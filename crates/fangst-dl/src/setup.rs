//! The daemon's side of the first-run setup and folder settings: reads and rewrites the file
//! layer of the settings, and checks folders on this machine.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fangst_core::config::{self as layered, Layers, Table, Value};
use fangst_core::folders::{FolderCheck, check_folder, check_hardlink};
use fangst_dl_api::{
    FolderCheckResult, FolderStatus, FoldersDto, FoldersInput, SetupControl, SetupError,
};
use fangst_providers::BoxFuture;

pub(crate) struct Setup {
    inner: Arc<Inner>,
}

struct Inner {
    data_dir: PathBuf,
    /// Held across a read and the rewrite of the file, so two saves can't interleave.
    layers: tokio::sync::Mutex<Layers>,
    /// The downloads folder this run uses; a saved change applies after a restart.
    running_downloads: PathBuf,
}

impl Setup {
    pub(crate) fn new(data_dir: &Path, layers: Layers, running_downloads: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                data_dir: data_dir.to_owned(),
                layers: tokio::sync::Mutex::new(layers),
                running_downloads,
            }),
        }
    }
}

fn failed(e: impl std::fmt::Display) -> SetupError {
    SetupError::Failed(e.to_string())
}

impl Inner {
    fn file_path(&self) -> PathBuf {
        self.data_dir.join(layered::FILE_NAME)
    }

    /// Writes `file` and makes it the file layer, once the merged settings still resolve.
    fn replace_file(&self, layers: &mut Layers, file: Table) -> Result<(), SetupError> {
        let next = layers.with_file(file);
        next.resolve()
            .map_err(|e| SetupError::Invalid(e.to_string()))?;
        layered::write_file(&self.file_path(), &next.file).map_err(failed)?;
        *layers = next;
        Ok(())
    }

    fn folders(&self, layers: &Layers) -> Result<FoldersDto, SetupError> {
        let config = layers.resolve().map_err(failed)?;
        let folders = &config.settings.folders;
        let downloads_path = folders.downloads_path(&self.data_dir);
        Ok(FoldersDto {
            downloads: folders
                .downloads
                .clone()
                .unwrap_or_else(|| layered::DEFAULT_DOWNLOADS.to_owned()),
            media: folders.media.clone(),
            restart_required: downloads_path != self.running_downloads,
            downloads_path: downloads_path.display().to_string(),
            media_path: folders
                .media_path(&self.data_dir)
                .map(|p| p.display().to_string()),
            locked: layers
                .locked()
                .into_iter()
                .filter(|key| key.starts_with("folders."))
                .collect(),
        })
    }
}

fn status(check: FolderCheck) -> FolderStatus {
    FolderStatus {
        path: check.path.display().to_string(),
        created: check.created,
        writable: check.writable,
        problem: check.problem,
    }
}

/// `None` and blank both mean no media folder.
fn media(request: &FoldersInput) -> Option<&str> {
    request
        .media
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
}

fn check(data_dir: &Path, request: &FoldersInput) -> Result<FolderCheckResult, SetupError> {
    let downloads = request.downloads.trim();
    if downloads.is_empty() {
        return Err(SetupError::Invalid(
            "the downloads folder can't be empty".to_owned(),
        ));
    }
    let downloads = check_folder(&layered::resolve(data_dir, downloads));
    let media = media(request).map(|m| check_folder(&layered::resolve(data_dir, m)));
    let (hardlinks, hardlink_problem) = match &media {
        Some(media) if media.writable && downloads.writable => {
            match check_hardlink(&downloads.path, &media.path) {
                Ok(()) => (Some(true), None),
                Err(why) => (Some(false), Some(why)),
            }
        }
        _ => (None, None),
    };
    Ok(FolderCheckResult {
        downloads: status(downloads),
        media: media.map(status),
        hardlinks,
        hardlink_problem,
    })
}

async fn check_blocking(
    data_dir: PathBuf,
    request: FoldersInput,
) -> Result<FolderCheckResult, SetupError> {
    tokio::task::spawn_blocking(move || check(&data_dir, &request))
        .await
        .map_err(failed)?
}

impl SetupControl for Setup {
    fn completed(&self) -> BoxFuture<Result<bool, SetupError>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            let layers = inner.layers.lock().await;
            Ok(layers.resolve().map_err(failed)?.settings.setup.completed)
        })
    }

    fn complete(&self) -> BoxFuture<Result<(), SetupError>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            let mut layers = inner.layers.lock().await;
            let mut file = layers.file.clone();
            layered::insert_path(
                &mut file,
                &["setup".to_owned(), "completed".to_owned()],
                Value::Boolean(true),
            );
            inner.replace_file(&mut layers, file)
        })
    }

    fn folders(&self) -> BoxFuture<Result<FoldersDto, SetupError>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            let layers = inner.layers.lock().await;
            inner.folders(&layers)
        })
    }

    fn check_folders(
        &self,
        request: FoldersInput,
    ) -> BoxFuture<Result<FolderCheckResult, SetupError>> {
        let data_dir = self.inner.data_dir.clone();
        Box::pin(check_blocking(data_dir, request))
    }

    fn save_folders(&self, request: FoldersInput) -> BoxFuture<Result<FoldersDto, SetupError>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            let mut layers = inner.layers.lock().await;
            let current = inner.folders(&layers)?;
            let new_media = media(&request).map(str::to_owned);
            for (key, changed) in [
                (
                    "folders.downloads",
                    request.downloads.trim() != current.downloads,
                ),
                ("folders.media", new_media != current.media),
            ] {
                if changed && current.locked.iter().any(|locked| locked == key) {
                    return Err(SetupError::Locked(format!(
                        "{key} is set by an environment variable or a flag, which wins over the settings file"
                    )));
                }
            }
            let checked = check_blocking(inner.data_dir.clone(), request.clone()).await?;
            for folder in std::iter::once(&checked.downloads).chain(checked.media.as_ref()) {
                if let Some(problem) = &folder.problem {
                    return Err(SetupError::Invalid(format!("{}: {problem}", folder.path)));
                }
            }
            let mut file = layers.file.clone();
            let mut folders = Table::new();
            folders.insert(
                "downloads".to_owned(),
                Value::String(request.downloads.trim().to_owned()),
            );
            if let Some(media) = new_media {
                folders.insert("media".to_owned(), Value::String(media));
            }
            file.insert("folders".to_owned(), Value::Table(folders));
            inner.replace_file(&mut layers, file)?;
            inner.folders(&layers)
        })
    }
}
