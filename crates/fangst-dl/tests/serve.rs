//! Boots the real binary with nothing optional configured: no usenet server, every adapter off,
//! and the torrent engine on with nothing that reaches past this machine (DHT, local discovery and
//! `UPnP` off), or off altogether.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Daemon {
    child: Child,
    addr: String,
    /// What the daemon printed up to its provider listing.
    banner: Vec<String>,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Keeps the torrent engine on this machine: a free port, no DHT, no multicast, no router.
const LOCAL_TORRENTS: &[&str] = &[
    "--torrent-port",
    "0",
    "--no-dht",
    "--no-local-discovery",
    "--no-upnp",
];

fn start(data_dir: &std::path::Path) -> Daemon {
    start_with(data_dir, LOCAL_TORRENTS)
}

fn start_with(data_dir: &std::path::Path, extra: &[&str]) -> Daemon {
    start_with_env(data_dir, extra, &[])
}

fn start_with_env(data_dir: &std::path::Path, extra: &[&str], env: &[(&str, &str)]) -> Daemon {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .args([
            "serve",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
        ])
        .args(extra)
        .env("FANGST_API_KEY", KEY)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut banner = Vec::new();
    loop {
        let mut line = String::new();
        if stdout.read_line(&mut line).unwrap() == 0 {
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut stderr)
                .unwrap();
            panic!("the daemon stopped after {banner:?}: {stderr}");
        }
        let line = line.trim().to_owned();
        let last = line.starts_with("providers:");
        banner.push(line);
        if last {
            break;
        }
    }
    let addr = banner[0]
        .strip_prefix("listening on ")
        .unwrap_or_else(|| panic!("{banner:?}"))
        .to_owned();
    Daemon {
        child,
        addr,
        banner,
    }
}

fn http(addr: &str, path: &str, key: Option<&str>) -> (u16, String) {
    request(addr, "GET", path, key, "")
}

fn request(addr: &str, method: &str, path: &str, key: Option<&str>, json: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).unwrap();
    let key_header = key.map_or_default(|k| format!("X-Api-Key: {k}\r\n"));
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{key_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
        json.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, response)
}

const KEY: &str = "a-long-enough-test-key-placeholder";

/// Adds a magnet link no peer can be found for, waits until the job has failed or `wait` passes,
/// and returns the job as the API shows it.
fn add_unresolvable_magnet(addr: &str, wait: std::time::Duration) -> String {
    let link = format!("magnet:?xt=urn:btih:{}&dn=Nobody", "ab".repeat(20));
    let (status, body) = request(
        addr,
        "POST",
        "/api/v1/jobs",
        Some(KEY),
        &format!(r#"{{"magnet":"{link}"}}"#),
    );
    assert_eq!(status, 201, "{body}");
    let id: String = body
        .split("\"id\":")
        .nth(1)
        .unwrap()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let deadline = std::time::Instant::now() + wait;
    loop {
        let (_, body) = http(addr, &format!("/api/v1/jobs/{id}"), Some(KEY));
        if body.contains("\"status\":\"failed\"") || std::time::Instant::now() > deadline {
            return body;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn torrents_run_without_a_usenet_server() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    assert!(
        daemon
            .banner
            .iter()
            .any(|l| l.starts_with("torrents: listening on ")),
        "{:?}",
        daemon.banner
    );
    // With every way to find peers off, the engine gives up on the link at once, which shows the
    // torrent lane picked the job up although no usenet server is configured.
    let job = add_unresolvable_magnet(&daemon.addr, std::time::Duration::from_secs(10));
    assert!(job.contains("\"status\":\"failed\""), "{job}");
    assert!(job.contains("resolve peers"), "{job}");
}

#[test]
fn boots_with_torrents_off_and_leaves_torrent_jobs_queued() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start_with(dir.path(), &["--no-torrent"]);
    assert!(
        daemon.banner.iter().any(|l| l.starts_with("torrents: off")),
        "{:?}",
        daemon.banner
    );
    assert_eq!(http(&daemon.addr, "/api/v1/health", None).0, 200);
    // Long enough for a running torrent lane to have failed the link, as in the test above.
    let job = add_unresolvable_magnet(&daemon.addr, std::time::Duration::from_secs(1));
    assert!(job.contains("\"status\":\"queued\""), "{job}");
}

#[test]
fn boots_with_nothing_optional_and_answers_health() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());

    let (status, body) = http(&daemon.addr, "/api/v1/health", None);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"status\":\"ok\""));
    assert_eq!(http(&daemon.addr, "/api/v1/jobs", None).0, 401);
    assert_eq!(
        http(
            &daemon.addr,
            "/api/v1/jobs",
            Some("a-long-enough-test-key-placeholder")
        )
        .0,
        200
    );
    assert!(dir.path().join("downloads.db").exists());
    assert_eq!(
        std::fs::read(dir.path().join("master.key")).unwrap().len(),
        32,
        "the master key is created on first start"
    );
}

