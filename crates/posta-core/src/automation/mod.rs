//! Automation (Additions 0.11; see `docs/CONTRACT.md`): posts from RSS and
//! Atom feeds, outgoing webhooks, the optional local HTTP API and media
//! from a web address.
//!
//! Postiz parts mirrored: `autopost.service.ts` (feeds), the post
//! activity's `sendWebhooks` and `webhooks.controller.ts` (webhooks), the
//! public API (`public.integrations.controller.ts`, `upload-from-url`).
//! Differences are listed with each part.

pub mod feed_parse;
mod feeds;
pub mod fetch;
pub mod local_api;
mod webhooks;

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;

use crate::clock::{Sleeper, TokioSleeper};

pub use feeds::{
    DEFAULT_FEED_INTERVAL, DEFAULT_FEED_TEMPLATE, FEED_BODY_LIMIT, MAX_FEED_POSTS_PER_RUN,
    render_template,
};
pub use fetch::Reach;
pub use local_api::{DEFAULT_LOCAL_API_PORT, LOCAL_API_TOKEN_KEY};
pub use webhooks::{MAX_DELIVERY_LOG, WEBHOOK_RETRY_WAITS, sign};

/// Largest file taken from a web address.
pub const MAX_URL_MEDIA_BYTES: u64 = 100 * 1024 * 1024;

