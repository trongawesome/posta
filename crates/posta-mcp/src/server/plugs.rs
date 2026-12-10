//! Plug tools (Additions 0.16): a read-only view of like rules and of the
//! actions that follow posts, and saving a like rule, which needs the
//! user's yes (`confirm: true`) because it makes Posta post on its own
//! later. Nothing here sends anything now, and no text from a platform is
//! returned: only like counts and Posta's own sentences.

use posta_core::{PlugKind, PlugQuery, PlugRuleInput};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::tool;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::{PostaServer, ToolResult, core_message, json_result, tool_error};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListPlugsArgs {
    /// Only this channel's rules and actions.
    #[serde(default)]
    pub channel_id: Option<String>,
    /// Only this post's actions (planned ones included).
    #[serde(default)]
    pub post_id: Option<String>,
    /// Only actions still to happen.
    #[serde(default)]
    pub open_only: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SavePlugRuleArgs {
    pub channel_id: String,
    /// "repost" or "reply".
    pub action: String,
    /// Likes a post needs before Posta acts.
    pub likes: u32,
    /// The reply's text (plain text), for "reply".
    #[serde(default)]
    pub text: Option<String>,
    /// false saves it turned off. Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Required: true once the user said yes to Posta reposting or replying
    /// by itself.
    #[serde(default)]
    pub confirm: bool,
}

#[rmcp::tool_router(router = plugs_router, vis = "pub(super)")]
impl PostaServer {
    /// Plugs: per-channel rules that repost or reply once a post gets
    /// enough likes (checked up to 3 times, 6 hours apart, while Posta
    /// runs), and other accounts reposting or commenting on a post (chosen
    /// per post in the settings key "plugs"). Returns the platforms that
    /// offer them, the rules, and the actions with their state (planned,
    /// watching, waiting, sending, done, failed, unknown, ended, stopped,
    /// cancelled). "unknown" means Posta can't tell whether it went out and
    /// will not try again.
    #[tool(annotations(title = "List plugs", read_only_hint = true, open_world_hint = false))]
    async fn list_plugs(&self, Parameters(args): Parameters<ListPlugsArgs>) -> ToolResult {
        let rules = match self.posta.plug_rules(args.channel_id.as_deref()) {
            Ok(r) => r,
            Err(e) => return tool_error(core_message(&e)),
        };
        let actions = match (&args.post_id, args.open_only, &args.channel_id) {
            (Some(p), false, None) => self.posta.post_plugs(p).await,
            _ => self.posta.plug_activity(&PlugQuery {
                channel_id: args.channel_id.clone(),
                post_id: args.post_id.clone(),
                open_only: args.open_only,
                limit: Some(100),
            }),
        };
        let actions = match actions {
            Ok(a) => a,
            Err(e) => return tool_error(core_message(&e)),
        };
        json_result(&json!({
            "platforms": self.posta.plug_support(),
            "rules": rules,
            "actions": actions,
        }))
    }

    /// Creates or changes a channel's like rule ("repost" or "reply"; one
    /// per channel and action). Posts published from then on are checked
    /// while Posta runs, and Posta reposts or replies by itself, once per
    /// post. On X each check is a paid read. Show the user the rule and
    /// call with confirm: true only after they say yes.
    #[tool(annotations(
        title = "Save plug rule",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn save_plug_rule(&self, Parameters(args): Parameters<SavePlugRuleArgs>) -> ToolResult {
        let plug = match args.action.as_str() {
            "repost" => PlugKind::Repost,
            "reply" => PlugKind::Reply,
            other => {
                return tool_error(format!(
                    "action must be \"repost\" or \"reply\", not \"{other}\""
                ));
            }
        };
        if !args.confirm {
            return tool_error(
                "This makes Posta repost or reply on the user's account by itself later. Show the user the rule (channel, action, likes, text) and after they explicitly say yes call again with confirm: true.",
            );
        }
        match self
            .posta
            .save_plug_rule(PlugRuleInput {
                channel_id: args.channel_id,
                plug,
                likes: args.likes,
                text: args.text,
                enabled: args.enabled,
            })
            .await
        {
            Ok(r) => json_result(&r),
            Err(e) => tool_error(core_message(&e)),
        }
    }
}

pub(super) fn router() -> ToolRouter<PostaServer> {
    PostaServer::plugs_router()
}
