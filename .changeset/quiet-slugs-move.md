---
fangst-core: minor
type: feat
---

A new install opens a setup in the web UI: owner password, downloads and media folders (with a check that imports can use hardlinks) and a first usenet server. Settings now live in `fangst.toml` in the data folder, and every one can be set with a `FANGST_<SECTION>__<KEY>` environment variable instead; `FANGST_SETUP__COMPLETED=true` skips the setup for a container configured that way.
