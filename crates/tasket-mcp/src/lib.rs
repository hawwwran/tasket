//! The MCP tools Tasket offers agents (plan section 8), defined once against
//! [`TasketApi`]. The `tasket mcp` bridge implements it over HTTP; the server can
//! implement it in-process once it serves `/mcp`.

mod attach;
pub mod brief;
mod params;

pub use params::parse_comment_id;
mod statusline;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, JsonObject, ReadResourceRequestParams,
    ReadResourceResponse, RequestMetaObject, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};
use tasket_types::{
    AgentId, AgentPatch, AgentView, Attachment, AttachmentId, Claim, Client, Complete, NewComment,
    NewTask, News, NextRequest, Place, Source, Task, TaskDetail, TaskId, TaskKind, TaskPatch,
    TaskQuery, TaskStatus,
};

use statusline::Seen;

use params::{
    CommentParams, CompleteParams, CreateParams, NextParams, NoteParams, TaskParams, TasksParams,
    UpdateParams,
};

/// A failure the agent reads as the tool's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

pub type ApiResult<T> = Result<T, Failure>;

/// What a tool call itself says about who makes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Call {
    /// `_meta.sessionId`, which Codex sends on every call (plan section 5).
    pub session_id: Option<String>,
}

/// The server's API as the tools need it.
pub trait TasketApi: Send + Sync + 'static {
    /// The agent making the call, registered first when it is new.
    fn caller(&self, call: &Call) -> impl Future<Output = ApiResult<AgentView>> + Send;
    /// The agent of a client's session, if it registered. Registers nobody.
    fn agent_by_session(
        &self,
        client: Client,
        session: &str,
    ) -> impl Future<Output = ApiResult<Option<AgentView>>> + Send;
    fn agents(&self) -> impl Future<Output = ApiResult<Vec<AgentView>>> + Send;
    fn agent_by_name(&self, name: &str) -> impl Future<Output = ApiResult<AgentView>> + Send;
    fn update_agent(
        &self,
        id: AgentId,
        patch: &AgentPatch,
    ) -> impl Future<Output = ApiResult<AgentView>> + Send;
    fn next(&self, req: &NextRequest) -> impl Future<Output = ApiResult<Claim>> + Send;
    /// The agent's news, handed over by this call.
    fn news(&self, id: AgentId) -> impl Future<Output = ApiResult<Vec<News>>> + Send;
    fn tasks(&self, query: &TaskQuery) -> impl Future<Output = ApiResult<Vec<Task>>> + Send;
    fn task(&self, id: TaskId) -> impl Future<Output = ApiResult<TaskDetail>> + Send;
    /// The bytes of an attachment's image.
    fn attachment_file(&self, id: AttachmentId) -> impl Future<Output = ApiResult<Vec<u8>>> + Send;
    /// Uploads a file for a comment to take.
    fn upload_attachment(
        &self,
        name: &str,
        bytes: Vec<u8>,
    ) -> impl Future<Output = ApiResult<Attachment>> + Send;
    fn create_task(&self, req: &NewTask) -> impl Future<Output = ApiResult<Task>> + Send;
    fn update_task(
        &self,
        id: TaskId,
        patch: &TaskPatch,
    ) -> impl Future<Output = ApiResult<Task>> + Send;
    fn comment(
        &self,
        id: TaskId,
        req: &NewComment,
    ) -> impl Future<Output = ApiResult<TaskDetail>> + Send;
    fn complete(&self, id: TaskId, req: &Complete) -> impl Future<Output = ApiResult<Task>> + Send;
}

