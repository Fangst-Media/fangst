//! Opening `downloads.db` for reading only, as `fangst-dl report` does next to a daemon that may
//! be older or newer than the reader.

use fangst_downloads::Store;

const NZB: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
<file poster="tester" date="1700000000" subject="&quot;a.bin&quot; yEnc (1/1)">
<groups><group>alt.binaries.test</group></groups>
<segments><segment bytes="1000" number="1">part1@test</segment></segments>
</file>
</nzb>"#;

/// Every file in `dir` with its bytes, so any write or new file shows up.
fn snapshot(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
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
        .collect();
    files.sort();
    files
}

/// A database as an older daemon left it: every migration but the newest recorded.
async fn older_database(path: &std::path::Path) -> i64 {
    let store = Store::open(path).await.unwrap();
    store.add_nzb("Show.S01E01", None, 0, NZB).await.unwrap();
    store.close().await;
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    let newest: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ?")
        .bind(newest)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    newest
}

#[tokio::test]
async fn read_only_open_reports_an_older_schema_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("downloads.db");
    let newest = older_database(&path).await;
    let before = snapshot(dir.path());

    let store = Store::open_read_only(&path).await.unwrap();
    let schema = store.schema_version().await.unwrap();
    assert_eq!(schema.known, newest);
    assert_eq!(schema.applied, Some(newest - 1));
    assert!(!schema.matches());
    assert_eq!(store.list().await.unwrap().len(), 1);
    store.close().await;

    // SQLite's WAL coordination files may appear, as they do whenever the daemon runs; the
    // database itself must not change and no backup may be written.
    let after: Vec<_> = snapshot(dir.path())
        .into_iter()
        .filter(|(name, bytes)| {
            !(name.ends_with("-shm") || (name.ends_with("-wal") && bytes.is_empty()))
        })
        .collect();
    assert_eq!(
        before.iter().map(|(n, _)| n).collect::<Vec<_>>(),
        after.iter().map(|(n, _)| n).collect::<Vec<_>>(),
        "no backup or other file may appear"
    );
    assert!(before == after, "the database bytes changed");
}

#[tokio::test]
async fn read_only_open_refuses_a_missing_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("downloads.db");
    assert!(Store::open_read_only(&path).await.is_err());
    assert!(!path.exists());
}

#[tokio::test]
async fn current_schema_matches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("downloads.db");
    Store::open(&path).await.unwrap().close().await;
    let store = Store::open_read_only(&path).await.unwrap();
    assert!(store.schema_version().await.unwrap().matches());
}
