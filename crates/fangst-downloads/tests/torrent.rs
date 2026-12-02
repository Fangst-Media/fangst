//! Torrent jobs in the shared queue, downloaded from seeders on 127.0.0.1 found through a local
//! tracker. DHT, local discovery and `UPnP` are off, so nothing leaves the machine.
//!
//! Assertions use the hash check, the timeline and the files on disk, never transfer counters or
//! sleeps, so they hold however fast the machine is.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fangst_bench::tracker::Tracker;
use fangst_downloads::{Change, Error, Event, Kind, Runner, Service, Status, Store, TorrentSource};
use fangst_torrent::{Config, Download, Engine, SeedLimits};

const TIMEOUT: Duration = Duration::from_mins(1);
const PIECE: u32 = 64 * 1024;
const A_LEN: usize = 1_500_000;
const B_LEN: usize = 700_001;
const TOTAL: u64 = (A_LEN + B_LEN) as u64;

/// Loopback listeners announce no port unless told one, and the tracker needs it to pair peers.
fn config() -> Config {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    Config {
        listen: ([127, 0, 0, 1], port).into(),
        announce_port: Some(port),
        dht: false,
        local_discovery: false,
        upnp: false,
        state_dir: None,
        download_limit: None,
        upload_limit: None,
    }
}

fn data(len: usize, seed: u32) -> Vec<u8> {
    (0..len)
        .map(|i| u32::try_from(i).unwrap().wrapping_mul(seed).to_le_bytes()[2])
        .collect()
}

/// The bytes of a.bin, in a.bin's own offsets, covered by pieces that lie entirely inside it.
/// File order in a generated torrent follows the directory listing, which differs between
/// platforms, so this reads the order from the torrent instead of assuming a.bin comes first.
fn a_pieces(torrent: &[u8]) -> std::ops::Range<usize> {
    let meta = fangst_torrent::inspect(torrent).unwrap();
    let mut offset = 0;
    let mut a_start = None;
    for file in &meta.files {
        if file.path == Path::new("a.bin") {
            a_start = Some(offset);
        }
        offset += usize::try_from(file.len).unwrap();
    }
    let total = offset;
    let a_start = a_start.unwrap();
    let a_end = a_start + A_LEN;
    let piece = PIECE as usize;
    let first = a_start.div_ceil(piece) * piece;
    // The torrent's last piece is short, so it lies inside a.bin whenever a.bin is the last file.
    let last = if a_end == total {
        a_end
    } else {
        a_end / piece * piece
    };
    (first - a_start)..(last - a_start)
}

fn write_release(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(folder.join("a.bin"), data(A_LEN, 2_654_435_761)).unwrap();
    std::fs::write(folder.join("b.bin"), data(B_LEN, 40_503)).unwrap();
}

/// Which pieces a seeder holds. Zeroed bytes fail the seeder's own check, so it never offers them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pieces {
    All,
    /// Only the pieces entirely inside a.bin (see [`a_pieces`]).
    OnlyA,
    /// Everything except the pieces entirely inside a.bin.
    WithoutA,
}

struct Swarm {
    tracker: Tracker,
    torrent: Vec<u8>,
    /// See [`a_pieces`].
    a: std::ops::Range<usize>,
    info_hash: String,
    source: PathBuf,
    dir: tempfile::TempDir,
}

