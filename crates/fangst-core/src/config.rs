//! The config file, `<data-dir>/fangst.toml`, and how it layers over the built-in defaults.
//!
//! Four layers, each overriding the one before: the built-in `defaults.toml`, the config file,
//! `FANGST_<SECTION>__<KEY>` environment variables, and command-line flags. Every layer is a TOML
//! table and they merge key by key, so a layer only holds the keys it changes. The file holds the
//! tunables from `defaults.toml` plus the sections in [`Settings`]. Secrets never live in it: a
//! setting names an environment variable instead. Usenet servers are not here either; they live
//! in the database (decision record 0008) and `first_server` only seeds the first one.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
pub use toml::{Table, Value};

use crate::defaults::Defaults;

pub const FILE_NAME: &str = "fangst.toml";

/// Environment variables starting with this, followed by `<SECTION>__<KEY>`, override a setting.
pub const ENV_PREFIX: &str = "FANGST_";
const ENV_SEPARATOR: &str = "__";

/// Sections of the file that are settings rather than tunables from `defaults.toml`.
pub const SETTINGS_SECTIONS: [&str; 4] = ["folders", "first_server", "providers", "setup"];

/// Folder a missing `folders.downloads` resolves to, inside the data folder.
pub const DEFAULT_DOWNLOADS: &str = "downloads";

const HEADER: &str = "\
# Fangst settings. The web UI rewrites this file when settings change; comments are not kept.
# Any value from defaults.toml (see TUNING.md) can be overridden here under its own section.
# Passwords and tokens are never stored here: name an environment variable instead, or enter
# them in the web UI, which keeps them encrypted in downloads.db.
";

/// Written on first start, so the file exists to edit.
const TEMPLATE: &str = "
[folders]
# Where downloads go; relative to the data folder.
downloads = \"downloads\"

[providers]
# Optional parts to switch on, such as \"adapter-sabnzbd\" or \"notify-ntfy\".
enabled = []
";

#[derive(Debug)]
pub enum Error {
    Io(PathBuf, io::Error),
    /// The file or a variable is not valid TOML, or a value has the wrong type.
    Parse(String),
    /// Valid TOML that breaks a rule, such as an empty downloads folder.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Parse(why) | Self::Invalid(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

/// Everything the settings sections of the file hold.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folders: Folders,
    pub first_server: FirstServer,
    pub providers: Providers,
    pub setup: Setup,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Folders {
    /// Relative paths are inside the data folder. Defaults to [`DEFAULT_DOWNLOADS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads: Option<String>,
    /// The media library, checked for hardlinks with the downloads folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
}

impl Folders {
    #[must_use]
    pub fn downloads_path(&self, data_dir: &Path) -> PathBuf {
        resolve(
            data_dir,
            self.downloads.as_deref().unwrap_or(DEFAULT_DOWNLOADS),
        )
    }

    #[must_use]
    pub fn media_path(&self, data_dir: &Path) -> Option<PathBuf> {
        self.media.as_deref().map(|m| resolve(data_dir, m))
    }
}

/// `path` as is when absolute, else inside `base`.
#[must_use]
pub fn resolve(base: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    }
}

/// The usenet server saved on a start when the database has none (decision record 0008).
/// Values left out take the `[usenet]` defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FirstServer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Environment variable holding the password.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connections: Option<usize>,
    /// Never written. Read only to refuse it with a message saying where passwords go.
    #[serde(skip_serializing)]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Providers {
    /// Provider ids to switch on. In an environment variable, a comma-separated list works too.
    #[serde(deserialize_with = "crate::defaults::list_or_commas")]
    pub enabled: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Setup {
    /// Set when the first-run setup in the web UI finished, or by the environment for a daemon
    /// configured without it.
    pub completed: bool,
}

/// The effective values once every layer is merged.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub defaults: Defaults,
    pub settings: Settings,
}

/// The four layers, kept apart so the file can be rewritten without the others leaking into it.
#[derive(Debug, Clone)]
pub struct Layers {
    pub defaults: Table,
    pub file: Table,
    pub env: Table,
    pub flags: Table,
}

impl Layers {
    /// The built-in defaults under `file`, `env` and `flags`.
    ///
    /// # Errors
    /// Only if the built-in defaults file is broken, which its tests catch.
    pub fn new(file: Table, env: Table, flags: Table) -> Result<Self, Error> {
        Ok(Self {
            defaults: toml::from_str(crate::DEFAULTS_TOML)
                .map_err(|e| Error::Parse(format!("defaults.toml: {e}")))?,
            file,
            env,
            flags,
        })
    }

