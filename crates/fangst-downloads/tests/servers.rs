//! Usenet servers kept in the database, with passwords sealed under the master key.

use std::sync::Arc;

use fangst_core::secret::MasterKey;
use fangst_downloads::{Error, Password, ServerSettings, Servers, Store, StoredServer};

const NONE: [StoredServer; 0] = [];

type Change = fn(&mut ServerSettings);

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
