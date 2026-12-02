//! Who is calling: API keys, session cookies, and the login, logout and password routes.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{Extension, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use fangst_downloads::{Error as QueueError, User};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::limit::LoginLimits;
use crate::{ApiError, ApiState, busy, error, internal};
use ipnet::IpNet;

pub(crate) const SESSION_COOKIE: &str = "fangst_session";
/// The cookie's name with `--secure-cookie`. Browsers only accept a `__Host-` cookie that is
/// `Secure`, has `Path=/` and no `Domain`, so a sibling subdomain can't set or overwrite it.
pub(crate) const HOST_SESSION_COOKIE: &str = "__Host-fangst_session";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSettings {
    /// How long a session lasts at most, however often it is used.
    pub session_lifetime: Duration,
    /// How long a session may go unused before it ends.
    pub session_idle: Duration,
    /// Mark the session cookie `Secure` and name it `__Host-fangst_session`. Turn on when the
    /// daemon is only reached over HTTPS; browsers then refuse to send the cookie over plain HTTP.
    pub secure_cookie: bool,
    pub login: LoginLimits,
    /// Reverse proxies whose `X-Forwarded-For` is believed. Empty: every caller is the TCP peer.
    pub trusted_proxies: Vec<IpNet>,
}

impl From<&fangst_core::defaults::Auth> for AuthSettings {
    fn from(d: &fangst_core::defaults::Auth) -> Self {
        Self {
            session_lifetime: Duration::from_secs(d.session_lifetime_secs),
            session_idle: Duration::from_secs(d.session_idle_secs),
            secure_cookie: false,
            login: LoginLimits::from(d),
            trusted_proxies: Vec::new(),
        }
    }
}

impl Default for AuthSettings {
    /// The values in the built-in `defaults.toml`, over plain HTTP with no trusted proxies.
    fn default() -> Self {
        let defaults = fangst_core::defaults::Defaults::builtin()
            .expect("the built-in defaults parse; fangst-core's tests check it");
        Self::from(&defaults.auth)
    }
}

impl AuthSettings {
    pub(crate) fn cookie_name(&self) -> &'static str {
        if self.secure_cookie {
            HOST_SESSION_COOKIE
        } else {
            SESSION_COOKIE
        }
    }
}

/// The signed-in user, put on the request by [`require_user`].
#[derive(Clone)]
pub(crate) struct Caller {
    user: User,
    session: Option<String>,
}

pub(crate) async fn require_user(
    State(state): State<ApiState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    mut request: Request,
    next: Next,
) -> Response {
    let credential = credential(&request, &state.settings);
    // SameSite=Strict stops other sites, but not other origins on the same site: another port on
    // this host, or a sibling subdomain such as another app behind the same domain. Those can
    // send the cookie, so a cookie may only change state, or open the event stream, when the
    // request comes from this origin. API keys are not sent automatically and need no check.
    let cross_origin = matches!(credential, Some(Credential::Session(_)))
        && needs_same_origin(request.method(), request.uri())
        && !same_origin(request.headers(), request.uri());
    let client = client(
        connect.as_ref().map(|Extension(c)| c),
        request.headers(),
        &state.settings,
    );
    let presented = credential.is_some();
    let session = match &credential {
        Some(Credential::Session(token)) => Some(token.clone()),
        _ => None,
    };
    match identify(&state, credential).await {
        Ok(Some(_)) if cross_origin => error(
            StatusCode::FORBIDDEN,
            "a session cookie only works from the daemon's own pages; other callers need an API key",
        ),
        Ok(Some(caller)) => {
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Ok(None) => {
            if presented {
                match count_unknown(&state, client, session.as_deref()).await {
                    Ok(Some(wait)) => return too_many(wait),
                    Ok(None) => {}
                    Err(e) => return internal(&e),
                }
            }
            let mut response = error(
                StatusCode::UNAUTHORIZED,
                "missing or wrong X-Api-Key header or session",
            );
            if session.is_some() {
                // Stops the browser sending a cookie that no longer opens anything.
                response.headers_mut().insert(
                    header::SET_COOKIE,
                    set_cookie(&state.settings, "", Duration::ZERO),
                );
            }
            response
        }
        Err(e) => internal(&e),
    }
}

/// Called when a credential matched nothing. While `client` waits out the limit this says how
/// long, and nothing more is counted; otherwise the failure is counted. Credentials are looked up
/// before this, so a good key or session works from a blocked address: a stale key in one tool, or
/// a stranger behind the same NAT or proxy, must not cut off every other tool there. Keys and
/// session tokens are too long to guess, so answering the lookup gives a guesser nothing useful.
/// A session that existed and has ended is an old cookie, not a guess, and doesn't count.
pub(crate) async fn count_unknown(
    state: &ApiState,
    client: IpAddr,
    session: Option<&str>,
) -> Result<Option<Duration>, QueueError> {
    if let Some(wait) = state.limiter.blocked(client, Instant::now()) {
        return Ok(Some(wait));
    }
    let known = match session {
        Some(token) => state.auth.session_known(token).await?,
        None => false,
    };
    if !known {
        state.limiter.lookup_failed(client, Instant::now());
    }
    Ok(None)
}

enum Credential {
    ApiKey(String),
    Session(String),
}

fn credential(request: &Request, settings: &AuthSettings) -> Option<Credential> {
    let header = request
        .headers()
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    // Browsers can't set headers on a WebSocket handshake, so the event stream also takes a query
    // key. It arrives URL-encoded; keys with `+`, `/` or `=` only match after decoding.
    let query = (request.uri().path() == "/api/v1/events")
        .then(|| {
            Query::<HashMap<String, String>>::try_from_uri(request.uri())
                .ok()
                .and_then(|Query(mut params)| params.remove("api_key"))
        })
        .flatten();
    header
        .or(query)
        .map(Credential::ApiKey)
        .or_else(|| session_cookie(request.headers(), settings).map(Credential::Session))
}

async fn identify(
    state: &ApiState,
    credential: Option<Credential>,
) -> Result<Option<Caller>, QueueError> {
    match credential {
        Some(Credential::ApiKey(key)) => {
            Ok(state.auth.user_for_api_key(&key).await?.map(|user| Caller {
                user,
                session: None,
            }))
        }
        Some(Credential::Session(token)) => Ok(state
            .auth
            .user_for_session(&token, state.settings.session_idle)
            .await?
            .map(|user| Caller {
                user,
                session: Some(token),
            })),
        None => Ok(None),
    }
}

fn needs_same_origin(method: &Method, uri: &Uri) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        || uri.path() == "/api/v1/events"
}