const INSTRUCTIONS: &str = "Tasket is the user's task queue for coding agents. Call `register` \
    at the start of a session to learn your agent name, then `set_note` with one line on what \
    you work on. Work on the tasks queued for you, whoever queued them, without asking first: \
    take them with `next`. With Tasket's hooks they also come by themselves: handed over when \
    a turn ends and, in Claude Code, announced while you sit idle. A task you queue for \
    another agent reaches it the same way, without a message from you. Finish \
    each with `complete` and a one-line summary. You may hold several tasks at once, for \
    example to hand each to a worker: `next` takes another while you hold some, and a turn's \
    end brings one only while you hold none. Which of your queued tasks you take is yours \
    to choose: `tasks` lists your tasks, and `next` with `task` takes that queued one rather \
    than the first, as when the first would collide with a task you hold. \
    Ask the user about a task you hold on the task, with `comment` and question: true, \
    whether it is unclear or you need the user's go-ahead before an action: the user follows \
    the task in Tasket and may not be watching the conversation. Where your app also has you \
    ask in the conversation, ask in both. Then call `next` \
    instead of waiting: the answer brings the task back to you. A question that belongs to no \
    task goes through `create` with question: true. Where a question has options to choose \
    from, or is several decisions at once, pass them as `points` instead of writing \
    \"a) ... b) ...\" in the body: the user then picks in a form and can add a note to each \
    point. `comment` and `complete` take \
    `attachments`, files by absolute path, to show the user a screenshot of the result or a \
    log. The user's comments on the task you work \
    on, and the answers to such questions, reach you as news when a turn ends or from `next`. \
    When the user asks you to stop after the current task, call `pause`.";

pub struct TasketTools<A> {
    api: Arc<A>,
    /// The folder the attachments' files are in, which agents open them from.
    attachments: Arc<Path>,
    tool_router: ToolRouter<Self>,
    /// Codex's subagent threads, each with its root's session, as their tool calls name
    /// both: the status line of a thread names only the thread.
    sessions: Arc<Mutex<HashMap<String, String>>>,
}

impl<A> Clone for TasketTools<A> {
    fn clone(&self) -> Self {
        Self {
            api: Arc::clone(&self.api),
            attachments: Arc::clone(&self.attachments),
            tool_router: self.tool_router.clone(),
            sessions: Arc::clone(&self.sessions),
        }
    }
}

/// More subagent threads than one bridge should see; past it the oldest are forgotten
/// all at once, and a thread that calls a tool again is learned again.
const THREADS_KEPT: usize = 1024;

type ToolResult = Result<CallToolResult, ErrorData>;

/// Failures go back as an error result the agent reads, not as a protocol error.
fn reply(outcome: ApiResult<String>) -> ToolResult {
    Ok(match outcome {
        Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
        Err(Failure(message)) => CallToolResult::error(vec![ContentBlock::text(message)]),
    })
}

fn meta_str<'a>(meta: &'a RequestMetaObject, key: &str) -> Option<&'a str> {
    meta.get(key).and_then(serde_json::Value::as_str)
}

// Every tool resolves its caller first, even when the answer does not depend on who
// asks: that call is the agent's sign of life, and where the bridge restarts a server
// that went away.
#[tool_router]
impl<A: TasketApi> TasketTools<A> {
    pub fn new(api: A, attachments: PathBuf) -> Self {
        Self {
            api: Arc::new(api),
            attachments: attachments.into(),
            tool_router: Self::tool_router(),
            sessions: Arc::default(),
        }
    }

