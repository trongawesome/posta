//! The provider interface (Postiz's `SocialProvider`, in Rust) and the
//! registry of available providers.
//!
//! Adding a platform: write `providers/<name>.rs` with a `register` function
//! and add its name to the `providers!` list below. See
//! `docs/PROVIDER-GUIDE.md`.

pub mod http;
pub mod insights;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::media_host::MediaHost;
pub use crate::oauth::{
    AppCredentials, AuthorizeRequest, OAuthSpec, Pkce, RedirectStyle, ServerSignIn, TokenSet,
};
pub use posta_text::{Editor, MentionFormat};

pub use crate::types::MentionCandidate;
use crate::types::{
    AccountOption, ConnectionMethod, Fields, LiveEditInfo, PlatformPostsInfo, PlatformScheduling,
    ProviderInfo, SettingField, ToolSpec,
};

/// Declares the built-in provider modules and registers them. Each module
/// has `pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>>`
/// (a `Vec` for one that connects in several ways).
/// **Adding a provider is one line here.**
macro_rules! providers {
    ($($m:ident),* $(,)?) => {
        $(pub mod $m;)*
        /// The provider modules in the `providers!` list, in order. A
        /// module's provider id is its name with `_` written as `-`
        /// (`pinterest` also has `pinterest-sandbox`).
        pub const BUILTIN_MODULES: &[&str] = &[$(stringify!($m)),*];

        fn builtin(env: &ProviderEnv) -> Vec<Arc<dyn Provider>> {
            let mut v: Vec<Arc<dyn Provider>> = Vec::new();
            $( v.extend($m::register(env)); )*
            v
        }
    };
}

providers! {
    bluesky,
    linkedin,
    instagram,
    instagram_facebook,
    instagram_unified,
    threads,
    mastodon,
    facebook,
    mock,
    mock_oauth,
    mock_upload,
    x,
    tiktok,
    youtube,
    pinterest,
}

/// What a provider's `register` function gets.
#[derive(Clone)]
pub struct ProviderEnv {
    /// Shared HTTP client with Postiz's retry rules.
    pub http: http::HttpClient,
    /// `POSTA_ENABLE_MOCK=1`: register the test providers.
    pub mock_enabled: bool,
}

/// Credentials and connection data for one channel, kept in the secret store.
pub type Secrets = serde_json::Map<String, Value>;

/// Typed provider failures. The scheduler decides what to do with each:
///
/// | Error | Meaning | Scheduler action |
/// |---|---|---|
/// | `RefreshToken` | credentials expired | refresh once and retry, else `failed` + reconnect |
/// | `BadBody` | platform rejected the post | `failed` with the message |
/// | `Retryable` | nothing was published (never sent, or rejected transiently) | retry, bounded |
/// | `Disconnected` | channel unusable until reconnected | `failed` + `needsReconnect` |
/// | `Unknown` | the request may have reached the platform | `needs_review`, never retried |
/// | `MediaHostRequired` | media must be at a public URL and no bucket is set up | `failed`, nothing sent |
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum ProviderError {
    #[error("The sign-in for this channel has expired")]
    RefreshToken,
    #[error("{}", crate::error::sentence(.0))]
    BadBody(String),
    #[error("Temporary failure: {0}")]
    Retryable(String),
    #[error("Channel disconnected: {0}")]
    Disconnected(String),
    #[error("Unknown outcome: {0}")]
    Unknown(String),
    /// Addition: the platform fetches media by URL and no storage bucket is
    /// configured. The message names the platform.
    #[error("{}", crate::error::sentence(.0))]
    MediaHostRequired(String),
}

impl ProviderError {
    pub fn code(&self) -> &'static str {
        match self {
            ProviderError::RefreshToken => "provider_refresh_token",
            ProviderError::BadBody(_) => "provider_bad_body",
            ProviderError::Retryable(_) => "provider_retryable",
            ProviderError::Disconnected(_) => "provider_disconnected",
            ProviderError::Unknown(_) => "provider_unknown",
            ProviderError::MediaHostRequired(_) => "media_host_required",
        }
    }
}

/// Account details returned by a successful connect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountDetails {
    /// The platform's stable id for the account (Bluesky DID, Mastodon account id).
    pub external_id: String,
    pub name: String,
    pub username: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Connected {
    pub account: AccountDetails,
    pub secrets: Secrets,
}

/// A media file ready to send.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaFile {
    pub path: PathBuf,
    pub mime: String,
    pub alt: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// For a video: an image chosen as its cover. Addition (0.13).
    pub thumbnail: Option<Box<MediaFile>>,
    /// For a video: the frame chosen as its cover, in milliseconds.
    /// Addition (0.13).
    pub thumbnail_ms: Option<u64>,
}

/// What a provider is asked to publish.
#[derive(Debug, Clone, PartialEq)]
pub struct OutgoingPost {
    /// Posta's post id; stable across attempts, usable as an idempotency key.
    pub post_id: String,
    pub content: String,
    pub media: Vec<MediaFile>,
    pub settings: Value,
}

/// What a provider's checks see besides the post (`validate_with`,
/// `max_length_for`, `needs_media_host_for`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ValidationContext {
    /// The post is a thread reply (a comment on platforms that thread with
    /// comments).
    pub is_reply: bool,
    /// The channel's stored data without credentials (see
    /// [`public_channel_data`]), such as X's `verified`. Empty when the
    /// check runs without a channel.
    pub channel: Secrets,
    /// A storage bucket (media host) is set up.
    pub has_media_host: bool,
    /// The settings of the thread's first post (for the first post, its own
    /// settings). Replies are stored without settings of their own, so a
    /// per-post choice such as X's "Verified account" is read from here.
    pub root_settings: Value,
}

impl ValidationContext {
    /// A setting of the thread's first post (`Null` if absent).
    pub fn root_setting(&self, key: &str) -> &Value {
        self.root_settings.get(key).unwrap_or(&Value::Null)
    }

    /// A stored channel value (`Null` if absent).
    pub fn channel_value(&self, key: &str) -> &Value {
        self.channel.get(key).unwrap_or(&Value::Null)
    }
}

/// Channel data key: the permissions the platform reported as granted at
/// sign-in (a list of names). Channels connected before Posta recorded it
/// have none; checks then let the platform decide.
pub const GRANTED_SCOPES: &str = "grantedScopes";

