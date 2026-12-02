//! `fangst-dl report` against a data folder seeded with known secret values: the zip must hold
//! none of them, in any entry, while still describing the setup and the jobs.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;

// Placeholders, never real credentials. Each is distinctive so a hit can only mean a leak.
const API_KEY: &str = "report-api-key-4d7e19c2-9b31f0a6-e57c28d4";
const NNTP_USER: &str = "nntp-user-3f9a";
const NNTP_PASSWORD: &str = "nntp-password-a61b";
const STORED_SECRET: &str = "stored-secret-77c0";
const HOOK_PATH_TOKEN: &str = "path-token-91af";
const HOOK_QUERY_TOKEN: &str = "query-token-55d2";
const HOOK_BEARER: &str = "hook-bearer-e3d4";
const NTFY_TOPIC: &str = "topic-secret-8e2b";
const NTFY_TOKEN: &str = "tk_ntfy-6c1f";
const DISCORD_TOKEN: &str = "discord-token-0a9d";
const ARCHIVE_PASSWORD: &str = "archive-pass-7c1e";
const TRACKER_PASSKEY: &str = "passkey-0b3d";
const URL_PASSWORD: &str = "url-password-2e8f";
/// The pipeline reads an archive password up to the trailing `}}`, so it may hold `}}` itself.
const ARCHIVE_TAIL: &str = "tail-9d2a";
const MAGNET_PASSKEY: &str = "magnet-pk-41c7";
const JSON_TOKEN: &str = "json-token-6b2e";
const SLASH_PASSWORD: &str = "slash/pass-5e1a";

const NZB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
<file poster="tester" date="1700000000" subject="&quot;a.bin&quot; yEnc (1/1)">
<groups><group>alt.binaries.test</group></groups>
<segments><segment bytes="1000" number="1">part1@test</segment></segments>
</file>
</nzb>"#;

fn webhook_url() -> String {
    format!("https://hooks.example.com/hook/{HOOK_PATH_TOKEN}?token={HOOK_QUERY_TOKEN}")
}

fn discord_url() -> String {
    format!("https://discord.com/api/webhooks/123/{DISCORD_TOKEN}")
}

fn job_name() -> String {
    format!("Show.S01E01.1080p{{{{{ARCHIVE_PASSWORD}}}}}{ARCHIVE_TAIL}}}}}")
}

/// Fills `data_dir` the way a running daemon would, returning secrets that only exist there.
async fn seed(data_dir: &Path) -> Vec<String> {
    std::fs::create_dir_all(data_dir).unwrap();
    let store = fangst_downloads::Store::open(&data_dir.join("downloads.db"))
        .await
        .unwrap();
    let id = store
        .add_nzb(&job_name(), Some("tv"), 0, NZB.as_bytes())
        .await
        .unwrap();
    store
        .add_event(
            id,
            "notify",
            &format!(
                "notify-webhook failed at {} with {HOOK_BEARER}",
                webhook_url()
            ),
        )
        .await
        .unwrap();
    store
        .add_event(
            id,
            "metadata",
            &format!("magnet:?xt=urn:btih:abc&tr=https://t.example.org/{TRACKER_PASSKEY}"),
        )
        .await
        .unwrap();
    store
        .set_status(
            id,
            fangst_downloads::Status::Failed,
            Some(&format!(
                "tracker https://user:{URL_PASSWORD}@t.example.org/announce?passkey={TRACKER_PASSKEY} refused via MAGNET:?xt=urn:btih:abc&tr=https://t.example.org/{MAGNET_PASSKEY} for {}",
                job_name()
            )),
        )
        .await
        .unwrap();

    let key = Arc::new(
        fangst_core::secret::MasterKey::load_or_create(&data_dir.join("master.key")).unwrap(),
    );
    let auth = fangst_downloads::Auth::new(&store, key.clone())
        .await
        .unwrap();
    let user = auth.bootstrap(API_KEY).await.unwrap();
    let session = auth
        .start_session(
            user.id,
            Duration::from_secs(3600),
            Duration::from_secs(3600),
        )
        .await
        .unwrap();
    fangst_downloads::Secrets::new(&store, key)
        .put("usenet.password", STORED_SECRET)
        .await
        .unwrap();
    // Settled on disk, so a later comparison sees only what the report does.
    store.close().await;
    vec![session]
}

