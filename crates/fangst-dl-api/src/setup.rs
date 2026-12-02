//! First-run setup and the folder settings: whether setup is done, marking it done, and checking
//! and saving the downloads and media folders.
//!
//! The settings file lives with the binary that reads it, so this crate asks the daemon through
//! [`SetupControl`] instead of touching files itself.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use fangst_providers::BoxFuture;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{ApiError, ApiState, error, internal};

/// Why the daemon refused or failed a setup request.
#[derive(Debug)]
pub enum SetupError {
    /// The request can't be done as asked, in words the caller can act on.
    Invalid(String),
    /// A value is set by an environment variable or a flag, which win over the file.
    Locked(String),
    /// Anything else; the daemon's log has the detail.
    Failed(String),
}

/// What the daemon does for the setup routes.
pub trait SetupControl: Send + Sync {
    /// Whether the first-run setup is done or was declared done by the environment.
    fn completed(&self) -> BoxFuture<Result<bool, SetupError>>;
    fn complete(&self) -> BoxFuture<Result<(), SetupError>>;
    fn folders(&self) -> BoxFuture<Result<FoldersDto, SetupError>>;
    /// Creates missing folders and tests them; saves nothing.
    fn check_folders(
        &self,
        request: FoldersInput,
    ) -> BoxFuture<Result<FolderCheckResult, SetupError>>;
    /// Checks, then saves to the settings file.
    fn save_folders(&self, request: FoldersInput) -> BoxFuture<Result<FoldersDto, SetupError>>;
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct SetupStatus {
    /// False until the setup is finished; the web UI shows it until then.
    pub completed: bool,
    /// Whether the owner chose a password. Without one, only the API key signs in.
    pub owner_has_password: bool,
}

/// The downloads and media folders as the settings file holds them.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FoldersInput {
    /// Relative paths are inside the data folder.
    pub downloads: String,
    /// The media library; checked for hardlinks with the downloads folder.
    pub media: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct FoldersDto {
    /// As written in the settings; relative paths are inside the data folder.
    pub downloads: String,
    pub media: Option<String>,
    /// `downloads` resolved, as the daemon sees it.
    pub downloads_path: String,
    pub media_path: Option<String>,
    /// Folder settings an environment variable or flag sets, such as `folders.downloads`. They
    /// can't be changed here.
    pub locked: Vec<String>,
    /// The saved downloads folder differs from the one the running daemon uses; it applies after
    /// a restart.
    pub restart_required: bool,
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct FolderStatus {
    /// The folder as the daemon sees it, absolute.
    pub path: String,
    /// It did not exist and the check created it.
    pub created: bool,
    pub writable: bool,
    /// Why the folder can't be used, when it can't.
    pub problem: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct FolderCheckResult {
    pub downloads: FolderStatus,
    pub media: Option<FolderStatus>,
    /// Whether finished downloads can be hardlinked into the media folder: instant and taking no
    /// extra space. `null` without a usable media folder.
    pub hardlinks: Option<bool>,
    /// Why hardlinks don't work, when they don't.
    pub hardlink_problem: Option<String>,
}

fn setup_error(e: SetupError) -> Response {
    match e {
        SetupError::Invalid(why) => error(StatusCode::BAD_REQUEST, why),
        SetupError::Locked(why) => error(StatusCode::CONFLICT, why),
        SetupError::Failed(why) => {
            eprintln!("error: {why}");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal error; the daemon's log has the details",
            )
        }
    }
}

fn no_control() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "this daemon keeps no settings file to set up",
    )
}

fn control(state: &ApiState) -> Option<Arc<dyn SetupControl>> {
    state.setup.clone()
}

#[utoipa::path(
    get,
    path = "/api/v1/setup",
    security(()),
    description = "Whether the first-run setup is still to do. Needs no credentials, so the web UI can decide what to show first.",
    responses((status = 200, body = SetupStatus))
)]
pub(crate) async fn setup_status(State(state): State<ApiState>) -> Response {
    let owner_has_password = match state.auth.user_by_name(fangst_downloads::FIRST_USER).await {
        Ok(Some(owner)) => match state.auth.has_password(owner.id).await {
            Ok(has) => has,
            Err(e) => return internal(&e),
        },
        Ok(None) => false,
        Err(e) => return internal(&e),
    };
    // Without a settings file there is nothing to set up.
    let completed = match control(&state) {
        Some(control) => match control.completed().await {
            Ok(done) => done,
            Err(e) => return setup_error(e),
        },
        None => true,
    };
    Json(SetupStatus {
        completed,
        owner_has_password,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/setup/complete",
    description = "Marks the first-run setup as done, so the web UI stops showing it.",
    responses((status = 204), (status = 401, body = ApiError), (status = 404, body = ApiError))
)]
pub(crate) async fn complete_setup(State(state): State<ApiState>) -> Response {
    let Some(control) = control(&state) else {
        return no_control();
    };
    match control.complete().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => setup_error(e),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/settings/folders",
    description = "The downloads and media folders, and which of them an environment variable or flag sets.",
    responses((status = 200, body = FoldersDto), (status = 401, body = ApiError), (status = 404, body = ApiError))
)]
pub(crate) async fn get_folders(State(state): State<ApiState>) -> Response {
    let Some(control) = control(&state) else {
        return no_control();
    };
    match control.folders().await {
        Ok(folders) => Json(folders).into_response(),
        Err(e) => setup_error(e),
    }
}

fn body<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, Box<Response>> {
    input
        .map(|Json(value)| value)
        .map_err(|e| Box::new(error(StatusCode::BAD_REQUEST, e.body_text())))
}

#[utoipa::path(
    post,
    path = "/api/v1/settings/folders/check",
    request_body = FoldersInput,
    description = "Creates the folders if missing, checks that the daemon can write to them, and whether a file can be hardlinked from the downloads folder into the media folder. Nothing is saved.",
    responses(
        (status = 200, body = FolderCheckResult),
        (status = 400, body = ApiError),
        (status = 401, body = ApiError),
        (status = 404, body = ApiError)
    )
)]
pub(crate) async fn check_folders(
    State(state): State<ApiState>,
    input: Result<Json<FoldersInput>, JsonRejection>,
) -> Response {
    let request = match body(input) {
        Ok(request) => request,
        Err(response) => return *response,
    };
    let Some(control) = control(&state) else {
        return no_control();
    };
    match control.check_folders(request).await {
        Ok(result) => Json(result).into_response(),
        Err(e) => setup_error(e),
    }
}

#[utoipa::path(
    put,
    path = "/api/v1/settings/folders",
    request_body = FoldersInput,
    description = "Checks the folders and saves them to the settings file. A new downloads folder applies after a restart; `restart_required` says so.",
    responses(
        (status = 200, body = FoldersDto),
        (status = 400, body = ApiError, description = "A folder can't be created or written to"),
        (status = 401, body = ApiError),
        (status = 404, body = ApiError),
        (status = 409, body = ApiError, description = "An environment variable or flag sets this folder")
    )
)]
pub(crate) async fn save_folders(
    State(state): State<ApiState>,
    input: Result<Json<FoldersInput>, JsonRejection>,
) -> Response {
    let request = match body(input) {
        Ok(request) => request,
        Err(response) => return *response,
    };
    let Some(control) = control(&state) else {
        return no_control();
    };
    match control.save_folders(request).await {
        Ok(folders) => Json(folders).into_response(),
        Err(e) => setup_error(e),
    }
}
