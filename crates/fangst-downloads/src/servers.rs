//! Usenet servers kept in the database, so they can be managed without restarting the daemon.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use fangst_core::secret::MasterKey;

use crate::{Error, Secrets, Store, now};

/// More connections than any provider sells; a typo like 1000 is caught here, not at the server.
pub const MAX_SERVER_CONNECTIONS: u32 = 100;
/// Longest DNS name (RFC 1035).
const MAX_HOST_CHARS: usize = 253;
const MAX_NAME_CHARS: usize = 255;
const MAX_USERNAME_CHARS: usize = 255;

/// Applied to every stored server's connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionTimeouts {
    /// DNS, TCP and TLS when opening a connection.
    pub connect: Duration,
    /// Any single reply; large articles on slow links need a generous value.
    pub command: Duration,
}

/// The usenet servers jobs download from, in priority order. Replaced whole when the stored
/// servers change; a job takes the list once when it starts, so a running job keeps its servers.
/// A writer only ever swaps one `Arc`, so a poisoned lock still holds a whole list and is used.
#[derive(Clone, Default)]
pub struct ServerList(Arc<RwLock<Arc<Vec<fangst_usenet::Server>>>>);

impl ServerList {
    #[must_use]
    pub fn new(servers: Vec<fangst_usenet::Server>) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(servers))))
    }

    #[must_use]
    pub fn current(&self) -> Arc<Vec<fangst_usenet::Server>> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn replace(&self, servers: Vec<fangst_usenet::Server>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(servers);
    }
}

/// What a caller sets on a server. The password is passed beside it, since it is never read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    /// Shown in timelines and the UI; an empty name becomes the host.
    pub name: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: Option<String>,
    pub connections: u32,
    /// Lower numbers are tried first.
    pub priority: i64,
    /// Only asked for articles every primary server is missing.
    pub backfill: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredServer {
    pub id: i64,
    pub settings: ServerSettings,
    pub has_password: bool,
}

/// What an update does to the stored password. A form that doesn't show the password sends
/// `Keep`, so saving it never wipes the password by accident.
#[derive(Clone, PartialEq, Eq)]
pub enum Password {
    Keep,
    Set(String),
    Clear,
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Keep => "Keep",
            Self::Set(_) => "Set(<redacted>)",
            Self::Clear => "Clear",
        })
    }
}

#[derive(Clone)]
pub struct Servers {
    store: Store,
    secrets: Secrets,
}

fn secret_name(id: i64) -> String {
    format!("usenet-server-{id}")
}

fn one_line(what: &str, value: &str, max: usize) -> Result<(), Error> {
    if value.chars().any(char::is_control) || value.chars().count() > max {
        return Err(Error::Invalid(format!(
            "{what} is one line of at most {max} characters"
        )));
    }
    Ok(())
}

impl ServerSettings {
    /// Whether the stored password would be sent somewhere it wasn't meant for: another host,
    /// port or user, or over plain TCP where it went over TLS.
    fn moves_password(&self, stored: &Self) -> bool {
        self.host != stored.host
            || self.port != stored.port
            || (stored.tls && !self.tls)
            || self.username != stored.username
    }

    /// These settings trimmed and checked, as they would be stored.
    ///
    /// # Errors
    /// [`Error::Invalid`] naming what to fix.
    pub fn validated(&self) -> Result<Self, Error> {
        check(self)
    }
}

fn check(settings: &ServerSettings) -> Result<ServerSettings, Error> {
    let host = settings.host.trim();
    if host.is_empty() {
        return Err(Error::Invalid("a server needs a host".to_owned()));
    }
    if host.chars().any(char::is_whitespace) {
        return Err(Error::Invalid(format!(
            "the host {host:?} has a space or line break in it"
        )));
    }
    one_line("the host", host, MAX_HOST_CHARS)?;
    if settings.port == 0 {
        return Err(Error::Invalid(
            "the port must be between 1 and 65535".to_owned(),
        ));
    }
    if settings.connections == 0 || settings.connections > MAX_SERVER_CONNECTIONS {
        return Err(Error::Invalid(format!(
            "connections must be between 1 and {MAX_SERVER_CONNECTIONS}"
        )));
    }
    let name = settings.name.trim();
    one_line("a server name", name, MAX_NAME_CHARS)?;
    let username = settings
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    if let Some(username) = username {
        one_line("the username", username, MAX_USERNAME_CHARS)?;
    }
    Ok(ServerSettings {
        name: if name.is_empty() { host } else { name }.to_owned(),
        host: host.to_owned(),
        username: username.map(str::to_owned),
        ..settings.clone()
    })
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    name: String,
    host: String,
    port: i64,
    tls: bool,
    username: Option<String>,
    connections: i64,
    priority: i64,
    backfill: bool,
    enabled: bool,
    has_password: i64,
}

