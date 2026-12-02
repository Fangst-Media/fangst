# 0009. A settings file layered over the defaults, and a first-run setup

Status: accepted
Date: 2026-12-02
Issue or PR: #31

## Context
Every setting of `fangst-dl serve` came from flags, each with its own built-in default, so a
container had to repeat them all in `command:` and the web UI could change none of them. #31 asks
for a fresh start that needs no config, a setup in the web UI for a new install, and every setting
settable through `FANGST_*` variables so a container needs no setup at all. A paused branch for
#31 (`issue-31-config-wizard`) had designed a file holding usenet servers and categories too, but
#119 had since put servers in the database (0008), so only its layering came over.

## Decision
- **One file, `<data-dir>/fangst.toml`, four layers.** The built-in `defaults.toml`, then the
  file, then `FANGST_<SECTION>__<KEY>` variables, then flags, merged key by key as TOML tables
  (`fangst_core::config`). A layer only holds what it changes; flags no longer carry their own
  defaults, so a flag left out never hides the file. The first start writes a short file.
  Unknown sections and keys stop the start with their name.
- **Tunables and settings share it.** Any section of `defaults.toml` can be overridden. The
  torrent switches, the first server's fallback values (`[usenet]`) and the HTTP settings moved
  into `defaults.toml` so they can be. Four settings sections sit beside them: `folders`,
  `first_server`, `providers` and `setup`.
- **No servers or secrets in the file.** Usenet servers stay in the database (0008).
  `first_server` (also `--host` and its siblings) only seeds the first one when none is stored.
  A password never goes in the file; `first_server.password_env` names a variable instead.
- **Setup is a flag in the file.** `GET /api/v1/setup` needs no key and answers only whether
  setup is done (whether a password is set is left to `/api/v1/auth/me`), so the web UI sends a
  new install to `/downloads/welcome`. A key the daemon rejects is forgotten and asked for again. The wizard signs in with the
  API key, sets the owner's password (optional), checks and saves the folders, optionally adds a
  server, then `POST /api/v1/setup/complete` writes `setup.completed = true`. A daemon configured
  by variables sets `FANGST_SETUP__COMPLETED=true`; an install from before the file is written as
  done when its first file is written, so neither sees the wizard.
- **Folders.** `folders.downloads` (default `downloads` in the data folder) replaces the fixed
  `<data-dir>/downloads`. `POST /api/v1/settings/folders/check` creates the folders, writes a test
  file and tries a hardlink from downloads to media. `PUT /api/v1/settings/folders` checks, then
  saves; a new downloads folder applies after a restart and the answer says so. A folder that a
  variable or flag sets is refused with 409, and its file value is kept as it was. A filesystem
  root, the data folder or a folder holding it can't be the downloads folder. Every save re-reads
  the file first, so a hand edit made while the daemon runs is kept.
- **The file stays with the binary.** `fangst-dl-api` defines `SetupControl`; `fangst-dl`
  implements it, rewriting only the file layer under one lock and through a temporary file.

## Alternatives
- **Servers and categories in the file** (the paused branch): config as code, but two sources of
  truth beside 0008 and a second place for usenet passwords.
- **A setup token printed at start** to claim the owner account (the paused branch): needed when
  the API key was optional. #117 made the key required, so the key already proves the operator.
- **`toml_edit` to keep comments in the file:** a new dependency, and the UI is the main editor.
  Revisit if people hand-edit the file often.
- **Changing the downloads folder without a restart:** the torrent engine and the job folders take
  it at start; a restart is cheaper than making both swappable.

## Consequences
- Every tunable is settable from the environment without code, which Docker and Helm use.
- Hand-written comments in `fangst.toml` disappear the first time the UI saves it.
- Text values that look like numbers need quoting in variables (`'"123"'`).
- Notifier settings are still flags; moving them into the file or the database is #122. A full
  settings page (`GET`/`PUT /api/v1/settings`) is not built yet.
