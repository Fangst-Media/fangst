# Tuning

Every value Fangst uses that you might want to change: connection counts, timeouts, retry backoff, seeding limits and the like. The built-in defaults live in `crates/fangst-core/defaults.toml`; your own config file overrides any of them.

Each entry says what the value does, its default, its allowed range, and when you'd change it. Entries are added together with the code that reads them.

## Where values come from

Four layers, each overriding the one before, key by key:

1. The built-in defaults (`crates/fangst-core/defaults.toml`).
2. `<data-dir>/fangst.toml`. The daemon writes a short one on first start, and the web UI rewrites it when settings change, so comments in it are not kept. Put any value from this page under its own section, for example `[torrent]` and `max_active = 3`.
3. Environment variables named `FANGST_<SECTION>__<KEY>`, with two underscores between section and key: `FANGST_TORRENT__MAX_ACTIVE=3`. Deeper settings take more pairs, as in `FANGST_FIRST_SERVER__HOST=news.example.com`. A value that reads as `true`, `false`, a number or a TOML array (`["a", "b"]`) takes that type; anything else is text. A list setting such as `http.trusted_proxies` also takes text with commas: `FANGST_HTTP__TRUSTED_PROXIES=10.0.0.2,10.0.0.3`. Quote text that looks like a number: `FANGST_FIRST_SERVER__USERNAME='"123"'`.
4. `fangst-dl serve` flags such as `--torrent-port`.

A value set by layer 3 or 4 wins over the file while it is set. Passwords never go into `fangst.toml`: usenet servers live in `downloads.db` with their passwords encrypted, and a setting can only name an environment variable that holds one (`first_server.password_env`).

Besides the tunables below, the file has four settings sections:

- `[folders]`: `downloads` (default `downloads` inside the data folder) and `media`, the library folder the setup checks for hardlinks.
- `[first_server]`: `host`, `port`, `tls`, `username`, `password_env` and `connections` of a usenet server saved on a start when the database holds none. After that servers are changed in the web UI or API, and this section is ignored. `--host`, `--user` and the like set it too.
- `[providers]`: `enabled`, the provider ids to switch on, as with `--enable`. A variable takes a comma-separated list.
- `[setup]`: `completed`, set by the first-run setup in the web UI. Set `FANGST_SETUP__COMPLETED=true` for a daemon configured entirely by variables.

## `[notify]`

### `timeout_secs`

How long one notifier (webhook, ntfy, Discord) may take to deliver one event before it counts as failed. A failed notification is written to the job's timeline as a `notify` entry; the job itself is never affected.

- Default: `10`
- Range: 1 or more
- Change it when a self-hosted notification service is slow to answer and you see timeouts on job timelines.

## `[disk]`

### `min_free_bytes`

When free space on the disk holding the downloads folder drops below this many bytes, the enabled notifiers get one disk-full notification. The next one goes out only after free space has gone back above the value and dropped below it again.

- Default: `5368709120` (5 GiB)
- Range: 0 (never) or more
- Raise it when your downloads are large, so the warning arrives while there is still room to finish the current job.

### `check_interval_secs`

How often free space in the downloads folder is checked. Only runs while at least one notifier is enabled.

- Default: `60`
- Range: 1 or more
- Lower it when the disk fills quickly, for example with fast connections and small disks.

## `[progress]`

### `publish_interval_ms`

How often a running job's downloaded bytes, rate and time left go out on the event stream (`/api/v1/events`) and are measured for the API. Each running job sends at most one progress message per interval.

- Default: `1000`
- Range: 1 or more
- Raise it when many clients watch the event stream over a slow link.

### `rate_window_secs`

The download rate is the bytes downloaded over this many recent seconds, divided by the time they took. A longer window gives a steadier rate and time left; a shorter one follows changes faster.

- Default: `5`
- Range: 1 or more
- Raise it when your connection's speed jumps around and the time left jumps with it.

### `persist_interval_secs`

How often a running job's downloaded bytes are written to the database, so the queue shows a sensible number after a restart. Bytes are also written whenever a job stops, pauses or finishes.

- Default: `10`
- Range: 1 or more
- Lower it if a crash should lose less of the shown progress; the downloaded data itself is never lost by this.

## `[torrent]`

### `max_active`

How many torrent jobs download at the same time. Further torrent jobs stay queued and start, highest priority first, when a running one finishes, fails, is paused or is deleted. A magnet link counts as running while the daemon asks peers for its file list, so a few links nobody seeds can hold every slot until you pause or delete them. Usenet jobs are not counted; they run one at a time in their own lane.

- Default: `5`
- Range: 1 or more
- Raise it when you add many torrents with few seeders each, so slow swarms don't keep the rest waiting. Lower it on a slow line, where every extra torrent splits the same bandwidth further.