    // It also offers Codex's status line, which Codex's picker lists under this title.
    #[tool(
        title = "Tasket",
        description = "Register with Tasket, or look up who you are: your agent name and how \
                       tasks reach you. Safe to call again.",
        meta = statusline::advertisement()
    )]
    async fn register(&self, meta: RequestMetaObject) -> ToolResult {
        reply(self.me(&meta).await.map(|me| brief::welcome(&me, false)))
    }

    #[tool(description = "Set the one-line note others see on what you work on.")]
    async fn set_note(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<NoteParams>,
    ) -> ToolResult {
        let patch = AgentPatch {
            note: Some(params.note),
            ..AgentPatch::default()
        };
        reply(
            self.patch_me(&meta, patch)
                .await
                .map(|me| format!("Note set: {}", me.agent.note.unwrap_or_default())),
        )
    }

    #[tool(
        description = "Pause your queue when the user asks you to stop after the current task: \
                       you finish it, and get nothing new until resumed."
    )]
    async fn pause(&self, meta: RequestMetaObject) -> ToolResult {
        let patch = AgentPatch {
            paused: Some(true),
            ..AgentPatch::default()
        };
        reply(self.patch_me(&meta, patch).await.map(|_| {
            "Your queue is paused: finish the tasks you hold; nothing new comes until it is \
             resumed."
                .to_owned()
        }))
    }

    #[tool(description = "Resume your queue when the user asks you to take tasks again.")]
    async fn resume(&self, meta: RequestMetaObject) -> ToolResult {
        let patch = AgentPatch {
            paused: Some(false),
            ..AgentPatch::default()
        };
        reply(
            self.patch_me(&meta, patch)
                .await
                .map(|_| "Your queue runs again.".to_owned()),
        )
    }

    #[tool(
        description = "Take your next task: answered questions first, then your queue in \
                       order, or with `task` the queued one you choose. Works while you hold \
                       other tasks too, as when you hand each to a worker. News from the user \
                       comes first, with or without a task. Says when there is none, or when \
                       your queue is paused."
    )]
    async fn next(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<NextParams>,
    ) -> ToolResult {
        reply(self.take(&meta, params).await)
    }

    #[tool(description = "List tasks: yours by default, your project's, all, or an agent's.")]
    async fn tasks(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<TasksParams>,
    ) -> ToolResult {
        reply(self.list(&meta, params).await)
    }

    #[tool(
        description = "Show one task with its body, captured context, discussion and \
                       attachments: images as images, up to four in one answer, and every \
                       file with the path to open it from."
    )]
    async fn task(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<TaskParams>,
    ) -> ToolResult {
        if let Err(failure) = self.me(&meta).await {
            return reply(Err(failure));
        }
        let detail = match self.api.task(params.task).await {
            Ok(detail) => detail,
            Err(failure) => return reply(Err(failure)),
        };
        let images = brief::images_to_show(&detail);
        let shown: Vec<AttachmentId> = images.iter().map(|image| image.id).collect();
        let text = brief::task(&detail, &self.attachments, &shown);
        let mut content = vec![ContentBlock::text(text)];
        for image in images {
            content.push(match self.api.attachment_file(image.id).await {
                Ok(bytes) => ContentBlock::image(BASE64.encode(bytes), image.mime.as_str()),
                Err(Failure(message)) => {
                    ContentBlock::text(format!("Image {} could not be loaded: {message}", image.id))
                }
            });
        }
        Ok(CallToolResult::success(content))
    }

    #[tool(
        description = "Queue a task for yourself (to: \"me\"), another agent by name, or a \
                       project's agents. A named agent gets it without your help: within \
                       seconds if it sits idle, otherwise when its turn ends. Do not message it \
                       yourself. It stays queued while the agent is paused, offline, waiting \
                       for the user's answer or still holds a task (`agents` shows which). \
                       Outside Claude Code an agent may need telling to call `next`: an idle \
                       one is not woken there, and one without Tasket's hooks gets nothing by \
                       itself. A project's task waits for an agent set to take from the pool, \
                       so name the agent when it should start now. With question: true, ask \
                       the user a question that belongs to no task, maybe about an element of \
                       a page."
    )]
    async fn create(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<CreateParams>,
    ) -> ToolResult {
        reply(self.file(&meta, params).await)
    }

    #[tool(
        description = "Change a task: title, body, done-when, status, assignee or place in the \
                       queue. Clarify a task this way after the user answered your question."
    )]
    async fn update(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<UpdateParams>,
    ) -> ToolResult {
        if let Err(failure) = self.me(&meta).await {
            return reply(Err(failure));
        }
        reply(self.change(params).await)
    }

    #[tool(
        description = "Comment on a task. With question: true the task waits for the user; call \
                       `next` right after. With answer: true, record an answer the user gave \
                       you in the conversation. reply_to names the comment you answer. \
                       attachments adds files by path, such as a screenshot or a log."
    )]
    async fn comment(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<CommentParams>,
    ) -> ToolResult {
        reply(self.discuss(&meta, params).await)
    }

    #[tool(
        description = "Mark a task done, with a one-line summary of what you did. attachments \
                       adds files that show the result, by path."
    )]
    async fn complete(
        &self,
        meta: RequestMetaObject,
        Parameters(params): Parameters<CompleteParams>,
    ) -> ToolResult {
        reply(self.finish(&meta, params).await)
    }

    #[tool(description = "List the agents: who is online, what they work on, their queues.")]
    async fn agents(&self, meta: RequestMetaObject) -> ToolResult {
        if let Err(failure) = self.me(&meta).await {
            return reply(Err(failure));
        }
        reply(self.api.agents().await.map(|agents| {
            if agents.is_empty() {
                "No agents.".to_owned()
            } else {
                agents
                    .iter()
                    .map(brief::agent_line)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }))
    }
}

