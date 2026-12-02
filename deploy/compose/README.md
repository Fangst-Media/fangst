# fangst-dl with Docker Compose

`fangst-dl.yml` runs the download daemon from `ghcr.io/fangst-media/fangst-dl`. The image is built for linux/amd64 and linux/arm64.

```sh
echo "FANGST_API_KEY=$(openssl rand -hex 24)" > .env
docker compose -f fangst-dl.yml up -d
curl http://localhost:7740/api/v1/health
```

The API listens on port 7740. The daemon does not serve the web app yet; until it does, use the API (`docs/api.md`) or the qBittorrent and SABnzbd adapters.

## Settings

| Setting | Default | What it does |
| --- | --- | --- |
| `FANGST_API_KEY` | none, required | The first user's API key, at least 32 characters. It replaces the key from the previous start. |
| `PUID`, `PGID` | `1000` | User and group the daemon runs as. Files in `/data` are handed to this user at start. `0` is refused. |
| `TZ` | `Etc/UTC` | Time zone, as a tz database name such as `Europe/Copenhagen`. |
| `command` | none | Extra `fangst-dl serve` flags, added after the container defaults. A secret named by a `--*-env` flag goes in `environment`. |
| `FANGST_<SECTION>__<KEY>` | none | Any setting from `/data/fangst.toml` or [TUNING.md](../../TUNING.md), such as `FANGST_TORRENT__MAX_ACTIVE=3`. A variable wins over the file, and a flag in `command` wins over both. Lists take commas: `FANGST_HTTP__TRUSTED_PROXIES=10.0.0.2,10.0.0.3`. |
| `FANGST_SETUP__COMPLETED` | `false` | Set to `true` when variables configure everything, so the web UI skips its first-run setup. |

Running with `user: "1000:1000"` instead of `PUID` and `PGID` also works; the container then skips the user switch and the folders must already belong to that user.

## Volumes and ports

| Path or port | What it holds |
| --- | --- |
| `/data` | Database, master key and torrent state. Back this up. |
| `/downloads` | Downloaded files. The host folder must be writable by `PUID`; the container does not change its owner. |
| `7740/tcp` | API, including `/api/v1/health` without a key. |
| `6881/tcp`, `6881/udp` | Torrent peers and the DHT. Forward both on the router; UPnP does not reach the host from a bridge network. |

The daemon reports file paths as `/data/downloads/...`: it keeps downloads under its data folder unless `folders.downloads` says otherwise, and in the container that path is a link to `/downloads`. Set `FANGST_FOLDERS__DOWNLOADS=/downloads` to have it report `/downloads/...` instead; jobs added before keep their old paths. A media manager in another container needs the same host folder mounted at `/data/downloads`, or a remote path mapping from `/data/downloads` to its own path.

## Usenet

```yaml
    environment:
      NEWS_PASSWORD: ${NEWS_PASSWORD}
    command: --host news.example.com --user me --password-env NEWS_PASSWORD --connections 20
```

The same server can come from variables instead, with no `command`:

```yaml
    environment:
      FANGST_FIRST_SERVER__HOST: news.example.com
      FANGST_FIRST_SERVER__USERNAME: me
      FANGST_FIRST_SERVER__PASSWORD_ENV: NEWS_PASSWORD
      FANGST_FIRST_SERVER__CONNECTIONS: "20"
      NEWS_PASSWORD: ${NEWS_PASSWORD}
```

Either way, these only count on the first start: the daemon saves them, with the password encrypted, as its first usenet server. After that the servers are kept in the database and changed through the API (`/api/v1/servers`) or the web UI; a later `--host` is ignored, and the daemon says so when it starts.

## Bug reports

`fangst-dl report` writes a zip to attach to a bug report: machine info, the flags with credentials removed, the newest job timelines and the log you save. It works whether the daemon runs or not, and only reads the database. Pass the same flags as in `command`: the report describes them, and reads the secrets they name (here `NEWS_PASSWORD` from the service's `environment`) so it can remove them from the log. It warns about a named variable that isn't set.

```sh
docker compose -f fangst-dl.yml logs --no-color fangst-dl > data/fangst.log
docker compose -f fangst-dl.yml run --rm fangst-dl report --data-dir /data \
    --out /data/fangst-report.zip --log /data/fangst.log \
    --host news.example.com --user me --password-env NEWS_PASSWORD --connections 20
```

The zip lands in `data/`. Credentials, URL user info, paths and queries, magnet links, archive passwords and the home folder are taken out. Job and file names stay, and paths outside the home folder may contain user names, so read it before posting it publicly.

## Building the image yourself

From the repo root:

```sh
docker build -f deploy/docker/Dockerfile -t fangst-dl .
```
