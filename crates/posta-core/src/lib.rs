//! Posta core: storage, providers, media and the scheduler behind one
//! facade, [`Posta`]. The CLI, MCP server and desktop app are thin fronts
//! over it (see `docs/CONTRACT.md`).

pub mod ai;
pub mod ai_apple;
pub mod ai_cli;
pub mod ai_local;
pub mod analytics;
pub mod appearance;
pub mod assistant;
pub mod assistant_setup;
pub mod automation;
pub mod broker;
pub mod calendar;
pub mod channel_org;
pub mod clock;
pub mod comment_replies;
pub mod confirm;
pub mod connect;
pub mod db;
pub mod email;
pub mod error;
mod extras;
mod held;
mod library;
pub mod links;
pub mod media;
pub mod media_details;
pub mod media_host;
pub mod mentions;
pub mod messages;
pub mod notices;
pub mod oauth;
pub mod plugs;
pub mod providers;
pub mod relay;
pub mod remote;
pub mod scheduler;
pub mod scheduler_state;
pub mod secrets;
pub mod series;
pub mod terminal_command;
pub mod text;
pub mod types;
pub mod video_length;
pub mod workspace;
pub mod zone;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

pub use ai::{
    AiDraft, AiGenerate, AiImageRequest, AiProvider, AiRewrite, AiSettings, AiSettingsInput,
    AiSplit, AiTestResult, AiThread, ImageAiInput, ImageAiSettings, RewriteAction,
};
pub use analytics::{
    Aggregation, AnalyticsBreakdown, AnalyticsError, AnalyticsMetric, AnalyticsPoint,
    AnalyticsStatus, AnalyticsSupport, BreakdownPart, ChannelAnalytics, PermissionHint,
    PostAnalytics, PreviousPeriod,
};
pub use appearance::Theme;
pub use automation::{
    Feed, FeedCheck, FeedInput, FeedMode, LocalApiChange, LocalApiStatus, Reach, Webhook,
    WebhookDelivery, WebhookEvent, WebhookInput,
};
pub use channel_org::{Customer, DEFAULT_TIME_SLOTS};
pub use clock::{Clock, MockClock, RecordingSleeper, Sleeper, SystemClock, TokioSleeper};
pub use comment_replies::{
    CommentError, CommentReplyCaps, CommentWindow, PlatformReplies, RemoteComment, RemoteMedia,
    ReplyActivity, ReplyLimits, ReplyQuery, ReplyRule, ReplyRuleInput, ReplyRun, ReplyState,
    ReplyStatus, ReplySupport,
};
pub use email::{EmailSettings, MailSender, SmtpSecurity};
pub use error::{Error, Result};
pub use links::{
    LinkClicks, LinkPreview, PostLinkClicks, ShortenerInput, ShortenerService, ShortenerSettings,
};
pub use media_details::{MediaDetailsInput, MediaSupport};
pub use media_host::{MediaHost, S3Host};
pub use mentions::{MAX_MENTION_RESULTS, MIN_MENTION_QUERY};
pub use notices::{
    Notice, NoticeEvent, NoticeKind, NoticeKinds, NotificationSettings, group_notices,
};
pub use plugs::{
    PlatformPlugs, PlugActivity, PlugCaps, PlugKind, PlugQuery, PlugRule, PlugRuleInput, PlugRun,
    PlugSource, PlugState, PostPlug,
};
pub use providers::{
    PendingCheck, Provider, ProviderContext, ProviderError, ProviderRegistry, PublishResult,
};
pub use relay::ReplyRelay;
pub use remote::{
    FindOptions, LinkSummary, PlatformPost, PlatformPostList, PlatformPostsStatus, ReleaseStatus,
};
pub use scheduler::SchedulerConfig;
pub use secrets::{
    Blob, FileSecretStore, KeyringBlob, KeyringSecretStore, MemorySecretStore, SecretStore,
    VaultSecretStore,
};
pub use types::*;
pub use workspace::{
    DEFAULT_WORKSPACE_ID, SchedulerLock, Workspace, WorkspaceInfo, WorkspaceInput, Workspaces,
};
pub use zone::{TimeZoneSetting, Zone};

use db::{CHANNEL_COLS, MEDIA_COLS, POST_COLS, ts};

/// Setting key for the catch-up window.
pub const LATE_WINDOW_KEY: &str = "late_window_minutes";
/// Setting key for the address of Posta's sign-in page (`docs/bounce/`).
pub const SIGN_IN_PAGE_KEY: &str = "oauth_sign_in_page_url";
pub const DEFAULT_LATE_WINDOW_MINUTES: i64 = 10;

/// The platform app-data dir (`.../posta`), or `POSTA_DATA_DIR` if set.
pub fn default_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("POSTA_DATA_DIR") {
        return PathBuf::from(d);
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("posta")
}

/// Everything `Posta::open` normally picks for itself; tests replace parts.
pub struct PostaOptions {
    pub clock: Arc<dyn Clock>,
    pub secrets: Box<dyn SecretStore>,
    pub registry: ProviderRegistry,
    pub config: SchedulerConfig,
}

impl PostaOptions {
    /// System clock, secret store from `POSTA_SECRETS`, default providers.
    pub fn from_env(data_dir: &Path) -> Self {
        Self {
            clock: Arc::new(SystemClock),
            secrets: secrets::from_env(data_dir),
            registry: ProviderRegistry::with_defaults(providers::http::HttpClient::default()),
            config: SchedulerConfig::default(),
        }
    }
}

pub(crate) struct Inner {
    pub(crate) conn: Mutex<Connection>,
    pub(crate) media_dir: PathBuf,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) secrets: Box<dyn SecretStore>,
    pub(crate) registry: ProviderRegistry,
    pub(crate) config: SchedulerConfig,
    pub(crate) semaphores: Mutex<HashMap<String, Arc<Semaphore>>>,
    pub(crate) in_flight: Mutex<HashSet<String>>,
    pub(crate) notify: Notify,
    pub(crate) running: AtomicBool,
    pub(crate) http: providers::http::HttpClient,
    pub(crate) oauth_sessions: Mutex<HashMap<String, connect::Session>>,
    pub(crate) connect_timeout: Mutex<Duration>,
    pub(crate) refresh_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The media host providers get (see [`Posta::media_host`]).
    pub(crate) media_host: Mutex<HostSlot>,
    pub(crate) change_seq: AtomicU64,
    /// `POSTA_OAUTH_BOUNCE_URL`, read once at open.
    pub(crate) sign_in_page_env: Option<String>,
    /// Replaces SMTP for email notifications (tests).
    pub(crate) mail_sender: Mutex<Option<Arc<dyn email::MailSender>>>,
    /// Feeds, webhooks and the local API (`automation`).
    pub(crate) automation: automation::State,
    /// Analytics results kept for an hour (`analytics.rs`).
    pub(crate) analytics_cache: analytics::Cache,
    /// Names this `Posta` on the posts it claims (`scheduler`): the
    /// process id and a random part, new at every open.
    pub(crate) owner: String,
    /// Each channel's latest listing of its posts on the platform
    /// (`remote`), kept a few minutes.
    pub(crate) platform_posts: remote::ListCache,
    /// Results of sends that could not be saved after every try (the
    /// database stayed locked): saved again at each turn of the scheduler
    /// while the claim is still this `Posta`'s (`scheduler::finish`).
    pub(crate) unsaved_results: Mutex<Vec<scheduler::UnsavedResult>>,
    /// Replaces the Apple Intelligence helper (tests; `ai_apple`).
    pub(crate) apple_bridge: Mutex<Option<Arc<dyn ai_apple::AppleBridge>>>,
    pub(crate) cli_env: Mutex<Option<Arc<ai_cli::CliEnv>>>,
}

