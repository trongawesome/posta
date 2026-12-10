//! Posta core: storage, providers, media and the scheduler behind one
//! facade, [`Posta`]. The CLI, MCP server and desktop app are thin fronts
//! over it (see `docs/CONTRACT.md`).

pub mod clock;
pub mod db;
pub mod error;
pub mod media;
pub mod providers;
pub mod scheduler;
pub mod secrets;
pub mod types;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

pub use clock::{Clock, MockClock, RecordingSleeper, Sleeper, SystemClock, TokioSleeper};
pub use error::{Error, Result};
pub use providers::{Provider, ProviderError, ProviderRegistry};
pub use scheduler::SchedulerConfig;
pub use secrets::{FileSecretStore, KeyringSecretStore, MemorySecretStore, SecretStore};
pub use types::*;

use db::{CHANNEL_COLS, MEDIA_COLS, POST_COLS, ts};

/// Setting key for the catch-up window.
pub const LATE_WINDOW_KEY: &str = "late_window_minutes";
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
}

/// The core facade. Cheap to clone; clones share state.
#[derive(Clone)]
pub struct Posta {
    pub(crate) inner: Arc<Inner>,
}

impl Posta {
    /// Opens (and migrates) `<data_dir>/posta.db` and `<data_dir>/media/`.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self> {
        let d = data_dir.as_ref();
        std::fs::create_dir_all(d)?;
        Self::open_with(d, PostaOptions::from_env(d))
    }

    pub fn open_with(data_dir: impl AsRef<Path>, opts: PostaOptions) -> Result<Self> {
        let d = data_dir.as_ref();
        std::fs::create_dir_all(d)?;
        let media_dir = d.join("media");
        std::fs::create_dir_all(&media_dir)?;
        let conn = db::open(&d.join("posta.db"))?;
        Ok(Self {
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
            }),
        })
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        self.inner.clock.now()
    }

    pub(crate) fn db<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let c = self.inner.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&c)
    }

    // ---------------------------------------------------------------- providers

    pub async fn providers(&self) -> Vec<ProviderInfo> {
        self.inner.registry.all().map(|p| p.info()).collect()
    }

    fn provider(&self, id: &str) -> Result<Arc<dyn Provider>> {
        self.inner
            .registry
            .get(id)
            .ok_or_else(|| Error::Invalid(format!("unknown provider `{id}`")))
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
        let connected = p.connect(&fields).await?;
        let a = connected.account;
        let now = ts(self.now());
        let id = self.db(|c| {
            let existing: Option<String> = c
                .query_row(
                    "SELECT id FROM channels WHERE provider = ?1 AND external_id = ?2",
                    params![provider, a.external_id],
                    |r| r.get(0),
                )
                .optional()?;
            match existing {
                Some(id) => {
                    c.execute(
                        "UPDATE channels SET name = ?2, username = ?3, avatar_url = ?4, \
                         needs_reconnect = 0 WHERE id = ?1",
                        params![id, a.name, a.username, a.avatar_url],
                    )?;
                    Ok(id)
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
                    Ok(id)
                }
            }
        })?;
        self.inner.secrets.set(&id, &connected.secrets)?;
        self.get_channel(&id).await
    }

    /// Removes the channel, its credentials and all its posts.
    pub async fn remove_channel(&self, id: &str) -> Result<()> {
        let n = self.db(|c| Ok(c.execute("DELETE FROM channels WHERE id = ?1", params![id])?))?;
        if n == 0 {
            return Err(Error::NotFound(format!("channel {id}")));
        }
        self.inner.secrets.delete(id)?;
        Ok(())
    }

    /// Enables or disables a channel (a disabled channel's posts fail instead
    /// of sending). Extension to the contract.
    pub async fn set_channel_disabled(&self, id: &str, disabled: bool) -> Result<Channel> {
        self.db(|c| {
            c.execute(
                "UPDATE channels SET disabled = ?2 WHERE id = ?1",
                params![id, disabled],
            )?;
            Ok(())
        })?;
        self.get_channel(id).await
    }

    // -------------------------------------------------------------------- media

    pub async fn import_media(&self, path: impl AsRef<Path>) -> Result<Media> {
        let id = Uuid::new_v4().to_string();
        let imp = media::import(path.as_ref(), &self.inner.media_dir, &id)?;
        let now = ts(self.now());
        let stored = imp.stored_path.to_string_lossy().into_owned();
        self.db(|c| {
            c.execute(
                "INSERT INTO media (id, path, mime, size, width, height, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    stored,
                    imp.mime,
                    imp.size as i64,
                    imp.width,
                    imp.height,
                    now
                ],
            )?;
            Ok(())
        })?;
        self.get_media(&id).await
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
                    })
                    .ok_or_else(|| Error::NotFound(format!("media {id}")))
                })
                .collect()
        })
    }

    // -------------------------------------------------------------------- posts

    /// Creates one root post per channel (sharing a `groupId`), each followed
    /// by its thread replies.
    pub async fn create_post(&self, new: NewPost) -> Result<Vec<Post>> {
        if new.channel_ids.is_empty() {
            return Err(Error::Invalid("pick at least one channel".into()));
        }
        let now = self.now();
        let (status, publish_at) = match new.mode {
            PostMode::Draft => (PostStatus::Draft, new.publish_at),
            PostMode::Now => (PostStatus::Scheduled, Some(now)),
            PostMode::Schedule => {
                let at = new
                    .publish_at
                    .ok_or_else(|| Error::Invalid("a scheduled post needs publishAt".into()))?;
                let window = chrono::Duration::minutes(self.late_window_minutes().await?);
                if at < now - window {
                    return Err(Error::Invalid("publishAt is in the past".into()));
                }
                (PostStatus::Scheduled, Some(at))
            }
        };
        let root_media = self.media_refs(&new.media)?;
        let thread_media = new
            .thread
            .iter()
            .map(|t| self.media_refs(&t.media))
            .collect::<Result<Vec<_>>>()?;

        // Validate everything before writing anything.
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
            if (!root_media.is_empty() || thread_media.iter().any(|m| !m.is_empty()))
                && !info.supports_media
            {
                return Err(Error::Invalid(format!(
                    "{} does not support media",
                    info.name
                )));
            }
            if status != PostStatus::Draft {
                let check = |content: &str, media: &[MediaRef], reply: bool| {
                    p.validate(&scheduler::outgoing_preview(content, media), reply)
                        .map_err(|m| Error::Invalid(format!("{}: {m}", info.name)))
                };
                check(&content, &root_media, false)?;
                for (t, m) in new.thread.iter().zip(&thread_media) {
                    check(&t.content, m, true)?;
                }
            }
            plans.push((cid.clone(), content, settings));
        }

        let group_id = Uuid::new_v4().to_string();
        let mut ids = Vec::new();
        self.db(|c| {
            let tx = c.unchecked_transaction()?;
            for (cid, content, settings) in &plans {
                let root_id = Uuid::new_v4().to_string();
                insert_post(
                    &tx,
                    &PostInsert {
                        id: &root_id,
                        group_id: &group_id,
                        channel_id: cid,
                        parent_id: None,
                        thread_index: 0,
                        delay_minutes: 0,
                        content,
                        media: &root_media,
                        settings,
                        status,
                        publish_at,
                        now,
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
                            channel_id: cid,
                            parent_id: Some(&prev),
                            thread_index: i as i64 + 1,
                            delay_minutes: delay as i64,
                            content: &t.content,
                            media: m,
                            settings: &Value::Object(Default::default()),
                            status,
                            publish_at: at,
                            now,
                        },
                    )?;
                    ids.push(id.clone());
                    prev = id;
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        self.inner.notify.notify_one();
        let mut out = Vec::new();
        for id in ids {
            out.push(self.get_post(&id).await?);
        }
        Ok(out)
    }

    pub async fn get_post(&self, id: &str) -> Result<Post> {
        self.db(|c| db::get_post(c, id)?.ok_or_else(|| Error::NotFound(format!("post {id}"))))
    }

    /// Edits a post that has not been sent. Setting `status` to `scheduled`
    /// on a `failed` or `needs_review` post queues it again (the user's
    /// explicit decision); the change applies to the rest of its thread.
    pub async fn update_post(&self, id: &str, patch: PostPatch) -> Result<Post> {
        let post = self.get_post(id).await?;
        if matches!(post.status, PostStatus::Publishing | PostStatus::Published) {
            return Err(Error::Invalid(format!(
                "a {} post can't be edited",
                post.status.as_str()
            )));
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
            return Err(Error::Invalid("a scheduled post needs publishAt".into()));
        }
        let now = ts(self.now());
        self.db(|c| {
            let tx = c.unchecked_transaction()?;
            if let Some(content) = &patch.content {
                tx.execute("UPDATE posts SET content = ?2 WHERE id = ?1", params![id, content])?;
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
            tx.execute("UPDATE posts SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
            tx.commit()?;
            Ok(())
        })?;
        self.inner.notify.notify_one();
        self.get_post(id).await
    }

    /// Deletes a post and the rest of its thread (local records only).
    pub async fn delete_post(&self, id: &str) -> Result<()> {
        let post = self.get_post(id).await?;
        if post.status == PostStatus::Publishing {
            return Err(Error::Invalid("the post is being sent right now".into()));
        }
        self.db(|c| Ok(c.execute("DELETE FROM posts WHERE id = ?1", params![id])?))?;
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
        self.db(|c| db::set_setting(c, LATE_WINDOW_KEY, &minutes.to_string()))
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
}

fn insert_post(c: &Connection, p: &PostInsert) -> Result<()> {
    c.execute(
        "INSERT INTO posts (id, group_id, channel_id, parent_id, thread_index, delay_minutes, \
         content, media, settings, status, publish_at, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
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
        ],
    )?;
    Ok(())
}