/// Whether the channel is known to lack `permission`: it recorded what was
/// granted at sign-in (`GRANTED_SCOPES`) and `permission` is not in it.
/// Unknown (nothing recorded) counts as not lacking.
pub fn lacks_permission(ctx: &ValidationContext, permission: &str) -> bool {
    match ctx.channel_value(GRANTED_SCOPES).as_array() {
        Some(granted) => !granted.iter().any(|g| g.as_str() == Some(permission)),
        None => false,
    }
}

/// The channel's stored data a check may see: everything except tokens,
/// passwords, secrets and the app credentials.
pub fn public_channel_data(secrets: &Secrets) -> Secrets {
    secrets
        .iter()
        .filter(|(k, _)| {
            let k = k.to_ascii_lowercase();
            !(k == "app"
                || k.contains("token")
                || k.contains("secret")
                || k.contains("password")
                || k.contains("verifier"))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The one length check, for every provider: the text as the platform
/// counts it (`text_length`) against `max_length_for` (0: no limit).
pub fn check_length(
    p: &dyn Provider,
    ctx: &ValidationContext,
    post: &OutgoingPost,
) -> Result<(), String> {
    let max = p.max_length_for(ctx, post);
    if max == 0 {
        return Ok(());
    }
    let n = p.text_length(&post.content);
    if n <= max {
        return Ok(());
    }
    use crate::messages::Msg;
    let platform = p.info().name;
    let (max, count) = (max, n);
    Err(match (ctx.is_reply, p.length_hint(ctx, post, n)) {
        (false, None) => Msg::PostsTooLong {
            platform,
            max,
            count,
        },
        (true, None) => Msg::RepliesTooLong {
            platform,
            max,
            count,
        },
        (false, Some(h)) => Msg::PostsTooLongHint {
            platform,
            max,
            count,
            hint: h.into(),
        },
        (true, Some(h)) => Msg::RepliesTooLongHint {
            platform,
            max,
            count,
            hint: h.into(),
        },
    }
    .into())
}

/// What a platform takes as one video; `None` where it publishes no limit
/// or contradicts itself. Platforms write "GB" and "MB" without saying how
/// many bytes, so these are the smaller reading (1 GB = 1,000,000,000).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoLimits {
    pub bytes: Option<u64>,
    pub minutes: Option<u64>,
}

/// Every provider check on one post, in order: length, then the
/// provider's own rules.
pub fn check_post(
    p: &dyn Provider,
    ctx: &ValidationContext,
    post: &OutgoingPost,
) -> Result<(), String> {
    check_length(p, ctx, post)?;
    p.validate_with(ctx, post)?;
    check_videos(p, ctx, post)
}

/// Every video against the platform's size and length. A file that can't be
/// read, or doesn't say how long it is, is left to the platform.
fn check_videos(
    p: &dyn Provider,
    ctx: &ValidationContext,
    post: &OutgoingPost,
) -> Result<(), String> {
    let limits = p.video_limits(ctx, post);
    let videos = post.media.iter().filter(|m| m.mime.starts_with("video/"));
    for m in videos {
        if let Some(max) = limits.bytes
            && let Ok(size) = std::fs::metadata(&m.path).map(|f| f.len())
            && size > max
        {
            return Err(crate::messages::Msg::VideoTooLarge {
                platform: p.info().name,
                max: max / 1_000_000,
                size: size.div_ceil(1_000_000),
            }
            .into());
        }
        // Export tools overshoot by a few frames; under a second is let go.
        if let Some(max) = limits.minutes
            && let Some(length) = crate::video_length::video_length(&m.path)
            && length.as_secs() > max * 60
        {
            let s = length.as_secs();
            return Err(crate::messages::Msg::VideoTooLong {
                platform: p.info().name,
                max,
                length: format!("{}:{:02}", s / 60, s % 60),
            }
            .into());
        }
    }
    Ok(())
}

/// A post already on the platform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub id: String,
    pub url: String,
    /// Provider-specific data needed to reply to this post later
    /// (for example Bluesky's `uri` and `cid`).
    #[serde(default)]
    pub meta: Value,
}

/// A post on the platform, as the account's recent posts list it
/// (`Provider::recent_posts`; Postiz `missing()` returns `{id, url}`).
/// Addition (0.18).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePost {
    /// The platform's id, as Posta stores it for a post it published (the
    /// `Release::id` the provider's publish would have returned).
    pub id: String,
    /// The post's address on the platform (may be empty when the platform
    /// gives none).
    pub url: String,
    /// The post's text as plain text (may be empty).
    pub text: String,
    /// When the platform says the post was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTime<Utc>>,
    /// A small picture of the post's first image or video, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_thumb: Option<String>,
    /// What Posta stores with the release (`Release::meta`), such as
    /// Bluesky's `uri` and `cid`, so replies can follow it.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub meta: Value,
}

impl RemotePost {
    /// The release Posta stores when this post is connected.
    pub fn release(&self) -> Release {
        Release {
            id: self.id.clone(),
            url: self.url.clone(),
            meta: self.meta.clone(),
        }
    }
}

/// What `resolve_release` found out about a published post whose stored id
/// is provisional (Postiz `resolveReleaseId`). Addition (0.18).
#[derive(Debug, Clone, PartialEq)]
pub enum ReleaseCheck {
    /// The platform's final id and address.
    Resolved(Release),
    /// No final id yet; ask again later.
    NotYet,
    /// The post will never get one (the reason, in words).
    Never(String),
}

/// Release meta key: the stored id is provisional and the scheduler asks
/// `resolve_release` for the final one (TikTok's publish id until
/// moderation gives the video its id). Addition (0.18).
pub const PROVISIONAL: &str = "provisional";

/// Whether a stored release is provisional ([`PROVISIONAL`]).
pub fn is_provisional(meta: &Value) -> bool {
    meta.get(PROVISIONAL).and_then(Value::as_bool) == Some(true)
}

/// A comment watch for the relay ([`Provider::relay_watch`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RelayWatch {
    /// The `watch` object the relay interprets (no secret in it).
    pub watch: Value,
    /// The token both requests use.
    pub token: String,
    /// When the token runs out, if known.
    pub token_expires_at: Option<DateTime<Utc>>,
}

/// A platform's time stamp: RFC 3339 (`2026-06-01T12:00:00.000Z`), Graph
/// API's `2026-06-01T12:00:00+0000`, or Unix seconds (a number or digits).
pub(crate) fn parse_time(v: &Value) -> Option<DateTime<Utc>> {
    if let Some(n) = v.as_i64() {
        return DateTime::from_timestamp(n, 0);
    }
    let s = v.as_str()?.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    if let Ok(d) = DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z") {
        return Some(d.with_timezone(&Utc));
    }
    s.parse::<i64>()
        .ok()
        .and_then(|n| DateTime::from_timestamp(n, 0))
}

