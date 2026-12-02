//! Usenet servers: testing one, and the servers the daemon keeps in its database.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use fangst_downloads::{Password, ServerSettings, StoredServer};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{ApiError, ApiState, error, queue_error};

/// Opening a connection includes DNS, TCP and the TLS handshake; a healthy provider answers well within this.
const TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Upper bound on connections a test may open, so the endpoint can't be used to flood a server.
const MAX_TEST_CONNECTIONS: usize = fangst_downloads::MAX_SERVER_CONNECTIONS as usize;

/// A usenet server to try. Nothing is saved.
#[derive(Deserialize, Serialize, ToSchema)]
pub struct ServerTestRequest {
    pub host: String,
    pub port: u16,
    #[serde(default = "default_true")]
    pub tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    /// How many connections to open at once; use the count you plan to configure.
    #[serde(default = "default_one")]
    pub connections: usize,
}

fn default_true() -> bool {
    true
}

fn default_one() -> usize {
    1
}

#[derive(Deserialize, Serialize, ToSchema, Debug, PartialEq, Eq)]
pub struct ServerTestResult {
    pub ok: bool,
    /// Stable name of what went wrong: `dns`, `refused`, `timeout`, `tls`, `network`,
    /// `auth_failed`, `auth_required`, `unavailable`, `protocol` or `connection_limit`.
    pub cause: Option<String>,
    /// What happened, in words a user can act on. Never contains the password.
    pub message: String,
    pub connections_accepted: usize,
    pub connections_requested: usize,
}

/// A stored usenet server. The password is never returned; `has_password` says whether one is set.
#[derive(Deserialize, Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Each is an independent field of the API.
pub struct ServerDto {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: Option<String>,
    pub connections: u32,
    /// Lower numbers are tried first.
    pub priority: i64,
    /// Only asked for articles every other server is missing.
    pub backfill: bool,
    pub enabled: bool,
    pub has_password: bool,
}

impl From<StoredServer> for ServerDto {
    fn from(server: StoredServer) -> Self {
        let s = server.settings;
        Self {
            id: server.id,
            name: s.name,
            host: s.host,
            port: s.port,
            tls: s.tls,
            username: s.username,
            connections: s.connections,
            priority: s.priority,
            backfill: s.backfill,
            enabled: s.enabled,
            has_password: server.has_password,
        }
    }
}

/// A server to add. It is tested first and only saved when the test passes, unless `skip_test`.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // Each is an independent field of the API.
pub struct ServerInput {
    /// Shown in timelines; empty means the host.
    #[serde(default)]
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default = "default_true")]
    pub tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    pub connections: u32,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub backfill: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Save without testing, for a server that can't be reached right now.
    #[serde(default)]
    pub skip_test: bool,
}

/// New settings for a stored server. Without `password` or `clear_password` the stored password
/// is kept. An enabled server is tested with the password it will use before anything is saved.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // Each is an independent field of the API.
pub struct ServerUpdate {
    #[serde(default)]
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default = "default_true")]
    pub tls: bool,
    pub username: Option<String>,
    /// A new password; leave out to keep the stored one.
    pub password: Option<String>,
    /// Remove the stored password.
    #[serde(default)]
    pub clear_password: bool,
    pub connections: u32,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub backfill: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub skip_test: bool,
}

/// Runs the connection test. `Err` is a response for a failure on this side, such as missing TLS
/// roots; a server that fails the test is an `Ok` result with `ok: false`.
async fn run_test(
    host: String,
    port: u16,
    tls: bool,
    credentials: Option<(String, String)>,
    connections: usize,
) -> Result<ServerTestResult, Box<Response>> {
    let tls = if tls {
        Some(
            fangst_nntp::native_tls_config()
                .map_err(|e| Box::new(error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))?,
        )
    } else {
        None
    };
    let config = fangst_nntp::ServerConfig {
        host,
        port,
        tls,
        credentials,
        max_connections: connections,
        connect_timeout: TEST_TIMEOUT,
        command_timeout: TEST_TIMEOUT,
    };
    Ok(match fangst_nntp::check_server(&config).await {
        Ok(check) => ServerTestResult {
            ok: true,
            cause: None,
            message: format!(
                "connected and logged in with {} connections",
                check.connections_accepted
            ),
            connections_accepted: check.connections_accepted,
            connections_requested: check.connections_requested,
        },
        Err(e) => ServerTestResult {
            ok: false,
            cause: Some(e.cause().to_owned()),
            message: e.to_string(),
            connections_accepted: match e {
                fangst_nntp::CheckError::ConnectionLimit { accepted, .. } => accepted,
                fangst_nntp::CheckError::Connect(_) => 0,
            },
            connections_requested: config.max_connections,
        },
    })
}

