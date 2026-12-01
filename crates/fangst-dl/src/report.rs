//! `fangst-dl report`: one zip a user can attach to a bug report.
//!
//! Settings are written from an allowlist: only fields known to be safe appear, and anything that
//! can carry a credential (usernames, tokens, URLs past their host, ntfy topics) only says whether
//! it is set. Job names, timelines and log files are free text from outside and can't be
//! allowlisted, so they are scrubbed instead: every credential the flags point at, URL paths and
//! queries, magnet links, archive passwords and the home folder are taken out.

use std::fmt::Write as _;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;

use crate::ServeArgs;

const REDACTED: &str = "[redacted]";

#[derive(clap::Args)]
pub(crate) struct ReportArgs {
    /// Where the zip is written; an existing file is never replaced. Defaults to
    /// `fangst-report-<unix seconds>.zip` in the current folder.
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
    /// A saved copy of the daemon's output to include, such as from `docker logs fangst`.
    /// Repeatable.
    #[arg(long = "log", value_name = "FILE")]
    logs: Vec<PathBuf>,
    #[command(flatten)]
    serve: ServeArgs,
}

pub(crate) async fn run(args: ReportArgs) -> anyhow::Result<ExitCode> {
    let defaults = fangst_core::defaults::Defaults::builtin()?;
    let env = |name: &str| std::env::var(name).ok();
    let scrubber = Scrubber::new(known_secrets(&args.serve, env), std::env::home_dir());

    let mut entries = vec![
        (
            "README.txt".to_owned(),
            readme(defaults.report.recent_jobs, args.logs.len()),
        ),
        ("machine.txt".to_owned(), machine(&args.serve.data_dir)),
        ("config.txt".to_owned(), config(&args.serve, &defaults, env)),
        (
            "jobs.txt".to_owned(),
            scrubber.scrub(&jobs(&args.serve.data_dir, defaults.report.recent_jobs).await),
        ),
    ];
    // Logs are read before the zip exists, so a mistyped path leaves nothing half-written.
    for (i, path) in args.logs.iter().enumerate() {
        let text = read_tail(path, defaults.report.max_log_bytes)?;
        entries.push((format!("logs/{}.log", i + 1), scrubber.scrub(&text)));
    }

    let out = args
        .out
        .unwrap_or_else(|| PathBuf::from(format!("fangst-report-{}.zip", unix_now())));
    write_zip(&out, &entries)?;
    println!("wrote {}", out.display());
    println!("it lists job and file names; read it before posting it publicly");
    Ok(ExitCode::SUCCESS)
}

/// Every credential the daemon's flags give or point at, so free text can be scrubbed of them.
fn known_secrets(serve: &ServeArgs, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let named = [
        Some(serve.api_key_env.as_str()),
        serve.usenet.password_env.as_deref(),
        serve.notify.webhook_token_env.as_deref(),
        serve.notify.ntfy_token_env.as_deref(),
        serve.notify.discord_webhook_env.as_deref(),
    ];
    let given = [
        serve.usenet.user.clone(),
        serve.notify.webhook_url.clone(),
        serve.notify.ntfy_topic.clone(),
    ];
    named
        .into_iter()
        .flatten()
        .map(env)
        .chain(given)
        .flatten()
        .collect()
}

fn readme(recent_jobs: usize, logs: usize) -> String {
    format!(
        "Fangst bug report, written by `fangst-dl report`.

machine.txt  operating system, CPU count, Fangst version and free disk space; no host or user names
config.txt   the flags passed to the report; credentials, usernames, URLs past their host and
             ntfy topics only say whether they are set
jobs.txt     the newest {recent_jobs} jobs with their timelines
logs/        {logs} log file(s) given with --log, numbered in the order given

Removed from jobs.txt and logs/: every credential the flags name, the path and query of every
URL, magnet links, archive passwords written as {{{{password}}}}, and the home folder, shown as ~.
Not included: downloads.db, master.key, stored passwords, API keys and sessions.
Job and file names are kept. Read the files before posting them publicly.
"
    )
}

