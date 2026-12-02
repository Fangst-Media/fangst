-- Seeding limits a category sets for itself. With seeding_custom 0 the category follows the
-- defaults file; with 1 the two limits below apply, where NULL means no limit of that kind.
ALTER TABLE categories ADD COLUMN seeding_custom INTEGER NOT NULL DEFAULT 0;
ALTER TABLE categories ADD COLUMN seed_ratio REAL;
ALTER TABLE categories ADD COLUMN seed_time_secs INTEGER;

-- What a finished torrent has seeded over every run, so its limits hold across restarts.
ALTER TABLE torrent_jobs ADD COLUMN uploaded_bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE torrent_jobs ADD COLUMN seeded_secs INTEGER NOT NULL DEFAULT 0;
ALTER TABLE torrent_jobs ADD COLUMN seeding_done INTEGER NOT NULL DEFAULT 0;

-- Torrents completed before seeding existed left the engine when they finished; they stay done.
UPDATE torrent_jobs SET seeding_done = 1
WHERE job_id IN (SELECT id FROM jobs WHERE status = 'completed');