/// Tests stored-to-be settings; `Some` is the response to send instead of saving.
async fn refuse_if_failing(
    settings: &ServerSettings,
    password: Option<String>,
) -> Option<Response> {
    let credentials = settings
        .username
        .clone()
        .map(|user| (user, password.unwrap_or_default()));
    let connections = usize::try_from(settings.connections).unwrap_or(MAX_TEST_CONNECTIONS);
    match run_test(
        settings.host.clone(),
        settings.port,
        settings.tls,
        credentials,
        connections,
    )
    .await
    {
        Ok(result) if result.ok => None,
        Ok(result) => Some((StatusCode::UNPROCESSABLE_ENTITY, Json(result)).into_response()),
        Err(response) => Some(*response),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/servers/test",
    request_body = ServerTestRequest,
    description = "Connects with every requested connection at once and logs in. A failed test is still a 200; read `ok` and `cause`.",
    responses((status = 200, body = ServerTestResult), (status = 400, body = ApiError), (status = 401, body = ApiError))
)]
pub(crate) async fn test_server(Json(request): Json<ServerTestRequest>) -> Response {
    if request.connections == 0 || request.connections > MAX_TEST_CONNECTIONS {
        return error(
            StatusCode::BAD_REQUEST,
            format!("connections must be between 1 and {MAX_TEST_CONNECTIONS}"),
        );
    }
    let credentials = request
        .username
        .map(|user| (user, request.password.unwrap_or_default()));
    match run_test(
        request.host,
        request.port,
        request.tls,
        credentials,
        request.connections,
    )
    .await
    {
        Ok(result) => Json(result).into_response(),
        Err(response) => *response,
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/servers",
    description = "The stored usenet servers in the order they are tried. Passwords are never returned.",
    responses((status = 200, body = Vec<ServerDto>), (status = 401, body = ApiError))
)]
pub(crate) async fn list_servers(State(state): State<ApiState>) -> Response {
    match state.service.servers().await {
        Ok(servers) => {
            Json(servers.into_iter().map(ServerDto::from).collect::<Vec<_>>()).into_response()
        }
        Err(e) => queue_error(&e),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/servers",
    request_body = ServerInput,
    description = "Tests the server, then saves it. Later usenet jobs use it; a running job keeps its servers. A failed test saves nothing and returns the test result with its cause.",
    responses(
        (status = 201, body = ServerDto),
        (status = 400, body = ApiError),
        (status = 401, body = ApiError),
        (status = 422, body = ServerTestResult, description = "The connection test failed; nothing was saved")
    )
)]
pub(crate) async fn add_server(
    State(state): State<ApiState>,
    input: Result<Json<ServerInput>, JsonRejection>,
) -> Response {
    // 422 means a failed connection test on these routes, so a body that doesn't parse is a 400.
    let Json(input) = match input {
        Ok(input) => input,
        Err(e) => return error(StatusCode::BAD_REQUEST, e.body_text()),
    };
    let settings = match (ServerSettings {
        name: input.name,
        host: input.host,
        port: input.port,
        tls: input.tls,
        username: input.username,
        connections: input.connections,
        priority: input.priority,
        backfill: input.backfill,
        enabled: input.enabled,
    })
    .validated()
    {
        Ok(settings) => settings,
        Err(e) => return queue_error(&e),
    };
    if settings.enabled
        && !input.skip_test
        && let Some(refused) = refuse_if_failing(&settings, input.password.clone()).await
    {
        return refused;
    }
    match state
        .service
        .add_server(&settings, input.password.as_deref())
        .await
    {
        Ok(server) => (StatusCode::CREATED, Json(ServerDto::from(server))).into_response(),
        Err(e) => queue_error(&e),
    }
}

#[utoipa::path(
    put,
    path = "/api/v1/servers/{id}",
    params(("id" = i64, Path)),
    request_body = ServerUpdate,
    description = "Replaces a server's settings. An enabled server is tested first with the password it will use; a failed test changes nothing.",
    responses(
        (status = 200, body = ServerDto),
        (status = 400, body = ApiError),
        (status = 401, body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, body = ServerTestResult, description = "The connection test failed; nothing was changed")
    )
)]
pub(crate) async fn update_server(
    State(state): State<ApiState>,
    Path(id): Path<i64>,
    update: Result<Json<ServerUpdate>, JsonRejection>,
) -> Response {
    let Json(update) = match update {
        Ok(update) => update,
        Err(e) => return error(StatusCode::BAD_REQUEST, e.body_text()),
    };
    let change = match (update.password, update.clear_password) {
        (Some(_), true) => {
            return error(
                StatusCode::BAD_REQUEST,
                "send either a new password or clear_password, not both",
            );
        }
        (Some(password), false) => Password::Set(password),
        (None, true) => Password::Clear,
        (None, false) => Password::Keep,
    };
    let settings = match (ServerSettings {
        name: update.name,
        host: update.host,
        port: update.port,
        tls: update.tls,
        username: update.username,
        connections: update.connections,
        priority: update.priority,
        backfill: update.backfill,
        enabled: update.enabled,
    })
    .validated()
    {
        Ok(settings) => settings,
        Err(e) => return queue_error(&e),
    };
    if settings.enabled && !update.skip_test {
        let password = match &change {
            Password::Set(password) => Some(password.clone()),
            Password::Clear => None,
            Password::Keep => match state.service.password_for_retest(id, &settings).await {
                Ok(password) => password,
                Err(e) => return queue_error(&e),
            },
        };
        if let Some(refused) = refuse_if_failing(&settings, password).await {
            return refused;
        }
    }
    match state.service.update_server(id, &settings, change).await {
        Ok(server) => Json(ServerDto::from(server)).into_response(),
        Err(e) => queue_error(&e),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/servers/{id}",
    params(("id" = i64, Path)),
    description = "Removes a server and its password. A running job keeps using it until it ends.",
    responses((status = 204), (status = 401, body = ApiError), (status = 404, body = ApiError))
)]
pub(crate) async fn delete_server(State(state): State<ApiState>, Path(id): Path<i64>) -> Response {
    match state.service.delete_server(id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => queue_error(&e),
    }
}
