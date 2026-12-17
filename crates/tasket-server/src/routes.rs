//! The REST routes of plan section 8 that Phase 1 needs.

use std::sync::Arc;

use axum::Extension;
use axum::Json;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_SECURITY_POLICY, ORIGIN};
use axum::response::{Html, IntoResponse};
use axum::routing::{delete, get, patch, post};
use tasket_types::{
    AgentId, AgentPatch, AgentQuery, AgentView, AppFocus, Claim, Client, Complete, CutRequest,
    Health, Inbox, InboxQuery, MAX_FILE, NewComment, NewProject, NewTask, News, NextRequest,
    PairCode, PairReply, PairRequest, Pairing, PairingId, ProcessQuery, ProcessRef, Project,
    ProjectPatch, ProjectQuery, RegisterAgent, Settings, SettingsPatch, StopOutcome, StopRequest,
    Task, TaskDetail, TaskId, TaskKind, TaskPatch, TaskQuery, TurnRequest, Wake,
};

use crate::apps;
use crate::attachments;
use crate::extract::{Body, Params, Segments};
use crate::guard::Caller;
use crate::notify;
use crate::pairing::{self, CODE_LIFETIME};
use crate::secret;
use crate::state::{AppSignal, AppState, Failure};
use crate::stream;

type Reply<T> = Result<Json<T>, Failure>;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/health", get(health))
        .route("/tasks", get(list_tasks).post(create_task))
        .route("/tasks/next", post(next_task))
        .route(
            "/tasks/{id}",
            get(task).patch(update_task).delete(delete_task),
        )
        .route("/tasks/{id}/comments", post(comment))
        .route("/tasks/{id}/seen", post(seen))
        .route("/inbox", get(inbox))
        .route("/tasks/{id}/complete", post(complete))
        .route("/agents", get(list_agents))
        .route("/agents/register", post(register))
        .route("/agents/by-session/{client}/{key}", get(agent_by_session))
        .route("/agents/by-process", get(agent_by_process))
        .route("/agents/by-name/{name}", get(agent_by_name))
        .route(
            "/agents/{id}",
            get(agent).patch(update_agent).delete(forget_agent),
        )
        .route("/agents/{id}/stop", post(agent_stop))
        .route("/agents/{id}/prompt", post(agent_prompt))
        .route("/agents/{id}/turn", post(agent_turn))
        .route("/agents/{id}/cut", post(agent_cut))
        .route("/agents/{id}/wake", get(agent_wake))
        .route("/agents/{id}/news", post(agent_news))
        .route("/agents/{id}/news/in-turn", post(agent_news_in_turn))
        .route("/agents/{id}/end", post(agent_end))
        .route(
            "/attachments",
            post(attachments::upload).layer(DefaultBodyLimit::max(MAX_FILE)),
        )
        .route("/attachments/{id}", get(attachments::download))
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/{name}", patch(update_project))
        .route("/pair", post(pair))
        .route("/pair/codes", post(pair_code))
        .route("/pairings", get(pairings))
        .route("/pairings/{id}", delete(unpair))
        .route("/settings", get(settings).patch(update_settings))
        .route("/events", get(stream::events))
        .route("/app/focus", post(app_focus))
        .route("/apps", get(apps::list).post(apps::register))
        .route("/apps/{id}/requests", get(apps::requests))
        .route("/apps/{id}/pick", post(apps::pick))
        .route("/apps/{id}/captures", post(apps::capture))
        .fallback(|| async { Failure::not_found("no such route") })
}

async fn settings(State(state): State<AppState>) -> Reply<Settings> {
    state.run(|store| store.settings()).await.map(Json)
}

async fn update_settings(
    State(state): State<AppState>,
    Body(patch): Body<SettingsPatch>,
) -> Reply<Settings> {
    state
        .run(move |store| store.update_settings(&patch))
        .await
        .map(Json)
}

/// `tasket open` and a second `tasket-app` ask here before they open a window.
async fn app_focus(State(state): State<AppState>) -> Json<AppFocus> {
    Json(AppFocus {
        running: state.app_signals.send(AppSignal::Focus).is_ok(),
    })
}

/// What a browser shows at the server's address: that this is Tasket's server, and no
/// more. The page loads nothing and runs nothing.
async fn home() -> impl IntoResponse {
    let page = include_str!("home.html").replace("{version}", env!("CARGO_PKG_VERSION"));
    let policy = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; \
                  frame-ancestors 'none'";
    ([(CONTENT_SECURITY_POLICY, policy)], Html(page))
}

async fn health() -> Json<Health> {
    Json(Health {
        name: "tasket".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        pid: std::process::id(),
    })
}

async fn list_tasks(
    State(state): State<AppState>,
    Params(query): Params<TaskQuery>,
) -> Reply<Vec<Task>> {
    state.run(move |store| store.tasks(&query)).await.map(Json)
}

