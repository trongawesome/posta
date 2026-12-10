//! Tauri commands for the Posta desktop app.
//!
//! Each command is a thin wrapper: the work is in [`ops`], plain async
//! functions over `&Posta` that tests can call without a window. The frontend
//! calls every command as `invoke(name, { args })`, so each command takes
//! exactly one `args` parameter. Errors cross to the UI as plain strings.

use chrono::{DateTime, Utc};
use posta_core::{
    Channel, Fields, LateAction, Media, NewPost, Post, PostPatch, PostStatus, Posta, ProviderInfo,
    SchedulerStatus,
};
use serde::{Deserialize, Serialize};
use tauri::State;

// ------------------------------------------------------------------ arguments

/// For commands that take no input. The frontend sends `{ args: {} }`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NoArgs {}

#[derive(Debug, Clone, Deserialize)]
pub struct IdArgs {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddChannelArgs {
    pub provider: String,
    pub fields: Fields,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdatePostArgs {
    pub id: String,
    pub patch: PostPatch,
}

/// Both bounds are optional; a post's time is `publishAt`, or `createdAt`
/// for undated drafts.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPostsArgs {
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
    #[serde(default)]
    pub status: Option<PostStatus>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportMediaArgs {
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResolveLateArgs {
    pub id: String,
    pub action: LateAction,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetLateWindowArgs {
    pub minutes: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetChannelDisabledArgs {
    pub id: String,
    pub disabled: bool,
}

/// One row of a post's attempt log, as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub attempt: i64,
    /// `ok`, `failed`, `retry`, ..., or `running` while it is in progress.
    pub outcome: String,
    pub message: Option<String>,
}

/// Error returned to the frontend as a plain string.
pub type CmdResult<T> = Result<T, String>;

/// Turns a core error into a sentence the UI can show as is.
pub fn message(e: posta_core::Error) -> String {
    use posta_core::Error;
    match e {
        // "invalid input: pick at least one channel" reads better without the prefix.
        Error::Invalid(m) => capitalize(&m),
        Error::NotFound(what) => format!("Could not find {what}. It may have been deleted."),
        other => capitalize(&other.to_string()),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

// ------------------------------------------------------------------ command bodies

/// The command bodies, callable from tests with a `Posta` opened on a temp dir.
pub mod ops {
    use super::*;

    pub async fn providers(p: &Posta) -> CmdResult<Vec<ProviderInfo>> {
        Ok(p.providers().await)
    }

    pub async fn channels(p: &Posta) -> CmdResult<Vec<Channel>> {
        p.channels().await.map_err(message)
    }

    pub async fn add_channel(p: &Posta, a: AddChannelArgs) -> CmdResult<Channel> {
        p.add_channel(&a.provider, a.fields).await.map_err(message)
    }

    pub async fn remove_channel(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.remove_channel(&a.id).await.map_err(message)
    }

    pub async fn create_post(p: &Posta, a: NewPost) -> CmdResult<Vec<Post>> {
        p.create_post(a).await.map_err(message)
    }

    pub async fn update_post(p: &Posta, a: UpdatePostArgs) -> CmdResult<Post> {
        p.update_post(&a.id, a.patch).await.map_err(message)
    }

    pub async fn delete_post(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.delete_post(&a.id).await.map_err(message)
    }

    pub async fn get_post(p: &Posta, a: IdArgs) -> CmdResult<Post> {
        p.get_post(&a.id).await.map_err(message)
    }

    pub async fn list_posts(p: &Posta, a: ListPostsArgs) -> CmdResult<Vec<Post>> {
        p.list_posts(a.from, a.to, a.status).await.map_err(message)
    }

    pub async fn import_media(p: &Posta, a: ImportMediaArgs) -> CmdResult<Media> {
        p.import_media(&a.path).await.map_err(message)
    }

    pub async fn list_media(p: &Posta) -> CmdResult<Vec<Media>> {
        p.list_media().await.map_err(message)
    }

    pub async fn delete_media(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.delete_media(&a.id).await.map_err(message)
    }

    pub async fn scheduler_status(p: &Posta) -> CmdResult<SchedulerStatus> {
        p.scheduler_status().await.map_err(message)
    }

    pub async fn late_posts(p: &Posta) -> CmdResult<Vec<Post>> {
        p.late_posts().await.map_err(message)
    }

    pub async fn resolve_late(p: &Posta, a: ResolveLateArgs) -> CmdResult<Post> {
        p.resolve_late(&a.id, a.action).await.map_err(message)
    }

    pub async fn late_window_minutes(p: &Posta) -> CmdResult<i64> {
        p.late_window_minutes().await.map_err(message)
    }

    pub async fn set_late_window_minutes(p: &Posta, a: SetLateWindowArgs) -> CmdResult<()> {
        p.set_late_window_minutes(a.minutes).await.map_err(message)
    }

    pub async fn set_channel_disabled(p: &Posta, a: SetChannelDisabledArgs) -> CmdResult<Channel> {
        p.set_channel_disabled(&a.id, a.disabled)
            .await
            .map_err(message)
    }

    /// The attempt log of a post, oldest first. Checks the post exists so a
    /// wrong id reads as "not found" rather than an empty log.
    pub async fn attempts(p: &Posta, a: IdArgs) -> CmdResult<Vec<Attempt>> {
        p.get_post(&a.id).await.map_err(message)?;
        let rows = p.attempts(&a.id).await.map_err(message)?;
        Ok(rows
            .into_iter()
            .map(|(attempt, outcome, message)| Attempt {
                attempt,
                outcome,
                message,
            })
            .collect())
    }
}

// ------------------------------------------------------------------ Tauri commands

#[tauri::command]
pub async fn providers(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<ProviderInfo>> {
    let _ = args;
    ops::providers(&posta).await
}

#[tauri::command]
pub async fn channels(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<Channel>> {
    let _ = args;
    ops::channels(&posta).await
}

#[tauri::command]
pub async fn add_channel(posta: State<'_, Posta>, args: AddChannelArgs) -> CmdResult<Channel> {
    ops::add_channel(&posta, args).await
}

#[tauri::command]
pub async fn remove_channel(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::remove_channel(&posta, args).await
}

#[tauri::command]
pub async fn create_post(posta: State<'_, Posta>, args: NewPost) -> CmdResult<Vec<Post>> {
    ops::create_post(&posta, args).await
}

#[tauri::command]
pub async fn update_post(posta: State<'_, Posta>, args: UpdatePostArgs) -> CmdResult<Post> {
    ops::update_post(&posta, args).await
}

#[tauri::command]
pub async fn delete_post(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::delete_post(&posta, args).await
}

#[tauri::command]
pub async fn get_post(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<Post> {
    ops::get_post(&posta, args).await
}

#[tauri::command]
pub async fn list_posts(posta: State<'_, Posta>, args: ListPostsArgs) -> CmdResult<Vec<Post>> {
    ops::list_posts(&posta, args).await
}

#[tauri::command]
pub async fn import_media(posta: State<'_, Posta>, args: ImportMediaArgs) -> CmdResult<Media> {
    ops::import_media(&posta, args).await
}

#[tauri::command]
pub async fn list_media(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<Media>> {
    let _ = args;
    ops::list_media(&posta).await
}

#[tauri::command]
pub async fn delete_media(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::delete_media(&posta, args).await
}

#[tauri::command]
pub async fn scheduler_status(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<SchedulerStatus> {
    let _ = args;
    ops::scheduler_status(&posta).await
}

#[tauri::command]
pub async fn late_posts(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<Post>> {
    let _ = args;
    ops::late_posts(&posta).await
}

#[tauri::command]
pub async fn resolve_late(posta: State<'_, Posta>, args: ResolveLateArgs) -> CmdResult<Post> {
    ops::resolve_late(&posta, args).await
}

#[tauri::command]
pub async fn late_window_minutes(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<i64> {
    let _ = args;
    ops::late_window_minutes(&posta).await
}

#[tauri::command]
pub async fn set_late_window_minutes(
    posta: State<'_, Posta>,
    args: SetLateWindowArgs,
) -> CmdResult<()> {
    ops::set_late_window_minutes(&posta, args).await
}

#[tauri::command]
pub async fn set_channel_disabled(
    posta: State<'_, Posta>,
    args: SetChannelDisabledArgs,
) -> CmdResult<Channel> {
    ops::set_channel_disabled(&posta, args).await
}

#[tauri::command]
pub async fn attempts(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<Vec<Attempt>> {
    ops::attempts(&posta, args).await
}
