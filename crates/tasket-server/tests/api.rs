use std::path::PathBuf;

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
    // A path no write succeeds at: only the test that uploads stores files, in a
    // directory of its own.
    app_at(PathBuf::from("/dev/null/attachments"))
}

fn app_at(attachments: PathBuf) -> Router {
    let (_, stopping) = watch::channel(false);
    router(
        AppState::new(
            Store::open_in_memory().unwrap(),
            TOKEN.into(),
            7787,
            stopping,
            attachments,
        )
        .unwrap(),
    )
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
async fn a_browser_at_the_address_is_told_what_answers_there() {
    let app = app();
    let home = |host: &str| {
        Request::get("/")
            .header("host", host)
            .body(Body::empty())
            .unwrap()
    };
    // No token: the page says no more than `/health` does.
    let response = app.clone().oneshot(home(HOST)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"],
        "text/html; charset=utf-8"
    );
    assert!(response.headers().contains_key("content-security-policy"));
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let page = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(page.contains("<h1>Tasket server</h1>"), "{page}");
    assert!(page.contains(env!("CARGO_PKG_VERSION")), "{page}");

    let (status, body) = call(&app, home("evil.example:7787")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "forbidden_host");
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
    // Idle since its session started: its monitor wakes it for the task.
    let wake = format!("/agents/{id}/wake");
    let (status, woken) = call(&app, request(Method::GET, &wake, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        woken,
        json!({"task": {"id": task_id, "title": "Fix the header"}, "news": []})
    );

    let (_, claim) = call(
        &app,
        request(Method::POST, "/tasks/next", Some(json!({"agent": id}))),
    )
    .await;
    assert_eq!(claim["outcome"], "claimed");
    assert_eq!(claim["task"]["task"]["id"], task_id);
    let (_, woken) = call(&app, request(Method::GET, &wake, None)).await;
    assert_eq!(woken, json!({"task": null, "news": []}));

    // A turn that ended with no Stop: free when the user stopped it, waiting otherwise.
    let cut = format!("/agents/{id}/cut");
    let (status, stopped) = call(
        &app,
        request(Method::POST, &cut, Some(json!({"stopped_by_user": true}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stopped["turn"], "idle");
    let (_, failed) = call(&app, request(Method::POST, &cut, Some(json!({})))).await;
    assert_eq!(failed["turn"], "waiting");
    // A turn that began since, its time taken as now at the latest: word of an earlier
    // turn's end changes nothing.
    let turn = format!("/agents/{id}/turn");
    let (status, began) = call(
        &app,
        request(Method::POST, &turn, Some(json!({"at": i64::MAX}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(began["turn"], "busy");
    let late = json!({"stopped_by_user": true, "at": 1_990});
    let (_, kept) = call(&app, request(Method::POST, &cut, Some(late))).await;
    assert_eq!(kept["turn"], "busy");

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

fn from(origin: &str, mut request: Request<Body>) -> Request<Body> {
    request
        .headers_mut()
        .insert("origin", origin.parse().unwrap());
    request
}

#[tokio::test]
async fn a_paired_extension_gets_the_token_and_is_answered() {
    let app = app();
    const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
    let tasks = || request(Method::GET, "/tasks", None);
    assert_eq!(
        call(&app, from(EXTENSION, tasks())).await.1["code"],
        "forbidden_origin"
    );

    let (status, issued) = call(&app, request(Method::POST, "/pair/codes", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(issued["port"], 7787);
    let code = issued["code"].as_str().unwrap().to_owned();

    // No token on /pair, and only an extension may knock.
    let pair = |code: &str| {
        Request::post("/pair")
            .header("host", HOST)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "code": code }).to_string()))
            .unwrap()
    };
    let (status, body) = call(&app, from("https://example.org", pair(&code))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "forbidden_origin");
    assert_eq!(
        call(&app, pair(&code)).await.0,
        StatusCode::FORBIDDEN,
        "a native client does not pair"
    );

    let (status, body) = call(&app, from(EXTENSION, pair(&code))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let own = body["token"].as_str().unwrap().to_owned();
    assert_ne!(own, TOKEN, "an extension gets a token of its own");
    let with_own = || {
        Request::get("/tasks")
            .header("host", HOST)
            .header("authorization", format!("Bearer {own}"))
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        call(&app, from(EXTENSION, with_own())).await.0,
        StatusCode::OK
    );
    let (status, _) = call(&app, from(EXTENSION, pair(&code))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a code works once");
    for (method, path) in [
        (Method::POST, "/pair/codes"),
        (Method::GET, "/pairings"),
        (Method::POST, "/app/focus"),
        (Method::POST, "/apps"),
        (Method::GET, "/settings"),
        (Method::PATCH, "/settings"),
    ] {
        let managing = Request::builder()
            .method(method)
            .uri(path)
            .header("host", HOST)
            .header("authorization", format!("Bearer {own}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            call(&app, from(EXTENSION, managing)).await.0,
            StatusCode::UNAUTHORIZED,
            "an extension does not manage pairings or settings: {path}"
        );
    }

    assert_eq!(call(&app, from(EXTENSION, tasks())).await.0, StatusCode::OK);
    // What an extension does to a task can be undone: it deletes none.
    let (_, filed) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "stays", "source": "cli"})),
        ),
    )
    .await;
    let deleting = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/tasks/{}", filed["id"]))
        .header("host", HOST)
        .header("authorization", format!("Bearer {own}"))
        .body(Body::empty())
        .unwrap();
    let (status, body) = call(&app, from(EXTENSION, deleting)).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::FORBIDDEN, &json!("forbidden"))
    );
    let kept = request(Method::GET, &format!("/tasks/{}", filed["id"]), None);
    assert_eq!(call(&app, kept).await.0, StatusCode::OK);
    assert_eq!(
        call(&app, from("chrome-extension://otherextension", tasks()))
            .await
            .1["code"],
        "forbidden_origin"
    );

    // A store extension has the same origin in every browser profile.
    let (_, issued) = call(&app, request(Method::POST, "/pair/codes", None)).await;
    let (_, second) = call(
        &app,
        from(EXTENSION, pair(issued["code"].as_str().unwrap())),
    )
    .await;
    let other_profile = second["token"].as_str().unwrap().to_owned();
    assert_ne!(other_profile, own);

    let (_, pairings) = call(&app, request(Method::GET, "/pairings", None)).await;
    assert_eq!(pairings.as_array().unwrap().len(), 2);
    assert_eq!(pairings[0]["origin"], EXTENSION);
    let unpair = |id: &Value| {
        request(
            Method::DELETE,
            &format!("/pairings/{}", id.as_i64().unwrap()),
            None,
        )
    };
    assert_eq!(
        call(&app, unpair(&pairings[0]["id"])).await.0,
        StatusCode::OK
    );
    assert_eq!(call(&app, with_own()).await.0, StatusCode::UNAUTHORIZED);
    let in_other_profile = Request::get("/tasks")
        .header("host", HOST)
        .header("authorization", format!("Bearer {other_profile}"))
        .header("origin", EXTENSION)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        call(&app, in_other_profile).await.0,
        StatusCode::OK,
        "the other profile stays paired"
    );
    assert_eq!(
        call(&app, unpair(&pairings[1]["id"])).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, from(EXTENSION, tasks())).await.1["code"],
        "forbidden_origin",
        "unpairing shuts the extension out again"
    );
    assert_eq!(
        call(&app, with_own()).await.0,
        StatusCode::UNAUTHORIZED,
        "also without an Origin: its token is gone"
    );
}

#[tokio::test]
async fn unpairing_ends_the_extensions_event_stream() {
    const EXTENSION: &str = "chrome-extension://abcdefghijklmnop";
    let app = app();
    let (_, issued) = call(&app, request(Method::POST, "/pair/codes", None)).await;
    let pair = Request::post("/pair")
        .header("host", HOST)
        .header("origin", EXTENSION)
        .header("content-type", "application/json")
        .body(Body::from(json!({ "code": issued["code"] }).to_string()))
        .unwrap();
    let (_, paired) = call(&app, pair).await;
    let token = paired["token"].as_str().unwrap();

    let open = Request::get("/events")
        .header("host", HOST)
        .header("origin", EXTENSION)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(open).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let ready = body.next().await.unwrap().unwrap();
    assert!(
        std::str::from_utf8(&ready)
            .unwrap()
            .contains("event: ready")
    );

    call(&app, request(Method::DELETE, "/pairings/1", None)).await;
    call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "after unpairing", "source": "cli"})),
        ),
    )
    .await;
    let after = tokio::time::timeout(std::time::Duration::from_secs(5), body.next())
        .await
        .expect("the stream ends instead of waiting");
    assert!(after.is_none(), "{after:?}");
}