/// True when the browser says the request comes from this origin: `Sec-Fetch-Site: same-origin`,
/// or an `Origin` whose host and port are the ones the request was sent to. A proxy that rewrites
/// `Host` still passes through the first.
fn same_origin(headers: &HeaderMap, uri: &Uri) -> bool {
    let text = |name| {
        headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    if text("sec-fetch-site") == Some("same-origin") {
        return true;
    }
    let Some(origin) = text(header::ORIGIN.as_str()) else {
        return false;
    };
    let Some(origin_authority) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    let target = uri
        .authority()
        .map(axum::http::uri::Authority::as_str)
        .or_else(|| text(header::HOST.as_str()));
    target.is_some_and(|target| target.eq_ignore_ascii_case(origin_authority))
}

fn session_cookie(headers: &HeaderMap, settings: &AuthSettings) -> Option<String> {
    let wanted = settings.cookie_name();
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            (name == wanted && !value.is_empty()).then(|| value.to_owned())
        })
}

fn set_cookie(settings: &AuthSettings, token: &str, max_age: Duration) -> HeaderValue {
    let secure = if settings.secure_cookie {
        "; Secure"
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        settings.cookie_name(),
        max_age.as_secs()
    ))
    .expect("cookie is ASCII")
}

/// The address rate limits count against: the TCP peer, or the client a trusted proxy names.
pub(crate) fn client(
    connect: Option<&ConnectInfo<SocketAddr>>,
    headers: &HeaderMap,
    settings: &AuthSettings,
) -> IpAddr {
    // Without connection info (in-process tests) every caller shares one bucket.
    let peer = connect.map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |c| c.0.ip());
    crate::proxy::client_address(peer, headers, &settings.trusted_proxies)
}

