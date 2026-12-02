//! `fangst-dl report`: one zip a user can attach to a bug report.
//!
//! Settings are written from an allowlist: only fields known to be safe appear, and anything that
//! can carry a credential (usernames, tokens, URLs past their host, ntfy topics) only says whether
//! it is set. Job names, timelines and log files are free text from outside and can't be
//! allowlisted, so they are scrubbed instead: every credential the flags point at, URL paths and
//! queries, magnet links, archive passwords and the home folder are taken out.

use fangst_core::config::Config;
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
    // Read-only: a report never writes fangst.toml. Settings that don't parse are reported as such.
    let settings = crate::config::load(
        &args.serve.data_dir,
        crate::config::flag_layer(&args.serve),
        false,
    )
    .ok()
    .map(|(_, config, _)| config);
    for name in secret_variables(&args.serve, settings.as_ref()) {
        if env(name).is_none() {
            eprintln!(
                "warning: {name} is not set here, so its value can't be removed from logs; run the report with the daemon's environment"
            );
        }
    }
    let scrubber = Scrubber::new(
        known_secrets(&args.serve, settings.as_ref(), env),
        std::env::home_dir(),
    );

    let mut entries = vec![
        (
            "README.txt".to_owned(),
            readme(defaults.report.recent_jobs, args.logs.len()),
        ),
        ("machine.txt".to_owned(), machine(&args.serve.data_dir)),
        (
            "config.txt".to_owned(),
            // Folder paths can hold the home folder; everything else here is allowlisted.
            scrubber.scrub(&config(&args.serve, settings.as_ref(), env)),
        ),
        (
            "jobs.txt".to_owned(),
            scrubber.scrub(&jobs(&args.serve.data_dir, defaults.report.recent_jobs).await),
        ),
    ];
    // Logs are read before the zip exists, so a mistyped path leaves nothing half-written.
    for (i, path) in args.logs.iter().enumerate() {
        check_log_path(path, &args.serve.data_dir)?;
        let text = read_tail(path, defaults.report.max_log_bytes)?;
        entries.push((format!("logs/{}.log", i + 1), scrubber.scrub(&text)));
    }

    let out = args
        .out
        .unwrap_or_else(|| PathBuf::from(format!("fangst-report-{}.zip", unix_now())));
    write_zip(&out, &entries)?;
    println!("wrote {}", out.display());
    println!(
        "it lists job and file names, and paths may contain user names; read it before posting it publicly"
    );
    Ok(ExitCode::SUCCESS)
}

/// Every credential the daemon's settings give or point at, so free text can be scrubbed of them.
fn known_secrets(
    serve: &ServeArgs,
    settings: Option<&Config>,
    env: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let given = [
        serve.usenet.user.clone(),
        settings.and_then(|c| c.settings.first_server.username.clone()),
        serve.notify.webhook_url.clone(),
        serve.notify.ntfy_topic.clone(),
    ];
    secret_variables(serve, settings)
        .map(env)
        .chain(given)
        .flatten()
        .collect()
}

/// Names of the environment variables the settings say hold a credential.
fn secret_variables<'a>(
    serve: &'a ServeArgs,
    settings: Option<&'a Config>,
) -> impl Iterator<Item = &'a str> {
    [
        Some(serve.api_key_env.as_str()),
        serve.usenet.password_env.as_deref(),
        settings.and_then(|c| c.settings.first_server.password_env.as_deref()),
        serve.notify.webhook_token_env.as_deref(),
        serve.notify.ntfy_token_env.as_deref(),
        serve.notify.discord_webhook_env.as_deref(),
    ]
    .into_iter()
    .flatten()
}