// A placeholder, never a real credential.
const NEW_PASSWORD: &str = "placeholder-password";

fn login(addr: &str, password: &str) -> u16 {
    let body = format!(r#"{{"username":"admin","password":"{password}"}}"#);
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "POST /api/v1/auth/login HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn reset_password(data_dir: &std::path::Path, user: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fangst-dl"));
    command.args([
        "reset-password",
        "--data-dir",
        data_dir.to_str().unwrap(),
        "--user",
        user,
    ]);
    command
}

#[test]
fn reset_password_from_the_environment_or_stdin_lets_the_user_log_in() {
    let dir = tempfile::tempdir().unwrap();
    drop(start(dir.path()));

    let output = reset_password(dir.path(), "admin")
        .args(["--password-env", "FANGST_TEST_NEW_PASSWORD"])
        .env("FANGST_TEST_NEW_PASSWORD", NEW_PASSWORD)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains(NEW_PASSWORD));
    let daemon = start(dir.path());
    assert_eq!(login(&daemon.addr, NEW_PASSWORD), 200);
    drop(daemon);

    let mut child = reset_password(dir.path(), "ADMIN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"another-placeholder\r\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let daemon = start(dir.path());
    assert_eq!(login(&daemon.addr, "another-placeholder"), 200);
    assert_eq!(login(&daemon.addr, NEW_PASSWORD), 401);
}

#[test]
fn reset_password_refuses_unknown_users_wrong_folders_and_argv_passwords() {
    let dir = tempfile::tempdir().unwrap();
    let output = reset_password(dir.path(), "admin")
        .args(["--password-env", "FANGST_TEST_NEW_PASSWORD"])
        .env("FANGST_TEST_NEW_PASSWORD", NEW_PASSWORD)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--data-dir"));
    assert!(
        !dir.path().join("downloads.db").exists(),
        "a wrong folder is not turned into a new install"
    );

    drop(start(dir.path()));
    let output = reset_password(dir.path(), "nobody")
        .args(["--password-env", "FANGST_TEST_NEW_PASSWORD"])
        .env("FANGST_TEST_NEW_PASSWORD", NEW_PASSWORD)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no user named nobody"));

    let output = reset_password(dir.path(), "admin")
        .args(["--password", NEW_PASSWORD])
        .output()
        .unwrap();
    assert!(!output.status.success(), "there is no argument for it");
}

