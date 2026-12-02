# 0007. Seeding runs after a torrent job completes, with limits per category

Status: accepted
Date: 2026-12-01
Issue or PR: #25

## Context
Until #25 a finished torrent left the engine at once, so Fangst never gave anything back to a
swarm. Seeding needs limits (ratio and time, whichever comes first), defaults in the defaults
file, and a way for a category to differ, since private trackers ask for more than public ones.

## Decision
- **The job is completed while it seeds.** A torrent job turns `completed` when every piece is on
  disk, notifications go out, and only then does seeding start. There is no `seeding` status: the
  queue, post-processing and clients that wait for completion see the same thing as before.
  `GET /api/v1/jobs/{id}/torrent` says `seeding: true` while the torrent is still in the engine.
- **Seeding takes no download slot.** `torrent.max_active` counts downloads only (see 0005).
- **The engine decides, the service supplies.** `fangst-torrent` holds the rule
  (`SeedLimits::reached`) and `Download::seed`, which asks a callback for the current limits on
  every check. `fangst-downloads` owns the limits: per category in `categories`
  (`seeding_custom`, `seed_ratio`, `seed_time_secs`), else `torrent.seed_ratio` and
  `torrent.seed_time_secs` from the defaults file. It reads them again on every progress save,
  so a changed category applies to torrents already seeding.
- **Ratio is uploaded bytes over the torrent's size**, uploads while downloading included. Seed
  time counts from the end of the download and adds up over runs.
- **Restarts continue.** Uploaded bytes (while downloading too, and when a job is paused) and
  seconds seeded are saved in `torrent_jobs` every `progress.persist_interval_secs`; on start the
  service seeds every completed torrent whose `seeding_done` is 0 again. Before that it checks the
  files: a missing, resized or changed file inside the job folder ends seeding for good, so moved
  media is never downloaded again. BEP 47 padding files are never on disk and are not checked.
  A missing job folder (a volume not mounted yet) or an engine error only skips that start, and
  restarting seeding never stops the queue: problems are logged, not returned.
- **Stopping keeps the files.** Reaching a limit removes the torrent from the engine, writes a
  `seeding` entry on the timeline and sets `seeding_done`. Deleting the job stops seeding too.

## Alternatives
- **A `seeding` job status.** Clearer in the queue, but every client and adapter that maps
  `completed` would change with it; worth adding later if the web app needs it.
- **Limits on each job.** qBittorrent clients can send `ratioLimit` and `seedingTimeLimit` per
  torrent. Categories cover the need today; per-job columns can come with the adapter work below.

## Consequences
- The qBittorrent adapter still reports every completed torrent as `stoppedUP` with limits of 0,
  so Sonarr and Radarr with "remove completed" delete a job right after import, which ends its
  seeding early. Mapping seeding torrents to `uploading`, and the share-limit fields to the real
  limits, is follow-up work on the adapter.
- On start, all unfinished seeds are hash-checked one after another, which reads every byte of
  them from disk.
- A torrent whose files a media manager moves while it seeds keeps running until a restart.
