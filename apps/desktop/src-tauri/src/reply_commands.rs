//! Tauri commands for keyword replies to comments (additions 0.22). Same
//! rules as `commands.rs`: one `args` object each, the work in [`ops`].

use posta_core::{
    Posta, ReplyActivity, ReplyQuery, ReplyRelay, ReplyRule, ReplyRuleInput, ReplyRun, ReplyStatus,
    ReplySupport,
};
use serde::Deserialize;
use tauri::State;

use crate::commands::{message, CmdResult, IdArgs, NoArgs};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRulesArgs {
    #[serde(default)]
    pub channel_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveReplyRuleArgs {
    pub rule: ReplyRuleInput,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReplyActivityArgs {
    #[serde(default)]
    pub query: ReplyQuery,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyStatusArgs {
    pub channel_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetReplyRelayArgs {
    pub channel_id: String,
    pub on: bool,
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub fn reply_support(p: &Posta) -> ReplySupport {
        p.reply_support()
    }

    pub fn reply_rules(p: &Posta, a: ReplyRulesArgs) -> CmdResult<Vec<ReplyRule>> {
        p.reply_rules(a.channel_id.as_deref()).map_err(message)
    }

    pub async fn save_reply_rule(p: &Posta, a: SaveReplyRuleArgs) -> CmdResult<ReplyRule> {
        p.save_reply_rule(a.rule).await.map_err(message)
    }

    pub async fn remove_reply_rule(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.remove_reply_rule(&a.id).await.map_err(message)
    }

    pub async fn set_reply_relay(p: &Posta, a: SetReplyRelayArgs) -> CmdResult<ReplyRelay> {
        p.set_reply_relay(&a.channel_id, a.on)
            .await
            .map_err(message)
    }

    pub fn reply_activity(p: &Posta, a: ReplyActivityArgs) -> CmdResult<Vec<ReplyActivity>> {
        p.reply_activity(&a.query).map_err(message)
    }

    pub async fn reply_status(p: &Posta, a: ReplyStatusArgs) -> CmdResult<ReplyStatus> {
        p.reply_status(&a.channel_id).await.map_err(message)
    }

    pub async fn run_replies(p: &Posta) -> CmdResult<ReplyRun> {
        p.run_replies_once().await.map_err(message)
    }
}

#[tauri::command]
pub async fn reply_support(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<ReplySupport> {
    let _ = args;
    Ok(ops::reply_support(&posta))
}

#[tauri::command]
pub async fn reply_rules(
    posta: State<'_, Posta>,
    args: ReplyRulesArgs,
) -> CmdResult<Vec<ReplyRule>> {
    ops::reply_rules(&posta, args)
}

#[tauri::command]
pub async fn save_reply_rule(
    posta: State<'_, Posta>,
    args: SaveReplyRuleArgs,
) -> CmdResult<ReplyRule> {
    ops::save_reply_rule(&posta, args).await
}

#[tauri::command]
pub async fn remove_reply_rule(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::remove_reply_rule(&posta, args).await
}

#[tauri::command]
pub async fn set_reply_relay(
    posta: State<'_, Posta>,
    args: SetReplyRelayArgs,
) -> CmdResult<ReplyRelay> {
    ops::set_reply_relay(&posta, args).await
}

#[tauri::command]
pub async fn reply_activity(
    posta: State<'_, Posta>,
    args: ReplyActivityArgs,
) -> CmdResult<Vec<ReplyActivity>> {
    ops::reply_activity(&posta, args)
}

#[tauri::command]
pub async fn reply_status(
    posta: State<'_, Posta>,
    args: ReplyStatusArgs,
) -> CmdResult<ReplyStatus> {
    ops::reply_status(&posta, args).await
}

#[tauri::command]
pub async fn run_replies(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<ReplyRun> {
    let _ = args;
    ops::run_replies(&posta).await
}
