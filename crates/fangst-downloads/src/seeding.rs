//! Seeding finished torrents until their category's limits, or the defaults, are reached.
//!
//! A finished torrent stays in the engine and keeps uploading; its job is already completed. What
//! it has seeded is written to the database every persist interval, so after a restart it picks
//! up where it was. Reaching a limit removes the torrent from the engine and keeps the files.

use std::sync::Mutex;
use std::time::Duration;

use fangst_torrent::{Download, SeedLimits, SeedStop, Seeded};

use crate::torrent::TorrentRunner;
use crate::{Error, Job, Kind, Status, Store, now};

/// What restarting a completed torrent's seeding came to.
pub(crate) enum Reseed {
    Seeding(Download),
    /// Seeding is over for good; the timeline says why.
    Done,
    /// Not this time, for this reason; the next start tries again.
    Later(String),
}

/// A category's seeding limits.
#[derive(Debug, Clone, PartialEq)]
pub struct CategorySeeding {
    /// As stored: trimmed.
    pub name: String,
    /// Whether the category sets its own limits instead of following the defaults.
    pub custom: bool,
    /// The limits its torrents seed to.
    pub limits: SeedLimits,
}

fn check_limits(limits: &SeedLimits) -> Result<(i64, Option<f64>, Option<i64>), Error> {
    if let Some(ratio) = limits.ratio
        && !(ratio.is_finite() && ratio >= 0.0)
    {
        return Err(Error::Invalid(
            "a seed ratio is a number of 0 or more".to_owned(),
        ));
    }
    let secs = limits
        .time
        .map(|t| {
            i64::try_from(t.as_secs())
                .map_err(|_| Error::Invalid("the seed time is too long".to_owned()))
        })
        .transpose()?;
    Ok((1, limits.ratio, secs))
}

fn limits_from_row(ratio: Option<f64>, secs: Option<i64>) -> SeedLimits {
    SeedLimits {
        ratio,
        time: secs.map(|s| Duration::from_secs(u64::try_from(s).unwrap_or(0))),
    }
}

fn seeded_from_row(uploaded: i64, secs: i64) -> Seeded {
    Seeded {
        uploaded_bytes: u64::try_from(uploaded).unwrap_or(0),
        time: Duration::from_secs(u64::try_from(secs).unwrap_or(0)),
    }
}