/// Migration `automation` (see `db::MIGRATIONS`): feeds, the items seen per
/// feed, webhooks and their delivery log.
pub(crate) const AUTOMATION_MIGRATION: &str = r#"
-- Feeds to post from. `channel_ids` is a JSON array; `mode` is 'draft' or
-- 'nextSlot'. `etag` / `last_modified` make the next fetch conditional.
CREATE TABLE IF NOT EXISTS feeds (
    id               TEXT PRIMARY KEY,
    url              TEXT NOT NULL,
    title            TEXT NOT NULL DEFAULT '',
    channel_ids      TEXT NOT NULL DEFAULT '[]',
    template         TEXT NOT NULL,
    mode             TEXT NOT NULL DEFAULT 'draft',
    enabled          INTEGER NOT NULL DEFAULT 1,
    interval_minutes INTEGER NOT NULL DEFAULT 60,
    etag             TEXT,
    last_modified    TEXT,
    checked_at       TEXT,
    next_check_at    TEXT,
    failures         INTEGER NOT NULL DEFAULT 0,
    last_error       TEXT,
    note             TEXT,
    posted_count     INTEGER NOT NULL DEFAULT 0,
    last_posted_at   TEXT,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
-- Every item a feed has shown, posted or not. The primary key makes
-- posting an item twice impossible: the row is inserted in the same
-- transaction as its posts.
CREATE TABLE IF NOT EXISTS feed_items (
    feed_id  TEXT NOT NULL REFERENCES feeds(id) ON DELETE CASCADE,
    item_key TEXT NOT NULL,
    link     TEXT,
    group_id TEXT,
    seen_at  TEXT NOT NULL,
    PRIMARY KEY (feed_id, item_key)
);
CREATE INDEX IF NOT EXISTS feed_items_link ON feed_items(feed_id, link);

-- Outgoing webhooks. `events` and `channel_ids` (empty: every channel) are
-- JSON arrays. The signing secret is in the keychain, never here.
CREATE TABLE IF NOT EXISTS webhooks (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    url         TEXT NOT NULL,
    events      TEXT NOT NULL DEFAULT '[]',
    channel_ids TEXT NOT NULL DEFAULT '[]',
    enabled     INTEGER NOT NULL DEFAULT 1,
    has_secret  INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
-- The last deliveries of each webhook (no bodies, no secrets).
CREATE TABLE IF NOT EXISTS webhook_deliveries (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    webhook_id  TEXT NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    delivery_id TEXT NOT NULL,
    event       TEXT NOT NULL,
    post_id     TEXT,
    outcome     TEXT NOT NULL,
    attempts    INTEGER NOT NULL DEFAULT 0,
    status_code INTEGER,
    message     TEXT,
    created_at  TEXT NOT NULL,
    finished_at TEXT
);
CREATE INDEX IF NOT EXISTS webhook_deliveries_hook ON webhook_deliveries(webhook_id, id);
"#;

/// What becomes of a feed's new items.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FeedMode {
    /// A draft per item: nothing is published until the person schedules it.
    #[default]
    Draft,
    /// Scheduled at the next free time slot of the feed's channels.
    NextSlot,
}

impl FeedMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FeedMode::Draft => "draft",
            FeedMode::NextSlot => "nextSlot",
        }
    }
    pub fn parse(s: &str) -> Self {
        if s == "nextSlot" {
            FeedMode::NextSlot
        } else {
            FeedMode::Draft
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Feed {
    pub id: String,
    pub url: String,
    /// The feed's own title, as last read.
    pub title: String,
    pub channel_ids: Vec<String>,
    /// Text of each post; `{title}`, `{link}` and `{summary}` are filled in.
    pub template: String,
    pub mode: FeedMode,
    pub enabled: bool,
    pub interval_minutes: u32,
    pub checked_at: Option<DateTime<Utc>>,
    pub next_check_at: Option<DateTime<Utc>>,
    /// Failed checks in a row (the wait doubles with each, up to a day).
    pub failures: u32,
    pub last_error: Option<String>,
    /// `last_error` and `note` as coded messages for the app's translation
    /// ([`crate::messages`]). Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error_coded: Option<crate::messages::Coded>,
    /// A sentence about the last check that found items (skipped ones,
    /// items saved as drafts because they did not pass the checks).
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_coded: Option<crate::messages::Coded>,
    pub posted_count: u32,
    pub last_posted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedInput {
    /// Absent: a new feed.
    #[serde(default)]
    pub id: Option<String>,
    pub url: String,
    #[serde(default)]
    pub channel_ids: Vec<String>,
    /// Absent or blank: [`DEFAULT_FEED_TEMPLATE`].
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub mode: FeedMode,
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Absent: [`DEFAULT_FEED_INTERVAL`]; at least 15.
    #[serde(default)]
    pub interval_minutes: Option<u32>,
}

/// What one check of a feed did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedCheck {
    pub feed: Feed,
    /// The feed answered "not modified" (ETag / Last-Modified).
    pub not_modified: bool,
    /// Items never seen before.
    pub new_items: usize,
    /// Root posts created, one per item and channel.
    pub posts: Vec<crate::Post>,
    /// New items marked as seen without a post (over the per-run limit).
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WebhookEvent {
    #[serde(rename = "post.published")]
    PostPublished,
    #[serde(rename = "post.failed")]
    PostFailed,
    /// Posta could not confirm the post went out, or it was interrupted.
    #[serde(rename = "post.needs_attention")]
    PostNeedsAttention,
    /// Sent by "Send test".
    #[serde(rename = "test")]
    Test,
}

impl WebhookEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            WebhookEvent::PostPublished => "post.published",
            WebhookEvent::PostFailed => "post.failed",
            WebhookEvent::PostNeedsAttention => "post.needs_attention",
            WebhookEvent::Test => "test",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: String,
    pub name: String,
    pub url: String,
    pub events: Vec<WebhookEvent>,
    /// Empty: posts on every channel.
    pub channel_ids: Vec<String>,
    pub enabled: bool,
    /// A signing secret is saved (in the keychain); it is never returned.
    pub has_secret: bool,
    pub last_delivery: Option<WebhookDelivery>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    pub url: String,
    pub events: Vec<WebhookEvent>,
    #[serde(default)]
    pub channel_ids: Vec<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Absent: keep the saved secret. `""`: remove it. Otherwise: the new
    /// secret (at least 16 characters).
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDelivery {
    pub id: i64,
    pub webhook_id: String,
    /// Sent as `X-Posta-Delivery`; the same on every retry.
    pub delivery_id: String,
    pub event: String,
    pub post_id: Option<String>,
    /// `sending`, `delivered` or `failed`.
    pub outcome: String,
    pub attempts: u32,
    pub status_code: Option<u16>,
    /// What went wrong, in a sentence (never the answer's body).
    pub message: Option<String>,
    /// `message` as a coded message for the app's translation. Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_coded: Option<crate::messages::Coded>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalApiStatus {
    pub enabled: bool,
    pub port: u16,
    /// Listening now, in this process.
    pub running: bool,
    /// `http://127.0.0.1:<port>` while running.
    pub address: Option<String>,
    /// Why it could not start (the port taken, for example).
    pub error: Option<String>,
    pub has_token: bool,
}

/// The result of changing the local API settings. `token` is present only
/// when a new access key was made: it is shown once and never again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalApiChange {
    pub status: LocalApiStatus,
    pub token: Option<String>,
}

/// In-process automation state, one per [`crate::Posta`].
pub(crate) struct State {
    pub(crate) sleeper: Mutex<Arc<dyn Sleeper>>,
    pub(crate) deliveries: Mutex<Vec<JoinHandle<()>>>,
    pub(crate) api: tokio::sync::Mutex<Option<local_api::Running>>,
    pub(crate) api_error: Mutex<Option<String>>,
    /// One feed check at a time in this process.
    pub(crate) feed_lock: tokio::sync::Mutex<()>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sleeper: Mutex::new(Arc::new(TokioSleeper)),
            deliveries: Mutex::new(Vec::new()),
            api: tokio::sync::Mutex::new(None),
            api_error: Mutex::new(None),
            feed_lock: tokio::sync::Mutex::new(()),
        }
    }
}