/// `v[key]` as a string, or empty.
pub(crate) fn str_of(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A listing's error for an HTTP 403 (a sign-in without read access).
pub(crate) fn listing_forbidden(platform: &str) -> http::Classified {
    http::Classified::BadBody(format!(
        "{platform} did not let Posta read your posts with this sign-in. Reconnect the channel and allow reading"
    ))
}

/// Where a thread reply goes.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplyTo {
    pub root: Release,
    pub parent: Release,
}

/// What `publish_with` / `comment_with` returned.
#[derive(Debug, Clone, PartialEq)]
pub enum PublishResult {
    /// The post is live (or, with `ctx.scheduled_for()`, held by the platform).
    Done(Release),
    /// The platform accepted the post and is still processing it. The data is
    /// opaque to Posta, stored, and handed to `check_status` / `finalize`.
    Pending(Value),
}

/// Result of `check_status` / `finalize` (Postiz's `PendingCheckResponse`).
///
/// Contract (from Postiz): once `finalize`'s mutations went through on the
/// platform, `check_status` must return `Completed`, never `Ready` again, or a
/// retried `finalize` could publish twice.
#[derive(Debug, Clone, PartialEq)]
pub enum PendingCheck {
    /// Still processing: poll again later with this (possibly updated) data.
    Pending(Value),
    /// Processing done: call `finalize` with this data.
    Ready(Value),
    /// Published.
    Completed(Release),
    /// The platform turned it down, or nothing of it can be there: it will
    /// not go out. For an upload whose last piece may have been sent
    /// ([`UploadProgress::may_exist`]) only this fails the post; a refused
    /// request (`BadBody`) doesn't say what became of it.
    Failed(String),
}

/// Where an upload stands ([`Provider::upload_progress`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadProgress {
    pub sent: u64,
    pub total: u64,
    /// The last piece may have been sent, so the post may exist on the
    /// platform. While this is false, stopping leaves nothing behind.
    pub may_exist: bool,
}

/// What was left of a stopped upload ([`Provider::abandon_upload`]).
#[derive(Debug, Clone)]
pub enum Abandoned {
    /// Nothing is on the platform.
    Nothing,
    /// It landed and is public: the post was sent.
    AlreadyPublic(Release),
}

/// What a platform says of a post it held ([`Provider::held_state`]).
#[derive(Debug, Clone)]
pub enum HeldState {
    /// It went out, `at` when the platform says so. Also for one only some
    /// people can see, which was there all along.
    Public {
        release: Release,
        at: Option<DateTime<Utc>>,
    },
    /// Still held, until then.
    Held(DateTime<Utc>),
    /// There, but it will not go out by itself any more.
    Unscheduled,
    /// Deleted.
    Gone,
    /// The platform refused it: the reason, as a sentence for the person.
    Rejected(String),
}

/// The result of changing or cancelling a post the platform holds.
#[derive(Debug, Clone)]
pub enum HeldResult {
    Done(Release),
    /// It was public before anything changed.
    AlreadyPublic(Release),
}

/// Called with each key uploaded to the media host.
pub(crate) type HostedHook = Arc<dyn Fn(&str) + Send + Sync>;
/// Whether the person asked to stop this post's upload.
pub(crate) type StopHook = Arc<dyn Fn() -> bool + Send + Sync>;
/// Called with (sent, total) bytes after a piece of an upload arrived.
pub(crate) type UploadedHook = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// Everything a provider call may need besides secrets and the post. Cheap to
/// clone.
#[derive(Clone)]
pub struct ProviderContext {
    http: http::HttpClient,
    now: DateTime<Utc>,
    post_id: Option<String>,
    scheduled_for: Option<DateTime<Utc>>,
    media_host: Option<Arc<dyn MediaHost>>,
    platform: String,
    hosted: Arc<Mutex<Vec<String>>>,
    on_hosted: Option<HostedHook>,
    temp_dir: Option<PathBuf>,
    stop: Option<StopHook>,
    on_uploaded: Option<UploadedHook>,
}

