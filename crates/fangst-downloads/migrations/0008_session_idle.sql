-- When each session was last used, so an unused session ends before its absolute expiry.
-- Existing sessions count as last used when they were opened.
ALTER TABLE sessions ADD COLUMN last_seen_at INTEGER NOT NULL DEFAULT 0;
UPDATE sessions SET last_seen_at = created_at;