pub(crate) fn too_many(wait: Duration) -> Response {
    // Round up so a client that waits exactly this long is let through.
    let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    let mut response = error(
        StatusCode::TOO_MANY_REQUESTS,
        format!("too many failed attempts; try again in {seconds} seconds"),
    );
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct UserDto {
    pub id: i64,
    pub username: String,
    /// False for a user who can only sign in with an API key so far.
    pub has_password: bool,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct PasswordChange {
    /// Required once the user has a password.
    pub current_password: Option<String>,
    pub new_password: String,
}

const WRONG_LOGIN: &str = "wrong username or password";

#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    security(()),
    request_body = LoginRequest,
    description = "Sets an HttpOnly session cookie. Repeated failures from one address are slowed down with 429 and `Retry-After`; repeated failures against one account name, from any address, make the answer take longer.",
    responses(
        (status = 200, body = UserDto),
        (status = 400, body = ApiError, description = "The username is longer than any account can have"),
        (status = 401, body = ApiError),
        (status = 429, body = ApiError),
        (status = 503, body = ApiError, description = "Too many password checks at once; retry after `Retry-After`")
    )
)]
pub(crate) async fn login(
    State(state): State<ApiState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Response {
    let client = client(
        connect.as_ref().map(|Extension(c)| c),
        &headers,
        &state.settings,
    );
    // No account has such a name, and the limiter must not keep one around.
    if body.username.len() > fangst_downloads::MAX_USERNAME_BYTES {
        return error(
            StatusCode::BAD_REQUEST,
            format!(
                "the username must be at most {} bytes",
                fangst_downloads::MAX_USERNAME_BYTES
            ),
        );
    }
    match state
        .limiter
        .attempt(client, &body.username, Instant::now())
    {
        Ok(hold) => tokio::time::sleep(hold).await,
        Err(wait) => return too_many(wait),
    }
    let user = match state.auth.login(&body.username, &body.password).await {
        Ok(Some(user)) => user,
        Ok(None) => return error(StatusCode::UNAUTHORIZED, WRONG_LOGIN),
        Err(QueueError::Busy) => {
            state
                .limiter
                .not_checked(client, &body.username, Instant::now());
            return busy();
        }
        Err(e) => return internal(&e),
    };
    state
        .limiter
        .succeeded(client, &body.username, Instant::now());
    let token = match state
        .auth
        .start_session(
            user.id,
            state.settings.session_lifetime,
            state.settings.session_idle,
        )
        .await
    {
        Ok(token) => token,
        Err(e) => return internal(&e),
    };
    let mut response = Json(UserDto {
        id: user.id,
        username: user.username,
        has_password: true,
    })
    .into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        set_cookie(&state.settings, &token, state.settings.session_lifetime),
    );
    response
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    security(()),
    description = "Ends the session in the cookie, if any, and clears the cookie.",
    responses((status = 204))
)]
pub(crate) async fn logout(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_cookie(&headers, &state.settings)
        && let Err(e) = state.auth.end_session(&token).await
    {
        return internal(&e);
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        set_cookie(&state.settings, "", Duration::ZERO),
    );
    response
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    responses((status = 200, body = UserDto), (status = 401, body = ApiError))
)]
pub(crate) async fn me(
    State(state): State<ApiState>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.auth.has_password(caller.user.id).await {
        Ok(has_password) => Json(UserDto {
            id: caller.user.id,
            username: caller.user.username,
            has_password,
        })
        .into_response(),
        Err(e) => internal(&e),
    }
}

#[utoipa::path(
    put,
    path = "/api/v1/auth/password",
    request_body = PasswordChange,
    description = "Sets the caller's password and ends their other sessions. A caller signed in with a session gets a fresh session cookie.",
    responses(
        (status = 204),
        (status = 400, body = ApiError),
        (status = 401, body = ApiError),
        (status = 403, body = ApiError, description = "The current password is wrong"),
        (status = 429, body = ApiError),
        (status = 503, body = ApiError)
    )
)]
pub(crate) async fn change_password(
    State(state): State<ApiState>,
    Extension(caller): Extension<Caller>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<PasswordChange>,
) -> Response {
    let user_id = caller.user.id;
    let has_password = match state.auth.has_password(user_id).await {
        Ok(has) => has,
        Err(e) => return internal(&e),
    };
    if has_password {
        // A stolen session or key must not be enough to guess the password and take the account.
        let client = client(
            connect.as_ref().map(|Extension(c)| c),
            &headers,
            &state.settings,
        );
        let account = caller.user.username.as_str();
        match state.limiter.attempt(client, account, Instant::now()) {
            Ok(hold) => tokio::time::sleep(hold).await,
            Err(wait) => return too_many(wait),
        }
        let current = body.current_password.as_deref().unwrap_or_default();
        match state.auth.check_password(user_id, current).await {
            Ok(true) => state.limiter.succeeded(client, account, Instant::now()),
            Ok(false) => return error(StatusCode::FORBIDDEN, "the current password is wrong"),
            Err(QueueError::Busy) => {
                state.limiter.not_checked(client, account, Instant::now());
                return busy();
            }
            Err(e) => return internal(&e),
        }
    }
    match state.auth.set_password(user_id, &body.new_password).await {
        Ok(()) => {}
        Err(QueueError::Invalid(why)) => return error(StatusCode::BAD_REQUEST, why),
        Err(QueueError::Busy) => return busy(),
        Err(e) => return internal(&e),
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    if caller.session.is_some() {
        match state
            .auth
            .start_session(
                user_id,
                state.settings.session_lifetime,
                state.settings.session_idle,
            )
            .await
        {
            Ok(token) => {
                response.headers_mut().insert(
                    header::SET_COOKIE,
                    set_cookie(&state.settings, &token, state.settings.session_lifetime),
                );
            }
            Err(e) => return internal(&e),
        }
    }
    response
}
