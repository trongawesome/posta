//! Separate workspaces (Additions 0.17): the Tauri commands, and the
//! background work of every workspace.
//!
//! The window shows one workspace: the registry's current one when the app
//! started. Every Tauri command works on that workspace's [`Posta`], which
//! is managed state for the life of the process. Switching saves the new
//! current workspace and restarts the app, so nothing (page state, the
//! asset scope of the media folder, caches, the local API) carries over.
//!
//! Which schedulers run: **all of them**. While the app is open, every
//! workspace's scheduler runs (each holding its folder's lock, so a
//! `posta daemon` for the same workspace never doubles it), so a post
//! scheduled in a workspace you are not looking at still goes out on time,
//! and its notifications are shown with the workspace's name. The cost is
//! one database connection and an idle loop per workspace; a loop sleeps
//! until its next post (or the poll interval) and the notification check
//! is one small query every few seconds. The change watcher and the local
//! API run for the shown workspace only.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use posta_core::{
    Notice, Posta, Theme, WorkspaceInfo, WorkspaceInput, Workspaces, DEFAULT_WORKSPACE_ID,
};
use serde::Deserialize;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager, Runtime, State};
use tokio::sync::watch;

use crate::commands::{message, CmdError, CmdResult, IdArgs, NoArgs};
use crate::notifier::{self, NoticeSink, OpenTarget};

/// How often a scheduler waiting for its workspace's lock (held by a
/// `posta daemon`) tries again.
pub const RETRY_LOCK_EVERY: Duration = Duration::from_secs(30);

/// Sent (no payload) when a workspace's scheduler stops or starts; the
/// window then asks `scheduler_problems` again.
pub const SCHEDULER_STATE_EVENT: &str = "scheduler-state";

/// Called when a workspace's scheduler state changes.
pub type OnSchedulerState = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Deserialize)]
pub struct CreateWorkspaceArgs {
    pub workspace: WorkspaceInput,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateWorkspaceArgs {
    pub id: String,
    pub workspace: WorkspaceInput,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteWorkspaceArgs {
    pub id: String,
    /// The workspace's name, typed by the person to confirm.
    pub confirm_name: String,
}

fn invalid(msg: impl Into<String>) -> CmdError {
    let message = msg.into();
    CmdError {
        code: "invalid".into(),
        coded: posta_core::messages::recognise(&message),
        message,
    }
}

/// The workspace the window shows: the current one, or Default if the
/// workspace list can't be read (said on stderr).
pub fn shown_workspace(ws: &Workspaces) -> WorkspaceInfo {
    match ws.current() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("posta: {e} Opening the Default workspace.");
            WorkspaceInfo {
                workspace: posta_core::Workspace {
                    id: DEFAULT_WORKSPACE_ID.into(),
                    name: posta_core::workspace::DEFAULT_WORKSPACE_NAME.into(),
                    color: None,
                    emoji: None,
                    created_at: None,
                },
                current: true,
                is_default: true,
                path: ws.root().to_path_buf(),
            }
        }
    }
}

/// Shows a workspace's notices with its name (once there are several), and
/// turns a click on another workspace's notice into "switch to it".
pub struct NamedSink {
    pub inner: Arc<dyn NoticeSink>,
    pub workspaces: Workspaces,
    /// The workspace whose notices these are.
    pub id: String,
    /// The workspace the window shows.
    pub shown_id: String,
}

impl NamedSink {
    /// The notice as shown: `"<workspace> · <title>"` when there are
    /// several workspaces.
    pub fn named(&self, notice: &Notice) -> Notice {
        let mut n = notice.clone();
        if let Ok(list) = self.workspaces.list() {
            if list.len() > 1 {
                if let Some(w) = list.iter().find(|w| w.id() == self.id) {
                    n.title = posta_core::messages::Msg::WorkspaceNotice {
                        workspace: w.name().to_string(),
                        title: n.title.as_str().into(),
                    }
                    .to_string();
                }
            }
        }
        n
    }

