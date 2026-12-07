use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tasket_core::Store;
use tasket_server::{AppState, router};
use tokio::sync::watch;
use tower::ServiceExt;

const TOKEN: &str = "secret";
const HOST: &str = "127.0.0.1:7787";

fn app() -> Router {
    let (_, stopping) = watch::channel(false);
    router(AppState::new(
        Store::open_in_memory().unwrap(),
        TOKEN.into(),
        7787,
        stopping,
    ))
}

fn request(method: Method, uri: &str, body: Option<Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", HOST)
        .header("authorization", format!("Bearer {TOKEN}"));
    match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .unwrap()
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

#[tokio::test]
async fn the_guard_turns_away_foreign_requests() {
    let app = app();
    let health = |host: &str| {
        Request::get("/health")
            .header("host", host)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(call(&app, health(HOST)).await.0, StatusCode::OK);
    assert_eq!(call(&app, health("localhost:7787")).await.0, StatusCode::OK);
    let (status, body) = call(&app, health("evil.example:7787")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "forbidden_host");
    assert_eq!(
        call(&app, health("127.0.0.1:9999")).await.0,
        StatusCode::FORBIDDEN
    );

    let mut from_page = request(Method::GET, "/tasks", None);
    from_page
        .headers_mut()
        .insert("origin", "http://localhost:3000".parse().unwrap());
    assert_eq!(call(&app, from_page).await.1["code"], "forbidden_origin");

    let no_token = Request::get("/tasks")
        .header("host", HOST)
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&app, no_token).await.0, StatusCode::UNAUTHORIZED);
    let wrong_token = Request::get("/tasks")
        .header("host", HOST)
        .header("authorization", "Bearer secreT")
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&app, wrong_token).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_agent_claims_and_completes_a_task() {
    let app = app();
    let (status, agent) = call(
        &app,
        request(
            Method::POST,
            "/agents/register",
            Some(json!({"client": "claude-code", "session_key": "s1", "source": "startup"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (name, id) = (
        agent["name"].as_str().unwrap(),
        agent["id"].as_i64().unwrap(),
    );

    let (status, task) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(
                json!({"body": "Fix the header\nIt overlaps.", "assignee": name, "source": "cli"}),
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(task["title"], "Fix the header");
    let task_id = task["id"].as_i64().unwrap();

    let (_, claim) = call(
        &app,
        request(Method::POST, "/tasks/next", Some(json!({"agent": id}))),
    )
    .await;
    assert_eq!(claim["outcome"], "claimed");
    assert_eq!(claim["task"]["task"]["id"], task_id);

    let (status, done) = call(
        &app,
        request(
            Method::POST,
            &format!("/tasks/{task_id}/complete"),
            Some(json!({"summary": "moved it down", "by": id})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(done["status"], "done");

    let (_, open) = call(&app, request(Method::GET, "/tasks?open=true", None)).await;
    assert_eq!(open, json!([]));
    let (_, found) = call(
        &app,
        request(Method::GET, "/agents/by-session/claude-code/s1", None),
    )
    .await;
    assert_eq!(found["id"], id);
    let (_, missing) = call(
        &app,
        request(Method::GET, "/agents/by-session/claude-code/nope", None),
    )
    .await;
    assert_eq!(missing, Value::Null);
}

#[tokio::test]
async fn failures_carry_an_error_body() {
    let app = app();
    let (status, body) = call(&app, request(Method::GET, "/tasks/41", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
    let (status, body) = call(
        &app,
        request(Method::POST, "/tasks", Some(json!({"title": "no body"}))),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["code"], "invalid");
    let (status, body) = call(&app, request(Method::GET, "/tasks/abc", None)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid");
    let (status, body) = call(&app, request(Method::GET, "/nowhere", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
}

/// The first `count` SSE frames of a stream that never ends by itself.
async fn frames(app: &Router, uri: &str, count: usize) -> Vec<String> {
    let response = app
        .clone()
        .oneshot(request(Method::GET, uri, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let mut text = String::new();
    while text.matches("\n\n").count() < count {
        let chunk = body.next().await.unwrap().unwrap();
        text.push_str(std::str::from_utf8(&chunk).unwrap());
    }
    text.split("\n\n").take(count).map(str::to_owned).collect()
}

#[tokio::test]
async fn the_event_stream_replays_and_reports_gaps() {
    let app = app();
    call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "one", "source": "cli"})),
        ),
    )
    .await;

    let fresh = frames(&app, "/events", 1).await;
    assert!(fresh[0].contains("event: ready"), "{fresh:?}");
    assert!(fresh[0].contains("id: 1"), "{fresh:?}");

    let resumed = frames(&app, "/events?after=0", 2).await;
    assert!(resumed[0].contains("event: change"), "{resumed:?}");
    assert!(resumed[0].contains("\"kind\":\"task\""), "{resumed:?}");
    assert!(resumed[1].contains("event: ready"), "{resumed:?}");

    let lost = frames(&app, "/events?after=50", 1).await;
    assert!(lost[0].contains("event: reload"), "{lost:?}");
}