fn machine(data_dir: &Path) -> String {
    let cpus = std::thread::available_parallelism()
        .map_or_else(|_| "unknown".to_owned(), |n| n.to_string());
    let in_container =
        Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists();
    // A relative path that doesn't exist yet has no existing ancestor to measure.
    let free = std::path::absolute(data_dir)
        .ok()
        .and_then(|dir| fangst_downloads::free_space(&dir))
        .map_or_else(|| "unknown".to_owned(), |b| b.to_string());
    let database = std::fs::metadata(data_dir.join("downloads.db"))
        .map_or_else(|_| "missing".to_owned(), |m| format!("{} bytes", m.len()));
    let master_key = if data_dir.join("master.key").is_file() {
        "present"
    } else {
        "missing"
    };
    format!(
        "version = fangst-dl {}
os = {}
family = {}
arch = {}
cpus = {cpus}
container = {in_container}
data_folder_free_bytes = {free}
downloads_db = {database}
master_key = {master_key}
written_at = {}
",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::FAMILY,
        std::env::consts::ARCH,
        unix_now(),
    )
}

/// What a value that holds or names a credential may show.
fn presence(given: Option<&str>) -> &'static str {
    if given.is_some() { "set" } else { "none" }
}

/// For a flag naming an environment variable: whether the variable is there, never its value.
fn named_presence(name: Option<&str>, env: &impl Fn(&str) -> Option<String>) -> &'static str {
    match name.map(env) {
        Some(Some(_)) => "set",
        Some(None) => "named variable is not set",
        None => "none",
    }
}

fn optional(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "none".to_owned(), |v| v.to_string())
}

fn config(
    serve: &ServeArgs,
    defaults: &fangst_core::defaults::Defaults,
    env: impl Fn(&str) -> Option<String>,
) -> String {
    let usenet = &serve.usenet;
    let torrent = &serve.torrent;
    let notify = &serve.notify;
    format!(
        "# The flags this report was run with. Credentials only say whether they are set.
listen = {}
secure_cookie = {}
api_key = {}
enabled = {}

[usenet]
host = {}
port = {}
tls = {}
user = {}
password = {}
connections = {}
pipeline = {}
connect_timeout_secs = {}
command_timeout_secs = {}

[torrent]
engine = {}
port = {}
announce_port = {}
dht = {}
local_discovery = {}
upnp = {}
download_limit = {}
upload_limit = {}
max_active = {}

[notify]
webhook = {}
webhook_token = {}
ntfy_server = {}
ntfy_topic = {}
ntfy_token = {}
discord_webhook = {}
",
        serve.listen,
        serve.secure_cookie,
        named_presence(Some(&serve.api_key_env), &env),
        crate::with_required_providers(&serve.enabled_providers).join(", "),
        optional(usenet.host.as_ref()),
        usenet.port,
        !usenet.no_tls,
        presence(usenet.user.as_deref()),
        named_presence(usenet.password_env.as_deref(), &env),
        usenet.connections,
        usenet.pipeline,
        usenet.connect_timeout,
        usenet.command_timeout,
        if torrent.no_torrent { "off" } else { "on" },
        torrent.torrent_port.unwrap_or(defaults.torrent.listen_port),
        optional(torrent.torrent_announce_port),
        !torrent.no_dht,
        !torrent.no_local_discovery,
        !torrent.no_upnp,
        optional(torrent.torrent_download_limit),
        optional(torrent.torrent_upload_limit),
        torrent.max_active(&defaults.torrent),
        notify.webhook_url.as_deref().map_or_else(
            || "none".to_owned(),
            |url| format!("set, {}", url_origin(url))
        ),
        named_presence(notify.webhook_token_env.as_deref(), &env),
        url_origin(&notify.ntfy_url),
        presence(notify.ntfy_topic.as_deref()),
        named_presence(notify.ntfy_token_env.as_deref(), &env),
        named_presence(notify.discord_webhook_env.as_deref(), &env),
    )
}