/// `master.key`, `downloads.db` and its WAL files and backups hold the secrets the report keeps
/// out; a mistyped `--log` must not put them in the zip.
fn check_log_path(path: &Path, data_dir: &Path) -> anyhow::Result<()> {
    let file =
        std::fs::canonicalize(path).with_context(|| format!("opening {}", path.display()))?;
    let Ok(data_dir) = std::fs::canonicalize(data_dir) else {
        return Ok(());
    };
    let name = file
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    if file.parent() == Some(data_dir.as_path())
        && (name == "master.key" || name.starts_with("downloads.db"))
    {
        anyhow::bail!(
            "{} is {name} from the data folder, not a log; it holds secrets and stays out of the report",
            path.display()
        );
    }
    Ok(())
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
Job and file names are kept, and paths outside the home folder may contain user names. Read the
files before posting them publicly.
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
    settings: Option<&Config>,
    env: impl Fn(&str) -> Option<String>,
) -> String {
    // The error could quote a value from the file or a variable, so only its existence is told.
    let Some(config) = settings else {
        return "# The settings could not be read; `fangst-dl serve` with the same flags says why.\n"
            .to_owned();
    };
    let d = &config.defaults;
    let s = &config.settings;
    let first = &s.first_server;
    let notify = &serve.notify;
    let mut enabled = s.providers.enabled.clone();
    enabled.extend(serve.enabled_providers.iter().cloned());
    format!(
        "# The daemon's settings from fangst.toml, the environment and these flags. Credentials only
# say whether they are set.
api_key = {}
enabled = {}
setup_completed = {}

[http]
listen = {}
secure_cookie = {}
trusted_proxies = {}

[folders]
downloads = {}
media = {}

[first_server]
host = {}
port = {}
tls = {}
user = {}
password = {}
connections = {}

[usenet]
pipeline = {}
connect_timeout_secs = {}
command_timeout_secs = {}
retries = {}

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
        named_presence(Some(&serve.api_key_env), &env),
        crate::with_required_providers(&enabled).join(", "),
        s.setup.completed,
        d.http.listen,
        d.http.secure_cookie,
        d.http.trusted_proxies.len(),
        s.folders.downloads_path(&serve.data_dir).display(),
        optional(s.folders.media_path(&serve.data_dir).map(|p| p.display().to_string())),
        optional(first.host.as_ref()),
        first.port.unwrap_or(d.usenet.port),
        first.tls.unwrap_or(d.usenet.tls),
        presence(first.username.as_deref()),
        named_presence(first.password_env.as_deref(), &env),
        first.connections.unwrap_or(d.usenet.connections),
        d.usenet.pipeline,
        d.usenet.connect_timeout_secs,
        d.usenet.command_timeout_secs,
        d.usenet.retries,
        if d.torrent.enabled { "on" } else { "off" },
        d.torrent.listen_port,
        d.torrent.announce_port,
        d.torrent.dht,
        d.torrent.local_discovery,
        d.torrent.upnp,
        d.torrent.download_limit,
        d.torrent.upload_limit,
        d.torrent.max_active,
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
    // Read-only: no migration or backup touches the database of a daemon of another version.
    let store = fangst_downloads::Store::open_read_only(db).await?;
    let mut text = String::new();
    let listed = describe_jobs(&store, recent, &mut text).await;
    store.close().await;
    if let Err(e) = listed {
        writeln!(text, "could not read the jobs: {e:#}")?;
    }
    Ok(text)
}

async fn describe_jobs(
    store: &fangst_downloads::Store,
    recent: usize,
    text: &mut String,
) -> anyhow::Result<()> {
    let schema = store.schema_version().await?;
    if schema.matches() {
        writeln!(text, "schema version {}", schema.known)?;
    } else {
        writeln!(
            text,
            "schema version {} but this fangst-dl expects {}: the daemon and this command are different versions, so the jobs below may be incomplete",
            optional(schema.applied),
            schema.known
        )?;
    }
    let jobs = store.list().await?;
    writeln!(
        text,
        "{} jobs in all; the newest {} follow with their timelines. Times are unix seconds.",
        jobs.len(),
        recent.min(jobs.len())
    )?;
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
    Ok(())
}

/// The last `max_bytes` of a log file. A cut first line is dropped, since a credential split by
/// the cut would no longer match when scrubbing.
fn read_tail(path: &Path, max_bytes: u64) -> anyhow::Result<String> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let start = file.metadata()?.len().saturating_sub(max_bytes);
    // Pipes can't seek and report no length; they are read from the start instead.
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut bytes = Vec::new();
    // `take` bounds a file that grows while it is read, and a pipe that never ends.
    file.take(max_bytes)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {}", path.display()))?;
    if start == 0 {
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let cut = bytes
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |i| i + 1);
    Ok(format!(
        "[{} earlier bytes left out]\n{}",
        start + cut as u64,
        String::from_utf8_lossy(&bytes[cut..])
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
            Some(home) => replace_home(&text, home),
            None => text,
        }
    }
}

/// Replaces `home` with `~` only where it is a whole path, so `/home/al` leaves `/home/alice`.
fn replace_home(text: &str, home: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        let whole = !after
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
        out.push_str(&rest[..at]);
        out.push_str(if whole { "~" } else { home });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Where a URL or magnet link in running text ends.
fn ends_link(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')
}

/// The host of a link without its scheme. User info may hold `/`, `?` or `#`, so it runs to the
/// last `@`; an `@` later in the path only costs some of the host.
fn link_host(link: &str) -> &str {
    let after_user = link.rfind('@').map_or(link, |at| &link[at + 1..]);
    let end = after_user
        .find(['/', '?', '#', '\\'])
        .unwrap_or(after_user.len());
    &after_user[..end]
}

/// Scheme and host of a URL, without user info, path or query; anything else becomes `[redacted]`.
fn url_origin(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{}", link_host(rest)),
        None => REDACTED.to_owned(),
    }
}

/// The next `://`, or `:\/\/` as JSON escapes it, with the separator's length.
fn next_scheme_separator(text: &str) -> Option<(usize, usize)> {
    let plain = text.find("://").map(|at| (at, 3));
    let escaped = text.find(r":\/\/").map(|at| (at, 5));
    match (plain, escaped) {
        (Some(p), Some(e)) => Some(if p.0 < e.0 { p } else { e }),
        (p, e) => p.or(e),
    }
}