impl Store {
    /// The limits a category sets for itself; `None` when it follows the defaults.
    ///
    /// # Errors
    /// [`Error::Invalid`] for a bad name, [`Error::CategoryNotFound`] for an unknown one, or a
    /// database error.
    pub async fn category_seeding(&self, name: &str) -> Result<Option<SeedLimits>, Error> {
        let name = crate::categories::check(name)?;
        self.require_category(name).await?;
        let row: Option<(Option<f64>, Option<i64>)> = sqlx::query_as(
            "SELECT seed_ratio, seed_time_secs FROM categories WHERE name = ? AND seeding_custom = 1",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(ratio, secs)| limits_from_row(ratio, secs)))
    }

    /// Gives a category its own seeding limits, creating it if needed, or with `None` puts it
    /// back on the defaults. Torrents already seeding pick up the change at their next save.
    ///
    /// # Errors
    /// [`Error::Invalid`] for a bad name or a negative ratio, or a database error.
    pub async fn set_category_seeding(
        &self,
        name: &str,
        limits: Option<SeedLimits>,
    ) -> Result<(), Error> {
        let name = crate::categories::check(name)?;
        let (custom, ratio, secs) = match &limits {
            Some(limits) => check_limits(limits)?,
            None => (0, None, None),
        };
        if custom == 0 {
            self.require_category(name).await?;
            sqlx::query(
                "UPDATE categories SET seeding_custom = 0, seed_ratio = NULL, seed_time_secs = NULL
                 WHERE name = ?",
            )
            .bind(name)
            .execute(&self.pool)
            .await?;
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO categories (name, created_at, seeding_custom, seed_ratio, seed_time_secs)
             VALUES (?, ?, 1, ?, ?)
             ON CONFLICT (name) DO UPDATE SET seeding_custom = 1,
                 seed_ratio = excluded.seed_ratio, seed_time_secs = excluded.seed_time_secs",
        )
        .bind(name)
        .bind(now())
        .bind(ratio)
        .bind(secs)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// [`Error::CategoryNotFound`] unless the category was created or a job carries it.
    async fn require_category(&self, name: &str) -> Result<(), Error> {
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM categories WHERE name = ?1)
                 OR EXISTS (SELECT 1 FROM jobs WHERE category = ?1)",
        )
        .bind(name)
        .fetch_one(&self.pool)
        .await?;
        if known {
            Ok(())
        } else {
            Err(Error::CategoryNotFound(name.to_owned()))
        }
    }

    /// The limits for a job's torrent: its category's own, else `defaults`.
    async fn job_seed_limits(&self, id: i64, defaults: SeedLimits) -> Result<SeedLimits, Error> {
        let row: Option<(Option<f64>, Option<i64>)> = sqlx::query_as(
            "SELECT c.seed_ratio, c.seed_time_secs FROM jobs j
             JOIN categories c ON c.name = j.category AND c.seeding_custom = 1
             WHERE j.id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map_or(defaults, |(ratio, secs)| limits_from_row(ratio, secs)))
    }

    /// What a torrent job has seeded in earlier runs.
    ///
    /// # Errors
    /// [`Error::NotFound`] when the job is not a torrent job.
    pub async fn seeded(&self, id: i64) -> Result<Seeded, Error> {
        let (uploaded, secs): (i64, i64) =
            sqlx::query_as("SELECT uploaded_bytes, seeded_secs FROM torrent_jobs WHERE job_id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(Error::NotFound(id))?;
        Ok(seeded_from_row(uploaded, secs))
    }

    /// Whether a torrent job has stopped seeding for good.
    ///
    /// # Errors
    /// [`Error::NotFound`] when the job is not a torrent job.
    pub async fn seeding_done(&self, id: i64) -> Result<bool, Error> {
        sqlx::query_scalar("SELECT seeding_done FROM torrent_jobs WHERE job_id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(Error::NotFound(id))
    }

    /// Saves what a running torrent has uploaded over every run. The count only grows, so an
    /// older reading arriving late never lowers it.
    pub(crate) async fn record_uploaded(&self, id: i64, uploaded_bytes: u64) -> Result<(), Error> {
        sqlx::query(
            "UPDATE torrent_jobs SET uploaded_bytes = MAX(uploaded_bytes, ?) WHERE job_id = ?",
        )
        .bind(i64::try_from(uploaded_bytes).unwrap_or(i64::MAX))
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn record_seeded(&self, id: i64, seeded: Seeded) -> Result<(), Error> {
        sqlx::query(
            "UPDATE torrent_jobs SET uploaded_bytes = MAX(uploaded_bytes, ?), seeded_secs = ?
             WHERE job_id = ?",
        )
        .bind(i64::try_from(seeded.uploaded_bytes).unwrap_or(i64::MAX))
        .bind(i64::try_from(seeded.time.as_secs()).unwrap_or(i64::MAX))
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Marks seeding as over for good, with why on the timeline.
    async fn finish_seeding(&self, id: i64, seeded: Seeded, why: &str) -> Result<(), Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE torrent_jobs SET uploaded_bytes = MAX(uploaded_bytes, ?), seeded_secs = ?,
                 seeding_done = 1
             WHERE job_id = ?",
        )
        .bind(i64::try_from(seeded.uploaded_bytes).unwrap_or(i64::MAX))
        .bind(i64::try_from(seeded.time.as_secs()).unwrap_or(i64::MAX))
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO job_events (job_id, at, kind, message) VALUES (?, ?, 'seeding', ?)",
        )
        .bind(id)
        .bind(now())
        .bind(why)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Completed torrent jobs that were still seeding when the last run stopped, oldest first.
    pub(crate) async fn unfinished_seeds(&self) -> Result<Vec<Job>, Error> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT j.id FROM jobs j JOIN torrent_jobs t ON t.job_id = j.id
             WHERE j.kind = ? AND j.status = ? AND t.seeding_done = 0 ORDER BY j.id",
        )
        .bind(Kind::Torrent.as_str())
        .bind(Status::Completed.as_str())
        .fetch_all(&self.pool)
        .await?;
        let mut jobs = Vec::with_capacity(ids.len());
        for id in ids {
            jobs.push(self.get(id).await?);
        }
        Ok(jobs)
    }
}

fn describe_duration(time: Duration) -> String {
    let secs = time.as_secs();
    if secs == 1 {
        "1 second".to_owned()
    } else if secs < 120 {
        format!("{secs} seconds")
    } else if secs < 2 * 3600 {
        format!("{} minutes", secs / 60)
    } else {
        format!("{} hours", secs / 3600)
    }
}