    pub fn target(&self, target: OpenTarget) -> OpenTarget {
        if self.id == self.shown_id {
            target
        } else {
            OpenTarget::Workspace {
                id: self.id.clone(),
            }
        }
    }
}

impl NoticeSink for NamedSink {
    fn show(&self, notice: &Notice, target: OpenTarget) {
        self.inner.show(&self.named(notice), self.target(target));
    }
}

/// One workspace's scheduler and notification loop.
pub struct Runner {
    pub posta: Posta,
    stop: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl Runner {
    /// Asks both loops to stop; sends in progress get up to 30 seconds.
    fn stop(self) -> Vec<JoinHandle<()>> {
        let _ = self.stop.send(true);
        self.tasks
    }
}

/// The background work of every workspace, by id.
pub struct Runners {
    pub workspaces: Workspaces,
    /// The workspace the window shows.
    pub shown_id: String,
    sink: Arc<dyn NoticeSink>,
    on_state: OnSchedulerState,
    map: Mutex<HashMap<String, Runner>>,
}

fn start_runner(
    posta: Posta,
    id: &str,
    workspaces: &Workspaces,
    shown_id: &str,
    sink: Arc<dyn NoticeSink>,
    on_state: OnSchedulerState,
) -> Runner {
    let (stop, rx) = watch::channel(false);
    let scheduler = {
        let posta = posta.clone();
        let mut rx = rx.clone();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            let shutdown = async move {
                let _ = rx.wait_for(|v| *v).await;
            };
            // The scheduler records why it stopped (`scheduler_state`), and
            // clears it when it starts; the window shows it as a banner.
            let started = on_state.clone();
            let notify_start = async move {
                tokio::time::sleep(Duration::from_millis(500)).await;
                started();
            };
            let run = posta.run_scheduler_exclusive(shutdown, RETRY_LOCK_EVERY);
            let (result, ()) = tokio::join!(run, notify_start);
            if let Err(e) = result {
                eprintln!("posta: the scheduler of workspace {id} stopped with an error: {e}");
                on_state();
            }
        })
    };
    let named = Arc::new(NamedSink {
        inner: sink,
        workspaces: workspaces.clone(),
        id: id.to_string(),
        shown_id: shown_id.to_string(),
    });
    let alerts = tauri::async_runtime::spawn(notifier::run(
        posta.clone(),
        rx,
        notifier::CHECK_EVERY,
        named,
    ));
    Runner {
        posta,
        stop,
        tasks: vec![scheduler, alerts],
    }
}

/// Starts the scheduler and notifications of every workspace: `shown` with
/// the window's `Posta`, the others with their own.
pub fn start_all(
    workspaces: Workspaces,
    shown: &WorkspaceInfo,
    shown_posta: &Posta,
    sink: Arc<dyn NoticeSink>,
    on_state: OnSchedulerState,
) -> Runners {
    let list = workspaces.list().unwrap_or_else(|_| vec![shown.clone()]);
    let mut map = HashMap::new();
    for w in list {
        let posta = if w.id() == shown.id() {
            shown_posta.clone()
        } else {
            match Posta::open(&w.path) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!(
                        "posta: could not open the {} workspace in {}: {e}",
                        w.name(),
                        w.path.display()
                    );
                    posta_core::scheduler_state::record_scheduler_problem(
                        &w.path,
                        &posta_core::messages::Msg::DataNotOpened {
                            detail: e.to_string().into(),
                        }
                        .to_string(),
                    );
                    continue;
                }
            }
        };
        let r = start_runner(
            posta,
            w.id(),
            &workspaces,
            shown.id(),
            sink.clone(),
            on_state.clone(),
        );
        map.insert(w.id().to_string(), r);
    }
    Runners {
        shown_id: shown.id().to_string(),
        workspaces,
        sink,
        on_state,
        map: Mutex::new(map),
    }
}