### `listen_port`

The TCP port other peers connect to. `fangst-dl serve --torrent-port` overrides it; `0` picks a free port at every start, which works for downloading but leaves peers behind a firewall unable to reach you.

- Default: `6881`
- Range: 0 to 65535
- Change it when the port is taken by another program, or to match a port forwarded on your router.

### `enabled`

Whether the torrent engine runs. Off, torrent jobs can still be added and wait in the queue. `--no-torrent` turns it off.

- Default: `true`
- Range: `true` or `false`
- Turn it off on a usenet-only setup, so the daemon opens no peer port.

### `announce_port`

The port told to trackers and the DHT, when peers reach this machine on another port than `listen_port`, such as one forwarded by a VPN. `0` announces `listen_port`.

- Default: `0`
- Range: 0 to 65535
- Set it to the forwarded port when a VPN or router maps a different outside port to `listen_port`.

### `dht`, `local_discovery`, `upnp`

Ways to find peers and open the port: the DHT (the tracker-less peer network), multicast on the local network, and asking the router to forward `listen_port`. Each reaches the network on its own as soon as the daemon starts.

- Default: `true` for each
- Range: `true` or `false`
- Turn them off on private trackers that forbid the DHT, or when nothing should leave the machine unasked.

### `download_limit`, `upload_limit`

Bytes per second across all torrents. `0` means no limit.

- Default: `0`
- Range: 0 to 4294967295
- Set an upload limit when seeding fills your line's upstream and slows everything else down.

### `seed_ratio`

A finished torrent keeps uploading to peers until it has uploaded this many times its size, or until `seed_time_secs` has passed, whichever comes first. Uploads while downloading count too. Reaching a limit removes the torrent from the engine; the files stay where they are. Leave the key out for no ratio limit. A category can set its own limits through `PUT /api/v1/categories/{name}/seeding`, and those win over this value.

- Default: `1.0`
- Range: 0 (stop as soon as the download finishes) or more
- Raise it for private trackers that ask you to give back more than you took; set it to 0 when you never want to seed.

### `seed_time_secs`

The most seconds a finished torrent seeds, counted over every run of the daemon, so a restart continues the count. Leave the key out for no time limit; with both keys left out a torrent seeds until its job is deleted.

- Default: `604800` (7 days)
- Range: 0 or more
- Raise it for trackers with a minimum seeding time; lower it when upload bandwidth is scarce.

## `[extract]`

### `delete_archives`

Whether the `postproc-extract` post-processor deletes a job's archive files (every volume of every RAR and 7z archive) once all of them extracted. When any archive fails, nothing is deleted and the files extracted so far are removed again, so the job can be retried.

- Default: `true`
- Range: `true` or `false`
- Turn it off when you seed or re-share the original archives, or want to keep them until you have checked the result.

## `[safety]`

### `blocked_extensions`

File types the `postproc-safety` post-processor refuses. A job fails, naming the file, when one of these appears inside an archive or lies in the job folder itself. Extensions are written without the dot and compared ignoring case.

- Default: `["exe", "lnk", "scr", "bat", "cmd", "com", "pif", "vbs", "js", "msi", "ps1"]`
- Range: any list, including an empty one
- Add types you never expect in media downloads, such as `jar` or `hta`. Removing one lets that type through the check.

## `[auth]`

Sessions and sign-in limits of the download daemon's API. Password attempts are counted per client address (IPv6 per /64) and per account name; API keys and session cookies that match nothing count toward the same per-address limit. All of it is kept in memory and starts over when the daemon restarts.

### `session_lifetime_secs`