fn describe_stop(stop: SeedStop, limits: SeedLimits, total_bytes: u64, seeded: Seeded) -> String {
    let ratio = fangst_torrent::share_ratio(seeded.uploaded_bytes, total_bytes);
    match (stop, limits.ratio, limits.time) {
        (SeedStop::Ratio, Some(limit), _) => {
            format!("seeding stopped: ratio {ratio:.2} reached the limit of {limit:.2}")
        }
        (SeedStop::Time, _, Some(limit)) => format!(
            "seeding stopped: seeded for {} at ratio {ratio:.2}, the limit is {}",
            describe_duration(seeded.time),
            describe_duration(limit)
        ),
        _ => format!("seeding stopped at ratio {ratio:.2}"),
    }
}

impl TorrentRunner {
    /// Restarts seeding for a completed job after a restart. Files that were moved or changed
    /// inside the job folder end seeding for good instead of being downloaded again. A missing
    /// job folder, as with a volume that is not mounted yet, or an engine error only skips this
    /// start; the next start tries again.
    ///
    /// # Errors
    /// When the database fails, or the job is gone.
    pub(crate) async fn reseed(&self, job: &Job) -> Result<Reseed, Error> {
        let row = self.store.torrent(job.id).await?;
        let (Some(metainfo), Some(folder)) = (row.metainfo, job.output_path.as_ref()) else {
            let seeded = self.store.seeded(job.id).await?;
            self.store
                .finish_seeding(job.id, seeded, "seeding stopped: the job has no files")
                .await?;
            return Ok(Reseed::Done);
        };
        if !tokio::fs::metadata(folder).await.is_ok_and(|m| m.is_dir()) {
            return Ok(Reseed::Later(format!(
                "the job folder {} is missing",
                folder.display()
            )));
        }
        match self.engine.start_seed(&metainfo, folder).await {
            Ok(download) => Ok(Reseed::Seeding(download)),
            Err(e @ fangst_torrent::Error::Engine(_)) => Ok(Reseed::Later(e.to_string())),
            Err(e) => {
                let seeded = self.store.seeded(job.id).await?;
                self.store
                    .finish_seeding(job.id, seeded, &format!("seeding stopped: {e}"))
                    .await?;
                Ok(Reseed::Done)
            }
        }
    }

    /// Seeds a finished torrent until its limits are reached, then removes it from the engine.
    /// The limits are read again every `save_every`, when progress is also saved, so a category
    /// change applies to torrents already seeding.
    ///
    /// # Errors
    /// When the database fails.
    pub(crate) async fn seed(
        &self,
        id: i64,
        download: Download,
        uploaded_before: u64,
        defaults: SeedLimits,
        save_every: Duration,
    ) -> Result<(), Error> {
        let _watching = self.live.watch(id, download.watch(), uploaded_before);
        let before = Seeded {
            uploaded_bytes: uploaded_before,
            time: self.store.seeded(id).await?.time,
        };
        let limits = Mutex::new(self.store.job_seed_limits(id, defaults).await?);
        let latest = Mutex::new(before);
        let save = async {
            let mut tick = tokio::time::interval(save_every.max(Duration::from_millis(1)));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            loop {
                tick.tick().await;
                let seeded = *latest.lock().expect("seeded lock");
                if let Err(e) = self.store.record_seeded(id, seeded).await {
                    return e;
                }
                match self.store.job_seed_limits(id, defaults).await {
                    Ok(fresh) => *limits.lock().expect("limits lock") = fresh,
                    Err(e) => return e,
                }
            }
        };
        let seeding = download.seed(before, |seeded| {
            *latest.lock().expect("seeded lock") = seeded;
            *limits.lock().expect("limits lock")
        });
        let outcome = tokio::select! {
            outcome = seeding => outcome,
            failed = save => return Err(failed),
        };
        let total = download.total_bytes();
        download.stop().await;
        match outcome {
            Ok((stop, seeded)) => {
                let limits = *limits.lock().expect("limits lock");
                let why = describe_stop(stop, limits, total, seeded);
                self.store.finish_seeding(id, seeded, &why).await
            }
            // An engine problem, such as a full disk, is not the torrent's doing; it seeds again
            // after the next start.
            Err(e) => {
                let seeded = *latest.lock().expect("seeded lock");
                self.store.record_seeded(id, seeded).await?;
                Err(Error::Download(format!(
                    "seeding stopped until the next start: {e}"
                )))
            }
        }
    }
}
