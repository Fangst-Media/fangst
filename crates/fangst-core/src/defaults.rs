//! The values in `defaults.toml`, typed.

use std::time::Duration;

use serde::Deserialize;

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
pub struct Torrent {
    /// Torrent jobs downloading at once; the rest wait in the queue.
    pub max_active: usize,
    /// TCP port peers connect to.
    pub listen_port: u16,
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

    /// Every section after `[disk]`, which the tests below don't vary.
    const REST: &str = "[progress]\npublish_interval_ms = 1\nrate_window_secs = 1\npersist_interval_secs = 1\n\
        [torrent]\nmax_active = 1\nlisten_port = 1\n\
        [extract]\ndelete_archives = true\n\
        [safety]\nblocked_extensions = [\"exe\"]\n\
        [auth]\nsession_lifetime_secs = 1\nsession_idle_secs = 1\nlogin_free_attempts = 1\nlogin_base_delay_secs = 1\nlogin_max_delay_secs = 1\n\
        login_forget_after_secs = 1\nlogin_max_tracked = 1\naccount_free_attempts = 1\n\
        account_base_delay_ms = 1\naccount_max_delay_secs = 1\n\
        [report]\nrecent_jobs = 1\nmax_log_bytes = 1\n";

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
    }

    #[test]
    fn missing_value_is_an_error() {
        let text = format!("[notify]\ntimeout_secs = 1\n[disk]\nmin_free_bytes = 1\n{REST}");
        let err = Defaults::parse(&text).unwrap_err();
        assert!(err.to_string().contains("check_interval_secs"), "{err}");
    }

    #[test]
    fn misspelled_key_is_an_error() {
        let text = format!(
            "[notify]\ntimeout_sec = 1\n[disk]\nmin_free_bytes = 1\ncheck_interval_secs = 1\n{REST}"
        );
        assert!(Defaults::parse(&text).is_err());
    }

    #[test]
    fn seeding_limits_left_out_mean_no_limit() {
        let text = format!(
            "[notify]\ntimeout_secs = 1\n[disk]\nmin_free_bytes = 1\ncheck_interval_secs = 1\n{REST}"
        );
        let torrent = Defaults::parse(&text).unwrap().torrent;
        assert_eq!(torrent.seed_ratio, None);
        assert_eq!(torrent.seed_time(), None);
    }

    #[test]
    fn seed_ratio_must_be_a_number_of_zero_or_more() {
        for bad in ["-1.0", "nan", "inf"] {
            let rest = REST.replace(
                "listen_port = 1\n",
                &format!("listen_port = 1\nseed_ratio = {bad}\n"),
            );
            let text = format!(
                "[notify]\ntimeout_secs = 1\n[disk]\nmin_free_bytes = 1\ncheck_interval_secs = 1\n{rest}"
            );
            let err = Defaults::parse(&text).unwrap_err();
            assert!(err.to_string().contains("seed_ratio"), "{bad}: {err}");
        }
    }

    #[test]
    fn unknown_section_is_ignored() {
        let text = format!(
            "[later]\nx = 1\n[notify]\ntimeout_secs = 1\n[disk]\nmin_free_bytes = 1\ncheck_interval_secs = 1\n{REST}"
        );
        assert_eq!(Defaults::parse(&text).unwrap().notify.timeout_secs, 1);
    }
}
