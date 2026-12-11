//! Tauri commands for AI writing (posta-core 0.10): settings, test, rewrite,
//! generate, split and images. Same rules as `commands.rs`: one `args`
//! object each, the work in [`ops`]. Keys go in and never come out.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use posta_core::ai_apple::AppleStatus;
use posta_core::ai_cli::ToolDetection;
use posta_core::ai_local::LocalDetection;
use posta_core::{
    AiDraft, AiGenerate, AiImageRequest, AiRewrite, AiSettings, AiSettingsInput, AiSplit,
    AiTestResult, AiThread, ImageAiInput, Media, Posta,
};
use serde::Deserialize;
use tauri::State;

use crate::commands::{message, CmdError, CmdResult, NoArgs};

#[derive(Debug, Clone, Deserialize)]
pub struct SettingsArgs {
    pub settings: AiSettingsInput,
}

/// `test_ai`: the settings typed in the form, or none for the saved ones.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TestArgs {
    #[serde(default)]
    pub settings: Option<AiSettingsInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImageSettingsArgs {
    pub settings: ImageAiInput,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TestImageArgs {
    #[serde(default)]
    pub settings: Option<ImageAiInput>,
}

/// `jobId` (optional on every request that writes): names the request so
/// `ai_cancel` can stop it. Stopping drops the request: the connection to
/// the AI service closes (a model on this computer stops working on it)
/// and the Apple Intelligence helper is ended.
#[derive(Debug, Clone, Deserialize)]
pub struct RewriteArgs {
    pub request: AiRewrite,
    #[serde(default, rename = "jobId")]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GenerateArgs {
    pub request: AiGenerate,
    #[serde(default, rename = "jobId")]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SplitArgs {
    pub request: AiSplit,
    #[serde(default, rename = "jobId")]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CancelArgs {
    #[serde(rename = "jobId")]
    pub job_id: String,
}

/// Requests that can be stopped, by `jobId`.
fn jobs() -> &'static Mutex<HashMap<String, tokio::task::AbortHandle>> {
    static JOBS: OnceLock<Mutex<HashMap<String, tokio::task::AbortHandle>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// Runs `work` as a task that `ai_cancel {jobId}` can stop. A stopped
/// request answers with the code `ai_cancelled`.
pub(crate) async fn cancellable<T: Send + 'static>(
    job_id: Option<String>,
    work: impl std::future::Future<Output = CmdResult<T>> + Send + 'static,
) -> CmdResult<T> {
    let task = tauri::async_runtime::spawn(work);
    let Some(id) = job_id else {
        return task.await.map_err(|_| cancelled())?;
    };
    {
        let tauri::async_runtime::JoinHandle::Tokio(h) = &task;
        jobs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), h.abort_handle());
    }
    let out = task.await.map_err(|_| cancelled());
    jobs().lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    out?
}

