//! The daemon's settings: `fangst.toml` in the data folder, `FANGST_<SECTION>__<KEY>` variables and
//! the flags of `serve`, layered over the built-in defaults (see `fangst_core::config`).

use std::num::NonZeroU32;
use std::path::Path;

use anyhow::Context;
use fangst_core::config::{self as layered, Config, Layers, Table, Value};
use fangst_core::defaults::Defaults;
use fangst_nntp::{Pool, ServerConfig};

use crate::{ServeArgs, TorrentArgs, UsenetArgs};

fn set(table: &mut Table, path: &[&str], value: impl Into<Value>) {
    let path: Vec<String> = path.iter().map(|key| (*key).to_owned()).collect();
    layered::insert_path(table, &path, value.into());
}

fn set_some<T: Into<Value>>(table: &mut Table, path: &[&str], value: Option<T>) {
    if let Some(value) = value {
        set(table, path, value);
    }
}

fn set_size(table: &mut Table, path: &[&str], value: Option<usize>) {
    set_some(
        table,
        path,
        value.map(|n| i64::try_from(n).unwrap_or(i64::MAX)),
    );
}

/// The flags of `serve` as the top layer. Only flags that were given go in, so a flag left out
/// never hides what the file or the environment set.
pub(crate) fn flag_layer(args: &ServeArgs) -> Table {
    let mut table = Table::new();
    set_some(&mut table, &["http", "listen"], args.listen.clone());
    if args.secure_cookie {
        set(&mut table, &["http", "secure_cookie"], true);
    }
    if !args.trusted_proxies.is_empty() {
        let proxies: Vec<Value> = args
            .trusted_proxies
            .iter()
            .map(|net| Value::String(net.to_string()))
            .collect();
        set(&mut table, &["http", "trusted_proxies"], proxies);
    }
    usenet_flags(&args.usenet, &mut table);
    torrent_flags(&args.torrent, &mut table);
    table
}

pub(crate) fn usenet_flags(usenet: &UsenetArgs, table: &mut Table) {
    set_some(table, &["first_server", "host"], usenet.host.clone());
    set_some(table, &["first_server", "port"], usenet.port.map(i64::from));
    if usenet.no_tls {
        set(table, &["first_server", "tls"], false);
    }
    set_some(table, &["first_server", "username"], usenet.user.clone());
    set_some(
        table,
        &["first_server", "password_env"],
        usenet.password_env.clone(),
    );
    set_size(table, &["first_server", "connections"], usenet.connections);
    set_size(table, &["usenet", "pipeline"], usenet.pipeline);
    set_some(
        table,
        &["usenet", "connect_timeout_secs"],
        usenet
            .connect_timeout
            .map(|s| i64::try_from(s).unwrap_or(i64::MAX)),
    );
    set_some(
        table,
        &["usenet", "command_timeout_secs"],
        usenet
            .command_timeout
            .map(|s| i64::try_from(s).unwrap_or(i64::MAX)),
    );
}

fn torrent_flags(torrent: &TorrentArgs, table: &mut Table) {
    if torrent.no_torrent {
        set(table, &["torrent", "enabled"], false);
    }
    set_some(
        table,
        &["torrent", "listen_port"],
        torrent.torrent_port.map(i64::from),
    );
    set_some(
        table,
        &["torrent", "announce_port"],
        torrent.torrent_announce_port.map(i64::from),
    );
    for (off, key) in [
        (torrent.no_dht, "dht"),
        (torrent.no_local_discovery, "local_discovery"),
        (torrent.no_upnp, "upnp"),
    ] {
        if off {
            set(table, &["torrent", key], false);
        }
    }
    set_some(
        table,
        &["torrent", "download_limit"],
        torrent.torrent_download_limit.map(|n| i64::from(n.get())),
    );
    set_some(
        table,
        &["torrent", "upload_limit"],
        torrent.torrent_upload_limit.map(|n| i64::from(n.get())),
    );
    set_some(
        table,
        &["torrent", "max_active"],
        torrent.max_active_torrents.map(i64::from),
    );
}

/// Merges the file (written first when `write_file` and there is none), the environment and
/// `flags`. Returns whether the file was written.
pub(crate) fn load(
    data_dir: &Path,
    flags: Table,
    write_file: bool,
) -> anyhow::Result<(Layers, Config, bool)> {
    let path = data_dir.join(layered::FILE_NAME);
    let written = write_file && layered::ensure_file(&path)?;
    let file = layered::read_file(&path)?.unwrap_or_default();
    let layers = Layers::new(file, layered::env_layer(std::env::vars()), flags)?;
    let config = layers
        .resolve()
        .with_context(|| format!("reading the settings ({})", path.display()))?;
    Ok((layers, config, written))
}

