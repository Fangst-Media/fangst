-- Usenet servers set up in the API or web UI. Passwords are not here: they live sealed in
-- `secrets` under `usenet-server-<id>`. Lower priority numbers are tried first.
CREATE TABLE servers (
    id INTEGER PRIMARY KEY,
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