fn report(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .arg("report")
        .args(args)
        .env("FANGST_API_KEY", API_KEY)
        .env("FANGST_TEST_NNTP_PASSWORD", NNTP_PASSWORD)
        .env("FANGST_TEST_HOOK_TOKEN", HOOK_BEARER)
        .env("FANGST_TEST_NTFY_TOKEN", NTFY_TOKEN)
        .env("FANGST_TEST_DISCORD", discord_url())
        .env("HOME", home)
        .env("USERPROFILE", home)
        .output()
        .unwrap()
}

/// Every entry of the zip as (name, raw bytes).
fn entries(zip_path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip_path).unwrap()).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

fn text<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> &'a str {
    let (_, bytes) = entries
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no {name} in the zip"));
    std::str::from_utf8(bytes).unwrap()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// A log as the daemon would print it, with credentials and a path under the home folder.
fn write_log(home: &Path, data_dir: &Path) -> std::path::PathBuf {
    let log = home.join("fangst.log");
    let mut bytes = format!(
        "listening on 127.0.0.1:7740\n\
         key {API_KEY} user {NNTP_USER} password {NNTP_PASSWORD}\n\
         posting to {} and {}\n\
         wrote {}\n\
         event {{\"url\":\"https:\\/\\/hooks.example.com\\/x?t={JSON_TOKEN}\"}}\n\
         fetching https://u:{SLASH_PASSWORD}@h.example.com/a\n",
        discord_url(),
        webhook_url(),
        data_dir.join("downloads").join("a.bin").display()
    )
    .into_bytes();
    // Output from a crashed process or another tool need not be UTF-8.
    bytes.extend_from_slice(b"\xff\xfe binary tail\n");
    std::fs::write(&log, bytes).unwrap();
    log
}

/// Every file in `dir` with its bytes. SQLite's coordination files are left out: a reader may
/// create them, as every running daemon does.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&p).unwrap(),
            )
        })
        .filter(|(name, bytes)| {
            !(name.ends_with("-shm") || (name.ends_with("-wal") && bytes.is_empty()))
        })
        .collect();
    files.sort();
    files
}

fn assert_no_secret(entries: &[(String, Vec<u8>)], secrets: &[String], master_key: &[u8]) {
    use std::fmt::Write as _;
    let master_hex = master_key.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    });
    assert_ne!(entries.len(), 0);
    for (name, bytes) in entries {
        for secret in secrets {
            assert!(
                !contains(name.as_bytes(), secret.as_bytes()),
                "{secret} in the name {name}"
            );
            assert!(
                !contains(bytes, secret.as_bytes()),
                "{secret} in {name}: {}",
                String::from_utf8_lossy(bytes)
            );
        }
        assert!(!contains(bytes, master_key), "master.key in {name}");
        assert!(
            !contains(bytes, master_hex.as_bytes()),
            "master.key in {name}"
        );
    }
}