impl crate::Posta {
    /// Replaces how automation waits between webhook retries (tests).
    pub fn set_automation_sleeper(&self, sleeper: Arc<dyn Sleeper>) {
        *self.inner.automation.sleeper.lock().unwrap() = sleeper;
    }

    pub(crate) fn automation_sleeper(&self) -> Arc<dyn Sleeper> {
        self.inner.automation.sleeper.lock().unwrap().clone()
    }

    /// Downloads an image or video from `url` into the media library.
    /// `http(s)` only, at most [`MAX_URL_MEDIA_BYTES`]; the answer must say
    /// it is an image or a video, and the bytes must be one Posta accepts.
    /// With [`Reach::PublicOnly`] (the MCP server, the local HTTP API)
    /// addresses on this computer or a private network are refused, after
    /// the name is resolved and on every redirect.
    pub async fn upload_media_from_url(
        &self,
        url: &str,
        reach: Reach,
    ) -> crate::Result<crate::Media> {
        let resp = fetch::request(
            reqwest::Method::GET,
            url,
            &[("Accept", "image/*, video/*".into())],
            None,
            &fetch::Limits {
                max_bytes: MAX_URL_MEDIA_BYTES,
                timeout: std::time::Duration::from_secs(120),
                reach,
                follow_redirects: true,
            },
        )
        .await?;
        if !(200..300).contains(&resp.status) {
            return Err(crate::Error::Invalid(format!(
                "the address answered with status {}",
                resp.status
            )));
        }
        let ctype = resp
            .headers
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !(ctype.starts_with("image/") || ctype.starts_with("video/")) {
            return Err(crate::Error::Invalid(format!(
                "the address is not an image or a video (it is {})",
                if ctype.is_empty() {
                    "of an unknown type"
                } else {
                    &ctype
                }
            )));
        }
        // The last part of the address, as the file's name (for search).
        let name = resp
            .url
            .path_segments()
            .and_then(|mut s| s.next_back())
            .map(|s| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .into_owned()
            })
            .filter(|s| !s.trim().is_empty());
        self.import_media_bytes(&resp.body, name.as_deref()).await
    }
}
