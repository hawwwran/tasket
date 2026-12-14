//! The checks every request passes before a route sees it (plan section 4, Security).

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use tasket_types::PairingId;

use crate::pairing;
use crate::secret::same;
use crate::state::{AppState, Failure};

/// Answer without a token: `/health`, so a client can tell whether Tasket runs on the
/// port, and `/`, the page that tells the same to a person with a browser.
const OPEN_PATHS: [&str; 2] = ["/health", "/"];
/// Where the extension trades a code for the token, which it does not have yet.
const PAIR_PATH: &str = "/pair";
/// Only the data dir's token manages pairings: an extension that could pair itself
/// again would outlive being unpaired. Nor does an extension stand in for the desktop app
/// or for an app with tasket-probe, or change the server's settings, one of which deletes
/// tasks.
const USER_ONLY: [&str; 5] = ["/pair/codes", "/pairings", "/app/", "/apps", "/settings"];

/// Who sent a request, as the guard found out. Routes behind it read it as an extension.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Caller {
    /// A route that needs no token: `/health`, `/` and `/pair`.
    Open,
    /// The data dir's token.
    User,
    /// A paired extension's own token.
    Paired(PairingId),
}

pub(crate) async fn guard(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    match check(&state, request.headers(), request.uri().path()) {
        Ok(caller) => {
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Err(failure) => failure.into_response(),
    }
}

fn check(state: &AppState, headers: &HeaderMap, path: &str) -> Result<Caller, Failure> {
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
    let origin = headers
        .get(ORIGIN)
        .map(|value| value.to_str().unwrap_or_default());
    if path == PAIR_PATH {
        return match origin {
            Some(origin) if pairing::is_extension(origin) => Ok(Caller::Open),
            _ => Err(forbidden_origin("only a browser extension pairs")),
        };
    }
    if origin.is_some_and(|origin| !state.pairing.allows(origin)) {
        return Err(forbidden_origin(
            "Tasket answers no web page, and no extension that is not paired",
        ));
    }
    if OPEN_PATHS.contains(&path) {
        return Ok(Caller::Open);
    }
    let presented = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let user_only = USER_ONLY.iter().any(|prefix| path.starts_with(prefix));
    let paired = presented
        .filter(|_| !user_only)
        .and_then(|token| state.pairing.owner(token));
    match (presented, paired) {
        (Some(token), _) if same(token.as_bytes(), state.token.as_bytes()) => Ok(Caller::User),
        // A paired extension has a token of its own, so unpairing takes its access back.
        (_, Some(id)) => Ok(Caller::Paired(id)),
        _ => Err(Failure::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "a valid bearer token is required",
        )),
    }
}

fn forbidden_origin(message: &str) -> Failure {
    Failure::new(StatusCode::FORBIDDEN, "forbidden_origin", message)
}
