//! Tauri commands for AI writing (posta-core 0.10): settings, test, rewrite,
//! generate, split and images. Same rules as `commands.rs`: one `args`
//! object each, the work in [`ops`]. Keys go in and never come out.

use posta_core::{
    AiDraft, AiGenerate, AiImageRequest, AiRewrite, AiSettings, AiSettingsInput, AiSplit,
    AiTestResult, AiThread, ImageAiInput, Media, Posta,
};
use serde::Deserialize;
use tauri::State;

use crate::commands::{message, CmdResult, NoArgs};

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

#[derive(Debug, Clone, Deserialize)]
pub struct RewriteArgs {
    pub request: AiRewrite,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GenerateArgs {
    pub request: AiGenerate,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SplitArgs {
    pub request: AiSplit,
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
    ops::ai_rewrite(&posta, args).await
}

#[tauri::command]
pub async fn ai_generate(posta: State<'_, Posta>, args: GenerateArgs) -> CmdResult<Vec<AiDraft>> {
    ops::ai_generate(&posta, args).await
}

#[tauri::command]
pub async fn ai_split(posta: State<'_, Posta>, args: SplitArgs) -> CmdResult<AiThread> {
    ops::ai_split(&posta, args).await
}

#[tauri::command]
pub async fn ai_image(posta: State<'_, Posta>, args: ImageArgs) -> CmdResult<Media> {
    ops::ai_image(&posta, args).await
}