impl ProviderContext {
    /// A context with no media host, `now` = wall clock.
    pub fn new(http: http::HttpClient) -> Self {
        Self {
            http,
            now: Utc::now(),
            post_id: None,
            scheduled_for: None,
            media_host: None,
            platform: "This platform".into(),
            hosted: Arc::new(Mutex::new(Vec::new())),
            on_hosted: None,
            temp_dir: None,
            stop: None,
            on_uploaded: None,
        }
    }
    pub(crate) fn on_stop(mut self, f: StopHook) -> Self {
        self.stop = Some(f);
        self
    }
    /// The person edits or deletes this post while it is being uploaded: send
    /// nothing more and return what `finalize` has so far. Ask before every
    /// piece.
    pub fn stop_requested(&self) -> bool {
        self.stop.as_ref().is_some_and(|f| f())
    }
    pub(crate) fn on_uploaded(mut self, f: UploadedHook) -> Self {
        self.on_uploaded = Some(f);
        self
    }
    /// The platform has `sent` of the upload's `total` bytes. Call it after
    /// every piece, so the person sees the upload move during a long
    /// `finalize`.
    pub fn uploaded(&self, sent: u64, total: u64) {
        if let Some(f) = &self.on_uploaded {
            f(sent, total);
        }
    }
    /// Where providers write temporary files (converted images): the
    /// workspace's `tmp/` folder. Without one, the system's.
    pub fn with_temp_dir(mut self, dir: PathBuf) -> Self {
        self.temp_dir = Some(dir);
        self
    }
    /// A new temporary file path ending in `.{ext}`, in the workspace's
    /// `tmp/` folder (made if missing). The caller removes the file; files
    /// left by a crash are removed when the workspace is opened later.
    pub fn temp_file(&self, prefix: &str, ext: &str) -> Result<PathBuf, ProviderError> {
        let dir = self.temp_dir.clone().unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir).map_err(|e| {
            ProviderError::Retryable(format!("could not make a temporary folder: {e}"))
        })?;
        Ok(dir.join(format!("{prefix}-{}.{ext}", uuid::Uuid::new_v4())))
    }
    pub fn with_media_host(mut self, host: Option<Arc<dyn MediaHost>>) -> Self {
        self.media_host = host;
        self
    }
    pub fn with_now(mut self, now: DateTime<Utc>) -> Self {
        self.now = now;
        self
    }
    pub fn with_post_id(mut self, id: &str) -> Self {
        self.post_id = Some(id.into());
        self
    }
    pub fn with_scheduled_for(mut self, at: Option<DateTime<Utc>>) -> Self {
        self.scheduled_for = at;
        self
    }
    /// Platform name used in user-facing messages.
    pub fn with_platform(mut self, name: &str) -> Self {
        self.platform = name.into();
        self
    }
    pub(crate) fn on_hosted(mut self, f: HostedHook) -> Self {
        self.on_hosted = Some(f);
        self
    }

    /// The shared HTTP client (retries and error classification).
    pub fn http(&self) -> &http::HttpClient {
        &self.http
    }
    /// The current time (simulated in tests).
    pub fn now(&self) -> DateTime<Utc> {
        self.now
    }
    /// Posta's post id, when publishing.
    pub fn post_id(&self) -> Option<&str> {
        self.post_id.as_deref()
    }
    /// Set when the post is handed to the platform to publish at this time
    /// (only for providers with `platform_scheduling`).
    pub fn scheduled_for(&self) -> Option<DateTime<Utc>> {
        self.scheduled_for
    }
    pub fn has_media_host(&self) -> bool {
        self.media_host.is_some()
    }
    /// Storage keys uploaded through this context.
    pub fn hosted_keys(&self) -> Vec<String> {
        self.hosted.lock().unwrap().clone()
    }

    /// The file's size, after checking it is a regular file within the
    /// cap for its type (`media::max_bytes`).
    pub fn media_len(&self, m: &MediaFile) -> Result<u64, ProviderError> {
        let (_, size) = crate::media::open_regular_file(&m.path).map_err(|e| {
            ProviderError::BadBody(format!(
                "could not read the media file {}: {e}",
                m.path.display()
            ))
        })?;
        if size > crate::media::max_bytes(&m.mime) {
            return Err(ProviderError::BadBody(
                crate::media::too_large(&m.mime, size).to_string(),
            ));
        }
        Ok(size)
    }

    /// The file's bytes, for platforms that take uploads. The file must be
    /// a regular file within the cap for its type; that is checked before
    /// anything is read.
    pub async fn media_bytes(&self, m: &MediaFile) -> Result<Vec<u8>, ProviderError> {
        use tokio::io::AsyncReadExt;
        let err = |e: std::io::Error| {
            ProviderError::BadBody(format!(
                "could not read the media file {}: {e}",
                m.path.display()
            ))
        };
        let size = self.media_len(m)?;
        let file = tokio::fs::File::open(&m.path).await.map_err(err)?;
        let mut out = Vec::with_capacity(size as usize);
        // Never more than the size checked, plus one byte to notice a file
        // that grew since.
        file.take(size + 1)
            .read_to_end(&mut out)
            .await
            .map_err(err)?;
        if out.len() as u64 != size {
            return Err(ProviderError::BadBody(format!(
                "the media file {} changed while it was being sent",
                m.path.display()
            )));
        }
        Ok(out)
    }

    /// `len` bytes of the file from `offset`, for uploads sent in parts
    /// (call [`ProviderContext::media_len`] first).
    pub async fn media_chunk(
        &self,
        m: &MediaFile,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, ProviderError> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let err = |e: std::io::Error| {
            ProviderError::BadBody(format!(
                "could not read the media file {}: {e}",
                m.path.display()
            ))
        };
        let mut file = tokio::fs::File::open(&m.path).await.map_err(err)?;
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(err)?;
        let mut buf = vec![0u8; len];
        file.read_exact(&mut buf).await.map_err(err)?;
        Ok(buf)
    }

    /// Uploads the file to the user's storage bucket and returns a URL the
    /// platform can fetch (the bucket's public URL, or a presigned link valid
    /// for about 15 minutes). Posta deletes the object once the post is
    /// published or has failed. Without a bucket: `MediaHostRequired`.
    pub async fn public_url(&self, m: &MediaFile) -> Result<String, ProviderError> {
        let Some(host) = &self.media_host else {
            return Err(ProviderError::MediaHostRequired(format!(
                "{} fetches media from a web address. Connect a storage bucket in Settings, then try again",
                self.platform
            )));
        };
        let bytes = self.media_bytes(m).await?;
        let ext = m
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin")
            .to_string();
        let key = format!(
            "posta/{}/{}.{ext}",
            self.post_id.as_deref().unwrap_or("unsorted"),
            uuid::Uuid::new_v4()
        );
        // Record first: if the upload half-succeeds, cleanup still tries.
        self.hosted.lock().unwrap().push(key.clone());
        if let Some(f) = &self.on_hosted {
            f(&key);
        }
        host.upload(&key, bytes, &m.mime).await
    }
}

