//! Tauri commands for plugs (additions 0.16): like rules per channel and the
//! actions that follow a post. Same rules as `commands.rs`: one `args`
//! object each, the work in [`ops`].

use posta_core::{PlatformPlugs, PlugActivity, PlugQuery, PlugRule, PlugRuleInput, Posta};
use serde::Deserialize;
use tauri::State;

use crate::commands::{message, CmdResult, IdArgs, NoArgs};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugRulesArgs {
    #[serde(default)]
    pub channel_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SavePlugRuleArgs {
    pub rule: PlugRuleInput,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlugActivityArgs {
    #[serde(default)]
    pub query: PlugQuery,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostPlugsArgs {
    pub post_id: String,
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub fn plug_support(p: &Posta) -> Vec<PlatformPlugs> {
        p.plug_support()
    }

    pub fn plug_rules(p: &Posta, a: PlugRulesArgs) -> CmdResult<Vec<PlugRule>> {
        p.plug_rules(a.channel_id.as_deref()).map_err(message)
    }

    pub async fn save_plug_rule(p: &Posta, a: SavePlugRuleArgs) -> CmdResult<PlugRule> {
        p.save_plug_rule(a.rule).await.map_err(message)
    }

    pub fn remove_plug_rule(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.remove_plug_rule(&a.id).map_err(message)
    }

    pub fn plug_activity(p: &Posta, a: PlugActivityArgs) -> CmdResult<Vec<PlugActivity>> {
        p.plug_activity(&a.query).map_err(message)
    }

    pub async fn post_plugs(p: &Posta, a: PostPlugsArgs) -> CmdResult<Vec<PlugActivity>> {
        p.post_plugs(&a.post_id).await.map_err(message)
    }

    pub fn cancel_plug(p: &Posta, a: IdArgs) -> CmdResult<PlugActivity> {
        p.cancel_plug(&a.id).map_err(message)
    }
}

#[tauri::command]
pub async fn plug_support(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<PlatformPlugs>> {
    let _ = args;
    Ok(ops::plug_support(&posta))
}

#[tauri::command]
pub async fn plug_rules(posta: State<'_, Posta>, args: PlugRulesArgs) -> CmdResult<Vec<PlugRule>> {
    ops::plug_rules(&posta, args)
}

#[tauri::command]
pub async fn save_plug_rule(
    posta: State<'_, Posta>,
    args: SavePlugRuleArgs,
) -> CmdResult<PlugRule> {
    ops::save_plug_rule(&posta, args).await
}

#[tauri::command]
pub async fn remove_plug_rule(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::remove_plug_rule(&posta, args)
}

#[tauri::command]
pub async fn plug_activity(
    posta: State<'_, Posta>,
    args: PlugActivityArgs,
) -> CmdResult<Vec<PlugActivity>> {
    ops::plug_activity(&posta, args)
}

#[tauri::command]
pub async fn post_plugs(
    posta: State<'_, Posta>,
    args: PostPlugsArgs,
) -> CmdResult<Vec<PlugActivity>> {
    ops::post_plugs(&posta, args).await
}

#[tauri::command]
pub async fn cancel_plug(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<PlugActivity> {
    ops::cancel_plug(&posta, args)
}