How long a web sign-in (the session cookie, and a qBittorrent client's `SID`) lasts at most, however often it is used. After that you sign in again.

- Default: `2592000` (30 days)
- Range: 1 or more
- Lower it on a daemon reachable from the internet or used from shared computers.

### `session_idle_secs`

How long a session may go unused before it ends. Every request with it starts the count again (to the minute), so a browser tab you keep using stays signed in until `session_lifetime_secs`, and one you forget about stops working after this long.

- Default: `604800` (7 days)
- Range: 1 or more; values above `session_lifetime_secs` have no effect
- Lower it to end forgotten sessions sooner; a qBittorrent client polling the daemon keeps its session in use and is not affected.

### `login_free_attempts`

Failed attempts one client address may make before it has to wait. Wrong passwords, unknown users, and API keys or session cookies that match nothing all count. A session cookie that was valid once and has since expired does not count. While an address waits, password sign-ins from it get 429 straight away. A request with an API key or session cookie is still looked up: a good one works, and only one that matches nothing gets 429, so one tool set up with an old key doesn't cut off the other tools on the same address.

- Default: `5`
- Range: 1 or more
- Raise it when several people share one address (an office, a VPN exit) and trip the limit by typing passwords wrong.

### `login_base_delay_secs`

The first wait once a client has used its free attempts. Each further failure doubles it.

- Default: `1`
- Range: 1 or more
- Raise it to slow down guessing from one address sooner.

### `login_max_delay_secs`

The longest wait the doubling reaches.

- Default: `900` (15 minutes)
- Range: `login_base_delay_secs` or more
- Lower it when you lock yourself out often; raise it when the daemon is reachable from the internet.

### `login_forget_after_secs`

A client address or account name without failures for this long starts over with its free attempts.

- Default: `3600` (1 hour)
- Range: 1 or more

### `login_max_tracked`

How many client addresses, and separately how many account names, are remembered at once. Past it the oldest quiet address, or the name with the fewest failures, is dropped, so a flood of addresses or made-up names can't use up memory.

- Default: `10000`
- Range: 1 or more

### `account_free_attempts`

Failed password attempts against one account name, from all addresses together, before further attempts against that name are held. The hold slows guessing from many addresses at once, which the per-address limit can't see. Addresses that signed in to the account before are never held or refused, so you keep getting in from your usual devices while someone guesses; a new address may have to wait or retry.

- Default: `10`
- Range: 1 or more
- Raise it when many people or tools sign in to one shared account.

### `account_base_delay_ms`

How long the first attempt over `account_free_attempts` is held before its password is checked. Each further failure doubles it, and attempts are checked one hold apart, however many addresses send them.

- Default: `500`
- Range: 1 or more

### `account_max_delay_secs`

The longest any attempt is held. An attempt that would have to wait longer, because others are already queued, gets 429 with `Retry-After` and is not counted. Together with the doubling this caps guessing at one account at about one password check per this many seconds.

- Default: `30`
- Range: 1 or more
- Lower it if sign-in feels slow during an attack and you trust the per-address limit; raise it for a daemon on the open internet.

## `[report]`

### `recent_jobs`

How many jobs, newest first, `fangst-dl report` writes to the zip with their timelines. Older jobs are left out.

- Default: `50`
- Range: 0 or more
- Raise it when the problem you are reporting started further back than the last 50 jobs.

### `max_log_bytes`

How much of each log file passed to `fangst-dl report --log` goes in the zip, counted from the end of the file, so the newest lines are kept.

- Default: `10485760` (10 MiB)
- Range: 0 or more
- Raise it when the lines that show the problem are further back in a busy log.

## `[usenet]`

Values for the first usenet server when `[first_server]` leaves them out, and how every server is used.

### `port`, `tls`

The port and whether to use TLS. Most providers offer TLS on 563 and plain text on 119.

- Default: `563` and `true`
- Range: 1 to 65535; `true` or `false`
- Change them only when your provider uses other ports.

### `connections`

Connections the first server gets when it is saved; every stored server then has its own count. Your provider's plan sets the most it accepts; more than that are refused.

- Default: `8`
- Range: 1 to 100
- Raise it to what your plan allows, usually 20 to 50, for full speed on a fast line.

### `pipeline`

Requests each connection keeps in flight, so the connection never waits for the server between articles.

- Default: `8`
- Range: 1 or more
- Lower it if a provider drops connections under load.

### `connect_timeout_secs`, `command_timeout_secs`

Seconds to wait for DNS, TCP and TLS when opening a connection, and for any single reply.

- Default: `15` and `60`
- Range: 1 or more
- Raise the command timeout on slow links where large articles take long to arrive.

### `retries`

Times a segment is retried after a connection error before it counts as failed.

- Default: `3`
- Range: 0 or more
- Raise it on an unstable connection.

## `[http]`

### `listen`

The address the API and the adapters listen on. `0.0.0.0:7740` listens on every network; port `0` picks a free port. `--listen` overrides it.

- Default: `"127.0.0.1:7740"`
- Range: an address and port
- Change it to reach the daemon from other machines, such as Sonarr on another host or in another container.

### `secure_cookie`

Names the session cookie `__Host-fangst_session` and marks it `Secure`, so browsers only send it over HTTPS. `--secure-cookie` turns it on.

- Default: `false`
- Range: `true` or `false`
- Turn it on when the daemon is only reached through an HTTPS reverse proxy.

### `trusted_proxies`

Reverse proxies whose `X-Forwarded-For` header is believed, as addresses or networks. Requests from anywhere else are counted against the address they come from. `--trusted-proxy` adds to it; `0.0.0.0/0` and `::/0` are refused.

- Default: `[]`
- Range: a list of addresses or networks, such as `["10.0.0.2"]`
- Set it to your reverse proxy's own address, so clients behind it get separate sign-in limits.
