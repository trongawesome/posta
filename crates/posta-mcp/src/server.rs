//! The MCP tools. Each tool is a thin wrapper over one `posta_core::Posta`
//! method: it parses the assistant's arguments, calls the core and returns
//! the result as JSON text. No business logic lives here.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use posta_core::{
    ChannelOverride, LateAction, NewPost, PostMode, PostPatch, PostStatus, Posta, ThreadItem,
};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData as McpError, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

type ToolResult = Result<CallToolResult, McpError>;

const INSTRUCTIONS: &str = "\
Posta is the user's local social media scheduler. These tools read and change the \
user's real posts and channels (connected social accounts).

Rules:
- Call list_channels to get channel ids, and list_providers to learn each platform's \
maximum post length and whether it supports threads and media. Write within those limits.
- Before scheduling or publishing anything, show the user the exact text, media, \
channels and time, and get an explicit yes. When unsure, create a draft (mode \"draft\"), \
which never publishes.
- Times are RFC 3339 in UTC, for example 2026-12-24T09:00:00Z. Convert the user's local \
time to UTC and tell them the time back in their own timezone.
- This server never publishes by itself. Scheduled posts are sent by the Posta desktop \
app or by `posta daemon`; scheduler_status tells you whether one is running.
- Before deleting a post, show the user which post (channel, time, text) and get a yes.";

fn json_result<T: Serialize>(value: &T) -> ToolResult {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| McpError::internal_error(format!("could not encode result: {e}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

/// A tool-level error: the assistant sees the message and can correct itself.
fn tool_error(message: impl std::fmt::Display) -> ToolResult {
    Ok(CallToolResult::error(vec![ContentBlock::text(format!(
        "Error: {message}"
    ))]))
}

fn parse_time(field: &str, s: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| {
            format!(
                "{field} must be an RFC 3339 time such as 2026-12-24T09:00:00Z (got {s:?}: {e})"
            )
        })
}

macro_rules! core {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(err) => return tool_error(err),
        }
    };
}

// ---------- tool arguments ----------

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModeArg {
    /// Save only; never published until changed. The safe default.
    Draft,
    /// Publish at `publishAt`.
    Schedule,
    /// Publish as soon as the Posta scheduler runs.
    Now,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverrideArg {
    /// Replacement text for this channel only.
    #[serde(default)]
    pub content: Option<String>,
    /// Provider-specific settings for this channel (JSON object).
    #[serde(default)]
    pub settings: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThreadItemArg {
    /// Text of this follow-up post.
    pub content: String,
    /// Media ids (from import_media or list_media) for this follow-up post.
    #[serde(default)]
    pub media_ids: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatePostArgs {
    /// Channel ids from list_channels. One post is created per channel; they share a groupId.
    pub channel_ids: Vec<String>,
    /// Text of the post.
    pub content: String,
    /// Optional per-channel overrides, keyed by channel id.
    #[serde(default)]
    pub per_channel: HashMap<String, OverrideArg>,
    /// Optional follow-up posts, published as a thread (replies) on platforms that support
    /// threads. Check supportsThreads in list_providers.
    #[serde(default)]
    pub thread: Vec<ThreadItemArg>,
    /// Media ids (from import_media or list_media) for the first post.
    #[serde(default)]
    pub media_ids: Vec<String>,
    /// "draft" (default), "schedule" or "now".
    #[serde(default)]
    pub mode: Option<ModeArg>,
    /// Publish time, RFC 3339 UTC (e.g. 2026-12-24T09:00:00Z). Required for mode "schedule".
    /// Optional for drafts (planned time).
    #[serde(default)]
    pub publish_at: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListPostsArgs {
    /// Start of the window, RFC 3339 UTC. Omit for no lower bound.
    #[serde(default)]
    pub from: Option<String>,
    /// End of the window, RFC 3339 UTC. Omit for no upper bound.
    #[serde(default)]
    pub to: Option<String>,
    /// Only posts with this status: draft, scheduled, publishing, published, failed, needs_review.
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IdArgs {
    /// Post id.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePostArgs {
    /// Post id.
    pub id: String,
    /// New text.
    #[serde(default)]
    pub content: Option<String>,
    /// New provider settings (JSON object); replaces the existing settings.
    #[serde(default)]
    pub settings: Option<Value>,
    /// Media ids; replaces all media on the post. An empty list removes all media.
    #[serde(default)]
    pub media_ids: Option<Vec<String>>,
    /// New publish time, RFC 3339 UTC.
    #[serde(default)]
    pub publish_at: Option<String>,
    /// "draft" (stop it from publishing) or "scheduled" (publish at publishAt).
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportMediaArgs {
    /// Absolute path of an image or video file on this computer.
    pub path: String,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LateActionArg {
    /// Publish it now.
    Send,
    /// Do not publish it; it goes back to draft.
    Skip,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResolveLateArgs {
    /// Post id from list_late_posts.
    pub id: String,
    /// "send" or "skip".
    pub action: LateActionArg,
}

// ---------- server ----------

#[derive(Clone)]
pub struct PostaServer {
    posta: Arc<Posta>,
    tool_router: ToolRouter<Self>,
}

impl PostaServer {
    pub fn new(posta: Posta) -> Self {
        Self {
            posta: Arc::new(posta),
            tool_router: Self::tool_router(),
        }
    }

    /// Scheduler state plus a plain-language note for the assistant.
    async fn scheduler_note(&self) -> Value {
        match self.posta.scheduler_status().await {
            Ok(s) => {
                let note = if s.running {
                    "A Posta scheduler (the app or `posta daemon`) is running; it checks for due posts about every 15 seconds."
                } else {
                    "No Posta scheduler is running, so nothing will be published until the \
                     user opens the Posta app or runs `posta daemon`. Tell the user."
                };
                json!({ "status": s, "note": note })
            }
            Err(e) => json!({ "error": e.to_string() }),
        }
    }
}

#[tool_router]
impl PostaServer {
    /// List the user's connected social media channels (accounts). Returns id, provider
    /// (platform id, matching list_providers), name, username, and whether the channel is
    /// disabled or needs reconnecting. Use these ids in create_post.
    #[tool(annotations(
        title = "List channels",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_channels(&self) -> ToolResult {
        json_result(&core!(self.posta.channels().await))
    }

    /// List the social platforms Posta supports, with each one's maxLength (maximum characters
    /// per post), supportsThreads and supportsMedia. Check these before writing a post so it
    /// fits the platform.
    #[tool(annotations(
        title = "List providers",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_providers(&self) -> ToolResult {
        json_result(&self.posta.providers().await)
    }

    /// Create a post on one or more channels. Modes: "draft" saves it without publishing
    /// (default; use it whenever you are unsure); "schedule" publishes at publishAt (RFC 3339
    /// UTC); "now" publishes as soon as possible. IMPORTANT: before using "schedule" or "now",
    /// show the user the exact text, media, channels and time and get their explicit
    /// confirmation. Keep content within the platform's maxLength (see list_providers). This
    /// server does not publish by itself: the result includes scheduler status, and if no
    /// scheduler is running, tell the user to open the Posta app or run `posta daemon`.
    #[tool(annotations(
        title = "Create post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn create_post(&self, Parameters(args): Parameters<CreatePostArgs>) -> ToolResult {
        if args.channel_ids.is_empty() {
            return tool_error("channelIds must list at least one channel id (see list_channels)");
        }
        let mode = args.mode.unwrap_or(ModeArg::Draft);
        let publish_at = match args.publish_at.as_deref() {
            Some(s) => Some(core!(parse_time("publishAt", s))),
            None => None,
        };
        if mode == ModeArg::Schedule && publish_at.is_none() {
            return tool_error("mode \"schedule\" needs publishAt (RFC 3339 UTC)");
        }
        let new_post = NewPost {
            channel_ids: args.channel_ids,
            content: args.content,
            per_channel: args
                .per_channel
                .into_iter()
                .map(|(id, o)| {
                    (
                        id,
                        ChannelOverride {
                            content: o.content,
                            settings: o.settings,
                        },
                    )
                })
                .collect(),
            thread: args
                .thread
                .into_iter()
                .map(|t| ThreadItem {
                    content: t.content,
                    media: t.media_ids,
                    ..Default::default()
                })
                .collect(),
            media: args.media_ids,
            publish_at,
            mode: match mode {
                ModeArg::Draft => PostMode::Draft,
                ModeArg::Schedule => PostMode::Schedule,
                ModeArg::Now => PostMode::Now,
            },
        };
        let posts = core!(self.posta.create_post(new_post).await);
        let mut out = json!({ "posts": posts });
        if mode != ModeArg::Draft {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }

    /// List posts in a time window, RFC 3339 UTC (a post's time is its publishAt, or its
    /// creation time for undated drafts), optionally filtered by status (draft, scheduled,
    /// publishing, published, failed, needs_review). Either bound may be omitted, but prefer a
    /// window, e.g. from now to 30 days ahead for "upcoming posts". Thread replies have a
    /// parentId.
    #[tool(annotations(title = "List posts", read_only_hint = true, open_world_hint = false))]
    async fn list_posts(&self, Parameters(args): Parameters<ListPostsArgs>) -> ToolResult {
        let from = match args.from.as_deref() {
            Some(s) => Some(core!(parse_time("from", s))),
            None => None,
        };
        let to = match args.to.as_deref() {
            Some(s) => Some(core!(parse_time("to", s))),
            None => None,
        };
        let status = match args.status.as_deref() {
            Some(s) => Some(core!(PostStatus::parse(s).ok_or_else(|| format!(
                "unknown status {s:?}; use draft, scheduled, publishing, published, failed or needs_review"
            )))),
            None => None,
        };
        json_result(&core!(self.posta.list_posts(from, to, status).await))
    }

    /// Get one post by id, with its status, publish time, media, error and published URL.
    #[tool(annotations(title = "Get post", read_only_hint = true, open_world_hint = false))]
    async fn get_post(&self, Parameters(args): Parameters<IdArgs>) -> ToolResult {
        json_result(&core!(self.posta.get_post(&args.id).await))
    }

    /// Change a post that has not been published: its text, settings, media (replaces all),
    /// publish time, or status ("draft" to stop it publishing, "scheduled" to publish at
    /// publishAt). Only the fields you pass change. Show the user the change and get a yes
    /// before scheduling.
    #[tool(annotations(
        title = "Update post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    async fn update_post(&self, Parameters(args): Parameters<UpdatePostArgs>) -> ToolResult {
        let publish_at = match args.publish_at.as_deref() {
            Some(s) => Some(core!(parse_time("publishAt", s))),
            None => None,
        };
        let status = match args.status.as_deref() {
            None => None,
            Some("draft") => Some(PostStatus::Draft),
            Some("scheduled") => Some(PostStatus::Scheduled),
            Some(other) => {
                return tool_error(format!(
                    "status can only be set to \"draft\" or \"scheduled\" (got {other:?})"
                ));
            }
        };
        let patch = PostPatch {
            content: args.content,
            settings: args.settings,
            media: args.media_ids,
            publish_at,
            status,
        };
        let post = core!(self.posta.update_post(&args.id, patch).await);
        let mut out = json!({ "post": post });
        if status == Some(PostStatus::Scheduled) {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }

    /// Delete a post (and the rest of its thread) from Posta. This cannot be undone. Deleting
    /// a published post only removes Posta's record; it stays live on the platform. A post
    /// that is being sent right now cannot be deleted. Show the user which post (channel, time,
    /// text) will be deleted and get confirmation first.
    #[tool(annotations(
        title = "Delete post",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn delete_post(&self, Parameters(args): Parameters<IdArgs>) -> ToolResult {
        core!(self.posta.delete_post(&args.id).await);
        json_result(&json!({ "deleted": args.id }))
    }

    /// Copy an image or video from an absolute path on this computer into Posta's media
    /// library. Returns the media item; pass its id in mediaIds of create_post or update_post.
    #[tool(annotations(
        title = "Import media",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    async fn import_media(&self, Parameters(args): Parameters<ImportMediaArgs>) -> ToolResult {
        let path = std::path::PathBuf::from(&args.path);
        if !path.is_absolute() {
            return tool_error(format!("path must be absolute (got {:?})", args.path));
        }
        json_result(&core!(self.posta.import_media(&path).await))
    }

    /// List the media library (images and videos already imported), newest first. Reuse these
    /// ids instead of importing the same file again.
    #[tool(annotations(title = "List media", read_only_hint = true, open_world_hint = false))]
    async fn list_media(&self) -> ToolResult {
        json_result(&core!(self.posta.list_media().await))
    }

    /// Whether a Posta scheduler (the desktop app or `posta daemon`) is running, when the next
    /// post is due, and how many posts are late. If none is running, scheduled posts will not
    /// go out: tell the user to open Posta or run `posta daemon`.
    #[tool(annotations(
        title = "Scheduler status",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn scheduler_status(&self) -> ToolResult {
        json_result(&self.scheduler_note().await)
    }

    /// List posts whose publish time passed while no scheduler was running and that are
    /// waiting for a decision. Ask the user, then call resolve_late_post for each.
    #[tool(annotations(
        title = "List late posts",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_late_posts(&self) -> ToolResult {
        json_result(&core!(self.posta.late_posts().await))
    }

    /// Decide what happens to a late post: "send" publishes it now, "skip" does not publish
    /// it. Ask the user first; sending publishes to their real account.
    #[tool(annotations(
        title = "Resolve late post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn resolve_late_post(&self, Parameters(args): Parameters<ResolveLateArgs>) -> ToolResult {
        let action = match args.action {
            LateActionArg::Send => LateAction::Send,
            LateActionArg::Skip => LateAction::Skip,
        };
        let result = core!(self.posta.resolve_late(&args.id, action).await);
        let mut out = json!({ "result": result });
        if matches!(args.action, LateActionArg::Send) {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PostaServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("posta", env!("CARGO_PKG_VERSION"))
                    .with_title("Posta social media scheduler"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}
