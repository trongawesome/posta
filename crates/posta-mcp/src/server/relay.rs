//! The relay: publishing while the computer is off (additions 0.19). The
//! assistant can explain the setup, read the status, run the health check,
//! and update or remove the relay after the user confirms. It never sees
//! the Cloudflare token or any platform sign-in: the user pastes the token
//! into the app (or `posta relay setup --token-from-stdin` in their own
//! terminal), and it stays in the OS keychain.

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::tool;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{PostaServer, ToolResult, core_message, json_result, tool_error};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RelayChangeArgs {
    /// Optional. Has no effect on its own: a confirmationToken is what lets the call
    /// through.
    #[serde(default, skip_serializing)]
    #[allow(dead_code)]
    pub confirm: bool,
    /// The confirmationToken from this exact call's refusal (same tool, same arguments).
    /// Pass it only after showing the user what will happen and the user agreed. Works
    /// once, for 5 minutes.
    #[serde(default, skip_serializing)]
    pub confirmation_token: Option<String>,
}

const SET_UP_HERE: &str = "The user sets it up themselves, so that the Cloudflare token never passes through you: in the Posta app, Settings → Computer off (paste the token, choose Set up relay), or in their own terminal with `posta relay setup --token-from-stdin`. Never ask the user to paste the token into this chat.";

#[rmcp::tool_router(router = relay_router, vis = "pub(super)")]
impl PostaServer {
    /// The relay (publishing while the user's computer is off): whether one
    /// is set up, its version and whether an update is available, the last
    /// time Posta reached it, how many posts it holds, the next one, the
    /// last problem, and about how much of Cloudflare's free plan it uses.
    /// Reads only what Posta last saw (no network).
    #[tool(annotations(
        title = "Relay status",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn relay_status(&self) -> ToolResult {
        match self.posta.relay_status().await {
            Ok(s) => json_result(&json!({
                "status": s,
                "note": if s.set_up { "" } else { SET_UP_HERE },
            })),
            Err(e) => tool_error(core_message(&e)),
        }
    }

    /// How to set up the relay, to coach the user through it: what it is
    /// (in their own Cloudflare account, free plan), the privacy
    /// explanation, the numbered steps, the Cloudflare page that creates a
    /// token with exactly the permissions Posta needs, and which post kinds
    /// it can send. Read only.
    #[tool(annotations(
        title = "Relay setup guide",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn relay_setup_guide(&self) -> ToolResult {
        json_result(&json!({
            "guide": posta_core::relay::setup_guide(),
            "whoSetsItUp": SET_UP_HERE,
            "relayable": "X: text posts and threads. Bluesky: text posts and threads (links and hashtags; no mentions). Mastodon: threads (single posts are held by Mastodon itself). Facebook: held by Facebook. Posts with pictures or video, recurring posts, and other platforms stay on the user's computer; each post says why.",
        }))
    }

    /// Health check: reaches the relay, runs its self-test (a plan that
    /// sends nothing), and brings finished results home. Sends nothing to
    /// any platform.
    #[tool(annotations(
        title = "Check relay",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    async fn relay_check(&self) -> ToolResult {
        match self.posta.relay_check().await {
            Ok(c) => json_result(&c),
            Err(e) => tool_error(core_message(&e)),
        }
    }

    /// Deploys the relay version this Posta carries to the user's
    /// Cloudflare account (same keys, the posts it holds stay), then tests
    /// it. Needs the user's confirmation.
    #[tool(annotations(
        title = "Update relay",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    async fn relay_update(&self, Parameters(args): Parameters<RelayChangeArgs>) -> ToolResult {
        if let Some(refusal) = self.confirmation(
            "relay_update",
            &args,
            args.confirmation_token.as_deref(),
            Some("it deploys a new version of the relay to the user's Cloudflare account".into()),
        ) {
            return refusal;
        }
        match self.posta.relay_update().await {
            Ok(s) => json_result(&s),
            Err(e) => tool_error(core_message(&e)),
        }
    }

    /// Removes the relay: takes back every post it holds (they are then
    /// sent from the user's computer), then deletes the relay and all it
    /// stored from the user's Cloudflare account. Refused while the relay
    /// is sending a post, or when it can't be reached. Needs the user's
    /// confirmation.
    #[tool(annotations(
        title = "Remove relay",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn relay_remove(&self, Parameters(args): Parameters<RelayChangeArgs>) -> ToolResult {
        let held = self
            .posta
            .relay_status()
            .await
            .map(|s| s.posts_held)
            .unwrap_or(0);
        if let Some(refusal) = self.confirmation(
            "relay_remove",
            &args,
            args.confirmation_token.as_deref(),
            Some(format!(
                "it deletes the relay from the user's Cloudflare account; the {held} post(s) it holds come back and need the computer on at their time"
            )),
        ) {
            return refusal;
        }
        match self.posta.relay_remove().await {
            Ok(()) => json_result(&json!({ "removed": true })),
            Err(e) => tool_error(core_message(&e)),
        }
    }

    /// "Forget this relay": the way out when the relay can't be reached any
    /// more (deleted in Cloudflare's dashboard, key revoked, account lost).
    /// Posta tries the normal removal first; if that fails it stops talking
    /// to the relay and takes every held post and comment-reply channel
    /// back WITHOUT the relay confirming. If the relay is in fact still
    /// running, it may still send what it holds and a post could go out
    /// twice: posts whose time has passed or is within the next hour come
    /// back needing review, later ones are scheduled on the computer again.
    /// Offer it only after `relay_remove` failed, or when the user insists.
    /// Always needs the user's confirmation.
    #[tool(annotations(
        title = "Forget relay",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn relay_forget(&self, Parameters(args): Parameters<RelayChangeArgs>) -> ToolResult {
        let held = self
            .posta
            .relay_status()
            .await
            .map(|s| s.posts_held)
            .unwrap_or(0);
        if let Some(refusal) = self.confirmation(
            "relay_forget",
            &args,
            args.confirmation_token.as_deref(),
            Some(format!(
                "Posta stops talking to the relay and takes the {held} post(s) and the comment-reply channels it holds back WITHOUT the relay confirming; if the relay is still running it may still send them, so a post could go out twice (posts due within the hour or already due come back needing review)"
            )),
        ) {
            return refusal;
        }
        match self.posta.relay_forget().await {
            Ok(f) => json_result(&f),
            Err(e) => tool_error(core_message(&e)),
        }
    }
}

pub(super) fn router() -> ToolRouter<PostaServer> {
    PostaServer::relay_router()
}