impl TryFrom<Row> for StoredServer {
    type Error = Error;

    fn try_from(row: Row) -> Result<Self, Error> {
        let corrupt = |what: &str| Error::Corrupt(format!("server {} has a bad {what}", row.id));
        Ok(Self {
            id: row.id,
            settings: ServerSettings {
                port: u16::try_from(row.port).map_err(|_| corrupt("port"))?,
                connections: u32::try_from(row.connections)
                    .map_err(|_| corrupt("connection count"))?,
                name: row.name,
                host: row.host,
                tls: row.tls,
                username: row.username,
                priority: row.priority,
                backfill: row.backfill,
                enabled: row.enabled,
            },
            has_password: row.has_password != 0,
        })
    }
}

const MOVED_PASSWORD: &str =
    "enter the password again when changing the host, port, username or turning TLS off";

impl Servers {
    /// A download refuses more servers than this, so storing more would fail every usenet job.
    async fn check_room(&self, settings: &ServerSettings, id: Option<i64>) -> Result<(), Error> {
        if !settings.enabled {
            return Ok(());
        }
        let others: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM servers WHERE enabled = 1 AND id IS NOT ?")
                .bind(id)
                .fetch_one(&self.store.pool)
                .await?;
        if usize::try_from(others).unwrap_or(usize::MAX) >= fangst_usenet::MAX_SERVERS {
            return Err(Error::Invalid(format!(
                "at most {} servers can be enabled at once; disable one first",
                fangst_usenet::MAX_SERVERS
            )));
        }
        Ok(())
    }

    /// The stored password, for testing changed settings before they are saved. Refused when the
    /// settings would send it to another host, port or user, or without TLS.
    ///
    /// # Errors
    /// [`Error::Invalid`] when the password would move, [`Error::NotFound`] for an unknown server.
    pub async fn password_for_retest(
        &self,
        id: i64,
        settings: &ServerSettings,
    ) -> Result<Option<String>, Error> {
        let settings = check(settings)?;
        let stored = self.get(id).await?;
        if stored.has_password && settings.moves_password(&stored.settings) {
            return Err(Error::Invalid(MOVED_PASSWORD.to_owned()));
        }
        match self.password(id).await {
            Err(Error::Secret(_) | Error::Corrupt(_)) => Err(Error::Invalid(
                "the saved password can't be opened with this master key; enter it again"
                    .to_owned(),
            )),
            other => other,
        }
    }

    #[must_use]
    pub fn new(store: &Store, key: Arc<MasterKey>) -> Self {
        Self {
            store: store.clone(),
            secrets: Secrets::new(store, key),
        }
    }