    #[must_use]
    pub fn with_file(&self, file: Table) -> Self {
        Self {
            file,
            ..self.clone()
        }
    }

    #[must_use]
    pub fn merged(&self) -> Table {
        let mut merged = self.defaults.clone();
        for layer in [&self.file, &self.env, &self.flags] {
            merge(&mut merged, layer.clone());
        }
        merged
    }

    /// Merges and checks every layer.
    ///
    /// # Errors
    /// [`Error::Parse`] for an unknown section or key or a value of the wrong type,
    /// [`Error::Invalid`] for settings that break a rule.
    pub fn resolve(&self) -> Result<Config, Error> {
        self.check_sections(&self.file, FILE_NAME)?;
        self.check_sections(&self.env, "the environment")?;
        let merged = self.merged();
        let defaults =
            Defaults::parse(&toml::to_string(&merged).map_err(|e| Error::Parse(e.to_string()))?)
                .map_err(|e| Error::Parse(format!("settings: {e}")))?;
        let settings: Settings = Value::Table(merged)
            .try_into()
            .map_err(|e| Error::Parse(format!("settings: {e}")))?;
        settings.validate()?;
        Ok(Config { defaults, settings })
    }

    fn check_sections(&self, layer: &Table, source: &str) -> Result<(), Error> {
        match layer.keys().find(|key| {
            !self.defaults.contains_key(*key) && !SETTINGS_SECTIONS.contains(&key.as_str())
        }) {
            Some(key) => Err(Error::Parse(format!(
                "{source} has an unknown section `{key}`"
            ))),
            None => Ok(()),
        }
    }

    /// Dotted names of every value the environment or a flag sets. Changing them in the file
    /// has no effect while they are set.
    #[must_use]
    pub fn locked(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        leaf_paths(&self.env, "", &mut paths);
        leaf_paths(&self.flags, "", &mut paths);
        paths
    }
}

fn leaf_paths(table: &Table, prefix: &str, out: &mut BTreeSet<String>) {
    for (key, value) in table {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            Value::Table(inner) => leaf_paths(inner, &path, out),
            _ => {
                out.insert(path);
            }
        }
    }
}

/// Copies `over` into `base`, descending into tables so `over` only replaces the keys it has.
pub fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(existing)), Value::Table(inner)) => merge(existing, inner),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// The `FANGST_<SECTION>__<KEY>` variables as a layer. `FANGST_TORRENT__MAX_ACTIVE=3` sets
/// `torrent.max_active`; more `__` go deeper. Values that read as a TOML boolean, integer, float,
/// array or quoted string take that type; anything else is text. Variables without `__`, such as
/// `FANGST_API_KEY`, are not settings and are skipped.
#[must_use]
pub fn env_layer(vars: impl IntoIterator<Item = (String, String)>) -> Table {
    let mut layer = Table::new();
    for (name, raw) in vars {
        let Some(rest) = name.strip_prefix(ENV_PREFIX) else {
            continue;
        };
        let path: Vec<String> = rest
            .split(ENV_SEPARATOR)
            .map(str::to_ascii_lowercase)
            .collect();
        if path.len() < 2 || path.iter().any(String::is_empty) {
            continue;
        }
        let mut nested = Table::new();
        insert_path(&mut nested, &path, env_value(&raw));
        merge(&mut layer, nested);
    }
    layer
}

/// Sets `path` in `table`, creating the tables on the way.
pub fn insert_path(table: &mut Table, path: &[String], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut current = table;
    for key in parents {
        let entry = current
            .entry(key.clone())
            .or_insert_with(|| Value::Table(Table::new()));
        if !entry.is_table() {
            *entry = Value::Table(Table::new());
        }
        let Value::Table(next) = entry else {
            return;
        };
        current = next;
    }
    current.insert(last.clone(), value);
}

fn env_value(raw: &str) -> Value {
    let trimmed = raw.trim();
    let typed = trimmed.starts_with('[')
        || trimmed.starts_with('"')
        || trimmed == "true"
        || trimmed == "false"
        || trimmed.parse::<i64>().is_ok()
        || trimmed.parse::<f64>().is_ok_and(f64::is_finite);
    if typed
        && let Ok(mut table) = toml::from_str::<Table>(&format!("v = {trimmed}"))
        && let Some(value) = table.remove("v")
    {
        return value;
    }
    Value::String(raw.to_owned())
}