impl Swarm {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tracker = Tracker::start().await.unwrap();
        let source = dir.path().join("source").join("Some.Release");
        write_release(&source);
        // Small pieces so a.bin holds whole ones.
        let torrent =
            fangst_torrent::create_torrent(&source, vec![tracker.announce_url()], Some(PIECE))
                .await
                .unwrap();
        let info_hash = fangst_torrent::inspect(&torrent).unwrap().info_hash;
        let a = a_pieces(&torrent);
        Self {
            tracker,
            torrent,
            a,
            info_hash,
            source,
            dir,
        }
    }

    /// Starts a seeder holding `pieces` and waits until the tracker knows it.
    async fn seeder(&self, pieces: Pieces) -> (Engine, Download) {
        let before = self.tracker.peer_count();
        let folder = self.dir.path().join(format!("seed-{before}"));
        write_release(&folder);
        let mut a = std::fs::read(folder.join("a.bin")).unwrap();
        match pieces {
            Pieces::All => {}
            Pieces::OnlyA => {
                a[..self.a.start].fill(0);
                a[self.a.end..].fill(0);
                std::fs::write(folder.join("b.bin"), vec![0u8; B_LEN]).unwrap();
            }
            Pieces::WithoutA => a[self.a.clone()].fill(0),
        }
        std::fs::write(folder.join("a.bin"), a).unwrap();
        let engine = Engine::start(config()).await.unwrap();
        let seed = engine.start_torrent(&self.torrent, &folder).await.unwrap();
        let expected = match pieces {
            Pieces::All => TOTAL,
            Pieces::OnlyA => self.a.len() as u64,
            Pieces::WithoutA => TOTAL - self.a.len() as u64,
        };
        assert_eq!(seed.kept_bytes(), expected);
        tokio::time::timeout(TIMEOUT, async {
            while self.tracker.peer_count() == before {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("seeder announced to the tracker");
        (engine, seed)
    }
}

/// A service with torrents on and usenet off; the usenet runner never connects anywhere.
fn service(store: Store, root: &Path, engine: Engine) -> Service {
    let runner = Runner {
        store,
        servers: vec![fangst_usenet::Server::primary(Arc::new(
            fangst_nntp::Pool::new(fangst_nntp::ServerConfig {
                host: "127.0.0.1".to_owned(),
                port: 0,
                tls: None,
                credentials: None,
                max_connections: 1,
                connect_timeout: Duration::from_secs(1),
                command_timeout: Duration::from_secs(1),
            }),
        ))],
        root: root.to_owned(),
        options: fangst_usenet::Options {
            connections: 1,
            pipeline_depth: 1,
            retries: 0,
        },
        post_processors: Vec::new(),
    };
    Service::new(runner).with_torrents(engine).without_usenet()
}

async fn wait_for(store: &Store, id: i64, status: Status) -> fangst_downloads::Job {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let job = store.get(id).await.unwrap();
            if job.status == status {
                return job;
            }
            assert_ne!(job.status, Status::Failed, "{:?}", job.error);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("job {id} never became {}", status.as_str()))
}

fn assert_same_files(a: &Path, b: &Path) {
    for name in ["a.bin", "b.bin"] {
        assert!(
            std::fs::read(a.join(name)).unwrap() == std::fs::read(b.join(name)).unwrap(),
            "{name} differs"
        );
    }
}

fn event<'a>(timeline: &'a [Event], kind: &str) -> Option<&'a Event> {
    timeline.iter().find(|e| e.kind == kind)
}