/// Scheme and host of a URL, without user info, path or query; anything else becomes `[redacted]`.
fn url_origin(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return REDACTED.to_owned();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}")
}

async fn jobs(data_dir: &Path, recent: usize) -> String {
    let db = data_dir.join("downloads.db");
    // Opening a missing database would create one, and a mistyped --data-dir with it.
    if !db.is_file() {
        return "no downloads.db in the data folder, so there are no jobs to list\n".to_owned();
    }
    // A report is most needed when something is broken, so a database it can't read is reported
    // in the zip instead of stopping it.
    list_jobs(&db, recent)
        .await
        .unwrap_or_else(|e| format!("could not read the jobs: {e:#}\n"))
}

async fn list_jobs(db: &Path, recent: usize) -> anyhow::Result<String> {
    let store = fangst_downloads::Store::open(db).await?;
    let jobs = store.list().await?;
    let mut text = format!(
        "{} jobs in all; the newest {} follow with their timelines. Times are unix seconds.\n",
        jobs.len(),
        recent.min(jobs.len())
    );
    for job in jobs.iter().take(recent) {
        writeln!(
            text,
            "\njob {} {} {}\n  name: {}\n  category: {}\n  priority: {}\n  bytes: {} of {}\n  added: {}\n  finished: {}\n  error: {}\n  output: {}\n  timeline:",
            job.id,
            job.kind.as_str(),
            job.status.as_str(),
            job.name,
            optional(job.category.as_ref()),
            job.priority,
            job.downloaded_bytes,
            job.total_bytes,
            job.added_at,
            optional(job.finished_at),
            optional(job.error.as_ref()),
            optional(job.output_path.as_ref().map(|p| p.display())),
        )?;
        for event in store.timeline(job.id).await? {
            writeln!(text, "    {}  {}  {}", event.at, event.kind, event.message)?;
        }
    }
    Ok(text)
}

/// The last `max_bytes` of a log file. A cut first line is dropped, since a credential split by
/// the cut would no longer match when scrubbing.
fn read_tail(path: &Path, max_bytes: u64) -> anyhow::Result<String> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .with_context(|| format!("reading {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    if start == 0 {
        return Ok(text.into_owned());
    }
    let kept = text.split_once('\n').map_or("", |(_, rest)| rest);
    Ok(format!(
        "[{} earlier bytes left out]\n{kept}",
        len - kept.len() as u64
    ))
}

fn write_zip(path: &Path, entries: &[(String, String)]) -> anyhow::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // The report describes the setup; only its owner should read it until they share it.
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    let result = fill_zip(file, entries).with_context(|| format!("writing {}", path.display()));
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

fn fill_zip(file: std::fs::File, entries: &[(String, String)]) -> anyhow::Result<()> {
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o600);
    for (name, content) in entries {
        zip.start_file(name.as_str(), options)?;
        zip.write_all(content.as_bytes())?;
    }
    zip.finish()?.sync_all()?;
    Ok(())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Takes credentials and personal paths out of free text.
struct Scrubber {
    /// Longest first, so a secret that contains another is removed whole.
    secrets: Vec<String>,
    home: Option<String>,
}

impl Scrubber {
    fn new(mut secrets: Vec<String>, home: Option<PathBuf>) -> Self {
        secrets.retain(|s| !s.is_empty());
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
        // A home of `/` would turn every path separator into `~`.
        let home = home
            .filter(|h| h.parent().is_some())
            .map(|h| h.display().to_string());
        Self { secrets, home }
    }

    fn scrub(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for secret in &self.secrets {
            text = text.replace(secret.as_str(), REDACTED);
        }
        // Magnets first: their tracker URLs would otherwise be cut short and the rest kept.
        let text = redact_braced(&redact_urls(&redact_magnets(&text)));
        match &self.home {
            Some(home) => text.replace(home.as_str(), "~"),
            None => text,
        }
    }
}