    /// Every server, in the order they are tried: priority, then the order they were added.
    ///
    /// # Errors
    /// When the database read fails.
    pub async fn list(&self) -> Result<Vec<StoredServer>, Error> {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT s.id, s.name, s.host, s.port, s.tls, s.username, s.connections, s.priority,
                    s.backfill, s.enabled,
                    EXISTS (SELECT 1 FROM secrets WHERE name = 'usenet-server-' || s.id)
                        AS has_password
             FROM servers s ORDER BY s.priority, s.id",
        )
        .fetch_all(&self.store.pool)
        .await?;
        rows.into_iter().map(StoredServer::try_from).collect()
    }

    /// # Errors
    /// [`Error::Invalid`] for settings a caller can fix, or a database error.
    pub async fn add(
        &self,
        settings: &ServerSettings,
        password: Option<&str>,
    ) -> Result<i64, Error> {
        let settings = check(settings)?;
        self.check_room(&settings, None).await?;
        let id = sqlx::query_scalar(
            "INSERT INTO servers
                (name, host, port, tls, username, connections, priority, backfill, enabled,
                 created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(&settings.name)
        .bind(&settings.host)
        .bind(settings.port)
        .bind(settings.tls)
        .bind(&settings.username)
        .bind(settings.connections)
        .bind(settings.priority)
        .bind(settings.backfill)
        .bind(settings.enabled)
        .bind(now())
        .fetch_one(&self.store.pool)
        .await?;
        if let Some(password) = password {
            self.secrets.put(&secret_name(id), password).await?;
        }
        Ok(id)
    }

    /// # Errors
    /// [`Error::NotFound`] for an unknown server, [`Error::Invalid`] for bad settings.
    pub async fn update(
        &self,
        id: i64,
        settings: &ServerSettings,
        password: Password,
    ) -> Result<(), Error> {
        let settings = check(settings)?;
        let stored = self.get(id).await?;
        if password == Password::Keep
            && stored.has_password
            && settings.moves_password(&stored.settings)
        {
            return Err(Error::Invalid(MOVED_PASSWORD.to_owned()));
        }
        self.check_room(&settings, Some(id)).await?;
        let result = sqlx::query(
            "UPDATE servers SET name = ?, host = ?, port = ?, tls = ?, username = ?,
                connections = ?, priority = ?, backfill = ?, enabled = ?
             WHERE id = ?",
        )
        .bind(&settings.name)
        .bind(&settings.host)
        .bind(settings.port)
        .bind(settings.tls)
        .bind(&settings.username)
        .bind(settings.connections)
        .bind(settings.priority)
        .bind(settings.backfill)
        .bind(settings.enabled)
        .bind(id)
        .execute(&self.store.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(Error::NotFound(id));
        }
        match password {
            Password::Keep => Ok(()),
            Password::Set(password) => self.secrets.put(&secret_name(id), &password).await,
            Password::Clear => self.secrets.delete(&secret_name(id)).await,
        }
    }

    /// # Errors
    /// [`Error::NotFound`] for an unknown server, or a database error.
    pub async fn delete(&self, id: i64) -> Result<(), Error> {
        let result = sqlx::query("DELETE FROM servers WHERE id = ?")
            .bind(id)
            .execute(&self.store.pool)
            .await?;
        if result.rows_affected() == 0 {
            return Err(Error::NotFound(id));
        }
        self.secrets.delete(&secret_name(id)).await
    }

    /// # Errors
    /// [`Error::NotFound`] for an unknown server, or a database error.
    pub async fn get(&self, id: i64) -> Result<StoredServer, Error> {
        self.list()
            .await?
            .into_iter()
            .find(|server| server.id == id)
            .ok_or(Error::NotFound(id))
    }

    /// Connection pools for the enabled servers, in the order they are tried.
    ///
    /// # Errors
    /// When the database read fails, a password can't be opened, or the system's TLS roots can't
    /// be loaded.
    pub async fn pools(
        &self,
        timeouts: ConnectionTimeouts,
    ) -> Result<Vec<fangst_usenet::Server>, Error> {
        let mut tls = None;
        let mut pools = Vec::new();
        for server in self.list().await? {
            let settings = server.settings;
            if !settings.enabled {
                continue;
            }
            // A server that can't be set up is left out with a warning rather than failing them
            // all: the daemon must still start so the server can be fixed in the UI.
            let tls = if settings.tls {
                if tls.is_none() {
                    match fangst_nntp::native_tls_config() {
                        Ok(config) => tls = Some(config),
                        Err(e) => {
                            eprintln!(
                                "warning: server {}: the system's TLS roots can't be loaded, so it is left out: {e}",
                                settings.name
                            );
                            continue;
                        }
                    }
                }
                tls.clone()
            } else {
                None
            };
            let credentials = match settings.username {
                Some(user) => match self.password(server.id).await {
                    Ok(password) => Some((user, password.unwrap_or_default())),
                    Err(e @ (Error::Secret(_) | Error::Corrupt(_))) => {
                        eprintln!(
                            "warning: server {}: its stored password can't be opened with this master key, so it is left out until the password is entered again: {e}",
                            settings.name
                        );
                        continue;
                    }
                    Err(e) => return Err(e),
                },
                None => None,
            };
            let max_connections = usize::try_from(settings.connections).map_err(|_| {
                Error::Corrupt(format!("server {} has a bad connection count", server.id))
            })?;
            pools.push(fangst_usenet::Server {
                name: settings.name,
                pool: Arc::new(fangst_nntp::Pool::new(fangst_nntp::ServerConfig {
                    host: settings.host,
                    port: settings.port,
                    tls,
                    credentials,
                    max_connections,
                    connect_timeout: timeouts.connect,
                    command_timeout: timeouts.command,
                })),
                backfill: settings.backfill,
            });
        }
        Ok(pools)
    }

    /// The stored password in plain text, for opening connections. Never sent to API clients.
    ///
    /// # Errors
    /// When the database read fails or the master key can't open the password.
    pub async fn password(&self, id: i64) -> Result<Option<String>, Error> {
        self.secrets.get(&secret_name(id)).await
    }
}
