//! Usenet servers kept in the database, with passwords sealed under the master key.

use std::sync::Arc;
use std::time::Duration;

use fangst_bench::{Config, Library, MockServer};
use fangst_core::secret::MasterKey;
use fangst_downloads::{
    ConnectionTimeouts, Error, Password, Runner, ServerList, ServerSettings, Servers, Service,
    Status, Store, StoredServer,
};
use fangst_nntp::{Pool, ServerConfig};

const NONE: [StoredServer; 0] = [];

type Change = fn(&mut ServerSettings);

const TIMEOUTS: ConnectionTimeouts = ConnectionTimeouts {
    connect: Duration::from_secs(3),
    command: Duration::from_secs(9),
};

struct Setup {
    _dir: tempfile::TempDir,
    db: std::path::PathBuf,
    servers: Servers,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("downloads.db");
    let store = Store::open(&db).await.unwrap();
    let key = Arc::new(MasterKey::from_bytes(&[7; 32]));
    Setup {
        servers: Servers::new(&store, key),
        db,
        _dir: dir,
    }
}

fn settings(name: &str, priority: i64) -> ServerSettings {
    ServerSettings {
        name: name.to_owned(),
        host: format!("{name}.example.com"),
        port: 563,
        tls: true,
        username: Some("me".to_owned()),
        connections: 20,
        priority,
        backfill: false,
        enabled: true,
    }
}

#[tokio::test]
async fn servers_are_listed_by_priority_without_their_passwords() {
    let s = setup().await;
    let block = s
        .servers
        .add(&settings("block", 1), Some("block-pass-91f3"))
        .await
        .unwrap();
    let main = s
        .servers
        .add(&settings("main", 0), Some("main-pass-27ac"))
        .await
        .unwrap();

    let listed = s.servers.list().await.unwrap();
    let ids: Vec<i64> = listed.iter().map(|server| server.id).collect();
    assert_eq!(ids, [main, block]);
    assert_eq!(listed[0].settings, settings("main", 0));
    assert!(listed[0].has_password);

    assert_eq!(
        s.servers.password(main).await.unwrap().as_deref(),
        Some("main-pass-27ac")
    );
    let raw = std::fs::read(&s.db).unwrap();
    let wal = std::fs::read(s.db.with_extension("db-wal")).unwrap_or_default();
    for bytes in [&raw, &wal] {
        assert!(
            !bytes
                .windows("main-pass-27ac".len())
                .any(|w| w == b"main-pass-27ac"),
            "the password is stored sealed"
        );
    }
}

#[tokio::test]
async fn updating_a_server_keeps_its_password_unless_told_otherwise() {
    let s = setup().await;
    let id = s
        .servers
        .add(&settings("main", 0), Some("first-pass"))
        .await
        .unwrap();

    let mut changed = settings("main", 0);
    changed.connections = 40;
    s.servers
        .update(id, &changed, Password::Keep)
        .await
        .unwrap();
    assert_eq!(s.servers.list().await.unwrap()[0].settings.connections, 40);
    assert_eq!(
        s.servers.password(id).await.unwrap().as_deref(),
        Some("first-pass")
    );

    s.servers
        .update(id, &changed, Password::Set("second-pass".to_owned()))
        .await
        .unwrap();
    assert_eq!(
        s.servers.password(id).await.unwrap().as_deref(),
        Some("second-pass")
    );

    s.servers
        .update(id, &changed, Password::Clear)
        .await
        .unwrap();
    assert_eq!(s.servers.password(id).await.unwrap(), None);
    assert!(!s.servers.list().await.unwrap()[0].has_password);
}

#[tokio::test]
async fn deleting_a_server_removes_its_password_too() {
    let s = setup().await;
    let id = s
        .servers
        .add(&settings("main", 0), Some("gone-pass"))
        .await
        .unwrap();
    s.servers.delete(id).await.unwrap();
    assert_eq!(s.servers.list().await.unwrap(), NONE);
    assert_eq!(s.servers.password(id).await.unwrap(), None);
    assert!(matches!(
        s.servers.delete(id).await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        s.servers
            .update(id, &settings("main", 0), Password::Keep)
            .await,
        Err(Error::NotFound(_))
    ));
}