/// Where a URL or magnet link in running text ends.
fn ends_link(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')
}

/// Keeps scheme and host of every URL; user info, path and query can carry tokens and passkeys.
fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        out.push_str(&rest[..at + 3]);
        let after = &rest[at + 3..];
        let end = after.find(ends_link).unwrap_or(after.len());
        let link = &after[..end];
        let authority_end = link.find(['/', '?', '#']).unwrap_or(link.len());
        let authority = &link[..authority_end];
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        out.push_str(host);
        if host.len() < link.len() {
            out.push('/');
            out.push_str(REDACTED);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// A magnet link carries tracker URLs with passkeys, so all of it goes.
fn redact_magnets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("magnet:?") {
        out.push_str(&rest[..at]);
        out.push_str("magnet:?");
        out.push_str(REDACTED);
        let after = &rest[at + "magnet:?".len()..];
        rest = &after[after.find(ends_link).unwrap_or(after.len())..];
    }
    out.push_str(rest);
    out
}

/// Archive passwords ride along in job names as `{{password}}`.
fn redact_braced(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        let Some(close) = rest[open + 2..].find("}}") else {
            break;
        };
        out.push_str(&rest[..open + 2]);
        out.push_str(REDACTED);
        out.push_str("}}");
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Scrubber, read_tail, url_origin};

    fn scrub(text: &str) -> String {
        Scrubber::new(
            vec!["abc".to_owned(), "abcdef".to_owned(), String::new()],
            Some(PathBuf::from("/home/alice")),
        )
        .scrub(text)
    }

    #[test]
    fn report_scrub_removes_known_secrets_longest_first() {
        assert_eq!(scrub("key abcdef and abc"), "key [redacted] and [redacted]");
    }

    #[test]
    fn report_scrub_keeps_only_the_url_host() {
        assert_eq!(
            scrub("posting to https://u:p@hooks.example.com:8443/x/y?token=t failed"),
            "posting to https://hooks.example.com:8443/[redacted] failed"
        );
        assert_eq!(
            scrub("at http://example.com done"),
            "at http://example.com done"
        );
        assert_eq!(
            scrub("url (\"https://example.com?a=1\")"),
            "url (\"https://example.com/[redacted]\")"
        );
    }

    #[test]
    fn report_scrub_hides_magnets_and_archive_passwords() {
        assert_eq!(
            scrub("got magnet:?xt=urn:btih:1&tr=https://t.example/pk now"),
            "got magnet:?[redacted] now"
        );
        assert_eq!(
            scrub("Show.S01E01{{hunter2}} and {{open"),
            "Show.S01E01{{[redacted]}} and {{open"
        );
    }

    #[test]
    fn report_scrub_replaces_the_home_folder() {
        assert_eq!(scrub("wrote /home/alice/data/a.bin"), "wrote ~/data/a.bin");
        let root = Scrubber::new(Vec::new(), Some(PathBuf::from("/")));
        assert_eq!(root.scrub("/data/a.bin"), "/data/a.bin");
    }

    #[test]
    fn report_url_origin_drops_user_info_and_path() {
        assert_eq!(
            url_origin("https://u:p@ntfy.example.com/base?x=1"),
            "https://ntfy.example.com"
        );
        assert_eq!(url_origin("not a url"), "[redacted]");
    }

    #[test]
    fn report_log_tail_drops_the_cut_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        std::fs::write(&path, "first secret-line\nsecond\nthird\n").unwrap();
        assert_eq!(
            read_tail(&path, 100).unwrap(),
            "first secret-line\nsecond\nthird\n"
        );
        let tail = read_tail(&path, 10).unwrap();
        assert!(tail.ends_with("\nthird\n"), "{tail}");
        assert!(!tail.contains("second"), "{tail}");
        assert!(tail.starts_with("[25 earlier bytes left out]"), "{tail}");
    }
}
