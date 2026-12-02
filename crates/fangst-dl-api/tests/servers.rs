//! Usenet servers managed through the API: tested before they are saved, passwords never shown.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use fangst_bench::{Config, Library, MockServer};
use fangst_core::secret::MasterKey;
use fangst_dl_api::{AuthSettings, JobDto, JobStatus, ServerDto, ServerTestResult, router};
use fangst_downloads::{
    Auth, ConnectionTimeouts, Runner, ServerList, Servers, Service, Status, Store,
};
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

const NONE: [ServerDto; 0] = [];
const KEY: &str = "servers-test-key-placeholder-32c";
// Placeholders, never real credentials.
const RIGHT: &str = "right-placeholder-pass";
const WRONG: &str = "wrong-placeholder-pass";

struct Harness {
    service: Service,
    auth: Auth,
    store: Store,
    mock: MockServer,
    nzb: String,
    _dir: tempfile::TempDir,
}

async fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let mut library = Library::new();
    library.add_file("a.bin", &vec![3u8; 20_000], 10_000, "g");
    let nzb = library.nzb();
    let mock = MockServer::start(
        library,
        Config {
            credentials: Some(("me".to_owned(), RIGHT.to_owned())),
            ..Config::default()
        },
    )
    .await
    .unwrap();
    let store = Store::open(&dir.path().join("downloads.db")).await.unwrap();
    let key = Arc::new(MasterKey::load_or_create(&dir.path().join("master.key")).unwrap());
    let auth = Auth::new(&store, Arc::clone(&key)).await.unwrap();
    auth.bootstrap(KEY).await.unwrap();
    let service = Service::new(Runner {
        store: store.clone(),
        servers: ServerList::default(),
        root: dir.path().join("downloads"),
        options: fangst_usenet::Options {
            connections: 2,
            pipeline_depth: 2,
            retries: 1,
        },
        post_processors: Vec::new(),
    })
    .with_stored_servers(
        Servers::new(&store, key),
        ConnectionTimeouts {
            connect: Duration::from_secs(5),
            command: Duration::from_secs(5),
        },
    );
    Harness {
        service,
        auth,
        store,
        mock,
        nzb,
        _dir: dir,
    }
}