impl Runners {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Runner>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts workspace `id`'s loops (a new workspace, or after a failed
    /// delete).
    fn start(&self, id: &str, posta: Posta) {
        let r = start_runner(
            posta,
            id,
            &self.workspaces,
            &self.shown_id,
            self.sink.clone(),
            self.on_state.clone(),
        );
        if let Some(old) = self.lock().insert(id.to_string(), r) {
            old.stop();
        }
    }

    /// Stops every workspace's loops and returns their tasks to wait for.
    pub fn stop_all(&self) -> Vec<JoinHandle<()>> {
        self.lock().drain().flat_map(|(_, r)| r.stop()).collect()
    }

    /// The `Posta` of each running workspace.
    pub fn postas(&self) -> Vec<Posta> {
        self.lock().values().map(|r| r.posta.clone()).collect()
    }
}

/// Saves the theme in every workspace: the theme is the app's, not a
/// workspace's (the window reads it from the shown one at start).
pub fn share_theme<R: Runtime>(app: &AppHandle<R>, theme: Theme) {
    if let Some(r) = app.try_state::<Runners>() {
        for p in r.postas() {
            let _ = p.set_theme(theme);
        }
    }
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    /// Every workspace; `current` marks the one the window shows.
    pub fn list(ws: &Workspaces, shown_id: &str) -> CmdResult<Vec<WorkspaceInfo>> {
        let mut list = ws.list().map_err(message)?;
        for w in &mut list {
            w.current = w.id() == shown_id;
        }
        Ok(list)
    }

    pub fn create(ws: &Workspaces, a: CreateWorkspaceArgs) -> CmdResult<WorkspaceInfo> {
        let mut w = ws.create(a.workspace).map_err(message)?;
        w.current = false;
        Ok(w)
    }

    pub fn update(
        ws: &Workspaces,
        shown_id: &str,
        a: UpdateWorkspaceArgs,
    ) -> CmdResult<WorkspaceInfo> {
        let mut w = ws.update(&a.id, a.workspace).map_err(message)?;
        w.current = w.id() == shown_id;
        Ok(w)
    }

    /// Makes `id` current (the app then restarts into it).
    pub fn switch(ws: &Workspaces, a: IdArgs) -> CmdResult<WorkspaceInfo> {
        ws.set_current(&a.id).map_err(message)
    }

    /// The checks before deleting, with `sending` posts being sent in it.
    pub fn check_delete(
        ws: &Workspaces,
        shown_id: &str,
        a: &DeleteWorkspaceArgs,
        sending: usize,
    ) -> CmdResult<WorkspaceInfo> {
        let w = ws.get(&a.id).map_err(message)?;
        if w.is_default {
            return Err(invalid("The Default workspace can’t be deleted."));
        }
        if w.id() == shown_id {
            return Err(invalid(
                "Switch to another workspace before deleting this one.",
            ));
        }
        if a.confirm_name.trim() != w.name() {
            return Err(invalid(format!(
                "Type the workspace name, {}, to delete it.",
                w.name()
            )));
        }
        if sending > 0 {
            return Err(invalid(format!(
                "{} being sent in {} right now. Try again in a minute.",
                if sending == 1 {
                    "A post is".to_string()
                } else {
                    format!("{sending} posts are")
                },
                w.name()
            )));
        }
        Ok(w)
    }

    pub async fn delete(ws: &Workspaces, id: &str) -> CmdResult<WorkspaceInfo> {
        ws.delete(id).await.map_err(message)
    }

    /// The workspaces whose posts are not being sent, with why.
    pub fn scheduler_problems(ws: &Workspaces) -> CmdResult<Vec<SchedulerProblemView>> {
        let list = ws.list().map_err(message)?;
        Ok(list
            .into_iter()
            .filter_map(|w| {
                let p = posta_core::scheduler_state::scheduler_problem(&w.path)?;
                Some(SchedulerProblemView {
                    message: posta_core::scheduler_state::problem_sentence(w.name(), &p.reason),
                    workspace_id: w.id().to_string(),
                    workspace_name: w.name().to_string(),
                    reason: p.reason,
                    at: p.at,
                })
            })
            .collect())
    }
}