/// A platform. Every method except `info` has a default, so a provider only
/// writes what its platform needs. The Postiz names are given for reference.
///
/// Fields sign-in (paste a token): implement `connect`. Browser sign-in:
/// return `Some` from `oauth` and implement `oauth_connect`.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Static description. Leave the addition fields at their default; the
    /// facade fills them from the methods below.
    fn info(&self) -> ProviderInfo;

    /// How many publishes may run at once for this provider.
    fn max_concurrent(&self) -> usize {
        1
    }

    // ------------------------------------------------------------- text

    /// How composer HTML is converted for this platform (Postiz `editor`).
    fn editor(&self) -> Editor {
        Editor::Normal
    }

    /// How mentions are written (Postiz `mentionFormat`).
    fn mention_format(&self) -> Option<MentionFormat> {
        None
    }

    /// Keep `<img>` in `html` output (Postiz `inlineImages(settings)`).
    fn inline_images(&self, _settings: &Value) -> bool {
        false
    }

    // ------------------------------------------------------------ checks

    /// Checks a post before it is scheduled (and again before it is sent).
    /// `post.content` is already converted for the platform and
    /// `post.settings` holds the post's settings. Returns a user-facing
    /// message (Postiz `checkValidity` + DTO validation).
    fn validate(&self, _post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        Ok(())
    }

    /// `validate` with the channel's stored data, whether a bucket is set up,
    /// and the thread's first-post settings. The core calls this one (after
    /// the length check, which it does itself with `max_length_for`); the
    /// default calls `validate`.
    fn validate_with(&self, ctx: &ValidationContext, post: &OutgoingPost) -> Result<(), String> {
        self.validate(post, ctx.is_reply)
    }

    /// The length of `text` as the platform counts it. Default: UTF-16 code
    /// units, or X's weighted count for `x` (`posta_text::count_length`).
    fn text_length(&self, text: &str) -> usize {
        crate::text::count_length(&self.info().id, text).max(0) as usize
    }

    /// How `text_length` counts, in words a person understands (shown next
    /// to counts). Override it together with `text_length`. Default: the
    /// description of the default count.
    fn length_rule(&self) -> String {
        match self.info().id.as_str() {
            "x" => "X weighted count: every link counts as 23, most emoji and CJK characters count as 2".into(),
            "threads" => "Unicode characters (code points)".into(),
            _ => "UTF-16 units (most emoji count as 2)".into(),
        }
    }

    /// The most `text_length` this post may have; 0 for no limit. Default:
    /// `info().max_length`. The core enforces it for every provider.
    fn max_length_for(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> usize {
        self.info().max_length
    }

    /// An extra sentence for the too-long message (X: how to allow 4,000).
    fn length_hint(
        &self,
        _ctx: &ValidationContext,
        _post: &OutgoingPost,
        _length: usize,
    ) -> Option<String> {
        None
    }

    /// The largest and longest video this post may have, from the platform's
    /// published limits. The core checks it for every provider. Default: no
    /// limit known.
    fn video_limits(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> VideoLimits {
        VideoLimits::default()
    }

    /// Per-post settings the composer shows. Required fields, select options
    /// and lengths are checked by the core before `validate`.
    fn settings_fields(&self) -> Vec<SettingField> {
        Vec::new()
    }

    /// The platform holds scheduled posts itself (Facebook). When set, a
    /// scheduled root post without replies is handed over early with
    /// `ctx.scheduled_for()` and its `sendFrom` is `platform`.
    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        None
    }

    /// [`Provider::platform_scheduling`] for one post, by its settings:
    /// `None` keeps that post on this computer, sent at its time (Facebook
    /// stories and posts labelled as made with AI, which the platform can't
    /// hold). Addition 0.15. Default: `platform_scheduling()`.
    fn platform_scheduling_for(&self, _settings: &Value) -> Option<PlatformScheduling> {
        self.platform_scheduling()
    }

    /// Whether a post can repeat (`create_series`). Default: yes.
    fn repeats(&self) -> bool {
        true
    }

    /// Media must be at a public URL (`ctx.public_url`). Used to tell the
    /// user to connect a bucket before scheduling.
    fn needs_media_host(&self) -> bool {
        false
    }

    /// Whether this post needs a storage bucket, decided per post: the core
    /// refuses to schedule it while none is set up. Default: the post has
    /// media and `needs_media_host()` (or `info().needs_media_host`).
    fn needs_media_host_for(&self, _ctx: &ValidationContext, post: &OutgoingPost) -> bool {
        !post.media.is_empty() && (self.needs_media_host() || self.info().needs_media_host)
    }

    // ------------------------------------------------------- fields sign-in

    /// Signs in with the user's fields.
    async fn connect(&self, _fields: &Fields) -> Result<Connected, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform connects through the browser; use Connect instead".into(),
        ))
    }

    // ------------------------------------------------------- browser sign-in

    /// OAuth settings. `Some` makes this an `oauth` provider; `info().fields`
    /// are then the app credentials (keys `client_id`, `client_secret`).
    fn oauth(&self) -> Option<OAuthSpec> {
        None
    }

    /// Sign-in URL parameters that come from the app's own fields (Meta's
    /// `config_id` for Facebook Login for Business). Added to
    /// `extra_auth_params` before [`Provider::authorize_url`]. Default none.
    fn app_auth_params(&self, _app: &AppCredentials) -> Vec<(String, String)> {
        Vec::new()
    }

    /// The URL the browser opens (Postiz `generateAuthUrl`). The default
    /// builds the standard query from the spec.
    fn authorize_url(&self, spec: &OAuthSpec, req: &AuthorizeRequest) -> String {
        crate::oauth::standard_authorize_url(spec, req)
    }

    /// Exchanges the callback's code for tokens (Postiz `authenticate`, first
    /// half). The default is a standard form POST to `spec.token_url`.
    async fn exchange_code(
        &self,
        ctx: &ProviderContext,
        spec: &OAuthSpec,
        app: &AppCredentials,
        code: &str,
        code_verifier: Option<&str>,
        redirect_uri: &str,
    ) -> Result<TokenSet, ProviderError> {
        crate::oauth::exchange_code(ctx.http(), spec, app, code, code_verifier, redirect_uri).await
    }

    /// Looks up the signed-in account and builds the channel's secrets
    /// (Postiz `authenticate`, second half). Store the tokens with
    /// [`TokenSet::into_secrets`] so the core can refresh them.
    async fn oauth_connect(
        &self,
        _ctx: &ProviderContext,
        _app: &AppCredentials,
        _tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform does not support browser sign-in".into(),
        ))
    }

    /// One of several ways to connect the same platform (Instagram through
    /// Facebook Login or through Instagram Login): the UI shows the group
    /// once and offers its methods. Default: `None`, a platform of its own.
    fn connection_method(&self) -> Option<ConnectionMethod> {
        None
    }

    /// Another provider whose saved app credentials this one can use when
    /// none are saved for it (both sign in with the same developer app).
    /// `begin_connect` falls back to them for fields left empty. Default:
    /// `None`.
    fn shares_app_with(&self) -> Option<&'static str> {
        None
    }

    /// For a platform that ends a sign-in nobody renews: how much of the
    /// access token's life may be left when the scheduler renews the sign-in
    /// of a channel that isn't used. Default: `None`, renewed only when used.
    fn renew_idle(&self) -> Option<chrono::Duration> {
        None
    }

    // ------------------------------------------- browser sign-in per server

    /// The person signs in on a server they name (Mastodon and servers with
    /// the same API): `Posta::begin_server_connect`. `Some` describes it for
    /// the setup screen. Default: `None`. Addition (0.18).
    fn server_sign_in(&self) -> Option<crate::types::ServerSignInInfo> {
        None
    }

    /// Checks the server address the person typed and returns the server's
    /// base address (`https://mastodon.social`). Nothing is sent. The error
    /// is a sentence for the person.
    fn check_server(&self, _input: &str) -> Result<String, String> {
        Err("this platform does not sign in on a server you name".into())
    }

    /// Prepares a sign-in on `server` (as `check_server` returned it): the
    /// server's sign-in addresses and PKCE, and the app credentials to use.
    /// `saved` is what an earlier call returned for this server (kept by the
    /// core per server); reuse it when it still fits, else register Posta
    /// on the server again.
    async fn prepare_server_sign_in(
        &self,
        _ctx: &ProviderContext,
        _server: &str,
        _saved: Option<&Fields>,
    ) -> Result<crate::oauth::ServerSignIn, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform does not sign in on a server you name".into(),
        ))
    }

    /// After sign-in the user picks which accounts to add (Facebook Pages).
    fn needs_account_selection(&self) -> bool {
        false
    }

    /// The accounts the signed-in user can add (Postiz `pages`). `secrets`
    /// is what `oauth_connect` returned.
    async fn list_accounts(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
    ) -> Result<Vec<AccountOption>, ProviderError> {
        Ok(Vec::new())
    }

    /// The channel for one picked account (Postiz `fetchPageInformation`).
    async fn select_account(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _account_id: &str,
    ) -> Result<Connected, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform has no accounts to choose from".into(),
        ))
    }

    /// Gets fresh credentials after a `RefreshToken` error.
    async fn refresh(&self, _secrets: &Secrets) -> Result<Secrets, ProviderError> {
        Err(ProviderError::Disconnected(
            "this channel's sign-in can't be renewed automatically; reconnect it".into(),
        ))
    }

    /// Like `refresh`, with the context (Postiz `refreshToken`). The core
    /// calls this one; the default calls `refresh`. Return the whole new
    /// secrets map (rotated refresh token included); the core saves it.
    async fn refresh_with(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        self.refresh(secrets).await
    }

    // ------------------------------------------------------------ revoke

    /// The platform documents a way for an app to end its own access (a
    /// token revocation endpoint), and `revoke` implements it. Only return
    /// true for an endpoint you can point to in the platform's docs.
    fn supports_revoke(&self) -> bool {
        false
    }

    /// Asks the platform to end Posta's access for this channel. Called on a
    /// best-effort basis when the channel is removed: an error is reported
    /// to the person, and the channel is removed anyway. Default: not
    /// supported.
    async fn revoke(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::BadBody(
            "this platform has no documented way for Posta to end its access".into(),
        ))
    }

    // ------------------------------------------------------------ publish

    async fn publish(
        &self,
        _secrets: &Secrets,
        _post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform's provider does not implement publishing".into(),
        ))
    }

    /// Publishes a reply in a thread.
    async fn comment(
        &self,
        _secrets: &Secrets,
        _post: &OutgoingPost,
        _reply_to: &ReplyTo,
    ) -> Result<Release, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform does not support threads".into(),
        ))
    }

    /// Publishes, with the context, and may answer `Pending` (Postiz
    /// `postPending`). The core calls this one; the default calls `publish`.
    async fn publish_with(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        self.publish(secrets, post).await.map(PublishResult::Done)
    }

    /// Thread reply, with the context. The default calls `comment`.
    async fn comment_with(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        self.comment(secrets, post, reply_to)
            .await
            .map(PublishResult::Done)
    }

    /// A read-only status check of a pending post (Postiz `checkPostStatus`).
    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform does not report post status".into(),
        ))
    }

    /// The remaining mutations once `check_status` said `Ready` (Postiz
    /// `finalizePost`).
    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        Err(ProviderError::BadBody(
            "this platform has nothing to finalize".into(),
        ))
    }

    /// How long to wait before the next `check_status` of this pending data,
    /// when the platform says so (X's `check_after_secs`). `None` (the
    /// default) uses the scheduler's ramp: 2, 3, 5, 8, 13 seconds, then
    /// `pending_interval`. Read it from the data, so it survives a restart.
    /// The scheduler keeps it between 1 second and 5 minutes.
    fn pending_check_after(&self, _pending: &Value) -> Option<std::time::Duration> {
        None
    }

    /// How far the upload in this pending data is, for platforms that take a
    /// file in pieces and can be asked where to go on (YouTube). `Some` gives
    /// the post the upload rules: a lost connection is not counted as an
    /// error, a held post keeps trying until its time, and one sent from this
    /// computer stops after [`crate::scheduler::UPLOAD_PATIENCE`] without
    /// progress. Read it from the data. Default: not an upload.
    fn upload_progress(&self, _pending: &Value) -> Option<UploadProgress> {
        None
    }

    /// Makes sure nothing of this upload is left on the platform, because the
    /// person edits or deletes the post. Called only while nobody sends. A
    /// video that landed is removed, unless it is already public.
    async fn abandon_upload(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _pending: &Value,
    ) -> Result<Abandoned, ProviderError> {
        Ok(Abandoned::Nothing)
    }

    /// Whether a post this platform holds until its time can be changed,
    /// cancelled and asked about there ([`Provider::change_held`],
    /// [`Provider::cancel_held`]). Default: no, and Posta then refuses edits.
    fn manages_held(&self) -> bool {
        false
    }

    /// Whether a held post's settings can change from `was` to `new` where it
    /// is. When not, it is taken back and handed over again. Default: yes.
    fn can_change_held(&self, _was: &Value, _new: &Value) -> bool {
        true
    }

    /// Changes a held post on the platform from `was` to `post`, publishing
    /// at `publish_at`, or now when it is `None`. The media stay the same.
    /// What is the same in both stays as the platform has it: the person may
    /// have changed it there. Read
    /// it first: when it is already public nothing may change
    /// (`AlreadyPublic`). An unclear answer is settled by reading it again;
    /// `Unknown` only when that fails too.
    async fn change_held(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
        _was: &OutgoingPost,
        _post: &OutgoingPost,
        _publish_at: Option<DateTime<Utc>>,
    ) -> Result<HeldResult, ProviderError> {
        Err(ProviderError::BadBody("not supported".into()))
    }

    /// What became of a held post, asked at its time. Only read.
    async fn held_state(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
    ) -> Result<HeldState, ProviderError> {
        Err(ProviderError::BadBody("not supported".into()))
    }

    /// Removes a held post from the platform. Already gone is `Done`.
    async fn cancel_held(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
    ) -> Result<HeldResult, ProviderError> {
        Err(ProviderError::BadBody("not supported".into()))
    }

    // ---------------------------------------------------------- analytics

    /// The statistics this platform offers (Postiz `analyticsDays`,
    /// `analyticsPreviousPeriod`, `postAnalytics`). Default: `None`, which
    /// the core reports as "not available".
    fn analytics(&self) -> Option<crate::analytics::AnalyticsSupport> {
        None
    }

    /// Why this platform has no statistics in Posta, when that is not just
    /// "not ported yet" (LinkedIn: the self-serve products cannot read
    /// them). Only asked when [`Provider::analytics`] is `None`. Addition
    /// (0.14).
    fn analytics_unavailable(&self) -> Option<String> {
        None
    }

    /// The permissions in `needed` this channel is known to lack, from what
    /// it recorded at sign-in. Default: the `grantedScopes` list; nothing
    /// recorded means nothing known to be lacking.
    fn analytics_missing(&self, channel: &Secrets, needed: &[String]) -> Vec<String> {
        crate::analytics::lacking_granted(channel, needed)
    }

    /// The permissions the platform grants this channel's sign-in now, asked
    /// again (for "Check again" after a permission was added elsewhere), as
    /// the list `analytics_missing` reads; saved under `GRANTED_SCOPES`.
    /// `None`: this platform can't be asked; the recorded list stands.
    async fn granted_now(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
    ) -> Result<Option<Vec<String>>, ProviderError> {
        Ok(None)
    }

    /// The permissions the platform reported as granted at sign-in, from a
    /// channel's (or a fresh sign-in's) secrets; `None` when the provider
    /// does not record them. Default: the `grantedScopes` list. Used to
    /// tell which sign-in choices were granted (`ConnectOutcome.declined`,
    /// `Posta::granted_options`).
    fn granted_scopes(&self, secrets: &Secrets) -> Option<Vec<String>> {
        secrets
            .get(GRANTED_SCOPES)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
    }

    /// A channel's metrics over `days` days, ending `offset` days before
    /// today (Postiz `analytics(id, token, date, offset)`; `offset = days`
    /// loads the previous period). Named series as the platform reports
    /// them; the core adds the period totals.
    async fn channel_analytics(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _days: u32,
        _offset: u32,
    ) -> Result<Vec<crate::analytics::AnalyticsMetric>, crate::analytics::AnalyticsError> {
        Err(crate::analytics::AnalyticsError::NotAvailable(
            "Posta can't read statistics from this platform yet".into(),
        ))
    }

    /// The metrics of one published post (Postiz `postAnalytics`).
    async fn post_analytics(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
    ) -> Result<Vec<crate::analytics::AnalyticsMetric>, crate::analytics::AnalyticsError> {
        Err(crate::analytics::AnalyticsError::NotAvailable(
            "Posta can't read post statistics from this platform yet".into(),
        ))
    }

    // ----------------------------------------------------------- mentions

    /// Accounts to mention can be searched (Postiz: `mention` returns a
    /// list rather than `{ none: true }`). Addition (0.6).
    fn searches_mentions(&self) -> bool {
        false
    }

    /// One plain sentence about mentions on this platform, shown when the
    /// person types `@` (for example why there is no search). Addition
    /// (0.6).
    fn mention_hint(&self) -> Option<String> {
        None
    }

    /// Accounts matching `query` (Postiz `mention`). The core has trimmed
    /// it, dropped a leading `@`, and checked it has at least two
    /// characters; it caps and caches what comes back. Use
    /// `ctx.http().send_once` and `http::search_error`: a person is waiting.
    /// An empty list means nothing was found. Addition (0.6).
    async fn search_mentions(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _query: &str,
    ) -> Result<Vec<MentionCandidate>, ProviderError> {
        Ok(Vec::new())
    }

    // -------------------------------------------------------------- plugs

    /// Which plugs this platform has (Postiz `@Plug` / `@PostPlug`).
    /// Default: none. Only declare a plug Postiz implements for the
    /// platform, with a request you can point to. Addition (0.16).
    fn plugs(&self) -> crate::plugs::PlugCaps {
        crate::plugs::PlugCaps::default()
    }

    /// Reposts `target` (a post on this platform, by any account) as the
    /// account in `secrets`. Used by the "repost" plugs. A reply plug uses
    /// [`Provider::comment_with`] instead. Default: not supported.
    /// Addition (0.16).
    async fn repost(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _target: &Release,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::BadBody(
            "Posta can't repost on this platform".into(),
        ))
    }

    // ------------------------------------------------- comment replies

    /// Whether Posta can answer comments on this account's posts with
    /// keyword rules, and the permission that needs (Additions 0.23,
    /// `comment_replies`). Default: no. Only for a platform whose API
    /// documents reading comments and replying to one.
    fn comment_replies(&self) -> Option<crate::comment_replies::CommentReplyCaps> {
        None
    }

    /// The account's latest posts with their newest top-level comments, in
    /// one read where the platform allows it (posts not made with Posta
    /// too). Reads only. Default: not supported.
    async fn recent_comments(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _window: &crate::comment_replies::CommentWindow,
    ) -> Result<Vec<crate::comment_replies::RemoteMedia>, crate::comment_replies::CommentError>
    {
        Err(crate::comment_replies::CommentError::Refused(
            "Posta can't read comments on this platform".into(),
        ))
    }

    /// Posts `text` as a public reply to the comment `comment_id` and
    /// returns the reply's id. Sent once: an unclear outcome is
    /// `CommentError::Unknown`, never sent again. Default: not supported.
    async fn reply_to_comment(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _comment_id: &str,
        _text: &str,
    ) -> Result<String, crate::comment_replies::CommentError> {
        Err(crate::comment_replies::CommentError::Refused(
            "Posta can't reply to comments on this platform".into(),
        ))
    }

    /// What the relay needs to answer this account's comments while the
    /// computer is off (Comment replies at the relay, 0.24): the read and
    /// reply requests and the error codes, as a `watch` (version 1), with
    /// the token that goes with it. `None`: not at the relay. Must not touch
    /// the network.
    fn relay_watch(&self, _secrets: &Secrets) -> Option<std::result::Result<RelayWatch, String>> {
        None
    }

    // ------------------------------------------------- the account's posts

    /// Whether Posta can list this account's recent posts
    /// ([`Provider::recent_posts`]). Default: not available, with a reason
    /// naming the platform. Addition (0.18).
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: false,
            reason: Some(format!(
                "Posta can't list your posts on {} yet",
                self.info().name
            )),
            ..Default::default()
        }
    }

    /// The account's latest posts, newest first, at most `limit` (Postiz
    /// `missing`). Reads only: every request is `Effect::Safe` and nothing
    /// is created. Addition (0.18).
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        Err(ProviderError::BadBody(
            self.platform_posts()
                .reason
                .unwrap_or_else(|| "Posta can't list posts on this platform".into()),
        ))
    }

    /// Whether Posta can change the text of a live post
    /// ([`Provider::edit_live`]). Only for a platform whose API documents
    /// it. Default: not available, with a reason. Addition (0.18).
    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: false,
            reason: Some(format!(
                "{} doesn't let apps change a post after it is published",
                self.info().name
            )),
            replies: false,
        }
    }

    /// Replaces the text of the live post `release` with `post.content`
    /// (already converted for the platform). Sent once (`Effect::Edit`):
    /// an unclear answer is `Unknown`. Never creates a post. Addition
    /// (0.18).
    async fn edit_live(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
        _post: &OutgoingPost,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::BadBody(
            self.live_edit()
                .reason
                .unwrap_or_else(|| "this platform can't change a live post".into()),
        ))
    }

    /// Looks up the final id of a published post whose stored release is
    /// provisional ([`PROVISIONAL`]); the scheduler asks a bounded number
    /// of times (Postiz `resolveReleaseId`). `settings` are the post's.
    /// Reads only. Default: never resolvable. Addition (0.18).
    async fn resolve_release(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
        _settings: &Value,
    ) -> Result<ReleaseCheck, ProviderError> {
        Ok(ReleaseCheck::Never(
            "this platform has no later id for a post".into(),
        ))
    }

    // -------------------------------------------------------------- relay

    /// Compiles a scheduled post and its thread into the steps of a relay
    /// plan (`relay::plan`), next to this provider's own publishing code so
    /// both stay one implementation of the platform. `Err` is the one
    /// sentence saying why the post stays on this computer (a coded
    /// [`crate::messages::Msg`]). Must not touch the network. Addition
    /// (0.19); default: not relayed.
    fn relay_plan(
        &self,
        _input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        Err(crate::messages::Msg::RelayPlatformNotYet {
            platform: self.info().name,
        }
        .into())
    }

    /// Looks up what a plan needs from the platform before it is handed
    /// over (Bluesky: the DIDs of mentioned handles), so the relay sends it
    /// without asking. Read-only. Addition (0.20); default: nothing.
    async fn relay_resolve(
        &self,
        _posts: &[crate::relay::plan::RelayPost],
        _secrets: &Secrets,
    ) -> Result<BTreeMap<String, String>, ProviderError> {
        Ok(BTreeMap::new())
    }

    // -------------------------------------------------------------- tools

    /// Dynamic data the composer can ask for (Postiz integration functions,
    /// such as boards or playlists).
    fn tools(&self) -> Vec<ToolSpec> {
        Vec::new()
    }

    async fn run_tool(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        name: &str,
        _args: &Value,
    ) -> Result<Value, ProviderError> {
        Err(ProviderError::BadBody(format!("unknown tool `{name}`")))
    }
}