async fn call_as(
    h: &Harness,
    method: &str,
    uri: &str,
    content_type: &str,
    body: Body,
) -> (StatusCode, String) {
    let app = router(h.service.clone(), h.auth.clone(), AuthSettings::default());
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-api-key", KEY)
        .header("content-type", content_type)
        .body(body)
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn call(h: &Harness, method: &str, uri: &str, body: Body) -> (StatusCode, String) {
    call_as(h, method, uri, "application/json", body).await
}

async fn json_call(
    h: &Harness,
    method: &str,
    uri: &str,
    body: &serde_json::Value,
) -> (StatusCode, String) {
    call(h, method, uri, Body::from(body.to_string())).await
}

fn server_body(h: &Harness, password: &str) -> serde_json::Value {
    json!({
        "name": "mock",
        "host": "127.0.0.1",
        "port": h.mock.addr.port(),
        "tls": false,
        "username": "me",
        "password": password,
        "connections": 2,
    })
}

async fn listed(h: &Harness) -> Vec<ServerDto> {
    let (status, body) = call(h, "GET", "/api/v1/servers", Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn adding_a_server_tests_it_first_and_saves_only_a_working_one() {
    let h = harness().await;
    let (status, body) = json_call(&h, "POST", "/api/v1/servers", &server_body(&h, WRONG)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let result: ServerTestResult = serde_json::from_str(&body).unwrap();
    assert!(!result.ok);
    assert_eq!(result.cause.as_deref(), Some("auth_failed"));
    assert!(!body.contains(WRONG), "the password is never echoed");
    assert_eq!(listed(&h).await, NONE);

    let (status, body) = json_call(&h, "POST", "/api/v1/servers", &server_body(&h, RIGHT)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(!body.contains(RIGHT), "the password is never echoed");
    let added: ServerDto = serde_json::from_str(&body).unwrap();
    assert_eq!(added.name, "mock");
    assert!(added.has_password);
    assert!(added.enabled);
    assert_eq!(listed(&h).await, [added]);
}

#[tokio::test]
async fn skip_test_saves_a_server_that_cannot_be_reached_now() {
    let h = harness().await;
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let mut body = json!({"host": "127.0.0.1", "port": port, "tls": false, "connections": 1});
    let (status, text) = json_call(&h, "POST", "/api/v1/servers", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert_eq!(
        serde_json::from_str::<ServerTestResult>(&text)
            .unwrap()
            .cause
            .as_deref(),
        Some("refused")
    );

    body["skip_test"] = json!(true);
    let (status, text) = json_call(&h, "POST", "/api/v1/servers", &body).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let added: ServerDto = serde_json::from_str(&text).unwrap();
    assert_eq!(added.name, "127.0.0.1", "named after its host");
    assert!(!added.has_password);
}

#[tokio::test]
async fn updating_keeps_the_password_unless_it_is_replaced_or_cleared() {
    let h = harness().await;
    let (_, body) = json_call(&h, "POST", "/api/v1/servers", &server_body(&h, RIGHT)).await;
    let added: ServerDto = serde_json::from_str(&body).unwrap();
    let uri = format!("/api/v1/servers/{}", added.id);

    // No password in the body: the stored one is kept and the retest passes with it.
    let mut update = server_body(&h, RIGHT);
    update.as_object_mut().unwrap().remove("password");
    update["connections"] = json!(1);
    let (status, body) = json_call(&h, "PUT", &uri, &update).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let updated: ServerDto = serde_json::from_str(&body).unwrap();
    assert_eq!(updated.connections, 1);
    assert!(updated.has_password);

    update["password"] = json!(WRONG);
    let (status, body) = json_call(&h, "PUT", &uri, &update).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        listed(&h).await,
        std::slice::from_ref(&updated),
        "a failed retest changes nothing"
    );

    update.as_object_mut().unwrap().remove("password");
    update["clear_password"] = json!(true);
    update["enabled"] = json!(false);
    let (status, body) = json_call(&h, "PUT", &uri, &update).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a disabled server is not tested: {body}"
    );
    let cleared: ServerDto = serde_json::from_str(&body).unwrap();
    assert!(!cleared.has_password);
    assert!(!cleared.enabled);

    let (status, _) = json_call(&h, "PUT", "/api/v1/servers/999", &update).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    update["password"] = json!(RIGHT);
    let (status, _) = json_call(&h, "PUT", &uri, &update).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "password and clear_password together"
    );
}

#[tokio::test]
async fn deleting_a_server_removes_it() {
    let h = harness().await;
    let (_, body) = json_call(&h, "POST", "/api/v1/servers", &server_body(&h, RIGHT)).await;
    let added: ServerDto = serde_json::from_str(&body).unwrap();
    let uri = format!("/api/v1/servers/{}", added.id);
    assert_eq!(
        call(&h, "DELETE", &uri, Body::empty()).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(listed(&h).await, NONE);
    assert_eq!(
        call(&h, "DELETE", &uri, Body::empty()).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn bad_settings_are_refused_with_the_reason() {
    let h = harness().await;
    let mut body = server_body(&h, RIGHT);
    body["connections"] = json!(0);
    let (status, text) = json_call(&h, "POST", "/api/v1/servers", &body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(text.contains("connections"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_job_starts_once_a_server_is_added() {
    let h = harness().await;
    let worker = tokio::spawn({
        let service = h.service.clone();
        async move { service.run().await }
    });
    let (status, body) = call_as(
        &h,
        "POST",
        "/api/v1/jobs?name=Waits",
        "application/x-nzb",
        Body::from(h.nzb.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let job: JobDto = serde_json::from_str(&body).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(h.store.get(job.id).await.unwrap().status, Status::Queued);

    let (status, body) = json_call(&h, "POST", "/api/v1/servers", &server_body(&h, RIGHT)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    tokio::time::timeout(Duration::from_secs(10), async {
        while h.store.get(job.id).await.unwrap().status != Status::Completed {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the job ran on the added server");
    assert_eq!(job.status, JobStatus::Queued);
    worker.abort();
}

#[tokio::test]
async fn the_stored_password_never_goes_to_another_host() {
    let h = harness().await;
    let (_, body) = json_call(&h, "POST", "/api/v1/servers", &server_body(&h, RIGHT)).await;
    let added: ServerDto = serde_json::from_str(&body).unwrap();
    let (_, listing) = call(&h, "GET", "/api/v1/servers", Body::empty()).await;
    assert!(!listing.contains(RIGHT), "{listing}");

    let mut moved = server_body(&h, RIGHT);
    moved.as_object_mut().unwrap().remove("password");
    moved["host"] = json!("127.0.0.2");
    for skip_test in [false, true] {
        moved["skip_test"] = json!(skip_test);
        let (status, body) =
            json_call(&h, "PUT", &format!("/api/v1/servers/{}", added.id), &moved).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "skip_test {skip_test}: {body}"
        );
        assert!(body.contains("enter the password again"), "{body}");
    }
    assert_eq!(listed(&h).await, [added]);
}

#[tokio::test]
async fn a_body_that_does_not_parse_is_a_400_not_a_failed_test() {
    let h = harness().await;
    let mut body = server_body(&h, RIGHT);
    body["priority"] = serde_json::Value::Null;
    let (status, text) = json_call(&h, "POST", "/api/v1/servers", &body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(serde_json::from_str::<fangst_dl_api::ServerTestResult>(&text).is_err());
}