#[tokio::test]
async fn the_user_reads_and_changes_the_settings() {
    let app = app();
    let (status, settings) = call(&app, request(Method::GET, "/settings", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings, json!({"autodelete_days": 0}));
    let set = |body| request(Method::PATCH, "/settings", Some(body));
    let (status, settings) = call(&app, set(json!({"autodelete_days": 30}))).await;
    assert_eq!(
        (status, &settings["autodelete_days"]),
        (StatusCode::OK, &json!(30))
    );
    let (_, settings) = call(&app, set(json!({}))).await;
    assert_eq!(settings["autodelete_days"], 30);
    let (status, body) = call(&app, set(json!({"autodelete_days": 100_000}))).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::BAD_REQUEST, &json!("invalid"))
    );
    let (_, settings) = call(&app, request(Method::GET, "/settings", None)).await;
    assert_eq!(settings["autodelete_days"], 30);
}

#[tokio::test]
async fn a_deleted_task_takes_its_folder_and_tells_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("attachments");
    let app = app_at(files.clone());
    let (_, kept) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "stays", "source": "cli"})),
        ),
    )
    .await;
    let (_, shot) = call(&app, upload(png(1280, 800))).await;
    let (status, gone) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "goes", "source": "cli", "attachments": [shot["id"]]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{gone}");
    let (_, log) = call(
        &app,
        upload_as("?name=build.log", Some("text/plain"), b"red".to_vec()),
    )
    .await;
    let gone = gone["id"].as_i64().unwrap();
    let (status, _) = call(
        &app,
        request(
            Method::POST,
            &format!("/tasks/{gone}/comments"),
            Some(json!({"body": "the log", "attachments": [log["id"]]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let folder = files.join(gone.to_string());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    // What the user put there goes with the folder.
    std::fs::write(folder.join("notes.txt"), "mine").unwrap();
    let before = frames(&app, "/events", 1).await;

    let delete = || request(Method::DELETE, &format!("/tasks/{gone}"), None);
    let (status, body) = call(&app, delete()).await;
    assert_eq!((status, &body), (StatusCode::NO_CONTENT, &Value::Null));
    assert!(!folder.exists());
    let (status, body) = call(&app, request(Method::GET, &format!("/tasks/{gone}"), None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _) = call(
        &app,
        request(Method::GET, &format!("/attachments/{}", log["id"]), None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = call(&app, delete()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (_, left) = call(&app, request(Method::GET, "/tasks", None)).await;
    let left: Vec<_> = left.as_array().unwrap().iter().map(|t| &t["id"]).collect();
    assert_eq!(left, [&kept["id"]]);

    // A client of v0.3.0 skips an event under a name it does not know, where a `change`
    // of a kind it cannot read would end its stream.
    let last = before[0]
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .unwrap();
    let after = frames(&app, &format!("/events?after={last}"), 2).await;
    assert!(after[0].contains("event: task_deleted"), "{after:?}");
    assert!(
        after[0].contains(&format!("\"kind\":\"task_deleted\",\"task\":{gone}")),
        "{after:?}"
    );
    assert!(after[1].contains("event: ready"), "{after:?}");
    // Nothing of the task is replayed to a client that starts over.
    let replayed = frames(&app, "/events?after=0", 3).await;
    assert!(replayed[0].contains("\"body\":\"stays\""), "{replayed:?}");
    assert!(replayed[1].contains("event: task_deleted"), "{replayed:?}");
    assert!(replayed[2].contains("event: ready"), "{replayed:?}");
}

/// The start of a PNG: enough for the server to tell its type and size.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend(b"pixels");
    bytes.extend([0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
    bytes
}

fn upload(bytes: Vec<u8>) -> Request<Body> {
    upload_as("", None, bytes)
}

/// `query` as it follows the path: `?name=build.log`.
fn upload_as(query: &str, mime: Option<&str>, bytes: Vec<u8>) -> Request<Body> {
    let mut builder = Request::post(format!("/attachments{query}"))
        .header("host", HOST)
        .header("authorization", format!("Bearer {TOKEN}"));
    if let Some(mime) = mime {
        builder = builder.header("content-type", mime);
    }
    builder.body(Body::from(bytes)).unwrap()
}

#[tokio::test]
async fn a_task_takes_an_uploaded_image() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_at(dir.path().join("attachments"));
    let tall = png(1280, 2400);
    let png = png(1280, 800);
    let (status, image) = call(&app, upload(png.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{image}");
    assert_eq!(image["mime"], "image/png");
    assert_eq!(image["task"], Value::Null);
    let id = image["id"].as_i64().unwrap();

    assert_eq!(
        (&image["width"], &image["height"]),
        (&json!(1280), &json!(800))
    );
    let too_big = vec![0; tasket_types::MAX_FILE + 1];
    let (status, body) = call(&app, upload(too_big)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["code"], "invalid");

    // An image of any size is taken. One too large for Claude's API to take inside a
    // tool's answer stands with the task's files, where no bridge sends it to an agent,
    // and is served as the picture it is.
    let heavy = [png.as_slice(), &vec![0; tasket_types::MAX_IMAGE]].concat();
    let mut large = Vec::new();
    for bytes in [tall.clone(), heavy] {
        let (status, taken) = call(&app, upload(bytes)).await;
        assert_eq!(status, StatusCode::CREATED, "{taken}");
        assert_eq!(taken["mime"], "image/png");
        large.push(taken["id"].clone());
    }
    let (status, task) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "Large", "source": "cli", "attachments": large})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let (_, detail) = call(
        &app,
        request(Method::GET, &format!("/tasks/{}", task["id"]), None),
    )
    .await;
    assert_eq!(detail["attachments"], json!([]));
    let files: Vec<_> = detail["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["id"].clone())
        .collect();
    assert_eq!(files, large);
    assert_eq!(detail["files"][0]["height"], 2400);
    let response = app
        .clone()
        .oneshot(request(
            Method::GET,
            &format!("/attachments/{}", large[0]),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.headers()["content-type"], "image/png");
    assert!(!response.headers().contains_key("content-disposition"));

    let new_task = || {
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "Fix this", "source": "browser", "attachments": [id]})),
        )
    };
    let (status, task) = call(&app, new_task()).await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let (_, detail) = call(
        &app,
        request(Method::GET, &format!("/tasks/{}", task["id"]), None),
    )
    .await;
    assert_eq!(detail["attachments"][0]["id"], id);
    assert_eq!(detail["attachments"][0]["task"], task["id"]);

    let response = app
        .clone()
        .oneshot(request(Method::GET, &format!("/attachments/{id}"), None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/png");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert!(!response.headers().contains_key("content-disposition"));
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(bytes.as_ref(), png.as_slice());

    let (status, body) = call(&app, new_task()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("taken already"),
        "{body}"
    );
    assert_eq!(
        call(&app, request(Method::GET, "/attachments/99", None))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // A task takes as many as it is given: only one answer to an agent is limited.
    let mut five = Vec::new();
    for _ in 0..5 {
        five.push(call(&app, upload(png.clone())).await.1["id"].clone());
    }
    let (status, task) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "Five", "source": "cli", "attachments": five})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
}

#[tokio::test]
async fn any_file_is_taken_and_served_as_a_download() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("attachments");
    let app = app_at(files.clone());
    let svg = b"<svg onload=alert(1)>".to_vec();
    let sent = upload_as("?name=logo.svg", Some("image/svg+xml"), svg.clone());
    let (status, logo) = call(&app, sent).await;
    assert_eq!(status, StatusCode::CREATED, "{logo}");
    assert_eq!(logo["name"], "logo.svg");
    assert_eq!(logo["mime"], "image/svg+xml");
    // The name is the last part of a path, and the type is taken without its parameters.
    let sent = upload_as(
        "?name=..%2F..%2Fbuild%20v%C3%BDstup.LOG",
        Some("text/plain; charset=utf-8"),
        b"ok".to_vec(),
    );
    let (_, log) = call(&app, sent).await;
    assert_eq!(log["name"], "build výstup.LOG");
    assert_eq!(log["mime"], "text/plain");
    // What is no image never carries an image's type, whatever its sender says.
    let sent = upload_as("?name=shot.png", Some("image/png"), b"not a png".to_vec());
    let (_, fake) = call(&app, sent).await;
    assert_eq!(fake["mime"], "application/octet-stream");
    let (_, shot) = call(&app, upload(png(10, 10))).await;
    let id = |attachment: &Value| attachment["id"].as_i64().unwrap();
    // Each waits under its own name, after its id, until a task takes it.
    let waiting =
        |attachment: &Value, name: &str| files.join(format!("new/{}{name}", id(attachment)));
    for (attachment, name) in [
        (&logo, "-logo.svg"),
        (&log, "-build výstup.LOG"),
        (&fake, "-shot.png.bin"),
        (&shot, ".png"),
    ] {
        let path = waiting(attachment, name);
        assert!(path.exists(), "{}", path.display());
    }

    let attachments = json!([id(&logo), id(&shot), id(&log)]);
    let (status, task) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "Use these", "source": "cli", "attachments": attachments})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    // The task's files moved to its folder; what it did not take still waits.
    let folder = files.join(task["id"].to_string());
    for (attachment, name) in [
        (&logo, "-logo.svg"),
        (&log, "-build výstup.LOG"),
        (&shot, ".png"),
    ] {
        let path = folder.join(format!("{}{name}", id(attachment)));
        assert!(path.exists(), "{}", path.display());
        assert!(!waiting(attachment, name).exists());
    }
    assert!(waiting(&fake, "-shot.png.bin").exists());
    let path = format!("/tasks/{}", task["id"]);
    let (_, detail) = call(&app, request(Method::GET, &path, None)).await;
    // The images stay where a client from before files looks; the files stand beside.
    let images = detail["attachments"].as_array().unwrap();
    assert_eq!(images.len(), 1, "{detail}");
    assert_eq!(images[0]["id"], shot["id"]);
    let files: Vec<_> = detail["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(files, ["logo.svg", "build výstup.LOG"]);

    for (attachment, bytes, name) in [
        (
            &logo,
            svg.as_slice(),
            "attachment; filename*=UTF-8''logo.svg",
        ),
        (
            &log,
            b"ok".as_slice(),
            "attachment; filename*=UTF-8''build%20v%C3%BDstup.LOG",
        ),
    ] {
        let path = format!("/attachments/{}", id(attachment));
        let response = app
            .clone()
            .oneshot(request(Method::GET, &path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers["content-type"], "application/octet-stream");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["content-disposition"], name);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(body.as_ref(), bytes);
    }
}

#[tokio::test]
async fn comments_and_completions_take_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_at(dir.path().join("attachments"));
    let (_, task) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "Fix this", "source": "cli"})),
        ),
    )
    .await;
    let comments = format!("/tasks/{}/comments", task["id"]);
    let (status, body) = call(
        &app,
        request(Method::POST, &comments, Some(json!({"body": ""}))),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (_, log) = call(&app, upload_as("?name=out.log", None, b"ok".to_vec())).await;
    let (status, detail) = call(
        &app,
        request(
            Method::POST,
            &comments,
            Some(json!({"body": "", "attachments": [log["id"]]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{detail}");
    let comment = &detail["comments"][0];
    assert_eq!(comment["body"], "");
    assert_eq!(comment["done"], false);
    assert_eq!(comment["attachments"][0]["name"], "out.log");
    assert_eq!(comment["attachments"][0]["comment"], comment["id"]);

    let (_, shot) = call(&app, upload(png(10, 10))).await;
    let (status, done) = call(
        &app,
        request(
            Method::POST,
            &format!("/tasks/{}/complete", task["id"]),
            Some(json!({"summary": "Fixed it", "attachments": [shot["id"]]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["result"], "Fixed it");
    let path = format!("/tasks/{}", task["id"]);
    let (_, detail) = call(&app, request(Method::GET, &path, None)).await;
    let summary = &detail["comments"][1];
    assert_eq!(summary["body"], "Fixed it");
    assert_eq!(summary["kind"], "note");
    assert_eq!(summary["done"], true);
    assert_eq!(summary["attachments"][0]["id"], shot["id"]);
    // Neither is the task's own.
    assert_eq!(detail["attachments"], json!([]));
    assert_eq!(detail["files"], json!([]));
    // Their files lie in the task's folder all the same.
    let folder = dir.path().join("attachments").join(task["id"].to_string());
    for name in [
        format!("{}-out.log", log["id"]),
        format!("{}.png", shot["id"]),
    ] {
        assert!(folder.join(&name).exists(), "{name}");
    }
}

#[tokio::test]
async fn a_page_finds_its_project() {
    let app = app();
    let (status, created) = call(
        &app,
        request(
            Method::POST,
            "/projects",
            Some(json!({"name": "shop web", "urls": ["http://localhost:5173/"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["urls"], json!(["http://localhost:5173"]));
    let (status, _) = call(
        &app,
        request(Method::POST, "/projects", Some(json!({"name": "shop web"}))),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (_, found) = call(
        &app,
        request(
            Method::GET,
            "/projects?url=http%3A%2F%2Flocalhost%3A5173%2Forders",
            None,
        ),
    )
    .await;
    assert_eq!(found[0]["name"], "shop web");
    let (_, none) = call(
        &app,
        request(Method::GET, "/projects?url=https%3A%2F%2Fexample.org", None),
    )
    .await;
    assert_eq!(none, json!([]));

    let (status, patched) = call(
        &app,
        request(
            Method::PATCH,
            "/projects/shop%20web",
            Some(json!({"urls": ["https://staging.example.org"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["urls"], json!(["https://staging.example.org"]));
    let (status, body) = call(
        &app,
        request(Method::PATCH, "/projects/nope", Some(json!({"urls": []}))),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(
        &app,
        request(
            Method::POST,
            "/projects",
            Some(json!({"name": "x", "urls": ["localhost:5173"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_page_lists_the_tasks_filed_from_it() {
    let app = app();
    let capture = |url: &str| {
        json!({
            "page": {"url": url, "title": "Orders", "viewport": {"width": 1280, "height": 800}},
            "element": {"selector": "main > button", "tag": "button", "text": "Save..."},
            "source": [{"file": "src/orders/SaveButton.tsx", "line": 12, "column": 5}],
        })
    };
    for (body, url) in [
        (
            "Remove the ... in the button",
            "http://localhost:5173/orders?id=7#top",
        ),
        ("Align the totals", "HTTP://LOCALHOST:5173/orders/"),
        ("Fix the logo", "http://localhost:5173/"),
    ] {
        let (status, task) = call(
            &app,
            request(
                Method::POST,
                "/tasks",
                Some(json!({"body": body, "source": "browser", "context": capture(url)})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{task}");
    }
    let (status, tasks) = call(
        &app,
        request(
            Method::GET,
            "/tasks?page=http%3A%2F%2Flocalhost%3A5173%2Forders",
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tasks}");
    let bodies: Vec<_> = tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, ["Remove the ... in the button", "Align the totals"]);
    assert_eq!(
        tasks[0]["context"]["source"][0]["file"],
        "src/orders/SaveButton.tsx"
    );

    let (status, body) = call(
        &app,
        request(
            Method::POST,
            "/tasks",
            Some(json!({"body": "x", "source": "browser", "context": {"element": {}}})),
        ),
    )
    .await;
    assert!(status.is_client_error(), "{status} {body}");
}

#[tokio::test]
async fn a_second_start_reaches_the_running_app() {
    let app = app();
    let focus = || request(Method::POST, "/app/focus", None);
    assert_eq!(call(&app, focus()).await.1, json!({"running": false}));

    let open = |uri: &str| app.clone().oneshot(request(Method::GET, uri, None));
    let mut plain = open("/events")
        .await
        .unwrap()
        .into_body()
        .into_data_stream();
    assert!(next_frame(&mut plain).await.contains("event: ready"));
    assert_eq!(call(&app, focus()).await.1, json!({"running": false}));

    let mut stream = open("/events?app=true")
        .await
        .unwrap()
        .into_body()
        .into_data_stream();
    frame_with(&mut stream, "event: apps").await;
    assert_eq!(call(&app, focus()).await.1, json!({"running": true}));
    let asked = next_frame(&mut stream).await;
    assert!(asked.contains("event: focus"), "{asked:?}");
    assert!(!asked.contains("id:"), "{asked:?}");

    drop(stream);
    assert_eq!(call(&app, focus()).await.1, json!({"running": false}));
}

async fn next_frame(
    body: &mut (impl futures_util::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin),
) -> String {
    let mut text = String::new();
    while !text.contains("\n\n") {
        let chunk = body.next().await.unwrap().unwrap();
        text.push_str(std::str::from_utf8(&chunk).unwrap());
    }
    text
}

/// The frames up to and with the first that holds `wanted`; frames can come together.
async fn frame_with(
    body: &mut (impl futures_util::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin),
    wanted: &str,
) -> String {
    let mut text = String::new();
    while !text.contains(wanted) {
        text.push_str(&next_frame(body).await);
    }
    text
}

#[tokio::test]
async fn an_app_with_the_probe_is_listed_asked_to_pick_and_heard_from() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_at(dir.path().join("attachments"));
    let mut stream = app
        .clone()
        .oneshot(request(Method::GET, "/events?app=true", None))
        .await
        .unwrap()
        .into_body()
        .into_data_stream();
    let none = frame_with(&mut stream, "event: apps").await;
    assert!(none.contains("data: []"), "{none:?}");

    let bakkit = json!({"name": "bakkit", "pid": 7, "toolkit": "iced 0.14"});
    let (status, registered) =
        call(&app, request(Method::POST, "/apps", Some(bakkit.clone()))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(registered, json!({"id": 1, "app": bakkit}));
    let came = frame_with(&mut stream, "event: apps").await;
    assert!(came.contains("\"bakkit\""), "{came:?}");
    assert_eq!(
        call(&app, request(Method::GET, "/apps", None)).await.1,
        json!([registered])
    );

    // Asked while the app was not waiting: its next wait answers at once.
    let (status, _) = call(&app, request(Method::POST, "/apps/1/pick", None)).await;
    assert_eq!(status, StatusCode::OK);
    let waited = call(&app, request(Method::GET, "/apps/1/requests", None)).await;
    assert_eq!(waited, (StatusCode::OK, json!({"pick": true})));

    let capture: Value =
        serde_json::from_str(include_str!("../../tasket-probe/src/capture-sample.json")).unwrap();
    let (status, shot) = call(&app, upload_as("?name=widget.png", None, png(963, 33))).await;
    assert_eq!(status, StatusCode::CREATED, "{shot}");
    let sent = json!({"capture": capture, "attachments": [shot["id"]]});
    let captures = "/apps/1/captures";
    let (status, taken) = call(&app, request(Method::POST, captures, Some(sent))).await;
    assert_eq!((status, taken), (StatusCode::OK, json!({"running": true})));
    // The upload comes with its record, for the desktop app to show.
    let picked = frame_with(&mut stream, "event: picked").await;
    assert!(picked.contains("quick-add"), "{picked:?}");
    assert!(picked.contains(r#""name":"widget.png""#), "{picked:?}");

    // An upload that is not there, or that a task took, goes with no pick.
    let gone = json!({"capture": capture, "attachments": [99]});
    let (status, _) = call(&app, request(Method::POST, captures, Some(gone))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let task = json!({"body": "Tidy the header", "source": "app", "attachments": [shot["id"]]});
    let (status, _) = call(&app, request(Method::POST, "/tasks", Some(task))).await;
    assert_eq!(status, StatusCode::CREATED);
    let again = json!({"capture": capture, "attachments": [shot["id"]]});
    let (status, _) = call(&app, request(Method::POST, captures, Some(again))).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, unknown) = call(&app, request(Method::GET, "/apps/9/requests", None)).await;
    assert_eq!(
        (status, &unknown["code"]),
        (StatusCode::NOT_FOUND, &json!("unknown_app"))
    );

    // The app quits while it waits: the wait is dropped and the app forgotten.
    let mut waiting = app
        .clone()
        .oneshot(request(Method::GET, "/apps/1/requests", None));
    let cut = tokio::time::timeout(std::time::Duration::from_millis(50), &mut waiting).await;
    assert!(cut.is_err(), "the wait answered with nothing asked");
    drop(waiting);
    let gone = frame_with(&mut stream, "event: apps").await;
    assert!(gone.contains("data: []"), "{gone:?}");
    assert_eq!(
        call(&app, request(Method::GET, "/apps", None)).await.1,
        json!([])
    );
}

#[tokio::test]
async fn the_user_answers_a_question_of_its_own_and_the_agent_gets_the_news() {
    let app = app();
    let post = |uri: &str, body: Value| request(Method::POST, uri, Some(body));
    let (_, agent) = call(
        &app,
        post(
            "/agents/register",
            json!({"client": "claude-code", "session_key": "s1", "source": "startup"}),
        ),
    )
    .await;
    let id = agent["id"].as_i64().unwrap();
    let page = "http://localhost:3000/orders";

    let (status, question) = call(
        &app,
        post(
            "/tasks",
            json!({"body": "This button?", "source": "mcp", "by": id, "question": true,
                   "page": page, "element": "button.save"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(question["kind"], "question");
    assert_eq!(question["status"], "blocked");
    let question_id = question["id"].as_i64().unwrap();

    let (status, inbox) = call(&app, request(Method::GET, "/inbox", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(inbox["questions"][0]["text"], "This button?");
    assert_eq!(inbox["questions"][0]["anchor"]["element"], "button.save");
    let here = "/inbox?page=http%3A%2F%2Flocalhost%3A3000%2Forders%3Ftab%3D1";
    let (_, on_page) = call(&app, request(Method::GET, here, None)).await;
    assert_eq!(on_page["questions"][0]["task"]["id"], question_id);
    let elsewhere = "/inbox?page=http%3A%2F%2Flocalhost%3A3000%2Fcart";
    let (_, off_page) = call(&app, request(Method::GET, elsewhere, None)).await;
    assert_eq!(off_page["questions"], json!([]));

    let comments = format!("/tasks/{question_id}/comments");
    let (status, answered) = call(&app, post(&comments, json!({"body": "Yes."}))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(answered["task"]["status"], "done");
    let answer = answered["comments"][0]["id"].as_i64().unwrap();

    let (_, wake) = call(
        &app,
        request(Method::GET, &format!("/agents/{id}/wake"), None),
    )
    .await;
    assert_eq!(wake["news"][0]["comment"]["id"], answer);
    let news = format!("/agents/{id}/news");
    let (status, handed) = call(&app, request(Method::POST, &news, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(handed[0]["answers_question"], true);
    assert_eq!(handed[0]["comment"]["body"], "Yes.");
    let (_, again) = call(&app, request(Method::POST, &news, None)).await;
    assert_eq!(again, json!([]));
    // An agent between turns gets nothing in a turn.
    let in_turn = format!("/agents/{id}/news/in-turn");
    let (status, between) = call(&app, request(Method::POST, &in_turn, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(between, json!([]));
}

#[tokio::test]
async fn a_reply_names_its_comment_and_seen_clears_what_is_new() {
    let app = app();
    let post = |uri: &str, body: Value| request(Method::POST, uri, Some(body));
    let (_, agent) = call(
        &app,
        post(
            "/agents/register",
            json!({"client": "claude-code", "session_key": "s1"}),
        ),
    )
    .await;
    let id = agent["id"].as_i64().unwrap();
    let (_, task) = call(
        &app,
        post("/tasks", json!({"body": "One", "source": "cli"})),
    )
    .await;
    let task_id = task["id"].as_i64().unwrap();
    let comments = format!("/tasks/{task_id}/comments");

    let (_, detail) = call(&app, post(&comments, json!({"body": "Started.", "by": id}))).await;
    let first = detail["comments"][0]["id"].as_i64().unwrap();
    assert_eq!(detail["task"]["new_comments"], 1);
    let (_, inbox) = call(&app, request(Method::GET, "/inbox", None)).await;
    assert_eq!(inbox["unseen"][0]["id"], task_id);

    let seen = format!("/tasks/{task_id}/seen");
    let (status, task) = call(&app, request(Method::POST, &seen, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(task["new_comments"], 0);

    let (status, detail) = call(
        &app,
        post(&comments, json!({"body": "Good.", "reply_to": first})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(detail["comments"][1]["reply_to"], first);
    let (status, _) = call(
        &app,
        post(&comments, json!({"body": "Hm.", "reply_to": first + 100})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
