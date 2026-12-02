//! What a download client such as Sonarr needs to reach this daemon.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{ApiError, ApiState, queue_error};

pub(crate) struct Listening {
    pub(crate) port: Option<u16>,
    pub(crate) adapters: Vec<AdapterDto>,
}

/// An enabled API adapter. Clients authenticate to it with one of the user's API keys.
#[derive(Deserialize, Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct AdapterDto {
    /// Provider id, also the `--enable` value: `adapter-sabnzbd`, `adapter-qbittorrent`.
    pub id: String,
    pub description: String,
    /// Where the adapter is mounted, such as `/api/v2`.
    pub path: String,
}

#[derive(Deserialize, Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct ConnectionDto {
    /// The port the daemon's API listens on. The host is whatever name or address reaches this
    /// machine from the client, which the daemon can't know.
    pub port: Option<u16>,
    /// Only the enabled adapters; the others have no routes.
    pub adapters: Vec<AdapterDto>,
    /// Categories a client can pick from.
    pub categories: Vec<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/connection",
    description = "Port, enabled adapters and categories, for setting up a download client. API keys are never included.",
    responses((status = 200, body = ConnectionDto), (status = 401, body = ApiError))
)]
pub(crate) async fn connection(State(state): State<ApiState>) -> Response {
    match state.service.store().categories().await {
        Ok(categories) => Json(ConnectionDto {
            port: state.connection.port,
            adapters: state.connection.adapters.clone(),
            categories,
        })
        .into_response(),
        Err(e) => queue_error(&e),
    }
}