fn cancelled() -> CmdError {
    CmdError {
        code: "ai_cancelled".into(),
        message: "Stopped.".into(),
        coded: None,
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImageArgs {
    pub request: AiImageRequest,
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub async fn ai_settings(p: &Posta) -> CmdResult<AiSettings> {
        p.ai_settings().await.map_err(message)
    }
    pub async fn set_ai_settings(p: &Posta, a: SettingsArgs) -> CmdResult<AiSettings> {
        p.set_ai_settings(a.settings).await.map_err(message)
    }
    pub async fn clear_ai_settings(p: &Posta) -> CmdResult<()> {
        p.clear_ai_settings().await.map_err(message)
    }
    pub async fn test_ai(p: &Posta, a: TestArgs) -> CmdResult<AiTestResult> {
        p.test_ai(a.settings).await.map_err(message)
    }
    pub async fn set_image_ai_settings(p: &Posta, a: ImageSettingsArgs) -> CmdResult<AiSettings> {
        p.set_image_ai_settings(a.settings).await.map_err(message)
    }
    pub async fn clear_image_ai_settings(p: &Posta) -> CmdResult<AiSettings> {
        p.clear_image_ai_settings().await.map_err(message)
    }
    pub async fn test_image_ai(p: &Posta, a: TestImageArgs) -> CmdResult<AiTestResult> {
        p.test_image_ai(a.settings).await.map_err(message)
    }
    pub async fn ai_rewrite(p: &Posta, a: RewriteArgs) -> CmdResult<String> {
        p.ai_rewrite(a.request).await.map_err(message)
    }
    pub async fn ai_generate(p: &Posta, a: GenerateArgs) -> CmdResult<Vec<AiDraft>> {
        p.ai_generate(a.request).await.map_err(message)
    }
    pub async fn ai_split(p: &Posta, a: SplitArgs) -> CmdResult<AiThread> {
        p.ai_split(a.request).await.map_err(message)
    }
    pub async fn ai_image(p: &Posta, a: ImageArgs) -> CmdResult<Media> {
        p.ai_image(a.request).await.map_err(message)
    }
    pub async fn detect_local_ai(p: &Posta) -> CmdResult<LocalDetection> {
        Ok(p.detect_local_ai().await)
    }
    pub async fn apple_ai_status(p: &Posta) -> CmdResult<AppleStatus> {
        Ok(p.apple_ai_status().await)
    }
    pub async fn detect_ai_tools(p: &Posta) -> CmdResult<ToolDetection> {
        Ok(p.detect_ai_tools().await)
    }
    /// Stops the request named `jobId`; `true` when one was running.
    pub fn ai_cancel(a: CancelArgs) -> CmdResult<bool> {
        let h = jobs()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&a.job_id);
        Ok(h.map(|h| h.abort()).is_some())
    }
}

#[tauri::command]
pub async fn ai_settings(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<AiSettings> {
    let _ = args;
    ops::ai_settings(&posta).await
}

#[tauri::command]
pub async fn set_ai_settings(posta: State<'_, Posta>, args: SettingsArgs) -> CmdResult<AiSettings> {
    ops::set_ai_settings(&posta, args).await
}

#[tauri::command]
pub async fn clear_ai_settings(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<()> {
    let _ = args;
    ops::clear_ai_settings(&posta).await
}

#[tauri::command]
pub async fn test_ai(posta: State<'_, Posta>, args: TestArgs) -> CmdResult<AiTestResult> {
    ops::test_ai(&posta, args).await
}

#[tauri::command]
pub async fn set_image_ai_settings(
    posta: State<'_, Posta>,
    args: ImageSettingsArgs,
) -> CmdResult<AiSettings> {
    ops::set_image_ai_settings(&posta, args).await
}

#[tauri::command]
pub async fn clear_image_ai_settings(
    posta: State<'_, Posta>,
    args: NoArgs,
) -> CmdResult<AiSettings> {
    let _ = args;
    ops::clear_image_ai_settings(&posta).await
}

#[tauri::command]
pub async fn test_image_ai(
    posta: State<'_, Posta>,
    args: TestImageArgs,
) -> CmdResult<AiTestResult> {
    ops::test_image_ai(&posta, args).await
}

#[tauri::command]
pub async fn ai_rewrite(posta: State<'_, Posta>, args: RewriteArgs) -> CmdResult<String> {
    let p = posta.inner().clone();
    cancellable(args.job_id.clone(), async move {
        ops::ai_rewrite(&p, args).await
    })
    .await
}

#[tauri::command]
pub async fn ai_generate(posta: State<'_, Posta>, args: GenerateArgs) -> CmdResult<Vec<AiDraft>> {
    let p = posta.inner().clone();
    cancellable(args.job_id.clone(), async move {
        ops::ai_generate(&p, args).await
    })
    .await
}

#[tauri::command]
pub async fn ai_split(posta: State<'_, Posta>, args: SplitArgs) -> CmdResult<AiThread> {
    let p = posta.inner().clone();
    cancellable(
        args.job_id.clone(),
        async move { ops::ai_split(&p, args).await },
    )
    .await
}

/// Looks for model apps on this computer (only when asked: the AI
/// settings screen, "Check again").
#[tauri::command]
pub async fn detect_local_ai(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<LocalDetection> {
    let _ = args;
    ops::detect_local_ai(&posta).await
}

#[tauri::command]
pub async fn apple_ai_status(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<AppleStatus> {
    let _ = args;
    ops::apple_ai_status(&posta).await
}

/// The signed-in AI tools on this computer (Claude Code, Codex, Gemini
/// CLI), only when asked (the AI settings screen, Rescan).
#[tauri::command]
pub async fn detect_ai_tools(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<ToolDetection> {
    let _ = args;
    ops::detect_ai_tools(&posta).await
}

#[tauri::command]
pub async fn ai_cancel(args: CancelArgs) -> CmdResult<bool> {
    ops::ai_cancel(args)
}

#[tauri::command]
pub async fn ai_image(posta: State<'_, Posta>, args: ImageArgs) -> CmdResult<Media> {
    ops::ai_image(&posta, args).await
}
