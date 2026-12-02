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
    /// The downloads folder this run uses, absolute; a saved change applies after a restart.
    running_downloads: PathBuf,
}

impl Setup {
    pub(crate) fn new(data_dir: &Path, layers: Layers, running_downloads: &Path) -> Self {
        Self {
            inner: Arc::new(Inner {
                data_dir: data_dir.to_owned(),
                layers: tokio::sync::Mutex::new(layers),
                running_downloads: absolute(running_downloads),
            }),
        }
    }
}

/// Absolute, with `.` and `..` resolved as text: `std::path::absolute` keeps `..`, which would let
/// `data/..` slip past the checks on where the downloads folder may be.
pub(crate) fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn failed(e: impl std::fmt::Display) -> SetupError {
    SetupError::Failed(e.to_string())
}

impl Inner {
    fn file_path(&self) -> PathBuf {
        self.data_dir.join(layered::FILE_NAME)
    }

    /// The file as it is on disk now, so a hand edit made while the daemon runs isn't lost by a
    /// save from the web UI.
    fn fresh(&self, layers: &mut Layers) -> Result<(), SetupError> {
        let file = layered::read_file(&self.file_path())
            .map_err(failed)?
            .unwrap_or_default();
        *layers = layers.with_file(file);
        Ok(())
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
        let downloads_path = absolute(&folders.downloads_path(&self.data_dir));
        Ok(FoldersDto {
            downloads: folders
                .downloads
                .clone()
                .unwrap_or_else(|| layered::DEFAULT_DOWNLOADS.to_owned()),
            media: folders.media.clone(),
            restart_required: downloads_path != self.running_downloads,
            downloads_path: downloads_path.display().to_string(),
            running_downloads_path: self.running_downloads.display().to_string(),
            media_path: folders
                .media_path(&self.data_dir)
                .map(|p| absolute(&p).display().to_string()),
            locked: locked_folders(layers),
        })
    }
}

fn locked_folders(layers: &Layers) -> Vec<String> {
    layers
        .locked()
        .into_iter()
        .filter(|key| key.starts_with("folders."))
        .collect()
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

/// Why `path` can't be the downloads folder: job folders would land in a filesystem root, or the
/// daemon's own files would sit among the downloads.
pub(crate) fn unsafe_downloads(path: &Path, data_dir: &Path) -> Option<String> {
    if path.parent().is_none() {
        return Some("a filesystem root can't be the downloads folder".to_owned());
    }
    let data_dir = absolute(data_dir);
    data_dir.starts_with(path).then(|| {
        format!(
            "the downloads folder can't be the data folder ({}) or a folder that holds it",
            data_dir.display()
        )
    })
}

fn check(data_dir: &Path, request: &FoldersInput) -> Result<FolderCheckResult, SetupError> {
    let downloads = request.downloads.trim();
    if downloads.is_empty() {
        return Err(SetupError::Invalid(
            "the downloads folder can't be empty".to_owned(),
        ));
    }
    let downloads_path = absolute(&layered::resolve(data_dir, downloads));
    if let Some(why) = unsafe_downloads(&downloads_path, data_dir) {
        return Err(SetupError::Invalid(why));
    }
    let downloads = check_folder(&downloads_path);
    let media = match media(request) {
        Some(m) => {
            let path = absolute(&layered::resolve(data_dir, m));
            if path.parent().is_none() {
                return Err(SetupError::Invalid(
                    "a filesystem root can't be the media folder".to_owned(),
                ));
            }
            Some(check_folder(&path))
        }
        None => None,
    };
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
            if layers.locked().contains("setup.completed") {
                return Err(SetupError::Locked(
                    "setup.completed is set by an environment variable or a flag, which wins over the settings file".to_owned(),
                ));
            }
            inner.fresh(&mut layers)?;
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
            let mut layers = inner.layers.lock().await;
            inner.fresh(&mut layers)?;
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
            inner.fresh(&mut layers)?;
            let current = inner.folders(&layers)?;
            let new_downloads = request.downloads.trim().to_owned();
            let new_media = media(&request).map(str::to_owned);
            let locked = |key: &str| current.locked.iter().any(|l| l == key);
            for (key, changed) in [
                ("folders.downloads", new_downloads != current.downloads),
                ("folders.media", new_media != current.media),
            ] {
                if changed && locked(key) {
                    return Err(SetupError::Locked(format!(
                        "{key} is set by an environment variable or a flag, which wins over the settings file"
                    )));
                }
            }
            let checked = check_blocking(inner.data_dir.clone(), request).await?;
            for folder in std::iter::once(&checked.downloads).chain(checked.media.as_ref()) {
                if let Some(problem) = &folder.problem {
                    return Err(SetupError::Invalid(format!("{}: {problem}", folder.path)));
                }
            }
            // A locked folder keeps what the file says, so a variable's value never ends up in the
            // file and outlives the variable.
            let mut file = layers.file.clone();
            let mut folders = file
                .get("folders")
                .and_then(Value::as_table)
                .cloned()
                .unwrap_or_default();
            if !locked("folders.downloads") {
                folders.insert("downloads".to_owned(), Value::String(new_downloads));
            }
            if !locked("folders.media") {
                match new_media {
                    Some(media) => {
                        folders.insert("media".to_owned(), Value::String(media));
                    }
                    None => {
                        folders.remove("media");
                    }
                }
            }
            file.insert("folders".to_owned(), Value::Table(folders));
            inner.replace_file(&mut layers, file)?;
            inner.folders(&layers)
        })
    }
}