#[test]
fn refuses_an_api_key_under_32_characters() {
    let dir = tempfile::tempdir().unwrap();
    // 31 characters, one short; multi-byte characters count once each.
    for short in [
        "0123456789012345678901234567890",
        "æøå-012345678901234567890123456",
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
            .args([
                "serve",
                "--data-dir",
                dir.path().to_str().unwrap(),
                "--listen",
                "127.0.0.1:0",
            ])
            .env("FANGST_API_KEY", short)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{short}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("at least 32 characters"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn committed_openapi_document_is_current() {
    let path = manifest_dir().join("../../openapi/dl.json");
    let output = Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .args(["openapi".as_ref(), "--check".as_ref(), path.as_os_str()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn unknown_provider_stops_startup_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .args([
            "serve",
            "--data-dir",
            dir.path().to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
            "--enable",
            "notify-nope",
        ])
        .env("FANGST_API_KEY", KEY)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown provider `notify-nope`"));
}

/// The crate folder at run time. `env!("CARGO_MANIFEST_DIR")` is baked in at compile time, and a
/// build folder shared between git worktrees can hand back a test binary built in another (perhaps
/// deleted) worktree; cargo and nextest set the variable correctly for every run.
fn manifest_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("run through cargo or nextest"),
    )
}

fn server_flags(host: &str) -> Vec<&str> {
    let mut flags = LOCAL_TORRENTS.to_vec();
    flags.extend([
        "--host",
        host,
        "--port",
        "119",
        "--no-tls",
        "--user",
        "me",
        "--password-env",
        "FANGST_TEST_NNTP_PASSWORD",
        "--connections",
        "12",
    ]);
    flags
}

// A placeholder, never a real credential.
const NNTP_PASSWORD: &str = "placeholder-nntp-password";

#[tokio::test(flavor = "multi_thread")]
async fn the_host_flag_becomes_the_first_stored_server_once() {
    let dir = tempfile::tempdir().unwrap();
    let env = [("FANGST_TEST_NNTP_PASSWORD", NNTP_PASSWORD)];
    let first = start_with_env(dir.path(), &server_flags("news.first.invalid"), &env);
    assert!(
        first
            .banner
            .iter()
            .any(|l| l.contains("saved --host news.first.invalid as the first usenet server")),
        "{:?}",
        first.banner
    );
    assert!(
        first
            .banner
            .iter()
            .any(|l| l == "usenet servers: news.first.invalid"),
        "{:?}",
        first.banner
    );
    drop(first);

    let second = start_with_env(dir.path(), &server_flags("news.second.invalid"), &env);
    assert!(
        second
            .banner
            .iter()
            .any(|l| l.contains("--host is ignored")),
        "{:?}",
        second.banner
    );
    drop(second);

    let store = fangst_downloads::Store::open(&dir.path().join("downloads.db"))
        .await
        .unwrap();
    let key =
        fangst_core::secret::MasterKey::load_or_create(&dir.path().join("master.key")).unwrap();
    let servers = fangst_downloads::Servers::new(&store, std::sync::Arc::new(key));
    let stored = servers.list().await.unwrap();
    assert_eq!(stored.len(), 1, "{stored:?}");
    let settings = &stored[0].settings;
    assert_eq!(settings.host, "news.first.invalid");
    assert_eq!(settings.port, 119);
    assert!(!settings.tls);
    assert_eq!(settings.username.as_deref(), Some("me"));
    assert_eq!(settings.connections, 12);
    assert_eq!(
        servers.password(stored[0].id).await.unwrap().as_deref(),
        Some(NNTP_PASSWORD)
    );
}

#[test]
fn without_a_server_usenet_jobs_wait() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    assert!(
        daemon
            .banner
            .iter()
            .any(|l| l == "no usenet server configured; usenet jobs will wait in the queue"),
        "{:?}",
        daemon.banner
    );
}

#[test]
fn the_first_start_writes_a_settings_file_and_later_starts_keep_it() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path());
    assert!(
        first.banner.iter().any(|l| l.starts_with("wrote ")),
        "{:?}",
        first.banner
    );
    drop(first);
    let path = dir.path().join("fangst.toml");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("[folders]"), "{written}");

    std::fs::write(&path, "[providers]\nenabled = []\n").unwrap();
    let second = start(dir.path());
    assert!(
        !second.banner.iter().any(|l| l.starts_with("wrote ")),
        "{:?}",
        second.banner
    );
    drop(second);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[providers]\nenabled = []\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn environment_variables_alone_seed_the_first_server() {
    let dir = tempfile::tempdir().unwrap();
    let env = [
        ("FANGST_FIRST_SERVER__HOST", "news.env.invalid"),
        ("FANGST_FIRST_SERVER__PORT", "119"),
        ("FANGST_FIRST_SERVER__TLS", "false"),
        ("FANGST_FIRST_SERVER__USERNAME", "me"),
        (
            "FANGST_FIRST_SERVER__PASSWORD_ENV",
            "FANGST_TEST_NNTP_PASSWORD",
        ),
        ("FANGST_TEST_NNTP_PASSWORD", NNTP_PASSWORD),
    ];
    let daemon = start_with_env(dir.path(), LOCAL_TORRENTS, &env);
    assert!(
        daemon
            .banner
            .iter()
            .any(|l| l == "usenet servers: news.env.invalid"),
        "{:?}",
        daemon.banner
    );
    drop(daemon);

    let store = fangst_downloads::Store::open(&dir.path().join("downloads.db"))
        .await
        .unwrap();
    let key =
        fangst_core::secret::MasterKey::load_or_create(&dir.path().join("master.key")).unwrap();
    let servers = fangst_downloads::Servers::new(&store, std::sync::Arc::new(key));
    let stored = servers.list().await.unwrap();
    assert_eq!(stored[0].settings.port, 119);
    assert!(!stored[0].settings.tls);
    assert_eq!(
        servers.password(stored[0].id).await.unwrap().as_deref(),
        Some(NNTP_PASSWORD)
    );
}

