//! Tauri commands that add Posta to Claude Code and Codex
//! (`posta_core::assistant_setup`). Same rules as `commands.rs`: one `args`
//! object each, the work in [`ops`].

use posta_core::ai_cli::CliTool;
use posta_core::assistant_setup::{AssistantSetup, SetupReport};
use posta_core::Posta;
use serde::Deserialize;
use tauri::State;

use crate::commands::{message, CmdResult, NoArgs};

#[derive(Debug, Clone, Deserialize)]
pub struct AddArgs {
    pub tool: CliTool,
    /// Also replace an entry named `posta` that isn't Posta's.
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoveArgs {
    pub tool: CliTool,
}

pub mod ops {
    use std::path::Path;

    use super::*;

    pub async fn status(p: &Posta, exe: &Path) -> CmdResult<SetupReport> {
        p.assistant_setup_status(exe).await.map_err(message)
    }
    pub async fn add(p: &Posta, exe: &Path, a: AddArgs) -> CmdResult<AssistantSetup> {
        p.assistant_setup_add(exe, a.tool, a.replace)
            .await
            .map_err(message)
    }
    pub async fn remove(p: &Posta, exe: &Path, a: RemoveArgs) -> CmdResult<AssistantSetup> {
        p.assistant_setup_remove(exe, a.tool).await.map_err(message)
    }
}

fn exe() -> CmdResult<std::path::PathBuf> {
    std::env::current_exe().map_err(|e| message(e.into()))
}

#[tauri::command]
pub async fn assistant_setup_status(
    posta: State<'_, Posta>,
    args: NoArgs,
) -> CmdResult<SetupReport> {
    let _ = args;
    ops::status(&posta, &exe()?).await
}

#[tauri::command]
pub async fn assistant_setup_add(
    posta: State<'_, Posta>,
    args: AddArgs,
) -> CmdResult<AssistantSetup> {
    ops::add(&posta, &exe()?, args).await
}

#[tauri::command]
pub async fn assistant_setup_remove(
    posta: State<'_, Posta>,
    args: RemoveArgs,
) -> CmdResult<AssistantSetup> {
    ops::remove(&posta, &exe()?, args).await
}