/// The set of providers the app knows about.
#[derive(Clone, Default)]
pub struct ProviderRegistry {
    map: BTreeMap<String, Arc<dyn Provider>>,
    /// The broker settings of the HTTP client the built-in providers share
    /// (`with_env`), so Posta can give them the licence.
    broker: Option<crate::broker::Broker>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every built-in provider (the `providers!` list). The mock providers
    /// are included only when `POSTA_ENABLE_MOCK=1`.
    pub fn with_defaults(http: http::HttpClient) -> Self {
        Self::with_env(&ProviderEnv {
            http,
            mock_enabled: std::env::var("POSTA_ENABLE_MOCK").as_deref() == Ok("1"),
        })
    }

    pub fn with_env(env: &ProviderEnv) -> Self {
        let mut r = Self::new();
        for p in builtin(env) {
            r.register(p);
        }
        r.broker = Some(env.http.broker().clone());
        r
    }

    /// Shares `broker` (an HTTP client's [`http::HttpClient::broker`]) with
    /// Posta, for providers registered one by one (tests).
    pub fn set_broker(&mut self, broker: crate::broker::Broker) {
        self.broker = Some(broker);
    }

    /// The broker settings shared by the built-in providers, if this
    /// registry was built with them.
    pub fn broker(&self) -> Option<&crate::broker::Broker> {
        self.broker.as_ref()
    }