#[tokio::test]
async fn server_settings_are_checked_before_they_are_stored() {
    let s = setup().await;
    let bad: [(&str, Change); 7] = [
        ("empty host", |v| v.host = "  ".to_owned()),
        ("host with a space", |v| {
            v.host = "news example.com".to_owned();
        }),
        ("host with a newline", |v| {
            v.host = "news\n.example.com".to_owned();
        }),
        ("port 0", |v| v.port = 0),
        ("no connections", |v| v.connections = 0),
        ("too many connections", |v| v.connections = 10_000),
        ("multi-line name", |v| v.name = "a\nb".to_owned()),
    ];
    for (what, change) in bad {
        let mut value = settings("main", 0);
        change(&mut value);
        assert!(
            matches!(s.servers.add(&value, None).await, Err(Error::Invalid(_))),
            "{what}"
        );
    }
    assert_eq!(s.servers.list().await.unwrap(), NONE);

    let mut unnamed = settings("main", 0);
    unnamed.name = " ".to_owned();
    let id = s.servers.add(&unnamed, None).await.unwrap();
    let listed = s.servers.list().await.unwrap();
    assert_eq!(listed[0].id, id);
    assert_eq!(
        listed[0].settings.name, "main.example.com",
        "named after its host"
    );
}

#[tokio::test]
async fn enabled_servers_become_pools_in_order_with_their_passwords() {
    let s = setup().await;
    let mut block = settings("block", 1);
    block.backfill = true;
    block.tls = false;
    block.port = 119;
    s.servers.add(&block, None).await.unwrap();
    s.servers
        .add(&settings("main", 0), Some("main-pass"))
        .await
        .unwrap();
    let mut off = settings("off", 2);
    off.enabled = false;
    s.servers.add(&off, Some("off-pass")).await.unwrap();

    let pools = s.servers.pools(TIMEOUTS).await.unwrap();
    let names: Vec<&str> = pools.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["main", "block"], "disabled servers are left out");
    assert_eq!(
        pools.iter().map(|p| p.backfill).collect::<Vec<_>>(),
        [false, true]
    );

    let main = pools[0].pool.config();
    assert_eq!(main.host, "main.example.com");
    assert_eq!(main.port, 563);
    assert!(main.tls.is_some());
    assert_eq!(
        main.credentials,
        Some(("me".to_owned(), "main-pass".to_owned()))
    );
    assert_eq!(main.max_connections, 20);
    assert_eq!(main.connect_timeout, TIMEOUTS.connect);
    assert_eq!(main.command_timeout, TIMEOUTS.command);

    let block = pools[1].pool.config();
    assert!(block.tls.is_none());
    assert_eq!(
        block.credentials,
        Some(("me".to_owned(), String::new())),
        "a username without a password logs in with an empty one"
    );
}

#[tokio::test]
async fn usenet_jobs_wait_for_a_server_and_start_once_one_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let mut library = Library::new();
    library.add_file("payload.bin", &[7; 4000], 1000, "alt.binaries.test");
    let nzb = library.nzb();
    let mock = MockServer::start(library, Config::default()).await.unwrap();
    let service = Service::new(Runner {
        store: store.clone(),
        servers: ServerList::default(),
        root: dir.path().join("downloads"),
        options: fangst_usenet::Options {
            connections: 2,
            pipeline_depth: 2,
            retries: 1,
        },
        post_processors: Vec::new(),
    });
    let worker = tokio::spawn({
        let service = service.clone();
        async move { service.run().await }
    });
    let id = service
        .add_nzb("waits", None, 0, nzb.as_bytes())
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(store.get(id).await.unwrap().status, Status::Queued);

    service.set_servers(vec![fangst_usenet::Server::primary(Arc::new(Pool::new(
        ServerConfig {
            host: "127.0.0.1".to_owned(),
            port: mock.addr.port(),
            tls: None,
            credentials: None,
            max_connections: 2,
            connect_timeout: TIMEOUTS.connect,
            command_timeout: TIMEOUTS.command,
        },
    )))]);
    tokio::time::timeout(Duration::from_secs(10), async {
        while store.get(id).await.unwrap().status != Status::Completed {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the job ran once a server was set");
    worker.abort();
}
