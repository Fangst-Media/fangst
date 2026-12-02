-- Usenet servers set up in the API or web UI. Passwords are not here: they live sealed in
-- `secrets` under `usenet-server-<id>`. Lower priority numbers are tried first. AUTOINCREMENT
-- never hands out an id again, so a new server can't pick up a deleted one's leftover password.
CREATE TABLE servers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    tls INTEGER NOT NULL,
    username TEXT,
    connections INTEGER NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    backfill INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL
);
