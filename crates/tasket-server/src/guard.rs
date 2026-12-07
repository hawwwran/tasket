//! The checks every request passes before a route sees it (plan section 4, Security).

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::state::{AppState, Failure};

/// Answers without a token, so a client can tell whether Tasket runs on the port.
const OPEN_PATH: &str = "/health";

pub(crate) async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    match check(&state, request.headers(), request.uri().path()) {
        Ok(()) => next.run(request).await,
        Err(failure) => failure.into_response(),
    }
}

fn check(state: &AppState, headers: &HeaderMap, path: &str) -> Result<(), Failure> {
    // DNS rebinding: a foreign domain resolved to 127.0.0.1 arrives with its own Host.
    let host = headers.get(HOST).and_then(|value| value.to_str().ok());
    let port = state.port.to_string();
    // Clients leave the port out when it is the scheme's default.
    let host_ok = host
        .map(|host| host.rsplit_once(':').unwrap_or((host, "80")))
        .is_some_and(|(name, host_port)| {
            host_port == port && (name == "127.0.0.1" || name == "localhost")
        });
    if !host_ok {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "forbidden_host",
            "Tasket answers only requests for 127.0.0.1 or localhost",
        ));
    }
    // Native clients send no Origin; browsers always do on the requests that matter.
    // The paired extension's origin is let through once pairing exists (Phase 2).
    if headers.contains_key(ORIGIN) {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "forbidden_origin",
            "Tasket does not answer web pages",
        ));
    }
    if path == OPEN_PATH {
        return Ok(());
    }
    let presented = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match presented {
        Some(token) if same(token.as_bytes(), state.token.as_bytes()) => Ok(()),
        _ => Err(Failure::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "a valid bearer token is required",
        )),
    }
}

/// Compares in time independent of where the inputs differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