/// Secret-store key of the media bucket settings.
pub const MEDIA_BUCKET_KEY: &str = "media-bucket";

/// The folder for temporary files, in each workspace's data folder.
pub const TEMP_DIR: &str = "tmp";
/// Temporary files older than this are removed when a workspace is opened
/// (left by a crash; younger ones may belong to a post being sent by
/// another program on the same workspace).
const TEMP_FILE_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes old files from a workspace's `tmp/` folder (best effort).
fn clean_temp_dir(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > TEMP_FILE_MAX_AGE);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
/// Setting key that changes whenever the bucket settings are saved or
/// cleared, by any process. The bucket itself lives in the secret store,
/// which other processes can't signal; this row moves SQLite's
/// `data_version`, so `change_seq` moves too, and tells `media_host` to read
/// the bucket again.
pub const MEDIA_BUCKET_REV_KEY: &str = "media_bucket_rev";

/// The media host in use: one set with `set_media_host`, else the saved
/// bucket as last read, with the revision it was read at.
#[derive(Default)]
pub(crate) struct HostSlot {
    forced: Option<Arc<dyn MediaHost>>,
    /// `None` until read.
    loaded: Option<LoadedHost>,
}

/// The saved bucket's host (none when no bucket is saved), with the
/// revision it was read at.
type LoadedHost = (Option<String>, Option<Arc<dyn MediaHost>>);

/// The core facade. Cheap to clone; clones share state.
#[derive(Clone)]
pub struct Posta {
    pub(crate) inner: Arc<Inner>,
}

