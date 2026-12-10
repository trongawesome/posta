//! The provider interface (Postiz's `SocialProvider`, in Rust) and the
//! registry of available providers.
//!
//! Adding a platform: write `providers/<name>.rs` with a `register` function
//! and add its name to the `providers!` list below. See
//! `docs/PROVIDER-GUIDE.md`.

pub mod http;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::media_host::MediaHost;
pub use crate::oauth::{
    AppCredentials, AuthorizeRequest, OAuthSpec, Pkce, RedirectStyle, TokenSet,
};
pub use posta_text::{Editor, MentionFormat};

use crate::types::{
    AccountOption, Fields, PlatformScheduling, ProviderInfo, SettingField, ToolSpec,
};

/// Declares the built-in provider modules and registers them. Each module
/// has `pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>>`.
/// **Adding a provider is one line here.**
macro_rules! providers {
    ($($m:ident),* $(,)?) => {
        $(pub mod $m;)*
        fn builtin(env: &ProviderEnv) -> Vec<Arc<dyn Provider>> {
            let mut v: Vec<Arc<dyn Provider>> = Vec::new();
            $( if let Some(p) = $m::register(env) { v.push(p); } )*
            v
        }
    };
}

providers! {
    bluesky,
    linkedin,
    instagram,
    mastodon,
    facebook,
    mock,
    mock_oauth,
    x,
    tiktok,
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
#[derive(Debug, Clone, PartialEq)]
pub struct MediaFile {
    pub path: PathBuf,
    pub mime: String,
    pub alt: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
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
}

/// Called with each key uploaded to the media host.
pub(crate) type HostedHook = Arc<dyn Fn(&str) + Send + Sync>;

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
        }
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

    /// The file's bytes, for platforms that take uploads.
    pub async fn media_bytes(&self, m: &MediaFile) -> Result<Vec<u8>, ProviderError> {
        tokio::fs::read(&m.path).await.map_err(|e| {
            ProviderError::BadBody(format!(
                "could not read the media file {}: {e}",
                m.path.display()
            ))
        })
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

    /// Media must be at a public URL (`ctx.public_url`). Used to tell the
    /// user to connect a bucket before scheduling.
    fn needs_media_host(&self) -> bool {
        false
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
        r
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