#[tokio::test]
async fn report_holds_no_secret_from_config_or_data() {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("fangst-data");
    let mut secrets = seed(&data_dir).await;
    let master_key = std::fs::read(data_dir.join("master.key")).unwrap();

    let log = write_log(home.path(), &data_dir);

    let out = home.path().join("report.zip");
    let webhook = webhook_url();
    let output = report(
        home.path(),
        &[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--log",
            log.to_str().unwrap(),
            "--host",
            "news.example.com",
            "--user",
            NNTP_USER,
            "--password-env",
            "FANGST_TEST_NNTP_PASSWORD",
            "--webhook-url",
            &webhook,
            "--webhook-token-env",
            "FANGST_TEST_HOOK_TOKEN",
            "--ntfy-url",
            &format!("https://{NNTP_USER}:{URL_PASSWORD}@ntfy.example.com/base"),
            "--ntfy-topic",
            NTFY_TOPIC,
            "--ntfy-token-env",
            "FANGST_TEST_NTFY_TOKEN",
            "--discord-webhook-env",
            "FANGST_TEST_DISCORD",
            "--enable",
            "notify-webhook",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    secrets.extend(
        [
            API_KEY,
            NNTP_USER,
            NNTP_PASSWORD,
            STORED_SECRET,
            HOOK_PATH_TOKEN,
            HOOK_QUERY_TOKEN,
            HOOK_BEARER,
            NTFY_TOPIC,
            NTFY_TOKEN,
            DISCORD_TOKEN,
            ARCHIVE_PASSWORD,
            ARCHIVE_TAIL,
            TRACKER_PASSKEY,
            URL_PASSWORD,
            MAGNET_PASSKEY,
            JSON_TOKEN,
            SLASH_PASSWORD,
        ]
        .map(str::to_owned),
    );
    secrets.push(home.path().display().to_string());
    let entries = entries(&out);
    assert_no_secret(&entries, &secrets, &master_key);

    let config = text(&entries, "config.txt");
    assert!(config.contains("news.example.com"), "{config}");
    assert!(config.contains("notify-webhook"), "{config}");
    assert!(config.contains("ntfy.example.com"), "{config}");
    let jobs = text(&entries, "jobs.txt");
    assert!(jobs.contains("Show.S01E01.1080p"), "{jobs}");
    assert!(jobs.contains("failed"), "{jobs}");
    assert!(jobs.contains("https://t.example.org/[redacted]"), "{jobs}");
    let machine = text(&entries, "machine.txt");
    assert!(machine.contains(std::env::consts::OS), "{machine}");
    assert!(machine.contains(env!("CARGO_PKG_VERSION")), "{machine}");
    let log = text(&entries, "logs/1.log");
    assert!(log.contains("listening on 127.0.0.1:7740"), "{log}");
    assert!(log.contains('~'), "{log}");
}

#[test]
fn report_on_a_missing_data_dir_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("typo");
    let out = home.path().join("report.zip");
    let output = report(
        home.path(),
        &[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!data_dir.exists());
    let entries = entries(&out);
    assert!(text(&entries, "jobs.txt").contains("no downloads.db"));
}

#[test]
fn report_never_overwrites_an_existing_file() {
    let home = tempfile::tempdir().unwrap();
    let out = home.path().join("report.zip");
    std::fs::write(&out, "keep me").unwrap();
    let output = report(
        home.path(),
        &[
            "--data-dir",
            home.path().join("data").to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep me");
}

#[tokio::test]
async fn report_leaves_the_data_folder_untouched() {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("data");
    seed(&data_dir).await;
    let before = snapshot(&data_dir);
    let out = home.path().join("report.zip");
    let output = report(
        home.path(),
        &[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let after = snapshot(&data_dir);
    assert_eq!(
        before.iter().map(|(n, _)| n).collect::<Vec<_>>(),
        after.iter().map(|(n, _)| n).collect::<Vec<_>>(),
        "no backup or other file may appear"
    );
    assert!(before == after, "the data folder changed");
    let entries = entries(&out);
    let jobs = text(&entries, "jobs.txt");
    assert!(jobs.contains("schema version"), "{jobs}");
    assert!(!jobs.contains("expects"), "{jobs}");
}

#[test]
fn report_warns_about_unset_variables() {
    let home = tempfile::tempdir().unwrap();
    let out = home.path().join("report.zip");
    let output = report(
        home.path(),
        &[
            "--data-dir",
            home.path().join("data").to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--host",
            "news.example.com",
            "--user",
            "someone",
            "--password-env",
            "FANGST_TEST_NEVER_SET",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("FANGST_TEST_NEVER_SET"), "{stderr}");
    let entries = entries(&out);
    let config = text(&entries, "config.txt");
    assert!(
        config.contains("password = named variable is not set"),
        "{config}"
    );
}

#[test]
fn report_refuses_the_master_key_as_a_log() {
    let home = tempfile::tempdir().unwrap();
    let data_dir = home.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let key = data_dir.join("master.key");
    std::fs::write(&key, "not a log").unwrap();
    let out = home.path().join("report.zip");
    let output = report(
        home.path(),
        &[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--log",
            key.to_str().unwrap(),
        ],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("master.key"));
    assert!(!out.exists());
}