impl Posta {
    /// Opens (and migrates) `<data_dir>/posta.db` and `<data_dir>/media/`.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        let d = data_dir.as_ref();
        workspace::check_workspace_folder(d)?;
        std::fs::create_dir_all(d)?;
        Self::open_with(d, PostaOptions::from_env(d))
    }

    pub fn open_with(data_dir: impl AsRef<Path>, opts: PostaOptions) -> Result<Self> {
        let d = data_dir.as_ref();
        // A folder inside `workspaces/` must carry its own marker, so its
        // keychain entries can't be mistaken for another workspace's.
        workspace::check_workspace_folder(d)?;
        std::fs::create_dir_all(d)?;
        let media_dir = d.join("media");
        std::fs::create_dir_all(&media_dir)?;
        clean_temp_dir(&d.join(TEMP_DIR));
        let conn = db::open(&d.join("posta.db"))?;
        let posta = Self {
            inner: Arc::new(Inner {
                conn: Mutex::new(conn),
                media_dir,
                clock: opts.clock,
                secrets: opts.secrets,
                registry: opts.registry,
                config: opts.config,
                semaphores: Mutex::new(HashMap::new()),
                in_flight: Mutex::new(HashSet::new()),
                notify: Notify::new(),
                running: AtomicBool::new(false),
                http: providers::http::HttpClient::default(),
                oauth_sessions: Mutex::new(HashMap::new()),
                connect_timeout: Mutex::new(connect::DEFAULT_CONNECT_TIMEOUT),
                refresh_locks: Mutex::new(HashMap::new()),
                media_host: Mutex::new(HostSlot::default()),
                change_seq: AtomicU64::new(0),
                sign_in_page_env: std::env::var(oauth::BOUNCE_URL_ENV).ok(),
                mail_sender: Mutex::new(None),
                automation: automation::State::default(),
                analytics_cache: analytics::Cache::default(),
                owner: format!("{}-{}", std::process::id(), Uuid::new_v4().simple()),
                platform_posts: Default::default(),
                unsaved_results: Mutex::new(Vec::new()),
                apple_bridge: Mutex::new(None),
                cli_env: Mutex::new(None),
            }),
        };
        posta.load_licence();
        Ok(posta)
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        self.inner.clock.now()
    }

    /// The workspace's folder for temporary files (`<data dir>/tmp`):
    /// images converted for a platform while a post is sent.
    pub fn temp_dir(&self) -> PathBuf {
        self.inner
            .media_dir
            .parent()
            .map(|d| d.join(TEMP_DIR))
            .unwrap_or_else(std::env::temp_dir)
    }

    pub(crate) fn db<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let c = self.inner.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&c)
    }

    /// Like [`Posta::db`], for a write that records something already done
    /// outside Posta (a post sent, a plug action done, a webhook delivered):
    /// tried again after [`db::RECORD_RETRY_WAITS`] while another program
    /// keeps the database locked past the busy timeout, with the connection
    /// free between tries. If it still fails, the error is logged (`what`
    /// names the record) and returned; each caller leaves its rows so that
    /// nothing is done again. `f` may run more than once.
    pub(crate) fn db_record<T>(
        &self,
        what: &str,
        f: impl FnMut(&Connection) -> Result<T>,
    ) -> Result<T> {
        self.db_record_with(what, &db::RECORD_RETRY_WAITS, f)
    }

    /// [`Posta::db_record`] with the given waits between tries.
    pub(crate) fn db_record_with<T>(
        &self,
        what: &str,
        waits: &[Duration],
        mut f: impl FnMut(&Connection) -> Result<T>,
    ) -> Result<T> {
        let r = db::retry_busy(
            waits,
            || self.db(&mut f),
            |n, e| {
                tracing::warn!("{what}: {e}; saving it again (try {})", n + 2);
            },
        );
        if let Err(e) = &r {
            tracing::error!("{what} could not be saved: {e}");
        }
        r
    }

    /// Records that stored data changed (see [`Posta::change_seq`]).
    pub(crate) fn changed(&self) {
        self.inner.change_seq.fetch_add(1, Ordering::SeqCst);
    }

    /// A number that grows whenever posts, channels, media or settings
    /// change, through this `Posta` or (via SQLite's `data_version`) another
    /// process using the same database. Cheap: a watcher polls it and
    /// re-reads only when it moved. Scheduler heartbeats do not count.
    pub fn change_seq(&self) -> u64 {
        let local = self.inner.change_seq.load(Ordering::SeqCst);
        let external: i64 = self
            .db(|c| Ok(c.query_row("PRAGMA data_version", [], |r| r.get(0))?))
            .unwrap_or(0);
        local + external.max(0) as u64
    }

    // ---------------------------------------------------------------- providers

    /// Every available provider, with the addition fields of
    /// [`ProviderInfo`] filled from the provider's methods.
    ///
    /// For platforms that sign in through Posta's sign-in page,
    /// `oauth.redirectUri` is the configured address, or empty with
    /// `oauth.signInPageMissing` set when there is none.
    pub async fn providers(&self) -> Vec<ProviderInfo> {
        let page = self.sign_in_page_url().await.ok().flatten();
        self.inner
            .registry
            .all()
            .map(|p| {
                let mut info = providers::describe(p.as_ref());
                if let Some(o) = info.oauth.as_mut().filter(|o| o.uses_sign_in_page) {
                    match &page {
                        Some(url) => o.redirect_uri = url.clone(),
                        None => {
                            o.sign_in_page_missing =
                                Some(Error::SignInPageMissing(info.name.clone()).to_string())
                        }
                    }
                }
                info
            })
            .collect()
    }

    pub(crate) fn provider(&self, id: &str) -> Result<Arc<dyn Provider>> {
        self.inner
            .registry
            .get(id)
            .ok_or_else(|| Error::Invalid(format!("unknown platform `{id}`")))
    }

    // ----------------------------------------------------------------- channels

    pub async fn channels(&self) -> Result<Vec<Channel>> {
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {CHANNEL_COLS} FROM channels ORDER BY created_at"
            ))?;
            let rows = st.query_map([], db::channel_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub async fn get_channel(&self, id: &str) -> Result<Channel> {
        self.db(|c| {
            c.query_row(
                &format!("SELECT {CHANNEL_COLS} FROM channels WHERE id = ?1"),
                params![id],
                db::channel_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("channel {id}")))
        })
    }

    /// Signs in with the provider and stores the channel. Connecting an
    /// account that is already a channel updates it and clears
    /// `needsReconnect` (this is how a channel is reconnected).
    pub async fn add_channel(&self, provider: &str, fields: Fields) -> Result<Channel> {
        let p = self.provider(provider)?;
        let info = p.info();
        if p.oauth().is_some() {
            return Err(Error::Invalid(format!(
                "{} connects through the browser; use begin_connect",
                info.name
            )));
        }
        // Defaults the form shows (FieldSpec.defaultValue) apply when empty.
        let mut fields = fields;
        for f in &info.fields {
            if let Some(d) = &f.default_value {
                let empty = fields
                    .get(&f.key)
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty());
                if empty {
                    fields.insert(f.key.clone(), Value::String(d.clone()));
                }
            }
        }
        let connected = p.connect(&fields).await?;
        self.save_connected(provider, connected).await
    }

    /// Stores a signed-in account as a channel (new, or the existing channel
    /// of the same account, which is then reconnected).
    pub(crate) async fn save_connected(
        &self,
        provider: &str,
        connected: providers::Connected,
    ) -> Result<Channel> {
        let mut a = connected.account;
        // Keep the platform's picture itself: its link expires (channel_org::keep_picture).
        if let Some(link) = a.avatar_url.take() {
            a.avatar_url = Some(self.keep_picture(&link).await.unwrap_or(link));
        }
        let now = ts(self.now());
        // Other ways to connect the same platform (Instagram's methods share
        // one account id): the same account through another method is the
        // same channel, switched to this method, keeping its posts.
        let siblings = self.same_platform_providers(provider);
        let id = self.db(|c| {
            // One write transaction: two programs adding the same account
            // at once make one channel.
            let tx = crate::db::write_tx(c)?;
            let c: &Connection = &tx;
            let mut existing: Option<String> = c
                .query_row(
                    "SELECT id FROM channels WHERE provider = ?1 AND external_id = ?2",
                    params![provider, a.external_id],
                    |r| r.get(0),
                )
                .optional()?;
            for other in &siblings {
                if existing.is_some() {
                    break;
                }
                existing = c
                    .query_row(
                        "SELECT id FROM channels WHERE provider = ?1 AND external_id = ?2 \
                         ORDER BY created_at LIMIT 1",
                        params![other, a.external_id],
                        |r| r.get(0),
                    )
                    .optional()?;
            }
            let id = match existing {
                Some(id) => {
                    c.execute(
                        "UPDATE channels SET provider = ?2, name = ?3, username = ?4, \
                         avatar_url = ?5, needs_reconnect = 0 WHERE id = ?1",
                        params![id, provider, a.name, a.username, a.avatar_url],
                    )?;
                    id
                }
                None => {
                    let id = Uuid::new_v4().to_string();
                    c.execute(
                        "INSERT INTO channels (id, provider, external_id, name, username, \
                         avatar_url, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            id,
                            provider,
                            a.external_id,
                            a.name,
                            a.username,
                            a.avatar_url,
                            now
                        ],
                    )?;
                    id
                }
            };
            tx.commit()?;
            Ok(id)
        })?;
        self.inner.secrets.set(&id, &connected.secrets)?;
        // A reconnect may add the statistics permission: ask again.
        self.forget_analytics(&id);
        self.changed();
        self.get_channel(&id).await
    }

    /// The other providers that connect the same platform as `provider`
    /// (`ConnectionMethod.group`), such as Instagram's three methods.
    fn same_platform_providers(&self, provider: &str) -> Vec<String> {
        let group = |id: &str| {
            self.inner
                .registry
                .get(id)
                .and_then(|p| p.connection_method())
                .map(|m| m.group)
        };
        let Some(mine) = group(provider) else {
            return Vec::new();
        };
        self.inner
            .registry
            .all()
            .filter(|p| p.connection_method().map(|m| m.group) == Some(mine.clone()))
            .map(|p| p.info().id)
            .filter(|id| id != provider)
            .collect()
    }

    /// Removes the channel, its credentials and all its posts. Where the
    /// platform documents a way, Posta first asks it to end Posta's access;
    /// that is best effort, and the result says whether it worked (the
    /// channel is removed either way). The one removal path: the app, the
    /// CLI and `disconnect_channel` all come here.
    pub async fn remove_channel(&self, id: &str) -> Result<ChannelRemoval> {
        self.disconnect_channel(id).await
    }

    /// Enables or disables a channel (a disabled channel's posts fail instead
    /// of sending). Extension to the contract.
    pub async fn set_channel_disabled(&self, id: &str, disabled: bool) -> Result<Channel> {
        if disabled {
            self.relay_take_back_channel(id).await?;
        }
        self.db(|c| {
            c.execute(
                "UPDATE channels SET disabled = ?2 WHERE id = ?1",
                params![id, disabled],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_channel(id).await
    }

    // -------------------------------------------------------------------- media

    pub async fn import_media(&self, path: impl AsRef<Path>) -> Result<Media> {
        let id = Uuid::new_v4().to_string();
        let imp = media::import(path.as_ref(), &self.inner.media_dir, &id)?;
        let name = calendar::media_file_name(path.as_ref());
        self.save_media(&id, imp, name).await
    }

    /// Adds a file's bytes to the media library (same checks as
    /// `import_media`), with the file name to keep, if known.
    pub async fn import_media_bytes(&self, bytes: &[u8], name: Option<&str>) -> Result<Media> {
        let id = Uuid::new_v4().to_string();
        let imp = media::import_bytes(bytes, &self.inner.media_dir, &id)?;
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        self.save_media(&id, imp, name).await
    }

    async fn save_media(
        &self,
        id: &str,
        imp: media::Imported,
        name: Option<String>,
    ) -> Result<Media> {
        let now = ts(self.now());
        let stored = imp.stored_path.to_string_lossy().into_owned();
        self.db(|c| {
            c.execute(
                "INSERT INTO media (id, path, mime, size, width, height, created_at, name) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    stored,
                    imp.mime,
                    imp.size as i64,
                    imp.width,
                    imp.height,
                    now,
                    name
                ],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_media(id).await
    }

    pub async fn get_media(&self, id: &str) -> Result<Media> {
        self.db(|c| {
            c.query_row(
                &format!("SELECT {MEDIA_COLS} FROM media WHERE id = ?1"),
                params![id],
                db::media_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("media {id}")))
        })
    }

    pub async fn list_media(&self) -> Result<Vec<Media>> {
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {MEDIA_COLS} FROM media ORDER BY created_at DESC"
            ))?;
            let rows = st.query_map([], db::media_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Deletes the library entry and its file. Posts that still use it fail
    /// at publish time with a clear message.
    pub async fn delete_media(&self, id: &str) -> Result<()> {
        let m = self.get_media(id).await?;
        self.db(|c| Ok(c.execute("DELETE FROM media WHERE id = ?1", params![id])?))?;
        self.changed();
        match std::fs::remove_file(&m.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn media_refs(&self, ids: &[String]) -> Result<Vec<MediaRef>> {
        self.db(|c| {
            ids.iter()
                .map(|id| {
                    c.query_row(
                        &format!("SELECT {MEDIA_COLS} FROM media WHERE id = ?1"),
                        params![id],
                        db::media_row,
                    )
                    .optional()?
                    .map(|m| MediaRef {
                        id: m.id,
                        path: m.path,
                        mime: m.mime,
                        alt: m.alt,
                        thumbnail_id: m.thumbnail_id,
                        thumbnail_ms: m.thumbnail_ms,
                    })
                    .ok_or_else(|| Error::NotFound(format!("media {id}")))
                })
                .collect()
        })
    }

    // -------------------------------------------------------------------- posts

    /// Creates one root post per channel (sharing a `groupId`), each followed
    /// by its thread replies. A scheduled post is validated first (settings,
    /// then the provider's checks on the converted text), and gets its
    /// `sendFrom`: `platform` when the platform can hold it, else
    /// `this_computer`.
    pub async fn create_post(&self, new: NewPost) -> Result<Vec<Post>> {
        let (status, publish_at) = self.mode_of(&new).await?;
        let plans = self.plan_posts(&new, status, publish_at).await?;
        let (_, ids) = self
            .insert_planned(&new, status, publish_at, &plans, |_, _| Ok(true))?
            .expect("nothing to roll back");
        self.changed();
        // Short links are made before the scheduler hears of the posts.
        self.shorten_scheduled(&ids).await;
        self.inner.notify.notify_one();
        let mut out = Vec::new();
        for id in ids {
            out.push(self.get_post(&id).await?);
        }
        Ok(out)
    }

    /// Writes planned posts (one root per plan, each followed by the thread
    /// of `new`) in one transaction with a new group id. `after` runs in the
    /// same transaction with the group id; returning `false` rolls it all
    /// back and gives `None`. Returns the group id and the post ids.
    pub(crate) fn insert_planned(
        &self,
        new: &NewPost,
        status: PostStatus,
        publish_at: Option<DateTime<Utc>>,
        plans: &[Plan],
        after: impl FnOnce(&Connection, &str) -> Result<bool>,
    ) -> Result<Option<(String, Vec<String>)>> {
        let now = self.now();
        let root_media = self.media_refs(&new.media)?;
        let thread_media = new
            .thread
            .iter()
            .map(|t| self.media_refs(&t.media))
            .collect::<Result<Vec<_>>>()?;

        let group_id = Uuid::new_v4().to_string();
        let mut ids = Vec::new();
        let kept = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            for plan in plans {
                let root_id = Uuid::new_v4().to_string();
                insert_post(
                    &tx,
                    &PostInsert {
                        id: &root_id,
                        group_id: &group_id,
                        channel_id: &plan.channel_id,
                        parent_id: None,
                        thread_index: 0,
                        delay_minutes: 0,
                        content: &plan.content,
                        media: &root_media,
                        settings: &plan.settings,
                        status,
                        publish_at,
                        now,
                        send_from: plan.send_from,
                        handoff_at: plan.handoff_at,
                    },
                )?;
                ids.push(root_id.clone());
                let mut prev = root_id;
                let mut at = publish_at;
                for (i, (t, m)) in new.thread.iter().zip(&thread_media).enumerate() {
                    let id = Uuid::new_v4().to_string();
                    let delay = t.delay_minutes.unwrap_or(0);
                    at = at.map(|a| a + chrono::Duration::minutes(delay as i64));
                    insert_post(
                        &tx,
                        &PostInsert {
                            id: &id,
                            group_id: &group_id,
                            channel_id: &plan.channel_id,
                            parent_id: Some(&prev),
                            thread_index: i as i64 + 1,
                            delay_minutes: delay as i64,
                            content: &t.content,
                            media: m,
                            settings: &Value::Object(Default::default()),
                            status,
                            publish_at: at,
                            now,
                            send_from: SendFrom::ThisComputer,
                            handoff_at: None,
                        },
                    )?;
                    ids.push(id.clone());
                    prev = id;
                }
            }
            if !after(&tx, &group_id)? {
                return Ok(false);
            }
            tx.commit()?;
            Ok(true)
        })?;
        Ok(kept.then_some((group_id, ids)))
    }

    /// Runs every check `create_post` would run, without saving anything.
    /// Drafts are checked as if they were being scheduled.
    pub async fn validate_post(&self, new: &NewPost) -> Result<()> {
        let mut n = new.clone();
        if n.mode == PostMode::Draft {
            n.mode = if n.publish_at.is_some() {
                PostMode::Schedule
            } else {
                PostMode::Now
            };
        }
        let (status, publish_at) = self.mode_of(&n).await?;
        self.plan_posts(&n, status, publish_at).await.map(|_| ())
    }

    /// Where each channel's post would be sent from if `new` were created
    /// now: `platform` (handed to the platform ahead of time) or
    /// `this_computer`. Drafts with a time are predicted as if scheduled.
    pub async fn predict_send_from(&self, new: &NewPost) -> Result<HashMap<String, SendFrom>> {
        let now = self.now();
        let mut out = HashMap::new();
        // With a relay set up and on, a post far enough ahead goes to it at
        // the next sync if its plan compiles.
        let relay_ahead = new.mode == PostMode::Schedule
            && new.publish_at.is_some_and(|at| {
                at > now + chrono::Duration::minutes(crate::relay::sync::HAND_MIN_LEAD_MINUTES)
            })
            && self.relay_endpoint().is_some()
            && self.relay_auto().await.unwrap_or(false);
        for cid in &new.channel_ids {
            let ch = self.get_channel(cid).await?;
            let p = self.provider(&ch.provider)?;
            let scheduled = new.mode != PostMode::Now && new.publish_at.is_some();
            let settings = new
                .per_channel
                .get(cid)
                .and_then(|o| o.settings.clone())
                .unwrap_or_else(|| Value::Object(Default::default()));
            let (from, _) = plan_send_from(
                p.as_ref(),
                &settings,
                if scheduled { new.publish_at } else { None },
                !new.thread.is_empty(),
                now,
            );
            // The relay only if it can send this post as it is (each
            // platform's plan says what it can).
            let from = match new.publish_at {
                Some(at)
                    if from == SendFrom::ThisComputer
                        && relay_ahead
                        && self.relay_would_take(new, cid, at).await =>
                {
                    SendFrom::Relay
                }
                _ => from,
            };
            out.insert(cid.clone(), from);
        }
        Ok(out)
    }

    pub(crate) async fn mode_of(
        &self,
        new: &NewPost,
    ) -> Result<(PostStatus, Option<DateTime<Utc>>)> {
        if new.channel_ids.is_empty() {
            return Err(crate::messages::Msg::PickChannel.into());
        }
        let now = self.now();
        Ok(match new.mode {
            PostMode::Draft => (PostStatus::Draft, new.publish_at),
            PostMode::Now => (PostStatus::Scheduled, Some(now)),
            PostMode::Schedule => {
                let at = new
                    .publish_at
                    .ok_or_else(|| -> Error { crate::messages::Msg::NeedsPublishAt.into() })?;
                let window = chrono::Duration::minutes(self.late_window_minutes().await?);
                if at < now - window {
                    return Err(crate::messages::Msg::PublishAtPast.into());
                }
                (PostStatus::Scheduled, Some(at))
            }
        })
    }

    /// Validates and plans each channel's root post.
    pub(crate) async fn plan_posts(
        &self,
        new: &NewPost,
        status: PostStatus,
        publish_at: Option<DateTime<Utc>>,
    ) -> Result<Vec<Plan>> {
        let now = self.now();
        let root_media = self.media_refs(&new.media)?;
        let thread_media = new
            .thread
            .iter()
            .map(|t| self.media_refs(&t.media))
            .collect::<Result<Vec<_>>>()?;
        let has_media = !root_media.is_empty() || thread_media.iter().any(|m| !m.is_empty());
        let mut plans = Vec::new();
        for cid in &new.channel_ids {
            let ch = self.get_channel(cid).await?;
            let p = self.provider(&ch.provider)?;
            let info = p.info();
            let ov = new.per_channel.get(cid).cloned().unwrap_or_default();
            let content = ov.content.unwrap_or_else(|| new.content.clone());
            let settings = ov
                .settings
                .unwrap_or_else(|| Value::Object(Default::default()));
            if !new.thread.is_empty() && !info.supports_threads {
                return Err(Error::Invalid(format!(
                    "{} does not support threads",
                    info.name
                )));
            }
            if has_media && !info.supports_media {
                return Err(Error::Invalid(format!(
                    "{} does not support media",
                    info.name
                )));
            }
            if status != PostStatus::Draft {
                check_settings(&p.settings_fields(), &settings)
                    .map_err(|m| platform_problem(&info.name, m))?;
                let base = self.validation_ctx(cid, &settings)?;
                self.check_one(p.as_ref(), &base, &content, &root_media, &settings, false)?;
                let empty = Value::Object(Default::default());
                for (t, m) in new.thread.iter().zip(&thread_media) {
                    self.check_one(p.as_ref(), &base, &t.content, m, &empty, true)?;
                }
            }
            let (send_from, handoff_at) =
                if status == PostStatus::Scheduled && new.mode != PostMode::Now {
                    plan_send_from(
                        p.as_ref(),
                        &settings,
                        publish_at,
                        !new.thread.is_empty(),
                        now,
                    )
                } else {
                    (SendFrom::ThisComputer, None)
                };
            plans.push(Plan {
                channel_id: cid.clone(),
                content,
                settings,
                send_from,
                handoff_at,
            });
        }
        Ok(plans)
    }

    pub async fn get_post(&self, id: &str) -> Result<Post> {
        self.db(|c| db::get_post(c, id)?.ok_or_else(|| Error::NotFound(format!("post {id}"))))
    }

    /// Edits a post that has not been sent. Setting `status` to `scheduled`
    /// on a `failed` or `needs_review` post queues it again (the user's
    /// explicit decision); the change applies to the rest of its thread.
    pub async fn update_post(&self, id: &str, mut patch: PostPatch) -> Result<Post> {
        let mut post = self.get_post(id).await?;
        // A post being uploaded is stopped first, once the change is known
        // to be valid; until then it counts as scheduled.
        let uploading = self.is_uploading(id)?;
        if uploading {
            post.status = PostStatus::Scheduled;
        }
        if matches!(post.status, PostStatus::Publishing | PostStatus::Published) {
            return Err(Error::Invalid(format!(
                "a {} post can't be edited",
                post.status.as_str()
            )));
        }
        // A post the relay holds comes back first (refused when the relay
        // started it or can't be reached).
        self.relay_take_back(id).await?;
        if self.is_handed_off(id)? && !self.holds_for_us(&post).await? {
            return Err(crate::messages::Msg::AlreadyScheduledOnPlatform.into());
        }
        if let Some(s) = patch.status
            && !matches!(s, PostStatus::Draft | PostStatus::Scheduled)
        {
            return Err(Error::Invalid(
                "status can only be set to draft or scheduled".into(),
            ));
        }
        let media = patch
            .media
            .as_ref()
            .map(|ids| self.media_refs(ids))
            .transpose()?;
        let publish_at = patch.publish_at.or(post.publish_at);
        if patch.status == Some(PostStatus::Scheduled) && publish_at.is_none() {
            return Err(crate::messages::Msg::NeedsPublishAt.into());
        }
        let new_status = patch.status.unwrap_or(post.status);
        let ch = self.get_channel(&post.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        if new_status == PostStatus::Scheduled {
            let content = patch
                .content
                .clone()
                .unwrap_or_else(|| post.content.clone());
            let settings = patch
                .settings
                .clone()
                .unwrap_or_else(|| post.settings.clone());
            let media_refs = media.clone().unwrap_or_else(|| post.media.clone());
            let reply = post.parent_id.is_some();
            let info = p.info();
            if !reply {
                check_settings(&p.settings_fields(), &settings)
                    .map_err(|m| platform_problem(&info.name, m))?;
            }
            let root_settings = if reply {
                self.root_settings_of(&post)?
            } else {
                settings.clone()
            };
            let base = self.validation_ctx(&post.channel_id, &root_settings)?;
            self.check_one(p.as_ref(), &base, &content, &media_refs, &settings, reply)?;
        }
        let has_thread = self.db(|c| Ok(!scheduler::descendants(c, id)?.is_empty()))?;
        let mut publish_at = publish_at;
        let mut stopped = None;
        if uploading {
            match self.stop_upload(id).await? {
                held::StopResult::Stopped(s) => stopped = Some(s),
                held::StopResult::Ended(p) => post = *p,
            }
            // It was going out already: it goes out again at once, however
            // long the upload took.
            if new_status == PostStatus::Scheduled && publish_at.is_some_and(|t| t <= self.now()) {
                publish_at = Some(self.now());
                patch.publish_at = publish_at;
            }
        }
        // A post the platform holds is changed there first. Nothing is saved
        // here unless that worked.
        let held = if self.is_handed_off(id)? {
            let mut new = post.clone();
            new.status = new_status;
            new.publish_at = publish_at;
            if let Some(t) = &patch.content {
                new.content = t.clone();
            }
            if let Some(s) = &patch.settings {
                new.settings = s.clone();
            }
            if let Some(m) = &media {
                new.media = m.clone();
            }
            Some(self.edit_held(&post, new).await?)
        } else {
            None
        };
        let (send_from, handoff_at) = if held.as_ref().is_some_and(|h| h.stays()) {
            (SendFrom::Platform, None) // as it was
        } else if new_status == PostStatus::Scheduled && post.parent_id.is_none() {
            plan_send_from(
                p.as_ref(),
                patch.settings.as_ref().unwrap_or(&post.settings),
                publish_at,
                has_thread,
                self.now(),
            )
        } else {
            (SendFrom::ThisComputer, None)
        };
        let now = ts(self.now());
        crate::db::test_point("update:save");
        let save = |c: &rusqlite::Connection| {
            let tx = crate::db::write_tx(c)?;
            if let Some(s) = &stopped {
                s.save(&tx, &now)?;
            }
            if !held.as_ref().is_some_and(|h| h.stays()) {
                tx.execute(
                    "UPDATE posts SET send_from = ?2, handoff_at = ?3 WHERE id = ?1",
                    params![id, send_from.as_str(), handoff_at.map(ts)],
                )?;
            }
            if let Some(h) = &held {
                h.save(&tx, id, &now)?;
            }
            if let Some(content) = &patch.content {
                tx.execute(
                    "UPDATE posts SET content = ?2 WHERE id = ?1",
                    params![id, content],
                )?;
            }
            if let Some(s) = &patch.settings {
                tx.execute(
                    "UPDATE posts SET settings = ?2 WHERE id = ?1",
                    params![id, s.to_string()],
                )?;
            }
            if let Some(m) = &media {
                tx.execute(
                    "UPDATE posts SET media = ?2 WHERE id = ?1",
                    params![id, serde_json::to_string(m)?],
                )?;
            }
            if let Some(at) = patch.publish_at {
                tx.execute(
                    "UPDATE posts SET publish_at = ?2, late_ok = 0, retry_at = NULL WHERE id = ?1",
                    params![id, ts(at)],
                )?;
            }
            if let Some(s) = patch.status {
                // The post and the unsent rest of its thread.
                let mut chain = vec![id.to_string()];
                chain.extend(scheduler::descendants(&tx, id)?);
                for pid in chain {
                    tx.execute(
                        "UPDATE posts SET status = ?2, error = NULL, attempts = 0, retry_at = NULL, \
                         late_ok = 0 WHERE id = ?1 AND status NOT IN ('published', 'publishing')",
                        params![pid, s.as_str()],
                    )?;
                }
            }
            tx.execute(
                "UPDATE posts SET updated_at = ?2 WHERE id = ?1",
                params![id, now],
            )?;
            series::detach(&tx, id)?;
            tx.commit()?;
            Ok(())
        };
        match held {
            // The platform has the change already: a busy database is waited
            // for, as with a send's result.
            Some(ref h) => {
                self.db_record(&format!("post {id}: its change on the platform"), save)?;
                if h.published() {
                    self.post_event(id, crate::automation::WebhookEvent::PostPublished);
                }
            }
            // Its upload is stopped already: as above.
            None if stopped.is_some() => {
                self.db_record(&format!("post {id}: the edit of its upload"), save)?;
            }
            None => self.db(save)?,
        }
        if let Some(h) = held {
            h.settled();
        }
        if let Some(s) = stopped {
            s.settled();
        }
        self.changed();
        self.shorten_scheduled(&[id.to_string()]).await;
        self.inner.notify.notify_one();
        self.get_post(id).await
    }

    /// What `validate_with` sees for a post on `channel_id` whose thread
    /// starts with `root_settings` (`is_reply` is set per post).
    fn validation_ctx(
        &self,
        channel_id: &str,
        root_settings: &Value,
    ) -> Result<providers::ValidationContext> {
        let stored = self.inner.secrets.get(channel_id)?.unwrap_or_default();
        Ok(providers::ValidationContext {
            is_reply: false,
            channel: providers::public_channel_data(&stored),
            has_media_host: self.media_host().is_some(),
            root_settings: root_settings.clone(),
        })
    }

    /// The settings of the first post of `post`'s thread.
    fn root_settings_of(&self, post: &Post) -> Result<Value> {
        let mut cur = post.clone();
        while let Some(parent) = cur.parent_id.clone() {
            cur = self.db(|c| {
                db::get_post(c, &parent)?.ok_or_else(|| Error::NotFound(format!("post {parent}")))
            })?;
        }
        Ok(cur.settings)
    }

    /// One post through every check: a bucket if this post needs one, the
    /// length, then the provider's rules.
    fn check_one(
        &self,
        p: &dyn Provider,
        base: &providers::ValidationContext,
        content: &str,
        media: &[MediaRef],
        settings: &Value,
        reply: bool,
    ) -> Result<()> {
        let name = p.info().name;
        let mut out =
            scheduler::outgoing_preview(&text::for_provider(p, content, settings, !reply), media);
        out.settings = settings.clone();
        let ctx = providers::ValidationContext {
            is_reply: reply,
            ..base.clone()
        };
        if !ctx.has_media_host && p.needs_media_host_for(&ctx, &out) {
            return Err(Error::MediaHostRequired(format!(
                "{name} fetches media from a web address. Connect a storage bucket in Settings first"
            )));
        }
        providers::check_post(p, &ctx, &out).map_err(|m| platform_problem(&name, m))?;
        if !reply {
            plugs::check_post_plugs(p, settings).map_err(|m| platform_problem(&name, m))?;
        }
        Ok(())
    }

    pub(crate) fn is_handed_off(&self, id: &str) -> Result<bool> {
        self.db(|c| {
            Ok(c.query_row(
                "SELECT handed_off FROM posts WHERE id = ?1",
                params![id],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
        })
    }

    /// Deletes a post and the rest of its thread (local records only).
    pub async fn delete_post(&self, id: &str) -> Result<()> {
        let post = self.get_post(id).await?;
        // Kept until the post is gone.
        let mut _stopped = None;
        if self.is_uploading(id)? {
            _stopped = Some(self.stop_upload(id).await?);
        } else if post.status == PostStatus::Publishing {
            return Err(crate::messages::Msg::PostBeingSent.into());
        }
        self.relay_take_back(id).await?;
        if self.is_handed_off(id)? && self.holds_for_us(&post).await? {
            self.cancel_held_post(&post).await?;
        }
        self.db(|c| Ok(c.execute("DELETE FROM posts WHERE id = ?1", params![id])?))?;
        self.changed();
        Ok(())
    }

    /// Posts whose time (`publishAt`, or `createdAt` for undated drafts) is
    /// within `[from, to]`; either bound may be omitted.
    pub async fn list_posts(
        &self,
        from: Option<DateTime<Utc>>,
        to: Option<DateTime<Utc>>,
        status: Option<PostStatus>,
    ) -> Result<Vec<Post>> {
        let from = from.map(ts).unwrap_or_else(|| "0000".into());
        let to = to.map(ts).unwrap_or_else(|| "9999".into());
        let status = status.map(|s| s.as_str().to_string());
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {POST_COLS} FROM posts \
                 WHERE COALESCE(publish_at, created_at) >= ?1 \
                   AND COALESCE(publish_at, created_at) <= ?2 \
                   AND (?3 IS NULL OR status = ?3) \
                 ORDER BY COALESCE(publish_at, created_at), group_id, channel_id, thread_index"
            ))?;
            let rows = st.query_map(params![from, to, status], db::post_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    // ----------------------------------------------------------------- settings

    pub async fn late_window_minutes(&self) -> Result<i64> {
        self.db(|c| {
            Ok(db::get_setting(c, LATE_WINDOW_KEY)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_LATE_WINDOW_MINUTES))
        })
    }

    pub async fn set_late_window_minutes(&self, minutes: i64) -> Result<()> {
        if minutes < 0 {
            return Err(Error::Invalid("the window can't be negative".into()));
        }
        self.db(|c| db::set_setting(c, LATE_WINDOW_KEY, &minutes.to_string()))?;
        self.changed();
        Ok(())
    }

    /// The address of Posta's sign-in page: the saved one, else
    /// `POSTA_OAUTH_BOUNCE_URL`, else `oauth::DEFAULT_SIGN_IN_PAGE_URL`.
    /// `None` when the one that applies is explicitly empty; LinkedIn,
    /// Facebook and Instagram can't connect then.
    pub async fn sign_in_page_url(&self) -> Result<Option<String>> {
        let saved = self.db(|c| db::get_setting(c, SIGN_IN_PAGE_KEY))?;
        Ok(oauth::resolve_sign_in_page(
            saved.as_deref(),
            self.inner.sign_in_page_env.as_deref(),
        ))
    }

    /// Saves the address of Posta's sign-in page (an `https://` address,
    /// checked). `Some("")` saves "no sign-in page" (connecting to the
    /// platforms that need one then fails with `Error::SignInPageMissing`);
    /// `None` forgets the saved value, so `POSTA_OAUTH_BOUNCE_URL` or the
    /// built-in address applies again. Returns the address now in effect.
    pub async fn set_sign_in_page_url(&self, url: Option<&str>) -> Result<Option<String>> {
        match url.map(str::trim) {
            Some("") => self.db(|c| db::set_setting(c, SIGN_IN_PAGE_KEY, ""))?,
            Some(u) => {
                let u = oauth::check_sign_in_page_url(u).map_err(Error::Invalid)?;
                self.db(|c| db::set_setting(c, SIGN_IN_PAGE_KEY, &u))?;
            }
            None => self.db(|c| db::delete_setting(c, SIGN_IN_PAGE_KEY))?,
        }
        self.changed();
        self.sign_in_page_url().await
    }

    // ------------------------------------------------------------- media host

    /// The media host providers get: the one set with `set_media_host`, else
    /// the saved bucket. The saved bucket is read again whenever its
    /// revision (a setting in the database) changed since the last read, so
    /// a bucket saved or cleared by another process (`posta bucket set`)
    /// applies without a restart.
    pub(crate) fn media_host(&self) -> Option<Arc<dyn MediaHost>> {
        if let Some(h) = self.inner.media_host.lock().unwrap().forced.clone() {
            return Some(h);
        }
        let rev = self
            .db(|c| db::get_setting(c, MEDIA_BUCKET_REV_KEY))
            .ok()
            .flatten();
        let mut slot = self.inner.media_host.lock().unwrap();
        if let Some(h) = slot.forced.clone() {
            return Some(h);
        }
        match &slot.loaded {
            Some((r, host)) if *r == rev => host.clone(),
            _ => {
                let host = self
                    .inner
                    .secrets
                    .get(MEDIA_BUCKET_KEY)
                    .ok()
                    .flatten()
                    .and_then(|m| serde_json::from_value::<BucketConfig>(Value::Object(m)).ok())
                    .and_then(|cfg| S3Host::new(cfg, self.inner.clock.clone()).ok())
                    .map(|h| Arc::new(h) as Arc<dyn MediaHost>);
                slot.loaded = Some((rev, host.clone()));
                host
            }
        }
    }

    /// Uses `host` for media instead of the saved bucket (tests, or a relay).
    /// `None` goes back to the saved bucket.
    pub fn set_media_host(&self, host: Option<Arc<dyn MediaHost>>) {
        let mut slot = self.inner.media_host.lock().unwrap();
        slot.forced = host;
        slot.loaded = None;
    }

    /// Records that the bucket settings changed, for this process and others.
    fn bucket_changed(&self) -> Result<()> {
        let rev = Uuid::new_v4().to_string();
        self.db(|c| db::set_setting(c, MEDIA_BUCKET_REV_KEY, &rev))?;
        self.inner.media_host.lock().unwrap().loaded = None;
        self.changed();
        Ok(())
    }

    /// The saved bucket settings, with the secret key blanked.
    pub async fn media_bucket(&self) -> Result<Option<BucketConfig>> {
        Ok(self
            .inner
            .secrets
            .get(MEDIA_BUCKET_KEY)?
            .and_then(|m| serde_json::from_value::<BucketConfig>(Value::Object(m)).ok())
            .map(|mut c| {
                c.secret_access_key = String::new();
                c
            }))
    }

    /// Checks the settings and saves them (secret in the secret store). An
    /// empty secret key keeps the saved one. Does not contact the bucket;
    /// see `test_media_bucket`.
    pub async fn set_media_bucket(&self, cfg: BucketConfig) -> Result<BucketConfig> {
        let cfg = self.complete_bucket(cfg)?;
        S3Host::new(cfg.clone(), self.inner.clock.clone()).map_err(Error::Invalid)?;
        let map = match serde_json::to_value(&cfg)? {
            Value::Object(m) => m,
            _ => unreachable!("struct serializes to an object"),
        };
        self.inner.secrets.set(MEDIA_BUCKET_KEY, &map)?;
        self.bucket_changed()?;
        Ok(self.media_bucket().await?.unwrap_or_default())
    }

    fn complete_bucket(&self, mut cfg: BucketConfig) -> Result<BucketConfig> {
        if cfg.secret_access_key.trim().is_empty()
            && let Some(old) = self
                .inner
                .secrets
                .get(MEDIA_BUCKET_KEY)?
                .and_then(|m| serde_json::from_value::<BucketConfig>(Value::Object(m)).ok())
        {
            cfg.secret_access_key = old.secret_access_key;
        }
        Ok(cfg)
    }

    /// Uploads a small file, fetches it from the URL a platform would get,
    /// and deletes it. `None` tests the saved bucket. Returns the host name
    /// the file was fetched from (never the link: a presigned link is a
    /// credential while it is valid); the error says what to fix.
    pub async fn test_media_bucket(&self, cfg: Option<BucketConfig>) -> Result<String> {
        let host: Arc<dyn MediaHost> = match cfg {
            Some(c) => Arc::new(
                S3Host::new(self.complete_bucket(c)?, self.inner.clock.clone())
                    .map_err(Error::Invalid)?,
            ),
            None => self.media_host().ok_or_else(|| {
                Error::MediaHostRequired(crate::messages::Msg::NoBucket.to_string())
            })?,
        };
        media_host::check_host(host.as_ref())
            .await
            .map_err(Error::Invalid)
    }

    /// Forgets the bucket settings.
    pub async fn clear_media_bucket(&self) -> Result<()> {
        self.inner.secrets.delete(MEDIA_BUCKET_KEY)?;
        self.bucket_changed()?;
        Ok(())
    }

    /// Publish attempts recorded for a post: (attempt, outcome, message).
    pub async fn attempts(&self, post_id: &str) -> Result<Vec<(i64, String, Option<String>)>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT attempt, COALESCE(outcome, 'running'), message FROM jobs \
                 WHERE post_id = ?1 ORDER BY id",
            )?;
            let rows = st.query_map(params![post_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }
}

struct PostInsert<'a> {
    id: &'a str,
    group_id: &'a str,
    channel_id: &'a str,
    parent_id: Option<&'a str>,
    thread_index: i64,
    delay_minutes: i64,
    content: &'a str,
    media: &'a [MediaRef],
    settings: &'a Value,
    status: PostStatus,
    publish_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    send_from: SendFrom,
    handoff_at: Option<DateTime<Utc>>,
}

pub(crate) struct Plan {
    pub(crate) channel_id: String,
    pub(crate) content: String,
    pub(crate) settings: Value,
    pub(crate) send_from: SendFrom,
    pub(crate) handoff_at: Option<DateTime<Utc>>,
}

/// Where a scheduled root post is sent from, and when it is handed to the
/// platform. Posts with replies, or too close / too far for the platform's
/// window, are sent from this computer; a post further out than the window
/// is handed over once it is inside it.
pub(crate) fn plan_send_from(
    p: &dyn Provider,
    settings: &Value,
    publish_at: Option<DateTime<Utc>>,
    has_thread: bool,
    now: DateTime<Utc>,
) -> (SendFrom, Option<DateTime<Utc>>) {
    let (Some(at), Some(ps), false) = (publish_at, p.platform_scheduling_for(settings), has_thread)
    else {
        return (SendFrom::ThisComputer, None);
    };
    let min = chrono::Duration::minutes(ps.min_lead_minutes);
    let max = chrono::Duration::minutes(ps.max_lead_minutes);
    if at - now < min {
        return (SendFrom::ThisComputer, None);
    }
    let handoff = if at - now <= max { now } else { at - max + min };
    (SendFrom::Platform, Some(handoff))
}

/// Generic checks of a post's settings against the provider's fields.
pub fn check_settings(
    fields: &[SettingField],
    settings: &Value,
) -> std::result::Result<(), String> {
    for f in fields {
        let v = settings.get(&f.key).filter(|v| !v.is_null());
        let empty = match v {
            None => true,
            Some(Value::String(s)) => s.trim().is_empty(),
            Some(Value::Array(a)) => a.is_empty(),
            _ => false,
        };
        if empty {
            if f.required {
                return Err(crate::messages::Msg::FieldRequired {
                    field: f.label.clone(),
                }
                .into());
            }
            continue;
        }
        let v = v.expect("not empty");
        match f.kind {
            SettingKind::Number if !v.is_number() => {
                return Err(crate::messages::Msg::FieldNumber {
                    field: f.label.clone(),
                }
                .into());
            }
            SettingKind::Checkbox if !v.is_boolean() => {
                return Err(crate::messages::Msg::FieldOnOff {
                    field: f.label.clone(),
                }
                .into());
            }
            SettingKind::Select if !f.options.is_empty() => {
                let s = v
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| v.to_string());
                if !f.options.iter().any(|o| o.value == s) {
                    return Err(crate::messages::Msg::FieldUnknownChoice {
                        field: f.label.clone(),
                        choice: s,
                    }
                    .into());
                }
            }
            _ => {}
        }
        if let (Some(max), Some(s)) = (f.max_length, v.as_str())
            && s.chars().count() > max
        {
            return Err(crate::messages::Msg::FieldTooLong {
                field: f.label.clone(),
                max,
            }
            .into());
        }
    }
    Ok(())
}

fn insert_post(c: &Connection, p: &PostInsert) -> Result<()> {
    c.execute(
        "INSERT INTO posts (id, group_id, channel_id, parent_id, thread_index, delay_minutes, \
         content, media, settings, status, publish_at, created_at, updated_at, send_from, \
         handoff_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13, ?14)",
        params![
            p.id,
            p.group_id,
            p.channel_id,
            p.parent_id,
            p.thread_index,
            p.delay_minutes,
            p.content,
            serde_json::to_string(p.media)?,
            p.settings.to_string(),
            p.status.as_str(),
            p.publish_at.map(ts),
            ts(p.now),
            p.send_from.as_str(),
            p.handoff_at.map(ts),
        ],
    )?;
    Ok(())
}

/// "<platform>: <problem>", the error of a check that failed for a platform.
fn platform_problem(platform: &str, problem: String) -> Error {
    messages::Msg::PlatformProblem {
        platform: platform.to_string(),
        detail: problem.into(),
    }
    .into()
}