/// A data folder from before the settings file was already set up by hand; the file written for
/// it says so, so the web UI doesn't start the first-run setup over an existing install.
pub(crate) fn mark_setup_completed(
    data_dir: &Path,
    layers: &Layers,
) -> anyhow::Result<(Layers, Config)> {
    let mut file = layers.file.clone();
    set(&mut file, &["setup", "completed"], true);
    layered::write_file(&data_dir.join(layered::FILE_NAME), &file)?;
    let layers = layers.with_file(file);
    let config = layers.resolve()?;
    Ok((layers, config))
}

/// The server `[first_server]` describes, with its password, or `None` without a host.
pub(crate) fn first_server(
    config: &Config,
    env: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Option<(fangst_downloads::ServerSettings, Option<String>)>> {
    let first = &config.settings.first_server;
    let Some(host) = first.host.clone().filter(|h| !h.trim().is_empty()) else {
        return Ok(None);
    };
    let password = match &first.password_env {
        Some(var) => {
            Some(env(var).with_context(|| format!("environment variable {var} is not set"))?)
        }
        None => None,
    };
    if first.username.is_none() && password.is_some() {
        anyhow::bail!("first_server.password_env needs first_server.username (--user)");
    }
    let usenet = &config.defaults.usenet;
    let connections = first.connections.unwrap_or(usenet.connections);
    let settings = fangst_downloads::ServerSettings {
        name: host.clone(),
        host,
        port: first.port.unwrap_or(usenet.port),
        tls: first.tls.unwrap_or(usenet.tls),
        username: first.username.clone(),
        connections: u32::try_from(connections).context("first_server.connections is too large")?,
        priority: 0,
        backfill: false,
        enabled: true,
    };
    Ok(Some((settings, password)))
}

pub(crate) fn timeouts(defaults: &Defaults) -> fangst_downloads::ConnectionTimeouts {
    fangst_downloads::ConnectionTimeouts {
        connect: defaults.usenet.connect_timeout(),
        command: defaults.usenet.command_timeout(),
    }
}

/// How a job uses each server. `connections` caps the workers per server.
pub(crate) fn options(defaults: &Defaults, connections: usize) -> fangst_usenet::Options {
    fangst_usenet::Options {
        connections,
        pipeline_depth: defaults.usenet.pipeline,
        retries: defaults.usenet.retries,
    }
}

/// A pool for one server outside the database, for `get`.
pub(crate) fn pool(
    settings: &fangst_downloads::ServerSettings,
    password: Option<String>,
    defaults: &Defaults,
) -> anyhow::Result<Pool> {
    let tls = if settings.tls {
        Some(fangst_nntp::native_tls_config()?)
    } else {
        None
    };
    Ok(Pool::new(ServerConfig {
        host: settings.host.clone(),
        port: settings.port,
        tls,
        credentials: settings
            .username
            .clone()
            .map(|user| (user, password.unwrap_or_default())),
        max_connections: usize::try_from(settings.connections).unwrap_or(usize::MAX),
        connect_timeout: defaults.usenet.connect_timeout(),
        command_timeout: defaults.usenet.command_timeout(),
    }))
}

/// The torrent engine's settings, or `None` when it is switched off.
pub(crate) fn torrent(defaults: &Defaults, data_dir: &Path) -> Option<fangst_torrent::Config> {
    let t = &defaults.torrent;
    t.enabled.then(|| fangst_torrent::Config {
        listen: (std::net::Ipv4Addr::UNSPECIFIED, t.listen_port).into(),
        announce_port: (t.announce_port != 0).then_some(t.announce_port),
        dht: t.dht,
        local_discovery: t.local_discovery,
        upnp: t.upnp,
        state_dir: Some(data_dir.join("torrent")),
        download_limit: NonZeroU32::new(t.download_limit),
        upload_limit: NonZeroU32::new(t.upload_limit),
    })
}

/// # Errors
/// Naming the entry that isn't an address or network, or is everything.
pub(crate) fn trusted_proxies(defaults: &Defaults) -> anyhow::Result<Vec<fangst_dl_api::IpNet>> {
    defaults
        .http
        .trusted_proxies
        .iter()
        .map(|text| {
            fangst_dl_api::parse_trusted_proxy(text)
                .map_err(|e| anyhow::anyhow!("http.trusted_proxies: {e}"))
        })
        .collect()
}
