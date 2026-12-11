//! Tauri commands for the assistant (`posta-agent`): the person's own AI
//! with Posta's tools. Reading runs at once; changes come back as proposals
//! the page shows as cards, and run only through `agent_apply`.

use std::path::PathBuf;
use std::sync::Arc;

use posta_agent::{Agent, Applied, ImportRules, Item, PostaServer, Progress};
use posta_core::assistant::{AssistantThread, AssistantThreadInfo};
use posta_core::Posta;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::OnceCell;

use crate::ai_commands::cancellable;
use crate::commands::{message, CmdError, CmdResult, NoArgs};

/// What a turn is doing, sent while it runs: `{jobId, progress}`.
pub const PROGRESS_EVENT: &str = "agent-progress";

/// The agent, started the first time it is used.
pub struct AgentState {
    data_dir: PathBuf,
    agent: OnceCell<Arc<Agent>>,
}

impl AgentState {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            agent: OnceCell::new(),
        }
    }

    async fn get(&self, posta: &Posta) -> CmdResult<Arc<Agent>> {
        self.agent
            .get_or_try_init(|| async {
                let rules = ImportRules::for_data_dir(&self.data_dir, Vec::new());
                Agent::start(PostaServer::new(posta.clone(), rules))
                    .await
                    .map(Arc::new)
            })
            .await
            .cloned()
            .map_err(|e| CmdError {
                code: "agent_failed".into(),
                message: e,
                coded: None,
            })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    /// An AI is set up in Settings → AI.
    pub ready: bool,
    /// Its service ("Claude Code") and model, when ready.
    pub service: Option<String>,
    pub model: Option<String>,
    /// Why not, when not ready (a sentence).
    pub problem: Option<String>,
}

/// Which AI the assistant uses, or why it can't start.
#[tauri::command]
pub async fn agent_info(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<AgentInfo> {
    let _ = args;
    Ok(match posta.ai_label() {
        Ok((service, model)) => AgentInfo {
            ready: true,
            service: Some(service),
            model: Some(model),
            problem: None,
        },
        Err(e) => AgentInfo {
            ready: false,
            service: None,
            model: None,
            problem: Some(e.to_string()),
        },
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct TurnArgs {
    /// The conversation so far, ending with the person's new message.
    pub history: Vec<Item>,
    /// The interface language's English name ("Vietnamese"), so the
    /// assistant answers in it unless the person writes in another.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(rename = "jobId")]
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    job_id: String,
    progress: Progress,
}

/// One turn; `ai_cancel {jobId}` stops it. Returns the new items, which
/// were also sent one by one as `agent-progress` events.
#[tauri::command]
pub async fn agent_turn(
    app: AppHandle,
    posta: State<'_, Posta>,
    state: State<'_, AgentState>,
    args: TurnArgs,
) -> CmdResult<Vec<Item>> {
    // A clear message (no key, tool signed out) before anything starts.
    posta.ai_label().map_err(message)?;
    let agent = state.get(&posta).await?;
    let p = posta.inner().clone();
    let context = context(&p, args.language.as_deref());
    let job = args.job_id.clone();
    cancellable(Some(args.job_id.clone()), async move {
        let emit = move |progress: Progress| {
            let _ = app.emit(
                PROGRESS_EVENT,
                ProgressEvent {
                    job_id: job.clone(),
                    progress,
                },
            );
        };
        agent
            .turn(&p, &args.history, &context, &emit)
            .await
            .map_err(|e| CmdError {
                code: "agent_failed".into(),
                message: e,
                coded: None,
            })
    })
    .await
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApplyArgs {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

/// Runs a proposal the person applied.
#[tauri::command]
pub async fn agent_apply(
    posta: State<'_, Posta>,
    state: State<'_, AgentState>,
    args: ApplyArgs,
) -> CmdResult<Applied> {
    let agent = state.get(&posta).await?;
    Ok(agent.apply(&args.name, &args.arguments).await)
}

/// Today's date and time where the person is, and their language.
fn context(posta: &Posta, language: Option<&str>) -> String {
    let zone = posta.zone();
    let now = chrono::Utc::now().with_timezone(&zone);
    let mut s = format!(
        "NOW\n{} ({}), time zone {}.",
        now.format("%A %-d %B %Y, %H:%M"),
        now.format("%Y-%m-%dT%H:%M:%S%:z"),
        zone.name()
    );
    if let Some(l) = language.filter(|l| !l.trim().is_empty()) {
        s.push_str(&format!(
            "\nThe app is in {l}: write to the user in {l} unless they write in another language."
        ));
    }
    s
}

// ---------------------------------------------------------------- conversations

/// Conversations kept in the workspace, newest first.
#[tauri::command]
pub async fn agent_threads(
    posta: State<'_, Posta>,
    args: NoArgs,
) -> CmdResult<Vec<AssistantThreadInfo>> {
    let _ = args;
    posta.assistant_threads().await.map_err(message)
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadIdArgs {
    pub id: String,
}

#[tauri::command]
pub async fn agent_thread(
    posta: State<'_, Posta>,
    args: ThreadIdArgs,
) -> CmdResult<AssistantThread> {
    posta.assistant_thread(&args.id).await.map_err(message)
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveThreadArgs {
    pub thread: AssistantThread,
}

#[tauri::command]
pub async fn save_agent_thread(
    posta: State<'_, Posta>,
    args: SaveThreadArgs,
) -> CmdResult<AssistantThread> {
    posta
        .save_assistant_thread(args.thread)
        .await
        .map_err(message)
}

#[tauri::command]
pub async fn delete_agent_thread(posta: State<'_, Posta>, args: ThreadIdArgs) -> CmdResult<()> {
    posta
        .delete_assistant_thread(&args.id)
        .await
        .map_err(message)
}