#[test]
fn a_typo_in_the_settings_file_stops_the_start_and_names_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fangst.toml"), "[torrent]\nmax_activ = 2\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .args([
            "serve",
            "--data-dir",
            dir.path().to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
            "--no-torrent",
        ])
        .env("FANGST_API_KEY", KEY)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("max_activ"), "{stderr}");
}

/// The JSON body of a raw response; axum writes it compact, so tests match on its text.
fn json_body(response: &str) -> &str {
    response.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

fn setup_status(addr: &str) -> String {
    let (status, response) = http(addr, "/api/v1/setup", None);
    assert_eq!(status, 200, "{response}");
    json_body(&response).to_owned()
}

#[test]
fn a_fresh_start_needs_setup_until_it_is_completed() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    assert!(setup_status(&daemon.addr).contains(r#""completed":false"#));
    assert!(
        !setup_status(&daemon.addr).contains("password"),
        "an anonymous caller doesn't learn whether a password is set"
    );
    let (status, _) = request(&daemon.addr, "POST", "/api/v1/setup/complete", None, "");
    assert_eq!(status, 401, "completing needs a key");
    let (status, body) = request(
        &daemon.addr,
        "POST",
        "/api/v1/setup/complete",
        Some(KEY),
        "",
    );
    assert_eq!(status, 204, "{body}");
    assert!(setup_status(&daemon.addr).contains(r#""completed":true"#));
    drop(daemon);

    let again = start(dir.path());
    assert!(
        setup_status(&again.addr).contains(r#""completed":true"#),
        "remembered in fangst.toml"
    );
}

#[test]
fn the_environment_can_declare_setup_done() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start_with_env(
        dir.path(),
        LOCAL_TORRENTS,
        &[("FANGST_SETUP__COMPLETED", "true")],
    );
    assert!(setup_status(&daemon.addr).contains(r#""completed":true"#));
}

fn serve_once(dir: &std::path::Path, env: &[(&str, &str)]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .args([
            "serve",
            "--data-dir",
            dir.to_str().unwrap(),
            "--listen",
            "127.0.0.1:0",
            "--no-torrent",
        ])
        .env("FANGST_API_KEY", KEY)
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

#[test]
fn an_install_from_before_the_settings_file_is_not_set_up_again() {
    let dir = tempfile::tempdir().unwrap();
    drop(start(dir.path()));
    std::fs::remove_file(dir.path().join("fangst.toml")).unwrap();
    // The first start of the new version fails on a typo, after it wrote the file.
    let failed = serve_once(dir.path(), &[("FANGST_TORRENT__MAX_ACTIV", "2")]);
    assert!(!failed.status.success());
    let daemon = start(dir.path());
    assert!(setup_status(&daemon.addr).contains(r#""completed":true"#));
}

#[test]
fn setup_pinned_by_the_environment_cannot_be_finished_in_the_ui() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start_with_env(
        dir.path(),
        LOCAL_TORRENTS,
        &[("FANGST_SETUP__COMPLETED", "false")],
    );
    let (status, body) = request(
        &daemon.addr,
        "POST",
        "/api/v1/setup/complete",
        Some(KEY),
        "",
    );
    assert_eq!(status, 409, "{body}");
}

#[test]
fn a_downloads_folder_set_outside_the_ui_is_checked_at_start_too() {
    let dir = tempfile::tempdir().unwrap();
    let output = serve_once(dir.path(), &[("FANGST_FOLDERS__DOWNLOADS", "..")]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("data folder"), "{stderr}");
}

#[test]
fn the_data_folder_or_a_folder_holding_it_cannot_be_the_downloads_folder() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    let data = dir.path().to_str().unwrap().replace('\\', "/");
    for downloads in [data.as_str(), "..", "/"] {
        let (status, body) = request(
            &daemon.addr,
            "POST",
            "/api/v1/settings/folders/check",
            Some(KEY),
            &format!(r#"{{"downloads": "{downloads}"}}"#),
        );
        assert_eq!(status, 400, "{downloads}: {body}");
    }
}

#[test]
fn a_hand_edit_made_while_running_survives_a_save_from_the_ui() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    let path = dir.path().join("fangst.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("\n[torrent]\nmax_active = 2\n");
    std::fs::write(&path, text).unwrap();
    let (status, body) = request(
        &daemon.addr,
        "PUT",
        "/api/v1/settings/folders",
        Some(KEY),
        r#"{"downloads": "dl"}"#,
    );
    assert_eq!(status, 200, "{body}");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("max_active = 2"), "{saved}");
    assert!(saved.contains("downloads = \"dl\""), "{saved}");
}

#[test]
fn get_refuses_a_user_without_a_password_variable() {
    let dir = tempfile::tempdir().unwrap();
    // A real NZB, so get reaches the server settings instead of stopping on the file.
    let nzb = manifest_dir().join("../../fixtures/nzb/password-two-files.nzb");
    let output = Command::new(env!("CARGO_BIN_EXE_fangst-dl"))
        .args(["get", nzb.to_str().unwrap(), "--out"])
        .arg(dir.path().join("out"))
        .args(["--host", "news.invalid", "--user", "me"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--user needs --password-env"), "{stderr}");
}

#[test]
fn folders_are_checked_for_hardlinks_and_saved_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start(dir.path());
    let (status, body) = request(
        &daemon.addr,
        "POST",
        "/api/v1/settings/folders/check",
        Some(KEY),
        r#"{"downloads": "dl", "media": "media"}"#,
    );
    assert_eq!(status, 200, "{body}");
    let check = json_body(&body).to_owned();
    assert!(
        check.contains(r#""created":true,"writable":true"#),
        "{check}"
    );
    assert!(check.contains(r#""hardlinks":true"#), "{check}");

    let (status, body) = request(
        &daemon.addr,
        "PUT",
        "/api/v1/settings/folders",
        Some(KEY),
        r#"{"downloads": "dl", "media": "media"}"#,
    );
    assert_eq!(status, 200, "{body}");
    let saved = json_body(&body).to_owned();
    assert!(saved.contains(r#""downloads":"dl""#), "{saved}");
    assert!(saved.contains(r#""restart_required":true"#), "{saved}");
    let file = std::fs::read_to_string(dir.path().join("fangst.toml")).unwrap();
    assert!(file.contains("downloads = \"dl\""), "{file}");

    let (status, body) = request(
        &daemon.addr,
        "PUT",
        "/api/v1/settings/folders",
        Some(KEY),
        r#"{"downloads": " "}"#,
    );
    assert_eq!(status, 400, "{body}");
    drop(daemon);

    let again = start(dir.path());
    let (_, body) = request(
        &again.addr,
        "GET",
        "/api/v1/settings/folders",
        Some(KEY),
        "",
    );
    let folders = json_body(&body).to_owned();
    assert!(folders.contains(r#""restart_required":false"#), "{folders}");
    assert!(folders.contains(r#""media":"media""#), "{folders}");
}

#[test]
fn a_folder_set_by_the_environment_cannot_be_changed_in_the_ui() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = start_with_env(
        dir.path(),
        LOCAL_TORRENTS,
        &[("FANGST_FOLDERS__DOWNLOADS", "env-downloads")],
    );
    let (_, body) = request(
        &daemon.addr,
        "GET",
        "/api/v1/settings/folders",
        Some(KEY),
        "",
    );
    let folders = json_body(&body).to_owned();
    assert!(
        folders.contains(r#""downloads":"env-downloads""#),
        "{folders}"
    );
    assert!(
        folders.contains(r#""locked":["folders.downloads"]"#),
        "{folders}"
    );
    let (status, body) = request(
        &daemon.addr,
        "PUT",
        "/api/v1/settings/folders",
        Some(KEY),
        r#"{"downloads": "other"}"#,
    );
    assert_eq!(status, 409, "{body}");
}