/// A workspace whose scheduler is not running, for the window's banner.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerProblemView {
    pub workspace_id: String,
    pub workspace_name: String,
    pub reason: String,
    /// "Posts in <workspace> are not being sent: <reason>".
    pub message: String,
    pub at: chrono::DateTime<chrono::Utc>,
}

/// Why posts of some workspaces are not being sent (empty when every
/// scheduler runs, or waits for a `posta daemon` that sends).
#[tauri::command]
pub async fn scheduler_problems(
    runners: State<'_, Runners>,
    args: NoArgs,
) -> CmdResult<Vec<SchedulerProblemView>> {
    let _ = args;
    ops::scheduler_problems(&runners.workspaces)
}

#[tauri::command]
pub async fn workspaces(
    runners: State<'_, Runners>,
    args: NoArgs,
) -> CmdResult<Vec<WorkspaceInfo>> {
    let _ = args;
    ops::list(&runners.workspaces, &runners.shown_id)
}

#[tauri::command]
pub async fn create_workspace(
    runners: State<'_, Runners>,
    posta: State<'_, Posta>,
    args: CreateWorkspaceArgs,
) -> CmdResult<WorkspaceInfo> {
    let w = ops::create(&runners.workspaces, args)?;
    // Its scheduler runs from now on, like every workspace's.
    let p = Posta::open(&w.path).map_err(message)?;
    if let Ok(t) = posta.theme() {
        let _ = p.set_theme(t);
    }
    runners.start(w.id(), p);
    Ok(w)
}

#[tauri::command]
pub async fn update_workspace(
    runners: State<'_, Runners>,
    args: UpdateWorkspaceArgs,
) -> CmdResult<WorkspaceInfo> {
    ops::update(&runners.workspaces, &runners.shown_id, args)
}

/// Makes `id` the current workspace and restarts the app into it. The
/// page should save or drop open work first.
#[tauri::command]
pub async fn switch_workspace<R: Runtime>(
    app: AppHandle<R>,
    runners: State<'_, Runners>,
    args: IdArgs,
) -> CmdResult<WorkspaceInfo> {
    let w = ops::switch(&runners.workspaces, args)?;
    if w.id() != runners.shown_id {
        tauri::async_runtime::spawn(async move {
            // Let the answer reach the page first.
            tokio::time::sleep(Duration::from_millis(150)).await;
            app.restart();
        });
    }
    Ok(w)
}

#[tauri::command]
pub async fn delete_workspace(
    runners: State<'_, Runners>,
    args: DeleteWorkspaceArgs,
) -> CmdResult<WorkspaceInfo> {
    let sending = {
        let map = runners.lock();
        match map.get(&args.id) {
            Some(r) => r.posta.sending_count().map_err(message)?,
            None => 0,
        }
    };
    ops::check_delete(&runners.workspaces, &runners.shown_id, &args, sending)?;
    // Stop its loops (a send in progress finishes first), then delete; the
    // core checks again with the lock held.
    let runner = runners.lock().remove(&args.id);
    if let Some(r) = runner {
        let tasks = r.stop();
        let _ = tokio::time::timeout(Duration::from_secs(35), async move {
            for t in tasks {
                let _ = t.await;
            }
        })
        .await;
    }
    match ops::delete(&runners.workspaces, &args.id).await {
        Ok(w) => Ok(w),
        Err(e) => {
            // Still there: keep sending its posts.
            if let Ok(w) = runners.workspaces.get(&args.id) {
                if let Ok(p) = Posta::open(&w.path) {
                    runners.start(w.id(), p);
                }
            }
            Err(e)
        }
    }
}
