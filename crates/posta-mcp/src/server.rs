//! The MCP tools. Each tool parses the assistant's arguments, calls
//! `posta_core::Posta` and returns a small JSON view. Rules about posts
//! (validation, where a post is sent from, scheduling) live in the core;
//! this layer adds argument checks, safety confirmations and wording for a
//! model.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use posta_core::confirm::{self, Confirmations, PostEdit};
use posta_core::{
    Channel, ChannelOverride, CopyKind, CopyPost, LateAction, NewPost, PostMode, PostPatch,
    PostQuery, PostStatus, Posta, ProviderInfo, Repeat, SeriesPatch, ThreadItem,
};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData as McpError, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{time, view};

type ToolResult = Result<CallToolResult, McpError>;

const INSTRUCTIONS: &str = "\
Posta is the user's local social media scheduler. These tools read and change the \
user's real posts on their connected social accounts (channels).

How to work:
- Start with list_channels: it returns channel ids, each platform's rules (maximum \
length and how it counts characters, media and thread support, per-post settings) and \
the current time in the user's timezone.
- Write within the platform's limits, then call validate_post to get every problem per \
channel before saving. create_post checks again.
- Times are ISO 8601 with an explicit offset, e.g. 2026-12-24T09:00:00+01:00 or \
2026-12-24T08:00:00Z. A time without an offset is rejected. When the user says a local \
time, use the timezone list_channels reports unless they name another, and tell them the \
time back in their own timezone.
- Before scheduling, show the user the exact text, media, channels and time. When unsure, \
save a draft (mode \"draft\"), which never publishes.
- A call that publishes now or within 15 minutes, changes a post about to go out, sends \
again a failed, needs_review or late post, deletes anything, or creates or changes something \
that posts by itself (a recurring post, a plug rule, a comment reply rule) is refused the first time with a \
confirmationToken and nothing is done. Show the user exactly what will happen; only after \
they agree, call again with the same arguments plus that confirmationToken (once, within 5 \
minutes). This cannot prove the user agreed: it makes the step a second, deliberate call. \
Never pass a token the user has not agreed to.
- This server never publishes by itself: the Posta desktop app or `posta daemon` sends \
scheduled posts. Results say when neither is running; tell the user.
- Connecting accounts, platform sign-in and storage bucket setup happen only in the Posta \
app. If something needs them, tell the user to do it there.
- This server works in one Posta workspace (list_workspaces shows which). Channels and \
posts of other workspaces are not visible here.";

fn json_result<T: Serialize>(value: &T) -> ToolResult {
    let text = serde_json::to_string(value)
        .map_err(|e| McpError::internal_error(format!("could not encode result: {e}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

/// A tool-level error: the assistant sees the sentence and can correct itself.
fn tool_error(message: impl std::fmt::Display) -> ToolResult {
    Ok(CallToolResult::error(vec![ContentBlock::text(
        message.to_string(),
    )]))
}

/// A core error as a sentence, with what to do about it where that helps.
fn core_message(e: &posta_core::Error) -> String {
    let msg = e.to_string();
    let hint = match e.code() {
        "not_found" => " Call list_channels or list_posts for current ids.",
        "media_host_required" => {
            " The user has to connect a storage bucket in the Posta app (Settings); this server can't set it up."
        }
        "keychain" => " The Posta app may need to be opened once to unlock the keychain.",
        c if c.starts_with("provider_") => {
            " If the channel's sign-in expired, the user must reconnect it in the Posta app."
        }
        _ => "",
    };
    format!("{msg}{hint}")
}

macro_rules! core {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(err) => return tool_error(core_message(&err)),
        }
    };
}

macro_rules! check {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(msg) => return tool_error(msg),
        }
    };
}

mod automation;
mod plugs;
mod relay;
mod replies;
mod terminal_command;
mod workspaces;

fn opt_time(field: &str, s: Option<&str>) -> Result<Option<DateTime<Utc>>, String> {
    s.map(|s| time::parse(field, s)).transpose()
}

const TIME_RULE: &str = "ISO 8601 with an explicit offset, e.g. 2026-12-24T09:00:00+01:00 or 2026-12-24T08:00:00Z; times without an offset are rejected";

// ---------- tool arguments ----------

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModeArg {
    /// Save only; never published until changed. The safe choice when unsure.
    Draft,
    /// Publish at publishAt.
    Schedule,
    /// Publish as soon as the Posta scheduler runs. Needs confirmation (a confirmationToken).
    Now,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverrideArg {
    /// Text for this channel instead of the shared content.
    #[serde(default)]
    pub content: Option<String>,
    /// This platform's per-post settings as {key: value}; the keys, types, choices and
    /// required ones are in list_channels (platforms.<platform>.settings).
    #[serde(default)]
    pub settings: Option<serde_json::Map<String, Value>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThreadItemArg {
    /// Text of this reply.
    pub content: String,
    /// Media ids (from import_media or list_media) for this reply.
    #[serde(default)]
    pub media_ids: Vec<String>,
    /// Minutes to wait after the previous post in the thread is published (default 0).
    #[serde(default)]
    #[schemars(range(min = 0, max = 10080))]
    pub delay_minutes: Option<u32>,
}

/// The post itself, shared by validate_post and create_post.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftArgs {
    /// Channel ids from list_channels. One post per channel is created; they share a groupId.
    pub channel_ids: Vec<String>,
    /// Text of the post (plain text). Used for every channel without its own perChannel content.
    pub content: String,
    /// Per-channel text and settings, keyed by channel id (each key must be in channelIds).
    #[serde(default)]
    pub per_channel: HashMap<String, OverrideArg>,
    /// Replies posted after the first post as a thread, in order. Only for platforms with
    /// supportsThreads.
    #[serde(default)]
    pub thread: Vec<ThreadItemArg>,
    /// Media ids (from import_media or list_media) for the first post.
    #[serde(default)]
    pub media_ids: Vec<String>,
    /// When to publish: ISO 8601 with an explicit offset, e.g. 2026-12-24T09:00:00+01:00 or
    /// 2026-12-24T08:00:00Z. Times without an offset are rejected. Required for mode
    /// "schedule"; optional for drafts (planned time).
    #[serde(default)]
    pub publish_at: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatePostArgs {
    #[serde(flatten)]
    pub post: DraftArgs,
    /// "draft" saves without publishing; "schedule" publishes at publishAt; "now" publishes
    /// immediately and needs confirmation.
    pub mode: ModeArg,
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
    /// Repeat the post (mode "schedule" only; publishAt is the first time). Each time
    /// becomes its own post; only the next one is created ahead of time.
    #[serde(default)]
    pub repeat: Option<RepeatArg>,
    /// Tag names for the post (created if new).
    #[serde(default)]
    pub tags: Vec<String>,
}

/// How a recurring post repeats. Times keep the first post's time of day (local time).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RepeatArg {
    /// Every `every` days (1 daily, 7 weekly, 14 every two weeks).
    Days {
        #[schemars(range(min = 1, max = 365))]
        every: u32,
    },
    /// On these days of the week: 0 = Monday ... 6 = Sunday.
    Weekly { weekdays: Vec<u8> },
    /// The same day each month (the last day for shorter months).
    Monthly,
}

impl From<RepeatArg> for Repeat {
    fn from(r: RepeatArg) -> Self {
        match r {
            RepeatArg::Days { every } => Repeat::Days { every },
            RepeatArg::Weekly { weekdays } => Repeat::Weekly { weekdays },
            RepeatArg::Monthly => Repeat::Monthly,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRecurringArgs {
    /// Recurring post id (recurringPostId on a post, or from list_recurring_posts).
    pub id: String,
    /// New text for the upcoming posts.
    #[serde(default)]
    pub content: Option<String>,
    /// New rule.
    #[serde(default)]
    pub repeat: Option<RepeatArg>,
    /// New tags (replaces them).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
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

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StopRecurringArgs {
    /// Recurring post id.
    pub id: String,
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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CopyPostArgs {
    /// Post id to copy.
    pub id: String,
    /// true: publish a sent, failed or needs_review post again. false (default): duplicate any post.
    #[serde(default)]
    pub republish: bool,
    /// Copy it on every channel of its group, not only this post's channel.
    #[serde(default)]
    pub all_channels: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetTagsArgs {
    /// Post id (tags apply to the post on every channel of its group).
    pub id: String,
    /// The complete new list of tag names; [] removes them all.
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StatusArg {
    Draft,
    Scheduled,
    Publishing,
    Published,
    Failed,
    NeedsReview,
}

impl From<StatusArg> for PostStatus {
    fn from(s: StatusArg) -> Self {
        match s {
            StatusArg::Draft => PostStatus::Draft,
            StatusArg::Scheduled => PostStatus::Scheduled,
            StatusArg::Publishing => PostStatus::Publishing,
            StatusArg::Published => PostStatus::Published,
            StatusArg::Failed => PostStatus::Failed,
            StatusArg::NeedsReview => PostStatus::NeedsReview,
        }
    }
}

fn default_limit() -> usize {
    25
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListPostsArgs {
    /// Start of the window (a post's time is its publishAt, or its creation time for undated
    /// drafts). ISO 8601 with an explicit offset. Omit for no lower bound.
    #[serde(default)]
    pub from: Option<String>,
    /// End of the window, same format. Omit for no upper bound.
    #[serde(default)]
    pub to: Option<String>,
    /// Only posts with this status.
    #[serde(default)]
    pub status: Option<StatusArg>,
    /// Only posts on this channel.
    #[serde(default)]
    pub channel_id: Option<String>,
    /// Only posts with this tag (name, case ignored).
    #[serde(default)]
    pub tag: Option<String>,
    /// Words to find, case ignored: each must be in the post's text (or a reply's), its
    /// channel's name or one of its tags. Omit the window to search every post.
    #[serde(default)]
    pub search: Option<String>,
    /// Include thread replies as separate items (default false: each first post shows a
    /// replies count instead).
    #[serde(default)]
    pub include_replies: bool,
    /// Most posts to return (1-100, default 25).
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 100))]
    pub limit: usize,
    /// Skip this many posts (use nextOffset from the previous page).
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PostIdArgs {
    /// Post id (from list_posts or create_post).
    pub id: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NewStatusArg {
    /// Stop it from publishing; it stays saved.
    Draft,
    /// Publish at publishAt. Also retries a failed or needs_review post.
    Scheduled,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePostArgs {
    /// Post id.
    pub id: String,
    /// New text.
    #[serde(default)]
    pub content: Option<String>,
    /// New per-post settings as {key: value}; replaces all existing settings.
    #[serde(default)]
    pub settings: Option<serde_json::Map<String, Value>>,
    /// Media ids; replaces all media on the post. An empty list removes all media.
    #[serde(default)]
    pub media_ids: Option<Vec<String>>,
    /// New publish time (reschedule): ISO 8601 with an explicit offset, e.g.
    /// 2026-12-24T09:00:00+01:00. Times without an offset are rejected.
    #[serde(default)]
    pub publish_at: Option<String>,
    /// "draft" stops it from publishing; "scheduled" publishes it at publishAt.
    #[serde(default)]
    pub status: Option<NewStatusArg>,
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
    /// The complete new list of thread replies after this first post, in order. Replies
    /// with an id (from get_post's thread) are kept and edited; replies without an id are
    /// added; replies left out are deleted; [] removes them all. Omit to leave the thread
    /// as it is. Only for the first post of a thread.
    #[serde(default)]
    pub thread: Option<Vec<ThreadEditArg>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEditArg {
    /// Id of an existing reply of this thread; omit for a new reply.
    #[serde(default)]
    pub id: Option<String>,
    /// Text of this reply.
    pub content: String,
    /// Media ids (from import_media or list_media) for this reply.
    #[serde(default)]
    pub media_ids: Vec<String>,
    /// Minutes to wait after the previous post in the thread is published (default 0).
    #[serde(default)]
    #[schemars(range(min = 0, max = 10080))]
    pub delay_minutes: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeletePostArgs {
    /// Post id.
    pub id: String,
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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportMediaArgs {
    /// Absolute path of an image or video file on this computer (~ is allowed).
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MediaDetailsArgs {
    /// Media id (from import_media or list_media).
    pub id: String,
    /// Description for people who can't see it; "" removes it.
    #[serde(default)]
    pub alt: Option<String>,
    /// For a video: the media id of a JPEG or PNG to use as its cover.
    #[serde(default)]
    pub cover_media_id: Option<String>,
    /// For a video: the moment to use as its cover, in seconds from the start.
    #[serde(default)]
    #[schemars(range(min = 0, max = 86400))]
    pub cover_at_seconds: Option<f64>,
    /// For a video: remove the chosen cover.
    #[serde(default)]
    pub remove_cover: bool,
}

fn default_media_limit() -> usize {
    20
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListMediaArgs {
    /// Words to find in the file name or alt text, case ignored (each must match).
    #[serde(default)]
    pub search: Option<String>,
    /// Most items to return (1-100, default 20), newest first.
    #[serde(default = "default_media_limit")]
    #[schemars(range(min = 1, max = 100))]
    pub limit: usize,
    /// Skip this many items (use nextOffset from the previous page).
    #[serde(default)]
    pub offset: usize,
}

fn default_attention_limit() -> usize {
    10
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttentionArgs {
    /// Most posts to return per group (late, failed, needs_review); 1-50, default 10.
    #[serde(default = "default_attention_limit")]
    #[schemars(range(min = 1, max = 50))]
    pub limit: usize,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FindPlatformPostsArgs {
    /// Post id (a needs_review post, or one the user published by hand).
    pub id: String,
    /// Most posts to list, 1-100; default 20.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Read again even if a listing from the last 15 minutes is kept.
    #[serde(default)]
    pub refresh: bool,
    /// The confirmationToken from this exact call's refusal (only on platforms that
    /// charge for reads, such as X). Pass it only after the user agreed to the cost.
    #[serde(default, skip_serializing)]
    pub confirmation_token: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkPlatformPostArgs {
    /// Post id.
    pub id: String,
    /// The platform post's id from find_platform_posts (posts[].id).
    pub remote_id: String,
    /// The confirmationToken from this exact call's refusal (same tool, same arguments).
    /// Pass it only after showing the user which platform post it is and the user agreed.
    /// Works once, for 5 minutes.
    #[serde(default, skip_serializing)]
    pub confirmation_token: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MarkNotSentArgs {
    /// Post id of a needs_review post.
    pub id: String,
    /// "draft" keeps it unsent; "scheduled" sends it again at publishAt.
    pub status: NewStatusArg,
    /// With status "scheduled": when to send it again (the time rule of create_post).
    #[serde(default)]
    pub publish_at: Option<String>,
    /// The confirmationToken from this exact call's refusal (same tool, same arguments).
    #[serde(default, skip_serializing)]
    pub confirmation_token: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EditLivePostArgs {
    /// Post id of a published post.
    pub id: String,
    /// The new text (HTML or plain text, as in create_post).
    pub content: String,
    /// The confirmationToken from this exact call's refusal (same tool, same arguments).
    /// Pass it only after showing the user the new text and the user agreed. Works once,
    /// for 5 minutes.
    #[serde(default, skip_serializing)]
    pub confirmation_token: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LateActionArg {
    /// Publish it now. Needs confirmation (a confirmationToken).
    Send,
    /// Do not publish it; it and the rest of its thread go back to draft.
    Skip,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResolveLateArgs {
    /// Post id from list_posts_needing_attention (late).
    pub id: String,
    /// "send" publishes now; "skip" turns it back into a draft. Both need confirmation.
    pub action: LateActionArg,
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

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingOptionsArgs {
    /// Channel id from list_channels.
    pub channel_id: String,
    /// The setting's key (from list_channels, platforms.<platform>.settings).
    pub key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchMentionsArgs {
    /// Channel id from list_channels. Its platform is searched.
    pub channel_id: String,
    /// A name or handle, at least 2 characters. On X it must be the exact username.
    pub query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChannelAnalyticsArgs {
    /// Channel id from list_channels.
    pub channel_id: String,
    /// The period in days, ending today. One of the platform's analyticsDays from
    /// list_platforms (Facebook: 7, 30 or 90; Instagram and TikTok: 7 or 30). Default 7.
    #[serde(default)]
    pub days: Option<u32>,
    /// Ask the platform again instead of using an answer from the last hour.
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PostAnalyticsArgs {
    /// Post id (from list_posts). Only published posts have statistics.
    pub id: String,
    /// Ask the platform again instead of using an answer from the last hour.
    #[serde(default)]
    pub refresh: bool,
}

// ---------- channel organization (posta-core 0.5) ----------

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FindSlotArgs {
    /// Channel ids from list_channels. Leave out or empty for every channel that is turned on.
    #[serde(default)]
    pub channel_ids: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetTimeSlotsArgs {
    /// Channel id from list_channels.
    pub channel_id: String,
    /// Preferred posting times as "HH:MM" in the user's timezone (the one list_channels
    /// reports), such as ["09:00", "17:30"]. An empty list removes every slot; null goes back
    /// to the defaults (02:00, 06:40, 11:40).
    pub times: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameChannelArgs {
    /// Channel id from list_channels.
    pub channel_id: String,
    /// The name Posta shows for the channel. null or "" goes back to the platform's name.
    /// The platform account itself is not renamed.
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetChannelGroupArgs {
    /// Channel id from list_channels.
    pub channel_id: String,
    /// The customer group's name (a client or brand). A new name makes a new group; an
    /// existing name (any case) reuses it. null or "" takes the channel out of its group.
    pub group: Option<String>,
}

// ---------- server ----------

#[derive(Clone)]
pub struct PostaServer {
    posta: Arc<Posta>,
    tool_router: ToolRouter<Self>,
    /// Confirmation tokens handed out (see `posta_core::confirm`).
    confirmations: Arc<Confirmations>,
    /// Where import_media may read files from.
    imports: Arc<ImportRules>,
}

/// Folders import_media may read from: the user's home folder, except
/// folders whose name starts with a dot and Posta's own data folder, plus
/// the folders given with `--allow-import-from`.
#[derive(Debug, Clone, Default)]
pub struct ImportRules {
    /// The home folder (resolved), if known.
    pub home: Option<std::path::PathBuf>,
    /// Folders never read: Posta's data (resolved).
    pub excluded: Vec<std::path::PathBuf>,
    /// `--allow-import-from` folders (resolved).
    pub allowed: Vec<std::path::PathBuf>,
}

impl ImportRules {
    /// The rules for this computer: `$HOME`, and Posta's data root and the
    /// served workspace's folder excluded.
    pub fn for_data_dir(data_dir: &std::path::Path, allowed: Vec<std::path::PathBuf>) -> Self {
        let real =
            |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        Self {
            home: std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| real(std::path::Path::new(&h))),
            excluded: vec![
                real(posta_core::Workspaces::from_env().root()),
                real(data_dir),
            ],
            allowed: allowed.iter().map(|p| real(p)).collect(),
        }
    }

    /// The resolved path of `path` if import_media may read it, else the
    /// sentence saying why not.
    pub fn check(&self, path: &std::path::Path) -> Result<std::path::PathBuf, String> {
        let real = std::fs::canonicalize(path)
            .map_err(|_| format!("There is no file at {}. Check the path.", path.display()))?;
        if self.allowed.iter().any(|d| real.starts_with(d)) {
            return Ok(real);
        }
        let how = "To import from elsewhere, the user can start posta-mcp with --allow-import-from <folder>.";
        let Some(home) = &self.home else {
            return Err(format!(
                "import_media reads only from folders the user allowed. {how}"
            ));
        };
        let Ok(rest) = real.strip_prefix(home) else {
            return Err(format!(
                "{} is outside the user's home folder, so import_media won't read it. {how}",
                path.display()
            ));
        };
        if rest
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
        {
            return Err(format!(
                "{} is in a hidden folder (or is a hidden file), so import_media won't read it. {how}",
                path.display()
            ));
        }
        if self.excluded.iter().any(|d| real.starts_with(d)) {
            return Err(format!(
                "{} is inside Posta's own data folder, so import_media won't read it. Use list_media for files already imported.",
                path.display()
            ));
        }
        Ok(real)
    }
}

/// Channels and platform descriptions, loaded once per call.
struct Lookup {
    channels: HashMap<String, Channel>,
    order: Vec<String>,
    platforms: HashMap<String, ProviderInfo>,
}

impl Lookup {
    fn info(&self, channel_id: &str) -> Option<&ProviderInfo> {
        self.channels
            .get(channel_id)
            .and_then(|c| self.platforms.get(&c.provider))
    }

    fn unknown_channel(&self, id: &str) -> String {
        let known: Vec<String> = self
            .order
            .iter()
            .take(10)
            .map(|id| format!("{id} = {}", view::channel_label(&self.channels[id])))
            .collect();
        format!(
            "There is no channel with id {id:?}. Use an id from list_channels: {}.",
            known.join("; ")
        )
    }
}

const NO_CHANNELS: &str = "No channels are connected yet. Ask the user to connect a social account in the Posta app (Channels, then Connect); accounts can't be connected through this server.";

impl PostaServer {
    pub fn new(posta: Posta, imports: ImportRules) -> Self {
        Self {
            posta: Arc::new(posta),
            tool_router: Self::tool_router()
                + automation::router()
                + workspaces::router()
                + plugs::router()
                + replies::router()
                + relay::router()
                + terminal_command::router(),
            confirmations: Arc::new(Confirmations::default()),
            imports: Arc::new(imports),
        }
    }

    /// The one confirmation gate for every tool (the rule itself is in
    /// `posta_core::confirm`). `reason`: why this call needs confirming, or
    /// `None`. With a token issued for exactly this tool and these
    /// arguments, the call goes ahead (`None` is returned) and the token is
    /// used up. Otherwise the refusal to return, with a new token.
    fn confirmation(
        &self,
        tool: &str,
        args: &impl Serialize,
        token: Option<&str>,
        reason: Option<String>,
    ) -> Option<ToolResult> {
        let reason = reason?;
        let value = serde_json::to_value(args).unwrap_or(Value::Null);
        if let Some(t) = token
            && self.confirmations.redeem(t, tool, &value)
        {
            return None;
        }
        let fresh = self.confirmations.issue(tool, &value);
        let again = if token.is_some() {
            "The confirmationToken given does not fit this call (another tool or other arguments, already used, or older than 5 minutes), so here is a new one. "
        } else {
            ""
        };
        let text = format!(
            "{again}Nothing was done: this needs the user's confirmation because {reason}. Show the user exactly what will happen, and only after they agree call {tool} again with the same arguments plus \"confirmationToken\": \"{fresh}\" (it works once, for 5 minutes). If they don't agree, don't call again."
        );
        let mut r = CallToolResult::error(vec![ContentBlock::text(text)]);
        r.structured_content = Some(json!({
            "confirmationToken": fresh,
            "expiresInSeconds": posta_core::confirm::TOKEN_TTL.as_secs(),
            "tool": tool,
            "reason": reason,
        }));
        Some(Ok(r))
    }

    async fn lookup(&self) -> posta_core::Result<Lookup> {
        let list = self.posta.channels().await?;
        let platforms = self
            .posta
            .providers()
            .await
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        Ok(Lookup {
            order: list.iter().map(|c| c.id.clone()).collect(),
            channels: list.into_iter().map(|c| (c.id.clone(), c)).collect(),
            platforms,
        })
    }

    async fn bucket_ready(&self) -> bool {
        matches!(self.posta.media_bucket().await, Ok(Some(_)))
    }

    /// Scheduler state plus a plain-language note for the assistant.
    async fn scheduler_note(&self) -> Value {
        match self.posta.scheduler_status().await {
            Ok(s) => {
                let note = if s.running {
                    "A Posta scheduler (the app or `posta daemon`) is running; it sends due posts within about 15 seconds."
                } else {
                    "No Posta scheduler is running right now, so posts sent from this computer go out only once the user opens the Posta app or runs `posta daemon`. Tell the user."
                };
                let mut v =
                    json!({ "running": s.running, "lateCount": s.late_count, "note": note });
                if let Some(at) = s.next_post_at {
                    v["nextPostAt"] = json!(time::utc(at));
                    v["nextPostAtLocal"] = json!(time::local(at));
                }
                v
            }
            Err(e) => json!({ "error": core_message(&e) }),
        }
    }

    /// Checks the arguments and builds the core's `NewPost`.
    fn new_post(&self, look: &Lookup, args: DraftArgs, mode: PostMode) -> Result<NewPost, String> {
        if look.channels.is_empty() {
            return Err(NO_CHANNELS.into());
        }
        if args.channel_ids.is_empty() {
            return Err(
                "channelIds is empty. Pass at least one channel id from list_channels.".into(),
            );
        }
        let mut seen = std::collections::HashSet::new();
        for id in &args.channel_ids {
            if !look.channels.contains_key(id) {
                return Err(look.unknown_channel(id));
            }
            if !seen.insert(id) {
                return Err(format!(
                    "channelIds lists {id:?} twice; list each channel once."
                ));
            }
        }
        for key in args.per_channel.keys() {
            if !args.channel_ids.contains(key) {
                return Err(format!(
                    "perChannel has an entry for {key:?}, which is not in channelIds. Key perChannel by the channel ids you post to."
                ));
            }
        }
        let publish_at = opt_time("publishAt", args.publish_at.as_deref())?;
        if mode == PostMode::Schedule && publish_at.is_none() {
            return Err(format!(
                "mode \"schedule\" needs publishAt ({TIME_RULE}). It is now {} in this computer's timezone.",
                time::local(Utc::now())
            ));
        }
        Ok(NewPost {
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
                            settings: o.settings.map(Value::Object),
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
                    delay_minutes: t.delay_minutes,
                })
                .collect(),
            media: args.media_ids,
            publish_at: if mode == PostMode::Now {
                None
            } else {
                publish_at
            },
            mode,
        })
    }

    /// Every problem of `new` per channel (`Posta::validate_post_all`), the
    /// character counts as the core counts them, and where each post would
    /// be sent from.
    async fn check_channels(&self, look: &Lookup, new: &NewPost) -> (bool, Vec<Value>) {
        let mut all_ok = true;
        let mut out = Vec::new();
        let checks = match self.posta.validate_post_all(new).await {
            Ok(c) => c,
            Err(e) => {
                let msg = core_message(&e);
                let v: Vec<Value> = new
                    .channel_ids
                    .iter()
                    .map(|cid| json!({ "channelId": cid, "ok": false, "problems": [msg] }))
                    .collect();
                return (false, v);
            }
        };
        let mut predicted = new.clone();
        if predicted.mode == PostMode::Draft {
            predicted.mode = if predicted.publish_at.is_some() {
                PostMode::Schedule
            } else {
                PostMode::Now
            };
        }
        let send_from = self
            .posta
            .predict_send_from(&predicted)
            .await
            .unwrap_or_default();
        for check in checks {
            let cid = &check.channel_id;
            let ch = &look.channels[cid];
            let mut problems = Vec::new();
            if ch.disabled {
                problems.push(
                    "This channel is disabled in Posta, so its posts fail. The user can enable it in the Posta app.".to_string(),
                );
            }
            if ch.needs_reconnect {
                problems.push(
                    "This channel's sign-in expired. The user must reconnect it in the Posta app before it can post.".to_string(),
                );
            }
            for p in &check.problems {
                let mut msg = problem_message(p);
                if let Some(i) = p.post_index.filter(|i| *i > 0) {
                    msg = format!("Thread reply {i}: {msg}");
                }
                problems.push(msg);
            }
            let ov = new.per_channel.get(cid);
            let content = ov
                .and_then(|o| o.content.as_deref())
                .unwrap_or(&new.content);
            let settings = ov
                .and_then(|o| o.settings.clone())
                .unwrap_or_else(|| json!({}));
            let mut v = json!({
                "channelId": cid,
                "channel": view::channel_label(ch),
                "ok": problems.is_empty(),
            });
            if !problems.is_empty() {
                all_ok = false;
                v["problems"] = json!(problems);
            }
            if let Ok(c) = self
                .posta
                .character_count(cid, content, &settings, false)
                .await
            {
                v["characters"] = view::characters(&c);
            }
            if !new.thread.is_empty() {
                let mut counts = Vec::new();
                for t in &new.thread {
                    if let Ok(c) = self
                        .posta
                        .character_count(cid, &t.content, &settings, true)
                        .await
                    {
                        counts.push(json!(c.count));
                    }
                }
                v["threadCharacters"] = Value::Array(counts);
            }
            if let (Some(info), Some(s)) = (look.info(cid), send_from.get(cid)) {
                v["sendFrom"] = json!(s.as_str());
                v["sendFromNote"] = json!(view::send_from_note(*s, &info.name));
            }
            out.push(v);
        }
        (all_ok, out)
    }
}

/// A problem from `validate_post_all` as a sentence, with the same hints
/// `core_message` adds.
/// Text for an HTML attribute value in double quotes.
fn attr(s: &str) -> String {
    text(s).replace('"', "&quot;")
}

/// Text for HTML element content.
fn text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn problem_message(p: &posta_core::PostProblem) -> String {
    let hint = match p.code.as_str() {
        "not_found" => " Call list_channels or list_media for current ids.",
        "media_host_required" => {
            " The user has to connect a storage bucket in the Posta app (Settings); this server can't set it up."
        }
        _ => "",
    };
    format!("{}{hint}", p.message)
}

#[tool_router]
impl PostaServer {
    /// Start here. Lists the user's connected social channels (accounts) with their ids and
    /// state, the rules of each of their platforms (maxLength and how characters are counted,
    /// text format, thread and media support, whether media needs a storage bucket, and the
    /// per-post settings with types, choices and which are required), and the current time in
    /// the user's timezone. Use the ids in validate_post and create_post.
    #[tool(annotations(
        title = "List channels and platform rules",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_channels(&self) -> ToolResult {
        let look = core!(self.lookup().await);
        let now = time::now_view();
        if look.channels.is_empty() {
            return json_result(&json!({ "channels": [], "message": NO_CHANNELS, "now": now }));
        }
        let bucket = self.bucket_ready().await;
        let groups: HashMap<String, String> = core!(self.posta.customers().await)
            .into_iter()
            .map(|g| (g.id, g.name))
            .collect();
        let channels: Vec<Value> = look
            .order
            .iter()
            .map(|id| {
                let c = &look.channels[id];
                let mut v = view::channel_view(c);
                if let Some(g) = c.customer_id.as_ref().and_then(|g| groups.get(g)) {
                    v["group"] = json!(g);
                }
                v
            })
            .collect();
        let mut platforms = serde_json::Map::new();
        for c in look.channels.values() {
            if let Some(info) = look.platforms.get(&c.provider) {
                platforms
                    .entry(c.provider.clone())
                    .or_insert_with(|| view::platform_rules(info, bucket));
            }
        }
        json_result(&json!({ "channels": channels, "platforms": platforms, "now": now }))
    }

    /// List every platform Posta supports (not only connected ones) with its character limit
    /// and thread/media support, and whether the user has a channel on it. Use it to tell the
    /// user which accounts they could connect; connecting happens in the Posta app.
    #[tool(annotations(
        title = "List supported platforms",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_platforms(&self) -> ToolResult {
        let look = core!(self.lookup().await);
        let mut list: Vec<&ProviderInfo> = look.platforms.values().collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        let out: Vec<Value> = list
            .into_iter()
            .map(|p| {
                let mut v = json!({
                    "platform": p.id,
                    "name": p.name,
                    "maxLength": p.max_length,
                    "supportsThreads": p.supports_threads,
                    "supportsMedia": p.supports_media,
                    "connectedChannels": look.channels.values().filter(|c| c.provider == p.id).count(),
                });
                // Statistics (get_channel_analytics): the ranges offered.
                if let Some(a) = &p.analytics {
                    v["analyticsDays"] = json!(a.days);
                    v["postAnalytics"] = json!(a.posts);
                }
                v
            })
            .collect();
        json_result(&json!({
            "platforms": out,
            "connectNote": "Accounts are connected in the Posta app (Channels, then Connect).",
        }))
    }

    /// Get the valid choices for one per-post setting of a channel, such as TikTok's
    /// privacy_level, when list_channels marks the setting with optionsFor. May ask the
    /// platform, so the answer reflects the user's account.
    #[tool(annotations(
        title = "Get setting choices",
        read_only_hint = true,
        open_world_hint = true
    ))]
    async fn get_setting_options(
        &self,
        Parameters(args): Parameters<SettingOptionsArgs>,
    ) -> ToolResult {
        let look = core!(self.lookup().await);
        if look.channels.is_empty() {
            return tool_error(NO_CHANNELS);
        }
        let Some(info) = look.info(&args.channel_id) else {
            return tool_error(look.unknown_channel(&args.channel_id));
        };
        let Some(field) = info.settings_fields.iter().find(|f| f.key == args.key) else {
            let keys: Vec<&str> = info
                .settings_fields
                .iter()
                .map(|f| f.key.as_str())
                .collect();
            return tool_error(if keys.is_empty() {
                format!("{} posts have no settings.", info.name)
            } else {
                format!(
                    "{} has no setting {:?}. Its settings are: {}.",
                    info.name,
                    args.key,
                    keys.join(", ")
                )
            });
        };
        if let Some(tool) = &field.options_tool {
            let options = core!(
                self.posta
                    .run_provider_tool(&args.channel_id, tool, json!({}))
                    .await
            );
            return json_result(&json!({ "key": field.key, "options": options }));
        }
        if field.options.is_empty() {
            return tool_error(format!(
                "{} ({}) is a {} setting without a list of choices; any value of that type is accepted.",
                field.label,
                field.key,
                match field.kind {
                    posta_core::SettingKind::Checkbox => "true/false",
                    posta_core::SettingKind::Number => "number",
                    _ => "text",
                }
            ));
        }
        json_result(&json!({ "key": field.key, "options": field.options }))
    }

    /// Find accounts to mention on a channel's platform (X: the exact username; Bluesky: a
    /// name or handle search). Each result has a `span` to put in that channel's text; Posta
    /// turns it into the platform's mention when sending. Other platforms get the span's
    /// text (@Name), so put mentions in perChannel.<channelId>.content. Platforms without
    /// search answer with a sentence saying so.
    #[tool(annotations(
        title = "Search accounts to mention",
        read_only_hint = true,
        open_world_hint = true
    ))]
    async fn search_mentions(
        &self,
        Parameters(args): Parameters<SearchMentionsArgs>,
    ) -> ToolResult {
        let look = core!(self.lookup().await);
        if look.channels.is_empty() {
            return tool_error(NO_CHANNELS);
        }
        let Some(info) = look.info(&args.channel_id) else {
            return tool_error(look.unknown_channel(&args.channel_id));
        };
        let platform = info.id.clone();
        let found = core!(
            self.posta
                .search_mentions(&args.channel_id, &args.query)
                .await
        );
        let accounts: Vec<Value> = found
            .items
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "name": m.label,
                    "handle": m.handle,
                    "span": format!(
                        "<span data-mention-id=\"{}\" data-mention-label=\"{}\" data-mention-platform=\"{}\">@{}</span>",
                        attr(&m.id),
                        attr(&m.label),
                        attr(&platform),
                        text(&m.label)
                    ),
                })
            })
            .collect();
        let mut out = json!({ "accounts": accounts });
        if let Some(m) = found.message {
            out["note"] = json!(m);
        }
        json_result(&out)
    }

    /// Check a post before saving it, without saving anything. Returns, for each channel, ok
    /// or every problem in plain language (length, media, required settings, thread support,
    /// a time in the past, a channel needing reconnection), the character count as the
    /// platform counts it, and where it would be sent from (this computer or the platform).
    /// Takes the same post fields as create_post. Times: ISO 8601 with an explicit offset.
    #[tool(annotations(
        title = "Validate post",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn validate_post(&self, Parameters(args): Parameters<DraftArgs>) -> ToolResult {
        let look = core!(self.lookup().await);
        let new = check!(self.new_post(&look, args, PostMode::Draft));
        let (ok, channels) = self.check_channels(&look, &new).await;
        let mut out = json!({ "ok": ok, "channels": channels });
        if let Some(at) = new.publish_at {
            out["publishAt"] = json!(time::utc(at));
            out["publishAtLocal"] = json!(time::local(at));
        }
        json_result(&out)
    }

    /// Create a post on one or more channels, optionally with per-channel text and settings, a
    /// thread of replies (with delays) and media (import local files with import_media first).
    /// mode "draft" saves it without publishing; "schedule" publishes at publishAt (ISO 8601
    /// with an explicit offset; times without one are rejected); "now" publishes immediately.
    /// "now", a publishAt within 15 minutes (or past) and repeat need confirmation: the first
    /// call is refused with a confirmationToken and nothing is saved; show the user exactly
    /// what will happen and call again with the token only after they agree (this cannot
    /// prove they agreed; it makes it a second, deliberate step). Before "schedule" or "now",
    /// show the user the exact text, media, channels and time and get a yes. Scheduled
    /// posts are checked first; if any channel has a problem nothing is saved and every problem
    /// is returned. This server does not publish: the result says whether the Posta app or
    /// `posta daemon` is running to send it.
    #[tool(annotations(
        title = "Create post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn create_post(&self, Parameters(args): Parameters<CreatePostArgs>) -> ToolResult {
        let look = core!(self.lookup().await);
        let mode = match args.mode {
            ModeArg::Draft => PostMode::Draft,
            ModeArg::Schedule => PostMode::Schedule,
            ModeArg::Now => PostMode::Now,
        };
        if mode == PostMode::Now && args.post.publish_at.is_some() {
            return tool_error(
                "mode \"now\" publishes immediately and takes no publishAt. Use mode \"schedule\" to publish at a time.",
            );
        }
        let call = serde_json::to_value(&args).unwrap_or_default();
        let token = args.confirmation_token.clone();
        let repeats = args
            .repeat
            .clone()
            .map(|r| posta_core::series::describe(&r.into()));
        let new = check!(self.new_post(&look, args.post, mode));
        let (ok, checks) = self.check_channels(&look, &new).await;
        if mode != PostMode::Draft && !ok {
            let lines: Vec<String> = checks
                .iter()
                .filter(|c| c["ok"] == false)
                .map(|c| {
                    format!(
                        "- {} [{}]: {}",
                        c["channel"].as_str().unwrap_or_default(),
                        c["channelId"].as_str().unwrap_or_default(),
                        c["problems"]
                            .as_array()
                            .map(|a| a
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" "))
                            .unwrap_or_default()
                    )
                })
                .collect();
            return tool_error(format!(
                "Nothing was saved. Fix these problems and try again (or save it with mode \"draft\"):\n{}",
                lines.join("\n")
            ));
        }
        if args.repeat.is_some() && mode != PostMode::Schedule {
            return tool_error("repeat needs mode \"schedule\" with publishAt, the first time.");
        }
        let reason = confirm::for_new_post(Utc::now(), mode, new.publish_at, repeats.as_deref())
            .map(|r| match new.publish_at {
                Some(at) => format!(
                    "{r} (publishAt is {} in the user's timezone; it is now {})",
                    time::local(at),
                    time::local(Utc::now())
                ),
                None => r,
            });
        if let Some(refusal) = self.confirmation("create_post", &call, token.as_deref(), reason) {
            return refusal;
        }
        let thread_len = new.thread.len();
        if let Some(rule) = args.repeat {
            let made = core!(
                self.posta
                    .create_series(new, rule.into(), args.tags.clone())
                    .await
            );
            let roots: Vec<Value> = made
                .posts
                .iter()
                .filter(|p| p.parent_id.is_none())
                .map(|p| view::post_view(p, &look.channels, false))
                .collect();
            return json_result(&json!({
                "saved": "recurring",
                "recurringPost": series_view(&made.series),
                "posts": roots,
                "scheduler": self.scheduler_note().await,
            }));
        }
        let mut posts = core!(self.posta.create_post(new).await);
        if !args.tags.is_empty()
            && let Some(first) = posts.first()
        {
            let first = first.id.clone();
            core!(self.posta.set_post_tags(&first, args.tags.clone()).await);
            for p in posts.iter_mut() {
                *p = core!(self.posta.get_post(&p.id).await);
            }
        }
        let roots: Vec<Value> = posts
            .iter()
            .filter(|p| p.parent_id.is_none())
            .map(|p| {
                let mut v = view::post_view(p, &look.channels, false);
                if thread_len > 0 {
                    v["threadReplies"] = json!(thread_len);
                }
                if let Some(c) = checks
                    .iter()
                    .find(|c| c["channelId"] == json!(p.channel_id))
                {
                    v["characters"] = c["characters"].clone();
                    if mode == PostMode::Draft && c["ok"] == false {
                        v["problemsIfScheduled"] = c["problems"].clone();
                    }
                }
                v
            })
            .collect();
        let mut out = json!({
            "saved": if mode == PostMode::Draft { "draft" } else { "scheduled" },
            "groupId": posts.first().map(|p| p.group_id.clone()),
            "posts": roots,
        });
        if mode != PostMode::Draft {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }

    /// List recurring posts: the rule in words, the next times, the text and the tags.
    #[tool(annotations(
        title = "List recurring posts",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_recurring_posts(&self) -> ToolResult {
        let all = core!(self.posta.list_series().await);
        json_result(&json!({ "recurringPosts": all.iter().map(series_view).collect::<Vec<_>>() }))
    }

    /// Change a recurring post's text, rule or tags. Upcoming posts not edited on their own
    /// are replaced; posts edited on their own and posts already handed to the platform
    /// (keptEdited, onPlatform) stay as they are. Sent posts never change. Always needs
    /// confirmation (Posta sends these posts by itself): the first call is refused with a
    /// confirmationToken; call again with it only after the user agreed.
    #[tool(annotations(
        title = "Update recurring post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn update_recurring_post(
        &self,
        Parameters(args): Parameters<UpdateRecurringArgs>,
    ) -> ToolResult {
        let series = core!(self.posta.get_series(&args.id).await);
        let mut what = vec![];
        if let Some(c) = &args.content {
            what.push(format!("the text becomes \"{}\"", view::preview(c, 80)));
        }
        if let Some(r) = &args.repeat {
            what.push(format!(
                "it repeats {}",
                posta_core::series::describe(&r.clone().into())
            ));
        }
        if let Some(t) = &args.tags {
            what.push(format!("the tags become [{}]", t.join(", ")));
        }
        let reason = confirm::for_rule(&format!(
            "it changes the recurring post \"{}\" ({}), which Posta sends by itself: {}",
            view::preview(&series.post.content, 60),
            posta_core::series::describe(&series.repeat),
            if what.is_empty() {
                "nothing given to change".to_string()
            } else {
                what.join("; ")
            }
        ));
        if let Some(refusal) = self.confirmation(
            "update_recurring_post",
            &args,
            args.confirmation_token.as_deref(),
            Some(reason),
        ) {
            return refusal;
        }
        let post = match args.content {
            Some(c) => {
                let mut p = series.post;
                p.content = c;
                p.publish_at = None;
                Some(p)
            }
            None => None,
        };
        let r = core!(
            self.posta
                .update_series(
                    &args.id,
                    SeriesPatch {
                        post,
                        repeat: args.repeat.map(Into::into),
                        tags: args.tags,
                    },
                )
                .await
        );
        json_result(&change_view(&r))
    }

    /// Stop a recurring post. Its unsent posts are deleted (sent ones stay); posts edited on
    /// their own or already handed to the platform are kept and listed. Always needs
    /// confirmation: the first call is refused with a confirmationToken; call again with it
    /// only after the user agreed.
    #[tool(annotations(
        title = "Stop recurring post",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn stop_recurring_post(
        &self,
        Parameters(args): Parameters<StopRecurringArgs>,
    ) -> ToolResult {
        let s = core!(self.posta.get_series(&args.id).await);
        let reason = confirm::for_rule(&format!(
            "stopping \"{}\" ({}) deletes its unsent posts",
            view::preview(&s.post.content, 60),
            posta_core::series::describe(&s.repeat)
        ));
        if let Some(refusal) = self.confirmation(
            "stop_recurring_post",
            &args,
            args.confirmation_token.as_deref(),
            Some(reason),
        ) {
            return refusal;
        }
        let r = core!(self.posta.stop_series(&args.id).await);
        json_result(&change_view(&r))
    }

    /// Copy a post as a new draft linked to it: a duplicate of any post, or (republish) a
    /// sent, failed or needs_review post to send again. Text, per-channel settings, media,
    /// thread and tags are copied. Schedule the copy with update_post.
    #[tool(annotations(
        title = "Copy post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    async fn copy_post(&self, Parameters(args): Parameters<CopyPostArgs>) -> ToolResult {
        let look = core!(self.lookup().await);
        let posts = core!(
            self.posta
                .copy_post(
                    &args.id,
                    CopyPost {
                        kind: if args.republish {
                            CopyKind::Republish
                        } else {
                            CopyKind::Duplicate
                        },
                        all_channels: args.all_channels,
                        ..Default::default()
                    },
                )
                .await
        );
        let roots: Vec<Value> = posts
            .iter()
            .filter(|p| p.parent_id.is_none())
            .map(|p| view::post_view(p, &look.channels, false))
            .collect();
        json_result(&json!({ "saved": "draft", "posts": roots }))
    }

    /// Set a post's tags (the complete list, by name; new names are created). Tags apply to
    /// the post on every channel of its group.
    #[tool(annotations(
        title = "Set post tags",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn set_post_tags(&self, Parameters(args): Parameters<SetTagsArgs>) -> ToolResult {
        let p = core!(self.posta.set_post_tags(&args.id, args.tags).await);
        json_result(&json!({ "id": p.id, "tags": p.tags }))
    }

    /// The user's library: tags (with post counts), templates (text to start from),
    /// signatures (lines added at the end; autoAdd ones are added to new posts in the app)
    /// and sets (saved channels, text, settings and tags).
    #[tool(annotations(title = "List library", read_only_hint = true, open_world_hint = false))]
    async fn list_library(&self) -> ToolResult {
        let tags = core!(self.posta.list_tags().await);
        let templates = core!(self.posta.list_templates().await);
        let signatures = core!(self.posta.list_signatures().await);
        let sets = core!(self.posta.list_sets().await);
        json_result(&json!({
            "tags": tags,
            "templates": templates,
            "signatures": signatures,
            "sets": sets,
        }))
    }

    /// List posts in a time window, oldest first, with short previews; paginated (limit,
    /// offset, nextOffset). Filter by status (e.g. scheduled for "what's coming up", failed for
    /// problems), channel and tag, or find posts by words with search. Times: ISO 8601 with an
    /// explicit offset; prefer a window such as from now to 30 days ahead. Use get_post for a
    /// post's full text, thread and attempt log.
    #[tool(annotations(title = "List posts", read_only_hint = true, open_world_hint = false))]
    async fn list_posts(&self, Parameters(args): Parameters<ListPostsArgs>) -> ToolResult {
        let from = check!(opt_time("from", args.from.as_deref()));
        let to = check!(opt_time("to", args.to.as_deref()));
        if let (Some(f), Some(t)) = (from, to)
            && f > t
        {
            return tool_error("from is after to; swap them.");
        }
        let look = core!(self.lookup().await);
        if let Some(c) = &args.channel_id
            && !look.channels.contains_key(c)
        {
            return tool_error(look.unknown_channel(c));
        }
        let limit = args.limit.clamp(1, 100);
        let page = core!(
            self.posta
                .query_posts(&PostQuery {
                    from,
                    to,
                    status: args.status.map(Into::into),
                    channel_id: args.channel_id.clone(),
                    roots_only: !args.include_replies,
                    limit: Some(limit),
                    offset: args.offset,
                    tag: args.tag.clone(),
                    search: args.search.clone(),
                    ..Default::default()
                })
                .await
        );
        let total = page.total;
        let mut items = Vec::new();
        for p in &page.items {
            let mut v = view::post_view(p, &look.channels, false);
            if !args.include_replies {
                let fam = core!(self.posta.post_family(&p.id).await);
                if fam.thread.len() > 1 {
                    v["threadReplies"] = json!(fam.thread.len() - 1);
                }
            }
            items.push(v);
        }
        let mut out = json!({ "total": total, "offset": args.offset, "posts": items });
        if args.offset + limit < total {
            out["nextOffset"] = json!(args.offset + limit);
        }
        json_result(&out)
    }

    /// Get one post in full: text, settings, media, status, times (UTC and the user's local
    /// time), where it is sent from, its URL once published, and, for problems, the error,
    /// the publish attempt log and what to do next. Also lists the rest of its thread and the
    /// same post on other channels.
    #[tool(annotations(title = "Get post", read_only_hint = true, open_world_hint = false))]
    async fn get_post(&self, Parameters(args): Parameters<PostIdArgs>) -> ToolResult {
        let post = core!(self.posta.get_post(&args.id).await);
        let look = core!(self.lookup().await);
        let mut out = view::post_view(&post, &look.channels, true);
        if let Some(step) = view::next_step(&post) {
            out["nextStep"] = json!(step);
        }
        let attempts = core!(self.posta.attempts(&post.id).await);
        if !attempts.is_empty() {
            let skip = attempts.len().saturating_sub(10);
            out["attempts"] = json!(
                attempts
                    .iter()
                    .skip(skip)
                    .map(|(n, outcome, msg)| json!({ "attempt": n, "outcome": outcome, "message": msg }))
                    .collect::<Vec<_>>()
            );
        }
        let fam = core!(self.posta.post_family(&post.id).await);
        let thread: Vec<Value> = fam
            .thread
            .iter()
            .filter(|p| p.id != post.id)
            .map(|p| {
                let mut v = view::post_view(p, &look.channels, false);
                if p.parent_id.is_some() {
                    v["delayMinutes"] = json!(p.delay_minutes);
                }
                v
            })
            .collect();
        if !thread.is_empty() {
            out["thread"] = json!(thread);
        }
        let others: Vec<Value> = fam
            .siblings
            .iter()
            .map(|p| {
                json!({
                    "id": p.id,
                    "channel": look.channels.get(&p.channel_id).map(view::channel_label),
                    "status": p.status.as_str(),
                })
            })
            .collect();
        if !others.is_empty() {
            out["otherChannels"] = json!(others);
        }
        json_result(&out)
    }

    /// Change a post that has not been published: text, settings (replaces all), media
    /// (replaces all), publish time (reschedule: ISO 8601 with an explicit offset), or status
    /// ("draft" stops it publishing; "scheduled" publishes at publishAt and also retries a
    /// failed or needs_review post), or the thread replies after a first post (thread: the
    /// whole new list). Only the fields you pass change. Needs confirmation when the post
    /// goes out within 15 minutes before or after the change (drafting it included), when
    /// it schedules a failed, needs_review or late post again, or when it deletes replies:
    /// the first call is refused with a confirmationToken and nothing changes; show the user
    /// the change and call again with the token only after they agree.
    #[tool(annotations(
        title = "Update or reschedule post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    async fn update_post(&self, Parameters(args): Parameters<UpdatePostArgs>) -> ToolResult {
        let publish_at = check!(opt_time("publishAt", args.publish_at.as_deref()));
        let current = core!(self.posta.get_post(&args.id).await);
        let (is, next) = (current.status.as_str(), view::next_step(&current));
        let Some(current) = current.to_change() else {
            return tool_error(format!(
                "This post is {is} and can't be changed here. {}",
                next.unwrap_or_default()
            ));
        };
        let status = args.status.map(|s| match s {
            NewStatusArg::Draft => PostStatus::Draft,
            NewStatusArg::Scheduled => PostStatus::Scheduled,
        });
        let will_be = status.unwrap_or(current.status);
        let effective_at = publish_at.or(current.publish_at);
        if will_be == PostStatus::Scheduled && effective_at.is_none() {
            return tool_error(format!(
                "To schedule this post it needs a publishAt ({TIME_RULE})."
            ));
        }
        if args.thread.is_some() && current.parent_id.is_some() {
            return tool_error(
                "thread can only be passed with the first post of a thread; get_post shows it.",
            );
        }
        // The confirmation rule (posta_core::confirm).
        let deletes_replies = match &args.thread {
            Some(items) => {
                let fam = core!(self.posta.post_family(&current.id).await);
                fam.thread
                    .iter()
                    .filter(|p| p.id != current.id)
                    .filter(|p| !items.iter().any(|i| i.id.as_deref() == Some(p.id.as_str())))
                    .count()
            }
            None => 0,
        };
        let late = core!(self.posta.late_posts().await)
            .iter()
            .any(|p| p.id == current.id);
        let edit = PostEdit {
            status_after: status,
            publish_at_after: effective_at,
            changes_anything: args.content.is_some()
                || args.settings.is_some()
                || args.media_ids.is_some()
                || publish_at.is_some()
                || status.is_some()
                || args.thread.is_some(),
            deletes_replies,
        };
        let reason = confirm::for_post_edit(Utc::now(), &current, late, &edit).map(|r| {
            format!(
                "{r} (the post: \"{}\"; it is now {})",
                view::preview(&current.content, 60),
                time::local(Utc::now())
            )
        });
        if let Some(refusal) = self.confirmation(
            "update_post",
            &args,
            args.confirmation_token.as_deref(),
            reason,
        ) {
            return refusal;
        }
        let patch = PostPatch {
            content: args.content,
            settings: args.settings.map(Value::Object),
            media: args.media_ids,
            publish_at,
            status,
        };
        let post = core!(self.posta.update_post(&args.id, patch).await);
        if let Some(items) = args.thread {
            let items = items
                .into_iter()
                .map(|t| posta_core::ThreadEdit {
                    id: t.id,
                    content: t.content,
                    media: t.media_ids,
                    delay_minutes: t.delay_minutes,
                })
                .collect();
            core!(self.posta.save_thread(&post.id, items).await);
        }
        let post = core!(self.posta.get_post(&post.id).await);
        let look = core!(self.lookup().await);
        let mut out = json!({ "post": view::post_view(&post, &look.channels, true) });
        if let Ok(c) = self
            .posta
            .character_count(
                &post.channel_id,
                &post.content,
                &post.settings,
                post.parent_id.is_some(),
            )
            .await
        {
            out["characters"] = view::characters(&c);
        }
        if let Some(info) = look.info(&post.channel_id)
            && post.status == PostStatus::Scheduled
        {
            out["sendFromNote"] = json!(view::send_from_note(post.send_from, &info.name));
        }
        if post.status == PostStatus::Scheduled {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }

    /// Delete a post and the rest of its thread from Posta. Cannot be undone. Deleting a
    /// scheduled post cancels it, except one that Facebook or Mastodon already holds: that one
    /// still goes out unless it is deleted there (the refusal says so); deleting a published post only removes Posta's record (it
    /// stays live on the platform). Always needs confirmation: the first call is refused with
    /// a confirmationToken and nothing is deleted; show the user which post (channel, time,
    /// text) and call again with the token only after they agree.
    #[tool(annotations(
        title = "Delete post",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn delete_post(&self, Parameters(args): Parameters<DeletePostArgs>) -> ToolResult {
        let post = core!(self.posta.get_post(&args.id).await);
        let look = core!(self.lookup().await);
        let label = look
            .channels
            .get(&post.channel_id)
            .map(view::channel_label)
            .unwrap_or_else(|| post.channel_id.clone());
        let when = post
            .publish_at
            .map(|t| format!(" for {}", time::local(t)))
            .unwrap_or_default();
        let reason = format!(
            "{} (the {} post{when} on {label}: \"{}\")",
            confirm::for_delete(&post, &core!(self.posta.held_by(&args.id).await)),
            post.status.as_str(),
            view::preview(&post.content, 80)
        );
        if let Some(refusal) = self.confirmation(
            "delete_post",
            &args,
            args.confirmation_token.as_deref(),
            Some(reason),
        ) {
            return refusal;
        }
        core!(self.posta.delete_post(&args.id).await);
        let mut out = json!({ "deleted": args.id, "channel": label, "was": post.status.as_str() });
        if post.status == PostStatus::Published {
            out["note"] = json!("Removed from Posta only; it is still live on the platform.");
        }
        json_result(&out)
    }

    /// Copy an image or video from a path on this computer into Posta's media library and
    /// return its id; pass the id in mediaIds of create_post, validate_post or update_post.
    /// Check list_media first to reuse a file already imported. Reads only regular files in
    /// the user's home folder, not in hidden folders (names starting with a dot) and not in
    /// Posta's data folder, unless the user started posta-mcp with --allow-import-from
    /// <folder>. Images up to 50 MB, videos up to 1024 MB (JPEG, PNG, GIF, WebP, MP4).
    #[tool(annotations(
        title = "Import media",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    async fn import_media(&self, Parameters(args): Parameters<ImportMediaArgs>) -> ToolResult {
        let raw = args.path.trim();
        let path = match raw.strip_prefix("~/") {
            Some(rest) => match std::env::var_os("HOME") {
                Some(home) => std::path::PathBuf::from(home).join(rest),
                None => std::path::PathBuf::from(raw),
            },
            None => std::path::PathBuf::from(raw),
        };
        if !path.is_absolute() {
            return tool_error(format!(
                "path must be absolute, such as /Users/me/Pictures/photo.jpg (got {raw:?})."
            ));
        }
        // Only from the user's home folder (not hidden folders, not Posta's
        // data) or a folder allowed with --allow-import-from; the core then
        // takes regular files within the size caps only.
        let real = check!(self.imports.check(&path));
        let m = core!(self.posta.import_media(&real).await);
        json_result(&json!({
            "id": m.id,
            "file": path.file_name().map(|f| f.to_string_lossy().into_owned()),
            "mime": m.mime,
            "size": m.size,
            "width": m.width,
            "height": m.height,
        }))
    }

    /// List the media library (images and videos already imported), newest first, paginated.
    /// search finds files by name (or alt text).
    #[tool(annotations(title = "List media", read_only_hint = true, open_world_hint = false))]
    async fn list_media(&self, Parameters(args): Parameters<ListMediaArgs>) -> ToolResult {
        let limit = args.limit.clamp(1, 100);
        let page = core!(
            self.posta
                .search_media(args.search.as_deref(), Some(limit), args.offset)
                .await
        );
        let items: Vec<Value> = page
            .items
            .iter()
            .map(|m| {
                let v = json!({
                    "id": m.id,
                    "name": m.name,
                    "mime": m.mime,
                    "size": m.size,
                    "width": m.width,
                    "height": m.height,
                    "importedAt": time::utc(m.created_at),
                });
                view::media_details(v, &m.alt, &m.thumbnail_id, m.thumbnail_ms)
            })
            .collect();
        let mut out = json!({ "total": page.total, "offset": args.offset, "media": items });
        if args.offset + limit < page.total {
            out["nextOffset"] = json!(args.offset + limit);
        }
        json_result(&out)
    }

    /// Describe a file in the media library for people who can't see it (alt), or choose the
    /// cover (thumbnail) of a video: a JPEG or PNG from the library (coverMediaId; YouTube,
    /// Pinterest, Instagram Reels) or a moment of the video (coverAtSeconds; Pinterest,
    /// Instagram, TikTok). A new cover replaces the old one; what is left out stays. Do this
    /// before create_post: a post takes these over when it is saved, so for a post that exists
    /// already, call update_post afterwards with the same mediaIds.
    #[tool(annotations(
        title = "Set media description and cover",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn set_media_details(
        &self,
        Parameters(args): Parameters<MediaDetailsArgs>,
    ) -> ToolResult {
        let covers = [
            args.cover_media_id.is_some(),
            args.cover_at_seconds.is_some(),
            args.remove_cover,
        ];
        let cover = match covers.iter().filter(|c| **c).count() {
            0 => false,
            1 => true,
            _ => {
                return tool_error(
                    "Pass only one of coverMediaId, coverAtSeconds and removeCover, not both.",
                );
            }
        };
        if !cover && args.alt.is_none() {
            return tool_error(
                "Nothing to change: pass alt, coverMediaId, coverAtSeconds or removeCover.",
            );
        }
        let ms = match args.cover_at_seconds {
            Some(s) if !(0.0..=86_400.0).contains(&s) => {
                return tool_error("coverAtSeconds is a number of seconds from the start.");
            }
            s => s.map(|s| (s * 1000.0).round() as u64),
        };
        let input = posta_core::MediaDetailsInput {
            alt: args.alt,
            thumbnail_id: cover.then_some(args.cover_media_id),
            thumbnail_ms: cover.then_some(ms),
        };
        let m = core!(self.posta.set_media_details(&args.id, input).await);
        let v = json!({ "id": m.id, "name": m.name, "mime": m.mime });
        json_result(&view::media_details(
            v,
            &m.alt,
            &m.thumbnail_id,
            m.thumbnail_ms,
        ))
    }

    /// Whether a Posta scheduler (the desktop app or `posta daemon`) is running, when the next
    /// post is due, how many posts are late, and the current time in the user's timezone. If
    /// none is running, posts sent from this computer will not go out: tell the user.
    #[tool(annotations(
        title = "Scheduler status",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn scheduler_status(&self) -> ToolResult {
        let mut out = self.scheduler_note().await;
        out["now"] = time::now_view();
        json_result(&out)
    }

    /// What needs the user's decision: late posts (their time passed while no scheduler ran;
    /// send or skip with resolve_late_post), failed posts and posts needing review (Posta could
    /// not confirm they were published). Each with its error. Use get_post for the attempt log.
    #[tool(annotations(
        title = "Posts needing attention",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_posts_needing_attention(
        &self,
        Parameters(args): Parameters<AttentionArgs>,
    ) -> ToolResult {
        let look = core!(self.lookup().await);
        let limit = args.limit.clamp(1, 50);
        let group = |posts: Vec<posta_core::Post>, hint: &str| {
            json!({
                "count": posts.len(),
                "posts": posts.iter().take(limit).map(|p| view::post_view(p, &look.channels, false)).collect::<Vec<_>>(),
                "whatToDo": hint,
            })
        };
        let late = core!(self.posta.late_posts().await);
        let failed = core!(
            self.posta
                .list_posts(None, None, Some(PostStatus::Failed))
                .await
        );
        let review = core!(
            self.posta
                .list_posts(None, None, Some(PostStatus::NeedsReview))
                .await
        );
        let nothing = late.is_empty() && failed.is_empty() && review.is_empty();
        let mut out = json!({
            "late": group(late, "Ask the user, then resolve_late_post with \"send\" or \"skip\" (both need confirmation)."),
            "failed": group(failed, "get_post shows why. Fix it, then update_post with status \"scheduled\" to retry, or delete_post."),
            "needsReview": group(review, "Posta can't tell whether these went out. find_platform_posts lists the account's latest posts on the platform and suggests the one that looks like it; show it to the user. If it went out, link_platform_post (confirmation) records it as published; if not, mark_post_not_sent turns it back into a draft or schedules it again. Never send it again without the user's yes."),
        });
        if nothing {
            out["message"] = json!("Nothing needs attention.");
        }
        json_result(&out)
    }

    /// The account's latest posts on the platform of a post's channel, newest first, with
    /// text, time, link and a small picture, and `suggestion`: the one post whose text
    /// starts the same and that was made after Posta's last attempt (only when exactly one
    /// fits). Use it for a needs_review post, or a post the user published by hand. Reads
    /// only. status: ok, notAvailable (the platform can't list posts; reason says why),
    /// needsPermission (reconnect the channel with the choice in `option`). On a platform
    /// that charges for reads (X) the first call is refused with a confirmationToken: ask
    /// the user, then call again with it. Nothing is linked: link_platform_post does that.
    #[tool(annotations(
        title = "Find post on the platform",
        read_only_hint = true,
        open_world_hint = true
    ))]
    async fn find_platform_posts(
        &self,
        Parameters(args): Parameters<FindPlatformPostsArgs>,
    ) -> ToolResult {
        let opts = |go_ahead: bool| posta_core::FindOptions {
            limit: args.limit,
            go_ahead,
            refresh: args.refresh,
        };
        let mut list = core!(self.posta.platform_posts(&args.id, opts(false)).await);
        if list.status == posta_core::PlatformPostsStatus::NeedsGoAhead {
            let note = list.cost_note.clone().unwrap_or_default();
            let reason = format!(
                "{} (listing the latest posts of this channel on {})",
                confirm::for_paid_read(&note),
                list.platform
            );
            if let Some(refusal) = self.confirmation(
                "find_platform_posts",
                &args,
                args.confirmation_token.as_deref(),
                Some(reason),
            ) {
                return refusal;
            }
            list = core!(self.posta.platform_posts(&args.id, opts(true)).await);
        }
        let mut out = json!(list);
        if let Some(s) = &list.suggestion {
            out["whatToDo"] = json!(format!(
                "Show the user the suggested post ({s}) and ask whether it is theirs; if yes, link_platform_post with remoteId \"{s}\". Never link without their yes."
            ));
        }
        json_result(&out)
    }

    /// Record that a post went out outside Posta (or that a needs_review post did go out):
    /// it becomes published with the platform post's id and link, the attempt log says it was
    /// linked by hand, and Posta never sends it. remoteId comes from find_platform_posts.
    /// Always needs confirmation: the first call is refused with a confirmationToken; show
    /// the user the platform post and call again with the token only after they agree.
    #[tool(annotations(
        title = "Link post to the platform",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    async fn link_platform_post(
        &self,
        Parameters(args): Parameters<LinkPlatformPostArgs>,
    ) -> ToolResult {
        let post = core!(self.posta.get_post(&args.id).await);
        let summary = core!(self.posta.link_summary(&args.id, &args.remote_id).await);
        let reason = format!(
            "{} (the post: \"{}\")",
            confirm::for_link(
                &post,
                &summary.platform,
                &summary.url,
                summary.replies_follow
            ),
            view::preview(&post.content, 60)
        );
        if let Some(refusal) = self.confirmation(
            "link_platform_post",
            &args,
            args.confirmation_token.as_deref(),
            Some(reason),
        ) {
            return refusal;
        }
        let post = core!(
            self.posta
                .link_platform_post(&args.id, &args.remote_id)
                .await
        );
        let look = core!(self.lookup().await);
        json_result(&json!({ "post": view::post_view(&post, &look.channels, false) }))
    }

    /// "It did not go out": a needs_review post goes back to a draft ("draft"), or is
    /// scheduled again for publishAt ("scheduled"). The attempt log says so. Scheduling it
    /// again needs confirmation (it is sent to the real account): the first call is refused
    /// with a confirmationToken; call again with it only after the user agreed.
    #[tool(annotations(
        title = "Mark post as not sent",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn mark_post_not_sent(
        &self,
        Parameters(args): Parameters<MarkNotSentArgs>,
    ) -> ToolResult {
        let publish_at = check!(opt_time("publishAt", args.publish_at.as_deref()));
        let current = core!(self.posta.get_post(&args.id).await);
        if current.status != PostStatus::NeedsReview {
            return tool_error(format!(
                "Only a needs_review post can be marked as not sent; this one is {}.",
                current.status.as_str()
            ));
        }
        let status = match args.status {
            NewStatusArg::Draft => PostStatus::Draft,
            NewStatusArg::Scheduled => PostStatus::Scheduled,
        };
        if status == PostStatus::Scheduled && publish_at.is_none() {
            return tool_error(format!(
                "To schedule it again it needs a publishAt ({TIME_RULE})."
            ));
        }
        let edit = PostEdit {
            status_after: Some(status),
            publish_at_after: publish_at.or(current.publish_at),
            changes_anything: true,
            deletes_replies: 0,
        };
        let reason = confirm::for_post_edit(Utc::now(), &current, false, &edit).map(|r| {
            format!(
                "{r} (the post: \"{}\")",
                view::preview(&current.content, 60)
            )
        });
        if let Some(refusal) = self.confirmation(
            "mark_post_not_sent",
            &args,
            args.confirmation_token.as_deref(),
            reason,
        ) {
            return refusal;
        }
        let post = core!(
            self.posta
                .mark_not_published(&args.id, status, publish_at)
                .await
        );
        let look = core!(self.lookup().await);
        let mut out = json!({ "post": view::post_view(&post, &look.channels, false) });
        if post.status == PostStatus::Scheduled {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }

    /// Change the text of a published post on the platform, where the platform allows it
    /// (Mastodon, LinkedIn, Facebook Page posts; list_platforms shows liveEdit per platform).
    /// Elsewhere it is refused with the reason. Sent once: if the platform's answer is
    /// unclear, the error says to check the post and Posta does not send it again. Always
    /// needs confirmation: the first call is refused with a confirmationToken; show the user
    /// the new text and call again with the token only after they agree.
    #[tool(annotations(
        title = "Edit live post",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    async fn edit_live_post(&self, Parameters(args): Parameters<EditLivePostArgs>) -> ToolResult {
        let post = core!(self.posta.get_post(&args.id).await);
        if post.status != PostStatus::Published {
            return tool_error(format!(
                "Only a published post can be changed on the platform; this one is {}. Use update_post for posts not sent yet.",
                post.status.as_str()
            ));
        }
        let look = core!(self.lookup().await);
        let platform = look
            .info(&post.channel_id)
            .map(|i| i.name.clone())
            .unwrap_or_else(|| "the platform".into());
        let reason = format!(
            "{} (new text: \"{}\")",
            confirm::for_live_edit(&platform, post.release_url.as_deref().unwrap_or_default()),
            view::preview(&args.content, 80)
        );
        if let Some(refusal) = self.confirmation(
            "edit_live_post",
            &args,
            args.confirmation_token.as_deref(),
            Some(reason),
        ) {
            return refusal;
        }
        let post = core!(self.posta.edit_live_post(&args.id, &args.content).await);
        json_result(&json!({ "post": view::post_view(&post, &look.channels, false) }))
    }

    /// Decide what happens to a late post (from list_posts_needing_attention): "send"
    /// publishes it now; "skip" turns it and the rest of its thread back into a draft. Both
    /// need confirmation: the first call is refused with a confirmationToken; call again with
    /// it only after the user agreed.
    #[tool(annotations(
        title = "Resolve late post",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn resolve_late_post(&self, Parameters(args): Parameters<ResolveLateArgs>) -> ToolResult {
        let current = core!(self.posta.get_post(&args.id).await);
        let late = core!(self.posta.late_posts().await)
            .iter()
            .any(|p| p.id == current.id);
        let edit = PostEdit {
            status_after: Some(match args.action {
                LateActionArg::Send => PostStatus::Scheduled,
                LateActionArg::Skip => PostStatus::Draft,
            }),
            publish_at_after: Some(Utc::now()),
            changes_anything: true,
            deletes_replies: 0,
        };
        let reason = confirm::for_post_edit(Utc::now(), &current, late, &edit).map(|r| {
            format!(
                "{r}: \"{}\" {} (\"send\" publishes it to the real account now; \"skip\" turns it and the rest of its thread back into a draft)",
                view::preview(&current.content, 60),
                match args.action {
                    LateActionArg::Send => "would be published now",
                    LateActionArg::Skip => "would become a draft",
                }
            )
        });
        if let Some(refusal) = self.confirmation(
            "resolve_late_post",
            &args,
            args.confirmation_token.as_deref(),
            reason,
        ) {
            return refusal;
        }
        let action = match args.action {
            LateActionArg::Send => LateAction::Send,
            LateActionArg::Skip => LateAction::Skip,
        };
        let post = core!(self.posta.resolve_late(&args.id, action).await);
        let look = core!(self.lookup().await);
        let mut out = json!({ "post": view::post_view(&post, &look.channels, false) });
        if args.action == LateActionArg::Send {
            out["scheduler"] = self.scheduler_note().await;
        }
        json_result(&out)
    }

    /// A channel's statistics over the last days (views, reach, engagement, followers...),
    /// read live from the platform: named metrics, each with daily points or one value, its
    /// total for the period and, where the platform gives it (Facebook), the previous period.
    /// status says what the answer means: ok, notAvailable (the platform has no statistics in
    /// Posta yet), needsPermission (the channel was connected without the statistics
    /// permission; permission says which sign-in choice to turn on when reconnecting),
    /// needsReconnect, or tryLater (rate limit). reason explains it in a sentence to pass on.
    #[tool(annotations(
        title = "Get channel statistics",
        read_only_hint = true,
        open_world_hint = true
    ))]
    async fn get_channel_analytics(
        &self,
        Parameters(args): Parameters<ChannelAnalyticsArgs>,
    ) -> ToolResult {
        let look = core!(self.lookup().await);
        if look.channels.is_empty() {
            return tool_error(NO_CHANNELS);
        }
        if look.info(&args.channel_id).is_none() {
            return tool_error(look.unknown_channel(&args.channel_id));
        }
        let a = core!(
            self.posta
                .channel_analytics(&args.channel_id, args.days.unwrap_or(7), args.refresh)
                .await
        );
        json_result(&a)
    }

    /// One published post's statistics (views, reach, likes, comments, shares, clicks...),
    /// read live from the platform. Same status and reason as get_channel_analytics; posts
    /// that are not published, thread replies and platforms without post statistics answer
    /// notAvailable with the reason.
    #[tool(annotations(
        title = "Get post statistics",
        read_only_hint = true,
        open_world_hint = true
    ))]
    async fn get_post_analytics(
        &self,
        Parameters(args): Parameters<PostAnalyticsArgs>,
    ) -> ToolResult {
        let a = core!(self.posta.post_analytics(&args.id, args.refresh).await);
        json_result(&a)
    }

    /// Find the next free time slot of channels: the first of their preferred posting times
    /// (timeSlots in list_channels), from now on, that none of their posts is at yet. Use it
    /// when the user says "the next free slot" or "whenever there's room", then pass the time
    /// as publishAt to create_post. Never in the past.
    #[tool(annotations(
        title = "Find next free slot",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn find_free_slot(&self, Parameters(args): Parameters<FindSlotArgs>) -> ToolResult {
        let look = core!(self.lookup().await);
        if look.channels.is_empty() {
            return tool_error(NO_CHANNELS);
        }
        if let Some(bad) = args
            .channel_ids
            .iter()
            .find(|id| !look.channels.contains_key(*id))
        {
            return tool_error(look.unknown_channel(bad));
        }
        let at = core!(self.posta.next_free_slot(&args.channel_ids).await);
        json_result(&json!({
            "publishAt": time::utc(at),
            "local": time::local(at),
            "timezone": time::tz_name(),
        }))
    }

    /// Set a channel's preferred posting times (its time slots), used by find_free_slot and
    /// shown on the user's calendar. Changes only Posta's settings, never the platform.
    #[tool(annotations(
        title = "Set time slots",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn set_time_slots(&self, Parameters(args): Parameters<SetTimeSlotsArgs>) -> ToolResult {
        let slots = match &args.times {
            None => None,
            Some(list) => Some(check!(
                list.iter()
                    .map(|t| posta_core::channel_org::parse_slot(t))
                    .collect::<Result<Vec<_>, _>>()
            )),
        };
        let c = core!(self.posta.set_time_slots(&args.channel_id, slots).await);
        json_result(&json!({ "channel": view::channel_view(&c) }))
    }

    /// Show a channel under another name in Posta (in the app and in these tools). The
    /// account's name on the platform does not change. null or "" goes back to it.
    #[tool(annotations(
        title = "Rename channel in Posta",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn rename_channel(&self, Parameters(args): Parameters<RenameChannelArgs>) -> ToolResult {
        let c = core!(
            self.posta
                .set_channel_name(&args.channel_id, args.name.as_deref())
                .await
        );
        json_result(&json!({ "channel": view::channel_view(&c) }))
    }

    /// Put a channel in a customer group (a client or brand), or take it out. Groups narrow
    /// the user's sidebar, calendar and channel picker in the Posta app.
    #[tool(annotations(
        title = "Set channel group",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn set_channel_group(
        &self,
        Parameters(args): Parameters<SetChannelGroupArgs>,
    ) -> ToolResult {
        let group = match args.group.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(name) => Some(core!(self.posta.create_customer(name).await)),
        };
        let c = core!(
            self.posta
                .set_channel_customer(&args.channel_id, group.as_ref().map(|g| g.id.as_str()))
                .await
        );
        let mut v = view::channel_view(&c);
        if let Some(g) = &group {
            v["group"] = json!(g.name);
        }
        json_result(&json!({ "channel": v }))
    }
}

fn series_view(s: &posta_core::Series) -> Value {
    let mut v = json!({
        "id": s.id,
        "repeats": posta_core::series::describe(&s.repeat),
        "rule": s.repeat,
        "channelIds": s.post.channel_ids,
        "content": s.post.content,
        "tags": s.tags,
        "firstAt": time::utc(s.starts_at),
    });
    match s.stopped_at {
        Some(t) => v["stoppedAt"] = json!(time::utc(t)),
        None => {
            v["nextTimes"] = json!(
                std::iter::once(s.last_at)
                    .chain(s.upcoming.iter().copied())
                    .filter(|t| *t > Utc::now())
                    .take(5)
                    .map(time::local)
                    .collect::<Vec<_>>()
            )
        }
    }
    v
}

fn change_view(r: &posta_core::SeriesChange) -> Value {
    json!({
        "recurringPost": series_view(&r.series),
        "replaced": r.replaced,
        "keptEdited": r.kept_edited.iter().map(|p| &p.id).collect::<Vec<_>>(),
        "onPlatform": r.on_platform.iter().map(|p| &p.id).collect::<Vec<_>>(),
        "note": if r.on_platform.is_empty() { Value::Null } else {
            json!("Posts in onPlatform are already held by the platform; change or delete them there.")
        },
    })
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