impl Settings {
    /// # Errors
    /// [`Error::Invalid`] naming the first setting that breaks a rule.
    pub fn validate(&self) -> Result<(), Error> {
        if let Some(folder) = &self.folders.downloads
            && folder.trim().is_empty()
        {
            return Err(Error::Invalid(
                "folders.downloads can't be empty".to_owned(),
            ));
        }
        if self.first_server.password.is_some() {
            return Err(Error::Invalid(
                "first_server.password: passwords are not stored in settings; name an environment variable with first_server.password_env".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Reads the file, or `None` when there is none.
///
/// # Errors
/// When the file can't be read or isn't valid TOML.
pub fn read_file(path: &Path) -> Result<Option<Table>, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map(Some)
            .map_err(|e| Error::Parse(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Io(path.to_owned(), e)),
    }
}

/// Writes the starting file when there is none. Returns whether it did. `setup_completed` marks
/// the first-run setup done in it, for a data folder that was set up before the file existed.
///
/// # Errors
/// When the file can't be written.
pub fn ensure_file(path: &Path, setup_completed: bool) -> Result<bool, Error> {
    if path.exists() {
        return Ok(false);
    }
    let setup = if setup_completed {
        "\n[setup]\n# This data folder was in use before the settings file existed.\ncompleted = true\n"
    } else {
        ""
    };
    write_text(path, &format!("{HEADER}{TEMPLATE}{setup}"))?;
    Ok(true)
}

/// Replaces the file with `table`, through a temporary file so a crash leaves the old or the new
/// file, never half of one.
///
/// # Errors
/// When the table doesn't serialize or the file can't be written.
pub fn write_file(path: &Path, table: &Table) -> Result<(), Error> {
    let text = toml::to_string(table).map_err(|e| Error::Parse(e.to_string()))?;
    write_text(path, &format!("{HEADER}\n{text}"))
}

fn write_text(path: &Path, text: &str) -> Result<(), Error> {
    let io = |e| Error::Io(path.to_owned(), e);
    let temp = path.with_extension("toml.tmp");
    // A temp file left by a crash, or a link planted in its place, is removed rather than followed.
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io)?;
    file.write_all(text.as_bytes()).map_err(io)?;
    file.sync_all().map_err(io)?;
    drop(file);
    std::fs::rename(&temp, path).map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Table {
        toml::from_str(text).unwrap()
    }

    fn layers(file: &str, env: &[(&str, &str)], flags: &str) -> Layers {
        Layers::new(
            table(file),
            env_layer(env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))),
            table(flags),
        )
        .unwrap()
    }

    #[test]
    fn later_layers_win_key_by_key() {
        let config = layers(
            "[torrent]\nmax_active = 2\nlisten_port = 7000\n",
            &[("FANGST_TORRENT__MAX_ACTIVE", "3")],
            "[torrent]\nlisten_port = 7001\n",
        )
        .resolve()
        .unwrap();
        assert_eq!(config.defaults.torrent.max_active, 3);
        assert_eq!(config.defaults.torrent.listen_port, 7001);
        // Untouched values stay at the built-in default.
        assert!(config.defaults.torrent.dht);
        assert_eq!(config.defaults.notify.timeout_secs, 10);
    }

    #[test]
    fn env_values_take_their_toml_type_or_stay_text() {
        let env = env_layer([
            ("FANGST_TORRENT__DHT".to_owned(), "false".to_owned()),
            ("FANGST_TORRENT__SEED_RATIO".to_owned(), "2.5".to_owned()),
            ("FANGST_FOLDERS__DOWNLOADS".to_owned(), "/srv/dl".to_owned()),
            (
                "FANGST_FIRST_SERVER__USERNAME".to_owned(),
                "\"123\"".to_owned(),
            ),
            ("FANGST_API_KEY".to_owned(), "not a setting".to_owned()),
            ("HOME".to_owned(), "/root".to_owned()),
        ]);
        assert_eq!(
            env,
            table(
                "[torrent]\ndht = false\nseed_ratio = 2.5\n[folders]\ndownloads = \"/srv/dl\"\n[first_server]\nusername = \"123\"\n"
            )
        );
    }

    #[test]
    fn providers_take_a_list_or_commas() {
        let config = layers(
            "",
            &[("FANGST_PROVIDERS__ENABLED", "adapter-sabnzbd, notify-ntfy")],
            "",
        )
        .resolve()
        .unwrap();
        assert_eq!(
            config.settings.providers.enabled,
            ["adapter-sabnzbd", "notify-ntfy"]
        );
    }

    #[test]
    fn unknown_sections_and_keys_are_errors() {
        let err = layers("[torrents]\nmax_active = 1\n", &[], "")
            .resolve()
            .unwrap_err();
        assert!(err.to_string().contains("torrents"), "{err}");
        let err = layers("[torrent]\nmax_activ = 1\n", &[], "")
            .resolve()
            .unwrap_err();
        assert!(err.to_string().contains("max_activ"), "{err}");
        let err = layers("", &[("FANGST_NOPE__X", "1")], "")
            .resolve()
            .unwrap_err();
        assert!(err.to_string().contains("nope"), "{err}");
        let err = layers("[servers]\nhost = \"a\"\n", &[], "")
            .resolve()
            .unwrap_err();
        assert!(
            err.to_string().contains("servers"),
            "servers live in the database: {err}"
        );
    }

    #[test]
    fn a_password_in_settings_is_refused_with_where_it_belongs() {
        let err = layers(
            "[first_server]\nhost = \"news.example.com\"\npassword = \"placeholder\"\n",
            &[],
            "",
        )
        .resolve()
        .unwrap_err();
        assert!(err.to_string().contains("password_env"), "{err}");
    }

    #[test]
    fn an_empty_downloads_folder_is_refused() {
        let err = layers("[folders]\ndownloads = \" \"\n", &[], "")
            .resolve()
            .unwrap_err();
        assert!(err.to_string().contains("folders.downloads"), "{err}");
    }

    #[test]
    fn a_seed_ratio_out_of_range_is_refused_from_any_layer() {
        let err = layers("", &[("FANGST_TORRENT__SEED_RATIO", "-1.0")], "")
            .resolve()
            .unwrap_err();
        assert!(err.to_string().contains("seed_ratio"), "{err}");
    }

    #[test]
    fn locked_lists_what_env_and_flags_set() {
        let locked = layers(
            "[torrent]\nmax_active = 2\n",
            &[("FANGST_TORRENT__MAX_ACTIVE", "3")],
            "[torrent]\nenabled = false\n",
        )
        .locked();
        assert_eq!(
            locked.into_iter().collect::<Vec<_>>(),
            ["torrent.enabled", "torrent.max_active"]
        );
    }

    #[test]
    fn the_first_file_is_written_once_and_parses() {
        let dir = std::env::temp_dir().join(format!(
            "fangst-config-{}",
            crate::secret::random_token().unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        assert!(ensure_file(&path, false).unwrap());
        assert!(!ensure_file(&path, true).unwrap());
        let file = read_file(&path).unwrap().unwrap();
        let config = Layers::new(file, Table::new(), Table::new())
            .unwrap()
            .resolve()
            .unwrap();
        assert_eq!(
            config.settings.folders.downloads_path(&dir),
            dir.join("downloads")
        );
        assert!(!config.settings.setup.completed);
        write_file(&path, &table("[torrent]\nmax_active = 1\n")).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .starts_with("# Fangst settings")
        );
        assert_eq!(
            read_file(&path).unwrap().unwrap(),
            table("[torrent]\nmax_active = 1\n")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod upgrade_tests {
    use super::*;

    #[test]
    fn a_first_file_for_an_existing_install_is_written_as_set_up() {
        let dir = std::env::temp_dir().join(format!(
            "fangst-config-{}",
            crate::secret::random_token().unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        assert!(ensure_file(&path, true).unwrap());
        let file = read_file(&path).unwrap().unwrap();
        let config = Layers::new(file, Table::new(), Table::new())
            .unwrap()
            .resolve()
            .unwrap();
        assert!(config.settings.setup.completed);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_take_commas_from_a_variable() {
        let env = env_layer([
            (
                "FANGST_HTTP__TRUSTED_PROXIES".to_owned(),
                "10.0.0.2, 10.0.0.3".to_owned(),
            ),
            (
                "FANGST_SAFETY__BLOCKED_EXTENSIONS".to_owned(),
                "exe,bat".to_owned(),
            ),
        ]);
        let config = Layers::new(Table::new(), env, Table::new())
            .unwrap()
            .resolve()
            .unwrap();
        assert_eq!(
            config.defaults.http.trusted_proxies,
            ["10.0.0.2", "10.0.0.3"]
        );
        assert_eq!(config.defaults.safety.blocked_extensions, ["exe", "bat"]);
    }
}