    pub fn register(&mut self, p: Arc<dyn Provider>) {
        self.map.insert(p.info().id, p);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn Provider>> {
        self.map.get(id).cloned()
    }

    pub fn all(&self) -> impl Iterator<Item = &Arc<dyn Provider>> {
        self.map.values()
    }
}

/// The full description of a provider: `info()` plus what its methods declare.
pub fn describe(p: &dyn Provider) -> ProviderInfo {
    let mut info = p.info();
    info.editor = match p.editor() {
        Editor::None => "none",
        Editor::Normal => "normal",
        Editor::Markdown => "markdown",
        Editor::Html => "html",
    }
    .into();
    info.settings_fields = p.settings_fields();
    info.tools = p.tools();
    info.platform_scheduling = p.platform_scheduling();
    info.needs_media_host = info.needs_media_host || p.needs_media_host();
    info.account_selection = p.needs_account_selection();
    info.revokes_access = p.supports_revoke();
    info.counted_as = p.length_rule();
    info.connection_method = p.connection_method();
    info.shares_app_with = p.shares_app_with().map(String::from);
    info.analytics = p.analytics();
    info.mention_search = p.searches_mentions();
    info.mention_hint = p.mention_hint();
    info.server_sign_in = p.server_sign_in();
    info.mention_format = p.mention_format().map(|m| {
        match m {
            MentionFormat::Handle => "handle",
            MentionFormat::LinkedIn => "linkedin",
            MentionFormat::Discord => "discord",
        }
        .to_string()
    });
    info.platform_posts = p.platform_posts();
    info.live_edit = p.live_edit();
    info.repeats = p.repeats();
    info.manages_held = p.manages_held();
    if let Some(spec) = p.oauth() {
        info.auth_kind = crate::types::AuthKind::Oauth;
        info.oauth = Some(spec.public_info());
    }
    info
}

/// Reads a required string field.
pub(crate) fn field<'a>(fields: &'a Fields, key: &str) -> Result<&'a str, ProviderError> {
    fields
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProviderError::BadBody(format!("missing field `{key}`")))
}