#[tokio::test]
async fn torrent_jobs_are_checked_and_stored_beside_usenet_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let source = dir.path().join("files");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("x.bin"), data(100_000, 7)).unwrap();
    let torrent = fangst_torrent::create_torrent(&source, Vec::new(), Some(PIECE))
        .await
        .unwrap();

    let file_job = store
        .add_torrent("From file", Some("tv"), 5, TorrentSource::File(&torrent))
        .await
        .unwrap();
    let magnet_job = store
        .add_torrent(
            "From magnet",
            None,
            0,
            TorrentSource::Magnet(
                "magnet:?xt=urn:btih:cab507494d02ebb1178b38f2e9d7be299c86b862&dn=x",
            ),
        )
        .await
        .unwrap();

    let job = store.get(file_job).await.unwrap();
    assert_eq!(job.kind, Kind::Torrent);
    assert_eq!(job.status, Status::Queued);
    assert_eq!(job.total_bytes, 100_000);
    assert_eq!(job.category.as_deref(), Some("tv"));
    assert_eq!(
        store.timeline(file_job).await.unwrap()[0].message,
        "added with 1 files, 100000 bytes"
    );
    assert_eq!(store.get(magnet_job).await.unwrap().total_bytes, 0);
    assert_eq!(
        store
            .next_queued_of(Kind::Torrent)
            .await
            .unwrap()
            .unwrap()
            .id,
        file_job
    );
    assert!(store.next_queued_of(Kind::Usenet).await.unwrap().is_none());

    assert!(matches!(
        store
            .add_torrent("again", None, 0, TorrentSource::File(&torrent))
            .await,
        Err(Error::DuplicateTorrent(id)) if id == file_job
    ));
    assert!(matches!(
        store
            .add_torrent("bad", None, 0, TorrentSource::File(b"not a torrent"))
            .await,
        Err(Error::InvalidTorrent(_))
    ));
    assert!(matches!(
        store
            .add_torrent("bad", None, 0, TorrentSource::Magnet("magnet:?dn=no-hash"))
            .await,
        Err(Error::InvalidTorrent(_))
    ));
    assert_eq!(store.list().await.unwrap().len(), 2);

    // Deleting the job frees the torrent to be added again.
    store.delete(file_job).await.unwrap();
    store
        .add_torrent("again", None, 0, TorrentSource::File(&torrent))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn service_downloads_a_torrent_file_and_a_magnet_link() {
    let swarm = Swarm::new().await;
    let _seeder = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let engine = Engine::start(config()).await.unwrap();
    let service = service(store.clone(), &dir.path().join("downloads"), engine);
    let worker = tokio::spawn({
        let service = service.clone();
        async move { service.run().await }
    });

    let from_file = service
        .add_torrent("From file", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    let job = wait_for(&store, from_file, Status::Completed).await;
    assert_same_files(&swarm.source, job.output_path.as_ref().unwrap());
    let status = service.torrent_status(from_file).await.unwrap().unwrap();
    assert_eq!(status.info_hash, swarm.info_hash);
    assert_eq!(
        status.have_bytes, TOTAL,
        "a finished torrent has every byte"
    );
    let mut files: Vec<(String, u64)> = status
        .files
        .iter()
        .map(|f| (f.path.clone(), f.bytes))
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            ("a.bin".to_owned(), A_LEN as u64),
            ("b.bin".to_owned(), B_LEN as u64)
        ]
    );
    let timeline = store.timeline(from_file).await.unwrap();
    assert_eq!(
        event(&timeline, "transfer").unwrap().message,
        format!("downloaded {TOTAL} bytes from peers")
    );
    assert!(event(&timeline, "resumed").is_none());

    // The same torrent can't be two jobs, so the magnet job takes over once the first is gone.
    service.delete(from_file, true).await.unwrap();
    assert!(!job.output_path.unwrap().exists());
    let link = format!(
        "magnet:?xt=urn:btih:{}&dn=Some.Release&tr={}",
        swarm.info_hash,
        swarm.tracker.announce_url()
    );
    let from_magnet = service
        .add_torrent(
            "From magnet",
            Some("movies"),
            0,
            TorrentSource::Magnet(&link),
        )
        .await
        .unwrap();
    let job = wait_for(&store, from_magnet, Status::Completed).await;
    assert_eq!(job.kind, Kind::Torrent);
    assert_eq!(job.total_bytes, 2_200_001);
    assert_same_files(&swarm.source, job.output_path.as_ref().unwrap());
    let kinds: Vec<String> = store
        .timeline(from_magnet)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            "added", "status", "metadata", "metadata", "transfer", "status"
        ]
    );
    worker.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_keeps_the_pieces_already_downloaded() {
    let swarm = Swarm::new().await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("downloads.db");
    let root = dir.path().join("downloads");

    // The first run can only get a.bin's pieces, so it is still downloading when it stops.
    let (first_seeder, _first_seed) = swarm.seeder(Pieces::OnlyA).await;
    let store = Store::open(&db).await.unwrap();
    let first_engine = Engine::start(config()).await.unwrap();
    let first = service(store.clone(), &root, first_engine.clone());
    let id = first
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    let worker = tokio::spawn({
        let first = first.clone();
        async move { first.run().await }
    });
    let job = wait_for(&store, id, Status::Downloading).await;
    let a_path = job.output_path.unwrap().join("a.bin");
    let want = std::fs::read(swarm.source.join("a.bin")).unwrap();
    tokio::time::timeout(TIMEOUT, async {
        loop {
            if let Ok(have) = std::fs::read(&a_path)
                && have.get(swarm.a.clone()) == Some(&want[swarm.a.clone()])
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the first run wrote a.bin's pieces");
    // The process stops: the queue and the engine go away with the job still downloading.
    worker.abort();
    first_engine.shutdown().await;
    first_seeder.shutdown().await;
    drop(first);
    assert_eq!(store.get(id).await.unwrap().status, Status::Downloading);

    // The only seeder left lacks a.bin's pieces, so finishing proves they were kept from disk.
    let (_second_seeder, _second_seed) = swarm.seeder(Pieces::WithoutA).await;
    let store = Store::open(&db).await.unwrap();
    let second = service(store.clone(), &root, Engine::start(config()).await.unwrap());
    let worker = tokio::spawn({
        let second = second.clone();
        async move { second.run().await }
    });
    let job = wait_for(&store, id, Status::Completed).await;
    worker.abort();

    assert_same_files(&swarm.source, job.output_path.as_ref().unwrap());
    let timeline = store.timeline(id).await.unwrap();
    assert_eq!(
        event(&timeline, "resumed").unwrap().message,
        format!(
            "resuming: {} of {TOTAL} bytes already on disk",
            swarm.a.len()
        )
    );
    let transfers: Vec<&str> = timeline
        .iter()
        .filter(|e| e.kind == "transfer")
        .map(|e| e.message.as_str())
        .collect();
    assert_eq!(
        transfers,
        [format!(
            "downloaded {} bytes from peers",
            TOTAL - swarm.a.len() as u64
        )]
    );
}

/// A magnet link only a local tracker without peers knows never gets its metadata, so its job holds
/// a slot until it is paused.
fn unseeded_magnet(n: u8, tracker: &Tracker) -> String {
    format!(
        "magnet:?xt=urn:btih:{}&dn=Nobody.Seeds.{n}&tr={}",
        format!("{n:02x}").repeat(20),
        tracker.announce_url()
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn no_more_torrents_run_than_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let engine = Engine::start(config()).await.unwrap();
    let tracker = Tracker::start().await.unwrap();
    let service =
        service(store.clone(), &dir.path().join("downloads"), engine).with_torrent_limit(2);
    let mut ids = Vec::new();
    for n in 1..=3 {
        let link = unseeded_magnet(n, &tracker);
        // Falling priority, so the first two are the ones that start.
        let priority = 10 - i64::from(n);
        ids.push(
            service
                .add_torrent("waits", None, priority, TorrentSource::Magnet(&link))
                .await
                .unwrap(),
        );
    }
    let mut changes = service.subscribe();
    let worker = tokio::spawn({
        let service = service.clone();
        async move { service.run().await }
    });
    wait_for(&store, ids[0], Status::Downloading).await;
    wait_for(&store, ids[1], Status::Downloading).await;
    // The lane would start the third right after the second; give it every chance to.
    let quiet = tokio::time::timeout(Duration::from_millis(500), async {
        while let Ok(change) = changes.recv().await {
            if change == fangst_downloads::Change::Updated(ids[2]) {
                return;
            }
        }
    })
    .await;
    assert!(
        quiet.is_err(),
        "the third torrent changed while two were running"
    );
    assert_eq!(store.get(ids[2]).await.unwrap().status, Status::Queued);
    let waiting = service.torrent_status(ids[2]).await.unwrap().unwrap();
    assert_eq!(waiting.info_hash, "03".repeat(20));
    assert!(waiting.files.is_empty(), "no metadata yet");
    assert_eq!(waiting.have_bytes, 0);
    assert!(
        service
            .torrent_status(ids[0] + 100)
            .await
            .unwrap()
            .is_none()
    );

    service.pause(ids[0]).await.unwrap();
    wait_for(&store, ids[2], Status::Downloading).await;
    assert_eq!(store.get(ids[1]).await.unwrap().status, Status::Downloading);
    worker.abort();
}

/// Waits until the job's seeding has ended and returns why, from its timeline.
async fn seeding_stopped(store: &Store, id: i64) -> String {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            if let Some(e) = event(&store.timeline(id).await.unwrap(), "seeding") {
                return e.message.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("seeding stopped in time")
}

/// Waits until a finished torrent job is in the engine, seeding.
async fn wait_seeding(service: &Service, id: i64) {
    tokio::time::timeout(TIMEOUT, async {
        while !service.torrent_status(id).await.unwrap().unwrap().seeding {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the finished torrent seeds");
}

fn no_limits() -> SeedLimits {
    SeedLimits::default()
}

fn ratio(limit: f64) -> SeedLimits {
    SeedLimits {
        ratio: Some(limit),
        time: None,
    }
}

#[tokio::test]
async fn seeding_limits_are_set_per_category() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let defaults = SeedLimits {
        ratio: Some(1.0),
        time: Some(Duration::from_hours(1)),
    };
    let service = service(store.clone(), &dir.path().join("downloads"), {
        Engine::start(config()).await.unwrap()
    })
    .with_seeding(defaults);

    assert!(
        matches!(
            service.category_seeding("tv").await,
            Err(Error::CategoryNotFound(name)) if name == "tv"
        ),
        "a category nobody created or uses is unknown"
    );
    assert!(matches!(
        service.set_category_seeding("tv", None).await,
        Err(Error::CategoryNotFound(_))
    ));
    service.create_category("tv").await.unwrap();
    let tv = service.category_seeding(" tv ").await.unwrap();
    assert_eq!(tv.name, "tv", "the stored name, trimmed");
    assert!(!tv.custom);
    assert_eq!(tv.limits, defaults);

    let own = SeedLimits {
        ratio: Some(2.5),
        time: None,
    };
    let movies = service
        .set_category_seeding("movies", Some(own))
        .await
        .unwrap();
    assert!(movies.custom);
    assert_eq!(
        store.categories().await.unwrap(),
        ["movies", "tv"],
        "setting limits creates the category"
    );
    let tv = service.set_category_seeding("tv", Some(own)).await.unwrap();
    assert!(tv.custom);
    assert_eq!(tv.limits, own);
    assert_eq!(store.category_seeding("tv").await.unwrap(), Some(own));

    let tv = service.set_category_seeding("tv", None).await.unwrap();
    assert!(!tv.custom);
    assert_eq!(tv.limits, defaults);
    assert_eq!(store.categories().await.unwrap(), ["movies", "tv"]);

    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                service.set_category_seeding("tv", Some(ratio(bad))).await,
                Err(Error::Invalid(_))
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        service.category_seeding("a\nb").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn seeding_stops_at_the_category_ratio_limit() {
    let swarm = Swarm::new().await;
    let (seeder, seed) = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let engine = Engine::start(config()).await.unwrap();
    // The defaults never stop seeding; only the category's ratio can.
    let service =
        service(store.clone(), &dir.path().join("downloads"), engine).with_seeding(no_limits());
    service
        .set_category_seeding("tv", Some(ratio(0.5)))
        .await
        .unwrap();
    let worker = tokio::spawn({
        let service = service.clone();
        async move { service.run().await }
    });
    let id = service
        .add_torrent(
            "Some.Release",
            Some("tv"),
            0,
            TorrentSource::File(&swarm.torrent),
        )
        .await
        .unwrap();
    let job = wait_for(&store, id, Status::Completed).await;
    wait_seeding(&service, id).await;

    // With the first seeder gone, a new peer can only get pieces from the finished job.
    seed.stop().await;
    seeder.shutdown().await;
    let leecher = Engine::start(config()).await.unwrap();
    let out = tempfile::tempdir().unwrap();
    let _download = leecher
        .start_torrent(&swarm.torrent, out.path())
        .await
        .unwrap();

    let why = seeding_stopped(&store, id).await;
    assert!(
        why.starts_with("seeding stopped: ratio ") && why.ends_with("reached the limit of 0.50"),
        "{why}"
    );
    assert!(store.seeding_done(id).await.unwrap());
    assert!(store.seeded(id).await.unwrap().uploaded_bytes >= TOTAL / 2);
    let status = service.torrent_status(id).await.unwrap().unwrap();
    assert!(!status.seeding);
    assert_eq!(store.get(id).await.unwrap().status, Status::Completed);
    assert_same_files(&swarm.source, job.output_path.as_ref().unwrap());
    worker.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn seeding_stops_at_the_time_limit_and_resumes_after_a_restart() {
    let swarm = Swarm::new().await;
    let _seeder = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("downloads.db");
    let root = dir.path().join("downloads");

    // The first run seeds without limits and stops while still seeding.
    let store = Store::open(&db).await.unwrap();
    let first_engine = Engine::start(config()).await.unwrap();
    let first = service(store.clone(), &root, first_engine.clone()).with_seeding(no_limits());
    let worker = tokio::spawn({
        let first = first.clone();
        async move { first.run().await }
    });
    let id = first
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    let job = wait_for(&store, id, Status::Completed).await;
    wait_seeding(&first, id).await;
    worker.abort();
    first_engine.shutdown().await;
    drop(first);
    assert!(!store.seeding_done(id).await.unwrap());

    // Nobody downloads from the second run, so only the time limit ends seeding.
    let store = Store::open(&db).await.unwrap();
    let second = service(store.clone(), &root, Engine::start(config()).await.unwrap())
        .with_seeding(SeedLimits {
            ratio: Some(1.0),
            time: Some(Duration::from_secs(1)),
        });
    let worker = tokio::spawn({
        let second = second.clone();
        async move { second.run().await }
    });
    let why = seeding_stopped(&store, id).await;
    assert!(why.starts_with("seeding stopped: seeded for "), "{why}");
    assert!(why.ends_with("the limit is 1 second"), "{why}");
    assert!(store.seeding_done(id).await.unwrap());
    assert!(store.seeded(id).await.unwrap().time >= Duration::from_secs(1));
    assert_same_files(&swarm.source, job.output_path.as_ref().unwrap());
    worker.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn seeding_after_a_restart_never_downloads_moved_files_again() {
    let swarm = Swarm::new().await;
    let _seeder = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("downloads.db");
    let root = dir.path().join("downloads");

    let store = Store::open(&db).await.unwrap();
    let first_engine = Engine::start(config()).await.unwrap();
    let first = service(store.clone(), &root, first_engine.clone()).with_seeding(no_limits());
    let worker = tokio::spawn({
        let first = first.clone();
        async move { first.run().await }
    });
    let id = first
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    let job = wait_for(&store, id, Status::Completed).await;
    wait_seeding(&first, id).await;
    worker.abort();
    first_engine.shutdown().await;
    drop(first);

    // A media manager moved a file away while the daemon was down.
    let folder = job.output_path.unwrap();
    std::fs::remove_file(folder.join("b.bin")).unwrap();
    let store = Store::open(&db).await.unwrap();
    let second = service(store.clone(), &root, Engine::start(config()).await.unwrap())
        .with_seeding(no_limits());
    let worker = tokio::spawn({
        let second = second.clone();
        async move { second.run().await }
    });
    let why = seeding_stopped(&store, id).await;
    assert!(why.contains("the files were moved or changed"), "{why}");
    assert!(store.seeding_done(id).await.unwrap());
    assert!(!folder.join("b.bin").exists());
    assert!(!second.torrent_status(id).await.unwrap().unwrap().seeding);
    worker.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_seeding_job_stops_seeding() {
    let swarm = Swarm::new().await;
    let _seeder = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let engine = Engine::start(config()).await.unwrap();
    let service = service(store.clone(), &dir.path().join("downloads"), engine.clone())
        .with_seeding(no_limits());
    let worker = tokio::spawn({
        let service = service.clone();
        async move { service.run().await }
    });
    let id = service
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    let job = wait_for(&store, id, Status::Completed).await;
    wait_seeding(&service, id).await;
    service.delete(id, true).await.unwrap();
    assert!(!job.output_path.unwrap().exists());
    // The engine no longer holds the torrent, so the same torrent can run again.
    let again = service
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    wait_for(&store, again, Status::Completed).await;
    worker.abort();
}

/// Runs a service until `id` completes and seeds, then stops it as a process stop would.
async fn complete_and_stop(swarm: &Swarm, db: &Path, root: &Path) -> (i64, PathBuf) {
    let store = Store::open(db).await.unwrap();
    let engine = Engine::start(config()).await.unwrap();
    let first = service(store.clone(), root, engine.clone()).with_seeding(no_limits());
    let worker = tokio::spawn({
        let first = first.clone();
        async move { first.run().await }
    });
    let id = first
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    let job = wait_for(&store, id, Status::Completed).await;
    wait_seeding(&first, id).await;
    worker.abort();
    engine.shutdown().await;
    (id, job.output_path.unwrap())
}

/// Windows refuses to move a folder while a file in it is still open, and the stopped engine
/// closes its handles shortly after shutdown returns.
async fn rename_when_closed(from: &std::path::Path, to: &std::path::Path) {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            match std::fs::rename(from, to) {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(e) => panic!("rename failed: {e}"),
            }
        }
    })
    .await
    .expect("the engine closed the files");
}

/// Waits until the service has handled `id` at start, which it announces as a change.
async fn wait_changed(changes: &mut tokio::sync::broadcast::Receiver<Change>, id: i64) {
    tokio::time::timeout(TIMEOUT, async {
        while changes.recv().await.unwrap() != Change::Updated(id) {}
    })
    .await
    .expect("the job was handled at start");
}

#[tokio::test(flavor = "multi_thread")]
async fn reseeding_waits_for_a_missing_job_folder() {
    let swarm = Swarm::new().await;
    let _seeder = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("downloads.db");
    let root = dir.path().join("downloads");
    let (id, folder) = complete_and_stop(&swarm, &db, &root).await;

    // The volume with the downloads is not mounted when the daemon starts.
    let away = dir.path().join("unmounted");
    rename_when_closed(&folder, &away).await;
    let store = Store::open(&db).await.unwrap();
    let second = service(store.clone(), &root, Engine::start(config()).await.unwrap())
        .with_seeding(no_limits());
    let mut changes = second.subscribe();
    let worker = tokio::spawn({
        let second = second.clone();
        async move { second.run().await }
    });
    wait_changed(&mut changes, id).await;
    worker.abort();
    assert!(
        !store.seeding_done(id).await.unwrap(),
        "tried again next start"
    );
    assert!(event(&store.timeline(id).await.unwrap(), "seeding").is_none());
    assert!(!folder.exists(), "nothing was created in its place");

    // Mounted again, the next start seeds.
    rename_when_closed(&away, &folder).await;
    let store = Store::open(&db).await.unwrap();
    let third = service(store.clone(), &root, Engine::start(config()).await.unwrap())
        .with_seeding(no_limits());
    let worker = tokio::spawn({
        let third = third.clone();
        async move { third.run().await }
    });
    wait_seeding(&third, id).await;
    worker.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_deleted_while_seeding_resumes_never_stops_the_queue() {
    let swarm = Swarm::new().await;
    let _seeder = swarm.seeder(Pieces::All).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("downloads.db");
    let root = dir.path().join("downloads");
    let (id, _) = complete_and_stop(&swarm, &db, &root).await;

    let store = Store::open(&db).await.unwrap();
    let second = service(store.clone(), &root, Engine::start(config()).await.unwrap())
        .with_seeding(no_limits());
    let worker = tokio::spawn({
        let second = second.clone();
        async move { second.run().await }
    });
    // Deleted while the start-up check of its files may still be running.
    second.delete(id, true).await.unwrap();
    let again = second
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    wait_for(&store, again, Status::Completed).await;
    assert!(!worker.is_finished(), "the queue still runs");
    worker.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_while_downloading_are_kept_when_the_job_pauses() {
    let swarm = Swarm::new().await;
    // The job can only get a.bin's pieces, so it is still downloading when it uploads them.
    let (first_seeder, first_seed) = swarm.seeder(Pieces::OnlyA).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let service = service(
        store.clone(),
        &dir.path().join("downloads"),
        Engine::start(config()).await.unwrap(),
    );
    let worker = tokio::spawn({
        let service = service.clone();
        async move { service.run().await }
    });
    let id = service
        .add_torrent("Some.Release", None, 0, TorrentSource::File(&swarm.torrent))
        .await
        .unwrap();
    tokio::time::timeout(TIMEOUT, async {
        while store.get(id).await.unwrap().downloaded_bytes < i64::try_from(swarm.a.len()).unwrap()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the job got a.bin's pieces");
    first_seed.stop().await;
    first_seeder.shutdown().await;

    // With the seeder gone, a new peer can only get pieces from the downloading job.
    let leecher = Engine::start(config()).await.unwrap();
    let out = tempfile::tempdir().unwrap();
    let download = leecher
        .start_torrent(&swarm.torrent, out.path())
        .await
        .unwrap();
    tokio::time::timeout(TIMEOUT, async {
        while download.have_bytes() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the leecher got a piece from the job");

    service.pause(id).await.unwrap();
    let uploaded = store.seeded(id).await.unwrap().uploaded_bytes;
    assert!(uploaded >= u64::from(PIECE), "{uploaded}");
    let status = service.torrent_status(id).await.unwrap().unwrap();
    assert_eq!(
        status.uploaded_bytes, uploaded,
        "without a live view the stored count shows"
    );
    worker.abort();
}