impl<A: TasketApi> TasketTools<A> {
    async fn me(&self, meta: &RequestMetaObject) -> ApiResult<AgentView> {
        self.api.caller(&self.call_of(meta)).await
    }

    /// Who makes the call, as its `_meta` says. A Codex subagent's thread is learned on
    /// the way, for its status line.
    fn call_of(&self, meta: &RequestMetaObject) -> Call {
        let session_id = meta_str(meta, "sessionId");
        if let (Some(session), Some(thread)) = (session_id, meta_str(meta, "threadId"))
            && session != thread
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            if sessions.len() >= THREADS_KEPT && !sessions.contains_key(thread) {
                sessions.clear();
            }
            sessions.insert(thread.to_owned(), session.to_owned());
        }
        Call {
            session_id: session_id.map(str::to_owned),
        }
    }

    /// Codex's status line for the thread it shows; an answer every time.
    async fn status_line(&self, meta: &JsonObject) -> ReadResourceResponse {
        let seen = match statusline::thread(meta) {
            None => Seen::Unknown,
            Some(thread) => {
                let session = self
                    .sessions
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(thread)
                    .cloned()
                    .unwrap_or_else(|| thread.to_owned());
                let lookup = self.api.agent_by_session(Client::Codex, &session);
                match tokio::time::timeout(statusline::BUDGET, lookup).await {
                    Ok(Ok(Some(view))) => Seen::Agent(Box::new(view)),
                    Ok(Ok(None)) => Seen::Unknown,
                    Ok(Err(_)) | Err(_) => Seen::Offline,
                }
            }
        };
        statusline::answer(&seen).into()
    }

    async fn patch_me(&self, meta: &RequestMetaObject, patch: AgentPatch) -> ApiResult<AgentView> {
        let me = self.me(meta).await?;
        self.api.update_agent(me.agent.id, &patch).await
    }

    async fn take(&self, meta: &RequestMetaObject, params: NextParams) -> ApiResult<String> {
        let me = self.me(meta).await?;
        // A server older than this bridge has no news to give.
        let news = self.api.news(me.agent.id).await.unwrap_or_default();
        let claim = self
            .api
            .next(&NextRequest {
                agent: me.agent.id,
                user_asked: params.user_asked,
                task: params.task,
            })
            .await;
        if news.is_empty() {
            return Ok(match claim? {
                Claim::Claimed { task } => brief::claimed(&task, &self.attachments),
                Claim::Empty => "No task for you right now.".into(),
                Claim::Paused => "Your queue is paused: you take no task by your own choice. \
                                  When the user asks you for a task, call `next` with \
                                  user_asked: true."
                    .into(),
                Claim::Holding { task } => format!(
                    "You still hold #{} {}: finish it with `complete`, or ask on it with \
                     `comment` and question: true.",
                    task.id, task.title
                ),
            });
        }
        // The news is handed over by now, so it is told whatever became of the task.
        let then = match claim {
            Ok(Claim::Claimed { task }) => {
                format!("\n{}", brief::claimed(&task, &self.attachments))
            }
            Ok(Claim::Holding { task }) => {
                format!("You still hold #{} {}: carry on.", task.id, task.title)
            }
            Ok(Claim::Empty) => "No task for you right now.".into(),
            Ok(Claim::Paused) => "Your queue is paused.".into(),
            Err(Failure(message)) => format!("Taking a task failed: {message}"),
        };
        Ok(format!("{}{then}", brief::news(&news, &self.attachments)))
    }

    async fn list(&self, meta: &RequestMetaObject, params: TasksParams) -> ApiResult<String> {
        let me = self.me(meta).await?;
        let mut query = TaskQuery {
            status: params.status,
            open: true,
            ..TaskQuery::default()
        };
        let whose = params
            .whose
            .as_deref()
            .map_or_else(|| "mine".to_owned(), |whose| whose.trim().to_lowercase());
        match whose.as_str() {
            "all" => {}
            "mine" | "me" | "" => query.assignee = Some(me.agent.id),
            "project" => {
                let project = me.agent.project.ok_or_else(|| {
                    Failure("you have no project; name an agent or ask for all".into())
                })?;
                query.project = Some(project);
            }
            name => query.assignee = Some(self.api.agent_by_name(name).await?.agent.id),
        }
        let tasks = self.api.tasks(&query).await?;
        if tasks.is_empty() {
            return Ok("No tasks.".into());
        }
        Ok(tasks
            .iter()
            .map(|task| {
                format!(
                    "#{} [{}, {}] {}",
                    task.id,
                    brief::state_word(task),
                    brief::holder(task),
                    task.title
                )
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    async fn file(&self, meta: &RequestMetaObject, params: CreateParams) -> ApiResult<String> {
        let me = self.me(meta).await?;
        let assignee = match params.to.as_deref().map(str::trim) {
            Some(name) if name.eq_ignore_ascii_case("me") => Some(me.agent.name.clone()),
            Some("") | None => None,
            Some(name) => Some(name.to_owned()),
        };
        let task = self
            .api
            .create_task(&NewTask {
                title: params.title,
                body: params.body,
                done_when: params.done_when,
                assignee,
                project: params.project,
                source: Source::Mcp,
                context: None,
                attachments: Vec::new(),
                by: Some(me.agent.id),
                question: params.question,
                points: params::points(params.points),
                page: params.page,
                element: params.element,
            })
            .await?;
        if task.kind == TaskKind::Question {
            return Ok(format!(
                "Asked the user as #{}. The answer reaches you as news, when a turn ends or \
                 from `next`; go on with what does not depend on it.",
                task.id
            ));
        }
        let whose = match (&task.assignee_name, &task.project) {
            (Some(agent), _) if *agent == me.agent.name => "for you".to_owned(),
            (Some(agent), _) => format!("for {agent}"),
            (None, Some(project)) => format!("for {project}"),
            (None, None) => "unassigned".into(),
        };
        Ok(format!("Queued #{} {whose}: {}", task.id, task.title))
    }

    async fn change(&self, params: UpdateParams) -> ApiResult<String> {
        let place = params.position.as_deref().map(parse_place).transpose()?;
        if params.status.is_some()
            && self.api.task(params.task).await?.task.kind == TaskKind::Question
        {
            return Err(Failure(format!(
                "#{} is a question: the user's answer closes it",
                params.task
            )));
        }
        let task = self
            .api
            .update_task(
                params.task,
                &TaskPatch {
                    title: params.title,
                    body: params.body,
                    done_when: params.done_when,
                    status: params.status,
                    assignee: params.assignee,
                    project: None,
                    place,
                },
            )
            .await?;
        Ok(format!(
            "Updated #{} [{}, {}] {}",
            task.id,
            brief::state_word(&task),
            brief::holder(&task),
            task.title
        ))
    }

    /// Reads the files an agent attaches and uploads them, all or none: the comment that
    /// takes them is filed after.
    async fn attach(&self, me: &AgentView, paths: Vec<String>) -> ApiResult<Vec<AttachmentId>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let cwd = me.agent.cwd.as_ref().map(PathBuf::from);
        let dir = Arc::clone(&self.attachments);
        let picked =
            tokio::task::spawn_blocking(move || attach::read(&paths, cwd.as_deref(), &dir))
                .await
                .map_err(|err| Failure(format!("reading the attachments failed: {err}")))?
                .map_err(|why| Failure(format!("Nothing was filed. {why}")))?;
        let mut ids = Vec::new();
        for file in picked {
            let uploaded = self.api.upload_attachment(&file.name, file.bytes).await;
            let uploaded = uploaded.map_err(|Failure(why)| {
                Failure(format!("Nothing was filed. {}: {why}", file.name))
            })?;
            ids.push(uploaded.id);
        }
        Ok(ids)
    }

    async fn discuss(&self, meta: &RequestMetaObject, params: CommentParams) -> ApiResult<String> {
        let me = self.me(meta).await?;
        let attachments = self.attach(&me, params.attachments).await?;
        let with = attached(attachments.len());
        let detail = self
            .api
            .comment(
                params.task,
                &NewComment {
                    picks_on: None,
                    body: params.body,
                    by: Some(me.agent.id),
                    question: params.question,
                    answer: params.answer,
                    reply_to: params.reply_to,
                    page: params.page,
                    element: params.element,
                    attachments,
                    points: params::points(params.points),
                    picks: Vec::new(),
                },
            )
            .await?;
        let id = detail.task.id;
        Ok(if params.question {
            format!(
                "Asked on #{id}{with}. It waits for the user's answer and then comes back to \
                 you first. Call `next` now to go on with your queue."
            )
        } else if params.answer && detail.task.status == TaskStatus::Queued {
            let whose = detail.task.assignee_name.as_deref().unwrap_or("the pool");
            format!("Answer recorded{with}; #{id} is queued for {whose}.")
        } else if params.answer {
            format!("Answer recorded on #{id}{with}.")
        } else {
            let added = detail.comments.last().map_or(0, |comment| comment.id);
            format!("Comment c{added} added to #{id}{with}.")
        })
    }

    async fn finish(&self, meta: &RequestMetaObject, params: CompleteParams) -> ApiResult<String> {
        let me = self.me(meta).await?;
        let attachments = self.attach(&me, params.attachments).await?;
        let with = attached(attachments.len());
        let task = self
            .api
            .complete(
                params.task,
                &Complete {
                    summary: params.summary,
                    by: Some(me.agent.id),
                    attachments,
                },
            )
            .await?;
        Ok(format!("Done: #{} {}{with}.", task.id, task.title))
    }
}

/// ", with 2 attachments", or nothing.
fn attached(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => ", with 1 attachment".to_owned(),
        count => format!(", with {count} attachments"),
    }
}

#[tool_handler]
impl<A: TasketApi> ServerHandler for TasketTools<A> {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("tasket", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    // The status line is the only resource. It is not listed: only Codex reads it, from
    // the `register` tool's advertisement.
    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri != statusline::URI {
            return Err(ErrorData::resource_not_found(
                format!("no resource {}", request.uri),
                None,
            ));
        }
        // The request's own `_meta`, or the context's, wherever rmcp left it.
        let meta = request.meta.unwrap_or(context.meta);
        Ok(self.status_line(&meta.0.0).await)
    }
}

/// "front", "back", "before:14" or "after:14".
fn parse_place(text: &str) -> ApiResult<Place> {
    let lowered = text.trim().to_lowercase();
    let text = lowered.as_str();
    let anchor = |rest: &str| {
        rest.trim()
            .trim_start_matches('#')
            .parse::<TaskId>()
            .map_err(|_| Failure(format!("{text:?} names no task number")))
    };
    match text.split_once(':') {
        None if text == "front" => Ok(Place::Front),
        None if text == "back" => Ok(Place::Back),
        Some(("before", rest)) => anchor(rest).map(Place::Before),
        Some(("after", rest)) => anchor(rest).map(Place::After),
        _ => Err(Failure(format!(
            "position is \"front\", \"back\", \"before:<task>\" or \"after:<task>\", not {text:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_parse() {
        assert_eq!(parse_place("front"), Ok(Place::Front));
        assert_eq!(parse_place(" back "), Ok(Place::Back));
        assert_eq!(parse_place("before:#12"), Ok(Place::Before(12)));
        assert_eq!(parse_place("after: 3"), Ok(Place::After(3)));
        assert!(parse_place("after:x").is_err());
        assert!(parse_place("sideways").is_err());
    }
}