async fn create_task(
    State(state): State<AppState>,
    Body(req): Body<NewTask>,
) -> Result<(StatusCode, Json<Task>), Failure> {
    let dir = Arc::clone(&state.attachments);
    let task = state
        .run(move |store| {
            let task = store.create_task(&req)?;
            attachments::settle(store, &dir, &req.attachments);
            Ok(task)
        })
        .await?;
    if task.kind == TaskKind::Question {
        notify::asked(&state, &task);
    }
    Ok((StatusCode::CREATED, Json(task)))
}

async fn next_task(State(state): State<AppState>, Body(req): Body<NextRequest>) -> Reply<Claim> {
    state
        .run(move |store| store.claim(req.agent, req.user_asked, req.task))
        .await
        .map(Json)
}

async fn task(State(state): State<AppState>, Segments(id): Segments<TaskId>) -> Reply<TaskDetail> {
    state.run(move |store| store.task(id)).await.map(Json)
}

async fn update_task(
    State(state): State<AppState>,
    Segments(id): Segments<TaskId>,
    Body(patch): Body<TaskPatch>,
) -> Reply<Task> {
    state
        .run(move |store| store.update_task(id, &patch))
        .await
        .map(Json)
}

/// Deletes the task for good, with its comments and its files. Its folder goes with the
/// store still held, as an upload's move there does (`attachments::settle`). Not for a
/// paired extension, which offers no Delete: what its token can do to a task can be
/// undone.
async fn delete_task(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Segments(id): Segments<TaskId>,
) -> Result<StatusCode, Failure> {
    if matches!(caller, Caller::Paired(_)) {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "the browser extension does not delete tasks",
        ));
    }
    let dir = Arc::clone(&state.attachments);
    state
        .run(move |store| {
            let had = store.delete_task(id)?;
            attachments::remove_task(&dir, id, &had);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn comment(
    State(state): State<AppState>,
    Segments(id): Segments<TaskId>,
    Body(req): Body<NewComment>,
) -> Result<(StatusCode, Json<TaskDetail>), Failure> {
    let asked = req.question;
    let dir = Arc::clone(&state.attachments);
    let detail = state
        .run(move |store| {
            let detail = store.comment(id, &req)?;
            attachments::settle(store, &dir, &req.attachments);
            Ok(detail)
        })
        .await?;
    if asked {
        notify::question(&state, &detail);
    }
    Ok((StatusCode::CREATED, Json(detail)))
}

async fn seen(State(state): State<AppState>, Segments(id): Segments<TaskId>) -> Reply<Task> {
    state.run(move |store| store.seen(id)).await.map(Json)
}

async fn inbox(State(state): State<AppState>, Params(query): Params<InboxQuery>) -> Reply<Inbox> {
    state
        .run(move |store| store.inbox(query.page.as_deref()))
        .await
        .map(Json)
}

async fn complete(
    State(state): State<AppState>,
    Segments(id): Segments<TaskId>,
    Body(req): Body<Complete>,
) -> Reply<Task> {
    // The user closing a task in the app is no news to the user.
    let by_agent = req.by.is_some();
    let dir = Arc::clone(&state.attachments);
    let task = state
        .run(move |store| {
            let task = store.complete(id, &req)?;
            attachments::settle(store, &dir, &req.attachments);
            Ok(task)
        })
        .await?;
    if by_agent {
        notify::finished(&state, &task);
    }
    Ok(Json(task))
}

async fn list_projects(
    State(state): State<AppState>,
    Params(query): Params<ProjectQuery>,
) -> Reply<Vec<Project>> {
    state
        .run(move |store| match &query.url {
            Some(url) => Ok(store.project_for_url(url)?.into_iter().collect()),
            None => store.projects(),
        })
        .await
        .map(Json)
}

async fn create_project(
    State(state): State<AppState>,
    Body(req): Body<NewProject>,
) -> Result<(StatusCode, Json<Project>), Failure> {
    let project = state.run(move |store| store.create_project(&req)).await?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn update_project(
    State(state): State<AppState>,
    Segments(name): Segments<String>,
    Body(patch): Body<ProjectPatch>,
) -> Reply<Project> {
    state
        .run(move |store| store.update_project(&name, &patch))
        .await
        .map(Json)
}

async fn list_agents(
    State(state): State<AppState>,
    Params(query): Params<AgentQuery>,
) -> Reply<Vec<AgentView>> {
    state
        .run(move |store| store.agents(query.ended))
        .await
        .map(Json)
}

async fn register(
    State(state): State<AppState>,
    Body(req): Body<RegisterAgent>,
) -> Reply<AgentView> {
    state.run(move |store| store.register(&req)).await.map(Json)
}

async fn agent_by_session(
    State(state): State<AppState>,
    Segments((client, key)): Segments<(Client, String)>,
) -> Reply<Option<AgentView>> {
    state
        .run(move |store| store.agent_by_session(client, &key))
        .await
        .map(Json)
}

async fn agent_by_process(
    State(state): State<AppState>,
    Params(query): Params<ProcessQuery>,
) -> Reply<Option<AgentView>> {
    let procs = ProcessRef::split(&query.procs)
        .ok_or_else(|| Failure::invalid("procs is a list of pid:start pairs"))?;
    state
        .run(move |store| store.agent_by_process(query.client, &query.spawn, &procs))
        .await
        .map(Json)
}

async fn agent_by_name(
    State(state): State<AppState>,
    Segments(name): Segments<String>,
) -> Reply<AgentView> {
    state
        .run(move |store| store.agent_by_name(&name))
        .await
        .map(Json)
}

async fn agent(State(state): State<AppState>, Segments(id): Segments<AgentId>) -> Reply<AgentView> {
    state.run(move |store| store.agent(id)).await.map(Json)
}

async fn update_agent(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
    Body(patch): Body<AgentPatch>,
) -> Reply<AgentView> {
    state
        .run(move |store| store.update_agent(id, &patch))
        .await
        .map(Json)
}

async fn forget_agent(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
) -> Result<StatusCode, Failure> {
    state.run(move |store| store.forget_agent(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn agent_stop(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
    Body(req): Body<StopRequest>,
) -> Reply<StopOutcome> {
    state
        .run(move |store| store.agent_stop(id, req.question))
        .await
        .map(Json)
}

async fn agent_wake(State(state): State<AppState>, Segments(id): Segments<AgentId>) -> Reply<Wake> {
    state.run(move |store| store.wake(id)).await.map(Json)
}

/// The agent's news, handed over by this call.
async fn agent_news(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
) -> Reply<Vec<News>> {
    state.run(move |store| store.take_news(id)).await.map(Json)
}

/// The news of an agent in the middle of a turn, handed over by this call for its watch to
/// tell it now; none for an agent between turns.
async fn agent_news_in_turn(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
) -> Reply<Vec<News>> {
    state
        .run(move |store| store.hand_news_in_turn(id))
        .await
        .map(Json)
}

async fn agent_prompt(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
) -> Reply<AgentView> {
    state
        .run(move |store| store.agent_prompt(id))
        .await
        .map(Json)
}

async fn agent_turn(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
    Body(req): Body<TurnRequest>,
) -> Reply<AgentView> {
    state
        .run(move |store| store.agent_turn(id, req.at))
        .await
        .map(Json)
}

async fn agent_cut(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
    Body(req): Body<CutRequest>,
) -> Reply<AgentView> {
    state
        .run(move |store| store.agent_cut(id, req.stopped_by_user, req.at))
        .await
        .map(Json)
}

async fn agent_end(
    State(state): State<AppState>,
    Segments(id): Segments<AgentId>,
) -> Reply<AgentView> {
    state.run(move |store| store.agent_end(id)).await.map(Json)
}

async fn pair_code(State(state): State<AppState>) -> Reply<PairCode> {
    let code = state
        .pairing
        .issue()
        .map_err(|err| Failure::internal(format!("generating a pairing code: {err}")))?;
    Ok(Json(PairCode {
        code,
        port: state.port,
        expires_in: CODE_LIFETIME.as_secs(),
    }))
}

async fn pair(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(req): Body<PairRequest>,
) -> Reply<PairReply> {
    // The guard let only an extension's origin through to here.
    let origin = headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .filter(|origin| pairing::is_extension(origin))
        .ok_or_else(|| Failure::invalid("pairing needs the extension's Origin"))?
        .to_owned();
    // Made before the code is taken, so that failing to make it leaves the code valid.
    let token = secret::new_token()
        .map_err(|err| Failure::internal(format!("generating a token: {err}")))?;
    if !state.pairing.redeem(&req.code, &origin) {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "pair_refused",
            "that code is wrong, used, expired or cancelled after wrong tries; run \
             `tasket pair` for a new one",
        ));
    }
    let pairing = Arc::clone(&state.pairing);
    let given = token.clone();
    state
        .run(move |store| {
            let paired = store.pair(&origin, &given)?;
            pairing.add(paired, given);
            Ok(())
        })
        .await?;
    Ok(Json(PairReply { token }))
}

async fn pairings(State(state): State<AppState>) -> Reply<Vec<Pairing>> {
    state.run(|store| store.pairings()).await.map(Json)
}

async fn unpair(
    State(state): State<AppState>,
    Segments(id): Segments<PairingId>,
) -> Reply<Pairing> {
    let pairing = Arc::clone(&state.pairing);
    state
        .run(move |store| {
            let removed = store.unpair(id)?;
            pairing.remove(removed.id);
            Ok(removed)
        })
        .await
        .map(Json)
}