/// Keeps scheme and host of every URL; user info, path and query can carry tokens and passkeys.
fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((at, separator)) = next_scheme_separator(rest) {
        out.push_str(&rest[..at + separator]);
        let after = &rest[at + separator..];
        let end = after.find(ends_link).unwrap_or(after.len());
        let link = &after[..end];
        let host = link_host(link);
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
    const PREFIX: &str = "magnet:?";
    // ASCII lowercasing keeps every byte offset, so positions found here apply to `text`.
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    while let Some(found) = lower[done..].find(PREFIX) {
        let at = done + found;
        let body = at + PREFIX.len();
        out.push_str(&text[done..body]);
        out.push_str(REDACTED);
        done = body + text[body..].find(ends_link).unwrap_or(text.len() - body);
    }
    out.push_str(&text[done..]);
    out
}

/// Archive passwords ride along in job names as `{{password}}`. The pipeline reads one from the
/// last `{{` to the trailing `}}`, so a password may itself hold `}}`; on each line everything
/// from the first `{{` to the last `}}` goes.
fn redact_braced(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| match (line.find("{{"), line.rfind("}}")) {
            (Some(open), Some(close)) if close >= open + 2 => {
                format!("{}{REDACTED}{}", &line[..open + 2], &line[close..])
            }
            _ => line.to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Scrubber, check_log_path, read_tail, url_origin};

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
    fn report_scrub_drops_user_info_holding_path_characters() {
        assert_eq!(
            scrub("at https://u:pa/ss?x#y@host.example/p done"),
            "at https://host.example/[redacted] done"
        );
    }

    #[test]
    fn report_scrub_handles_json_escaped_urls() {
        assert_eq!(
            scrub(r#"{"url":"https:\/\/hooks.example.com\/x?t=secret"}"#),
            r#"{"url":"https:\/\/hooks.example.com/[redacted]"}"#
        );
    }

    #[test]
    fn report_scrub_hides_magnets_and_archive_passwords() {
        assert_eq!(
            scrub("got magnet:?xt=urn:btih:1&tr=https://t.example/pk now"),
            "got magnet:?[redacted] now"
        );
        assert_eq!(
            scrub("got MAGNET:?xt=urn:btih:1&tr=pk now"),
            "got MAGNET:?[redacted] now"
        );
        assert_eq!(
            scrub("Show.S01E01{{hunter2}} and {{open"),
            "Show.S01E01{{[redacted]}} and {{open"
        );
    }

    #[test]
    fn report_scrub_takes_the_archive_password_up_to_the_last_braces() {
        // The pipeline reads the password from the last `{{` to the trailing `}}`.
        assert_eq!(scrub("Show{{pa}}ss}} failed"), "Show{{[redacted]}} failed");
        assert_eq!(
            scrub("a{{x}}b{{c d}}\nnext {{y}}"),
            "a{{[redacted]}}\nnext {{[redacted]}}"
        );
    }

    #[test]
    fn report_scrub_replaces_the_home_folder() {
        assert_eq!(scrub("wrote /home/alice/data/a.bin"), "wrote ~/data/a.bin");
        assert_eq!(scrub("in /home/alice"), "in ~");
        let root = Scrubber::new(Vec::new(), Some(PathBuf::from("/")));
        assert_eq!(root.scrub("/data/a.bin"), "/data/a.bin");
    }

    #[test]
    fn report_scrub_replaces_home_only_at_a_path_boundary() {
        let al = Scrubber::new(Vec::new(), Some(PathBuf::from("/home/al")));
        assert_eq!(
            al.scrub("/home/alice/x and /home/al/y and /home/al"),
            "/home/alice/x and ~/y and ~"
        );
    }

    #[test]
    fn report_url_origin_drops_user_info_and_path() {
        assert_eq!(
            url_origin("https://u:p@ntfy.example.com/base?x=1"),
            "https://ntfy.example.com"
        );
        assert_eq!(
            url_origin("https://u:p/w@ntfy.example.com"),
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

    #[test]
    fn report_log_tail_survives_binary_and_oversize_logs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let mut bytes = vec![0xff_u8; 30];
        bytes.extend_from_slice(b"\nok\n");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            read_tail(&path, 5).unwrap(),
            "[31 earlier bytes left out]\nok\n"
        );
        assert!(read_tail(&path, 100).unwrap().ends_with("\nok\n"));

        std::fs::write(&path, [0xc3_u8; 40]).unwrap();
        assert_eq!(
            read_tail(&path, 10).unwrap(),
            "[40 earlier bytes left out]\n"
        );
    }

    #[test]
    fn report_refuses_data_files_as_logs() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "master.key",
            "downloads.db",
            "downloads.db-wal",
            "downloads.db.before-6.bak",
        ] {
            std::fs::write(dir.path().join(name), "x").unwrap();
            let err = check_log_path(&dir.path().join(name), dir.path()).unwrap_err();
            assert!(err.to_string().contains(name), "{err}");
        }
        let log = dir.path().join("fangst.log");
        std::fs::write(&log, "x").unwrap();
        check_log_path(&log, dir.path()).unwrap();
        // The same file reached through another spelling of the folder.
        let dotted = dir.path().join(".").join("master.key");
        assert!(check_log_path(&dotted, dir.path()).is_err());
    }
}
