# 0008. Usenet servers live in the database; flags only seed the first one

Status: accepted
Date: 2026-12-02
Issue or PR: #30

## Context
Until #30 the daemon had one usenet server, given by `serve --host/--port/--user/--password-env`
and fixed for the life of the process. The web UI (#30), the setup wizard (#31) and the SABnzbd
import (#32) all need to add, change and remove servers, with priorities and backfill, without a
restart and without editing a compose file.

## Decision
- **Stored in `fangst-downloads`.** A `servers` table (migration `0010`) holds name, host, port,
  TLS, username, connection count, priority, backfill and an enabled switch. Passwords are sealed
  in `secrets` under `usenet-server-<id>` (see 0003) and never returned: the API and `Servers::list`
  say only `has_password`.
- **Flags seed once.** On start, when no server is stored and `--host` is given, that server is
  saved as the first one, password included. Once any server is stored, `--host` is ignored and
  the daemon says so on start, so a restart never undoes a change made in the web UI. `download`
  still uses the flags directly. Connection and command timeouts stay flags for every server.
- **Changes apply without a restart.** `Runner.servers` is a `ServerList`: pools swapped whole.
  Each job takes the list once when it starts, so a running job keeps its servers. `Service` owns
  add, update and delete, and rebuilds the pools after each under one lock, so two edits can't
  publish their pools in the wrong order. With no enabled server, usenet jobs wait in the queue.
- **Tested before saved.** `POST` and `PUT /api/v1/servers` run the connection test on an enabled
  server first and save nothing when it fails, answering 422 with the test result and its cause.
  `skip_test` saves a server that can't be reached right now. A `PUT` without `password` keeps the
  stored one, so a form that never shows the password can't wipe it; `clear_password` removes it.
- **The password stays where it was saved.** Keeping the stored password is refused, for the test
  and for the save, when the host, port or username changes or TLS is turned off: the user enters
  it again. Otherwise an API key holder, such as a compromised Sonarr, could point a server at
  their own host and read the password from its `AUTHINFO PASS`.
- **Each server opens its own connection count.** `--connections` only describes the server it
  seeds. At most 64 servers can be enabled at once, the most a download takes.
- **A server that can't be set up is left out, not fatal.** When its password can't be opened
  with this master key (a database restored without its `master.key`) or the TLS roots can't
  load, the daemon starts without it and logs why, so the server can be fixed in the UI.

## Alternatives
- **Flags always win**, shown read-only beside stored servers: suits config as code, but leaves
  two sources of truth and a server the UI can't edit.
- **Remove the flags**: simplest code, but every compose file and the Helm chart would need the API
  or the UI before the first download.
- **Restart to apply**: no shared list, but a settings page that needs a restart is a trap, and a
  restart cuts off running downloads.
- **Per-server timeouts**: more columns for something almost nobody changes per provider.

## Consequences
- The compose `command:` and Helm `extraArgs` keep working for a first start; after that the
  database is the place to change servers. Deleting every server and restarting seeds `--host`
  again.
- A deleted or disabled server is still used by a job already running until that job ends.
- `fangst-dl report` lists the flags it is given, not the stored servers; it should read them
  too (read-only, without passwords).
