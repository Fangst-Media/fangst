//! The values in `defaults.toml`, typed.

use std::time::Duration;

use serde::{Deserialize, Deserializer};

/// Every section of `defaults.toml`. A section unknown here is ignored so a crate can add its own
/// section before it reads it through this type.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Defaults {
    pub notify: Notify,
    pub disk: Disk,
    pub progress: Progress,
    pub torrent: Torrent,
    pub extract: Extract,
    pub safety: Safety,
    pub auth: Auth,
    pub report: Report,
    pub usenet: Usenet,
    pub http: Http,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notify {
    pub timeout_secs: u64,
}

impl Notify {
    #[must_use]
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_secs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub min_free_bytes: u64,
    pub check_interval_secs: u64,
}

impl Disk {
    #[must_use]
    pub fn check_interval(&self) -> Duration {
        Duration::from_secs(self.check_interval_secs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub publish_interval_ms: u64,
    pub rate_window_secs: u64,
    pub persist_interval_secs: u64,
}

impl Progress {
    #[must_use]
    pub fn publish_interval(&self) -> Duration {
        Duration::from_millis(self.publish_interval_ms)
    }

    #[must_use]
    pub fn rate_window(&self) -> Duration {
        Duration::from_secs(self.rate_window_secs)
    }

    #[must_use]
    pub fn persist_interval(&self) -> Duration {
        Duration::from_secs(self.persist_interval_secs)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // Independent switches, each its own setting.
pub struct Torrent {
    /// Torrent jobs downloading at once; the rest wait in the queue.
    pub max_active: usize,
    /// TCP port peers connect to.
    pub listen_port: u16,
    pub enabled: bool,
    /// 0 means `listen_port`.
    pub announce_port: u16,
    pub dht: bool,
    pub local_discovery: bool,
    pub upnp: bool,
    /// Bytes per second across all torrents; 0 means no limit.
    pub download_limit: u32,
    pub upload_limit: u32,
    /// Bytes uploaded divided by the torrent's size at which a finished torrent stops seeding.
    /// Left out, there is no ratio limit; TOML has no null.
    #[serde(default)]
    pub seed_ratio: Option<f64>,
    /// Seconds a finished torrent seeds at most. Left out, there is no time limit.
    #[serde(default)]
    pub seed_time_secs: Option<u64>,
}

impl Torrent {
    #[must_use]
    pub fn seed_time(&self) -> Option<Duration> {
        self.seed_time_secs.map(Duration::from_secs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extract {
    pub delete_archives: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    /// Without the dot; compared ignoring case.
    #[serde(deserialize_with = "list_or_commas")]
    pub blocked_extensions: Vec<String>,
}

/// Sign-in rate limits of the daemon's API.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Auth {
    pub session_lifetime_secs: u64,
    pub session_idle_secs: u64,
    pub login_free_attempts: u32,
    pub login_base_delay_secs: u64,
    pub login_max_delay_secs: u64,
    pub login_forget_after_secs: u64,
    pub login_max_tracked: usize,
    pub account_free_attempts: u32,
    pub account_base_delay_ms: u64,
    pub account_max_delay_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Newest jobs whose timelines go in the zip.
    pub recent_jobs: usize,
    /// Kept from the end of each log file.
    pub max_log_bytes: u64,
}

/// What a usenet server gets for each setting it leaves out, and the queue's per-job options.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usenet {
    pub port: u16,
    pub tls: bool,
    pub connections: usize,
    pub pipeline: usize,
    pub connect_timeout_secs: u64,
    pub command_timeout_secs: u64,
    pub retries: u32,
}

impl Usenet {
    #[must_use]
    pub fn connect_timeout(&self) -> Duration {
        Duration::from_secs(self.connect_timeout_secs)
    }

    #[must_use]
    pub fn command_timeout(&self) -> Duration {
        Duration::from_secs(self.command_timeout_secs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Http {
    pub listen: String,
    pub secure_cookie: bool,
    /// Parsed by the daemon, which knows the address types.
    #[serde(deserialize_with = "list_or_commas")]
    pub trusted_proxies: Vec<String>,
}

/// A list, or text with commas: a `FANGST_*` variable can't easily hold a TOML array.
pub(crate) fn list_or_commas<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ListOrText {
        List(Vec<String>),
        Text(String),
    }
    Ok(match ListOrText::deserialize(deserializer)? {
        ListOrText::List(list) => list,
        ListOrText::Text(text) => text
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
    })
}

#[derive(Debug)]
pub enum Error {
    Toml(toml::de::Error),
    /// A value that parses but is out of its range.
    Range(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Toml(e) => write!(f, "invalid defaults: {e}"),
            Self::Range(what) => write!(f, "invalid defaults: {what}"),
        }
    }
}

impl std::error::Error for Error {}

impl Defaults {
    /// Parses a defaults file. Config files (#31) will layer on top of the built-in one.
    ///
    /// # Errors
    /// When the text is not valid TOML, or a value is missing, of the wrong type or out of range.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let defaults: Self = toml::from_str(text).map_err(Error::Toml)?;
        if let Some(ratio) = defaults.torrent.seed_ratio
            && !(ratio.is_finite() && ratio >= 0.0)
        {
            return Err(Error::Range(
                "torrent.seed_ratio must be a number of 0 or more",
            ));
        }
        Ok(defaults)
    }

    /// The defaults compiled into the binary.
    ///
    /// # Errors
    /// Only if `defaults.toml` itself is broken, which its tests catch.
    pub fn builtin() -> Result<Self, Error> {
        Self::parse(crate::DEFAULTS_TOML)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::Defaults;

    /// The built-in file with `edit` applied, as text.
    fn builtin_with(edit: impl FnOnce(&mut toml::Table)) -> String {
        let mut table: toml::Table = toml::from_str(crate::DEFAULTS_TOML).unwrap();
        edit(&mut table);
        toml::to_string(&table).unwrap()
    }

    fn section<'a>(table: &'a mut toml::Table, name: &str) -> &'a mut toml::Table {
        table.get_mut(name).unwrap().as_table_mut().unwrap()
    }

    #[test]
    fn builtin_defaults_parse() {
        let defaults = Defaults::builtin().unwrap();
        assert_eq!(defaults.notify.timeout_secs, 10);
        assert_eq!(defaults.disk.min_free_bytes, 5 * 1024 * 1024 * 1024);
        assert_eq!(defaults.disk.check_interval_secs, 60);
        assert_eq!(defaults.progress.publish_interval_ms, 1000);
        assert_eq!(defaults.progress.rate_window_secs, 5);
        assert_eq!(defaults.progress.persist_interval_secs, 10);
        assert_eq!(defaults.torrent.max_active, 5);
        assert_eq!(defaults.torrent.listen_port, 6881);
        assert_eq!(defaults.torrent.seed_ratio, Some(1.0));
        assert_eq!(
            defaults.torrent.seed_time(),
            Some(Duration::from_hours(7 * 24))
        );
        assert!(defaults.extract.delete_archives);
        assert_eq!(
            defaults.safety.blocked_extensions,
            [
                "exe", "lnk", "scr", "bat", "cmd", "com", "pif", "vbs", "js", "msi", "ps1"
            ]
        );
        assert_eq!(defaults.auth.session_lifetime_secs, 30 * 24 * 60 * 60);
        assert_eq!(defaults.auth.session_idle_secs, 7 * 24 * 60 * 60);
        assert_eq!(defaults.auth.login_free_attempts, 5);
        assert_eq!(defaults.auth.login_max_delay_secs, 15 * 60);
        assert_eq!(defaults.auth.account_free_attempts, 10);
        assert_eq!(defaults.auth.account_max_delay_secs, 30);
        assert_eq!(defaults.report.recent_jobs, 50);
        assert_eq!(defaults.report.max_log_bytes, 10 * 1024 * 1024);
        assert!(defaults.torrent.enabled && defaults.torrent.dht);
        assert_eq!(defaults.torrent.download_limit, 0);
        assert_eq!(defaults.usenet.port, 563);
        assert_eq!(defaults.usenet.connections, 8);
        assert_eq!(defaults.usenet.retries, 3);
        assert_eq!(defaults.http.listen, "127.0.0.1:7740");
        assert_eq!(defaults.http.trusted_proxies, Vec::<String>::new());
    }

    #[test]
    fn missing_value_is_an_error() {
        let text = builtin_with(|t| {
            section(t, "disk").remove("check_interval_secs");
        });
        let err = Defaults::parse(&text).unwrap_err();
        assert!(err.to_string().contains("check_interval_secs"), "{err}");
    }

    #[test]
    fn misspelled_key_is_an_error() {
        let text = builtin_with(|t| {
            let notify = section(t, "notify");
            let value = notify.remove("timeout_secs").unwrap();
            notify.insert("timeout_sec".into(), value);
        });
        assert!(Defaults::parse(&text).is_err());
    }

    #[test]
    fn seeding_limits_left_out_mean_no_limit() {
        let text = builtin_with(|t| {
            let torrent = section(t, "torrent");
            torrent.remove("seed_ratio");
            torrent.remove("seed_time_secs");
        });
        let torrent = Defaults::parse(&text).unwrap().torrent;
        assert_eq!(torrent.seed_ratio, None);
        assert_eq!(torrent.seed_time(), None);
    }

    #[test]
    fn seed_ratio_must_be_a_number_of_zero_or_more() {
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            let text = builtin_with(|t| {
                section(t, "torrent").insert("seed_ratio".into(), bad.into());
            });
            let err = Defaults::parse(&text).unwrap_err();
            assert!(err.to_string().contains("seed_ratio"), "{bad}: {err}");
        }
    }

    #[test]
    fn unknown_section_is_ignored() {
        let text = builtin_with(|t| {
            let mut later = toml::Table::new();
            later.insert("x".into(), 1.into());
            t.insert("later".into(), later.into());
        });
        assert_eq!(Defaults::parse(&text).unwrap().notify.timeout_secs, 10);
    }
}
