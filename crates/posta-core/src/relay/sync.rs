//! Handing posts to the relay, taking them back, and bringing results home
//! (`docs/CONTRACT.md`, "Posta Relay", "Who holds a post").
//!
//! A post (with the rest of its thread) is held by exactly one side:
//!
//! - `handed_off = 0`: this computer. Only these are ever claimed by the
//!   local scheduler (`status 'scheduled' -> 'publishing' WHERE handed_off = 0`).
//! - `handed_off = 2`: the relay. `relay_state` is `handing` (the hold was
//!   sent, not yet confirmed), `held` (confirmed) or `taking` (a take-back is
//!   on its way). Only the relay's answer `returned` (or `unknown_post`: it
//!   never had it, and a late hold of that id is refused there) brings it
//!   back to `handed_off = 0`.
//!
//! The hand-over is a compare-and-set from `handed_off = 0` with no claim,
//! in one write transaction; a claim by the local scheduler is the same
//! kind of compare-and-set, so exactly one of them wins. Every request that
//! hands over or takes back runs under the relay lock (in this process and,
//! through a lock file, across processes), so a hold and a take of the same
//! plan never cross. Lock order: a channel's refresh locks, then the relay
//! lock.

use std::collections::{BTreeMap, HashMap};

use base64::Engine as _;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::client::{self, RelayEndpoint, RelayError};
use super::plan::{
    self, Auth, MediaConvert, PLAN_VERSION, Plan, PlanMedia, RelayInput, RelayMedia, RelayPost,
};
use crate::automation::WebhookEvent;
use crate::db::{self, ts};
use crate::messages::Msg;
use crate::scheduler::{descendants, needs_review_message};
use crate::{Error, PostStatus, Posta, Result};

/// Secret-store entry of the relay: `url`, `authKey`, `dataKey` (base64).
pub const RELAY_KEY: &str = "relay";
/// Setting: "1" (default) hands posts to the relay when it can send them.
pub const AUTO_SETTING: &str = "relay.auto";
/// Setting: the last time the relay answered (RFC 3339).
pub const LAST_CONTACT_SETTING: &str = "relay.last_contact";
/// Setting: the last problem reaching the relay, cleared when it answers.
pub const LAST_PROBLEM_SETTING: &str = "relay.last_problem";
/// A post due sooner than this stays on this computer.
pub const HAND_MIN_LEAD_MINUTES: i64 = 3;
/// How often the scheduler talks to the relay.
pub const SYNC_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
/// Lock name for the relay (an in-process and a file lock).
const LOCK: &str = "relay";

/// "Forget this relay": a held post whose time has passed or comes within
/// this many minutes comes back `needs_review` (the relay may be sending
/// it), a later one comes back scheduled.
pub const FORGET_REVIEW_MINUTES: i64 = 60;

/// What [`Posta::relay_force_back`] brought back.
#[derive(Debug, Default)]
pub(crate) struct Forced {
    pub scheduled: Vec<String>,
    pub needs_review: Vec<String>,
    pub reply_channels: Vec<String>,
    pub replies_unknown: usize,
}

/// What a sync did.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub handed: usize,
    pub confirmed: usize,
    pub results: usize,
    pub returned: usize,
    pub problem: Option<String>,
}

/// `status, handed_off, relay_state, relay_plan, claim_owner, publish_at`.
type HandRow = (
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// A plan ready to be sent, with the lease it needs.
/// One post of a thread as a plan is compiled from it, saved or not.
struct ThreadPost {
    id: String,
    content: String,
    settings: Value,
    media: Vec<crate::MediaRef>,
    delay_minutes: u32,
}

struct Compiled {
    plan: Plan,
    thread: Vec<String>,
    lease: bool,
    /// The files to put in the bucket before the hold, in `plan.media`
    /// order.
    uploads: Vec<Upload>,
}

/// One file the relay will send.
struct Upload {
    post_id: String,
    path: String,
    /// The type in the bucket (after any conversion).
    mime: String,
    size: u64,
    convert: MediaConvert,
}

/// Bucket keys of a plan's files: `posta/relay/<planId>/<i>.<ext>`. The
/// Worker serves and deletes only keys under its plan's own folder.
fn set_media_keys(plan: &mut Plan, uploads: &[Upload]) {
    plan.media = uploads
        .iter()
        .enumerate()
        .map(|(i, u)| PlanMedia {
            key: format!(
                "posta/relay/{}/{i}.{}",
                plan.plan_id,
                extension_for(&u.mime)
            ),
            mime: u.mime.clone(),
            size: (u.convert == MediaConvert::None).then_some(u.size),
        })
        .collect();
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        _ => "bin",
    }
}

impl Posta {
    // ------------------------------------------------------------ settings

    /// The relay's address and key, when one is set up.
    pub(crate) fn relay_endpoint(&self) -> Option<RelayEndpoint> {
        let s = self.inner.secrets.get(RELAY_KEY).ok().flatten()?;
        let url = s.get("url")?.as_str()?.trim_end_matches('/').to_string();
        let key = s.get("authKey")?.as_str()?;
        let auth_key = base64::engine::general_purpose::STANDARD.decode(key).ok()?;
        Some(RelayEndpoint { url, auth_key })
    }

    /// Connects Posta to a relay that is already running at `url` with
    /// these keys (base64 of 32 bytes each). `relay_connect` deploys one and
    /// calls this; tests use it directly.
    #[doc(hidden)]
    pub async fn relay_attach(&self, url: &str, auth_key: &str, data_key: &str) -> Result<()> {
        let mut s = crate::providers::Secrets::new();
        s.insert("url".into(), json!(url.trim_end_matches('/')));
        s.insert("authKey".into(), json!(auth_key));
        s.insert("dataKey".into(), json!(data_key));
        self.inner.secrets.set(RELAY_KEY, &s)?;
        self.changed();
        Ok(())
    }

    /// Records the deployed relay's version as `relay_connect` and
    /// `relay_update` do (tests of a relay attached with `relay_attach`).
    #[doc(hidden)]
    pub fn relay_set_deployed_version(&self, version: u32) -> Result<()> {
        let mut d = self.relay_deployed().unwrap_or_else(|| json!({}));
        d["version"] = json!(version);
        self.db(|c| db::set_setting(c, super::cloudflare::DEPLOYED_SETTING, &d.to_string()))?;
        self.changed();
        Ok(())
    }

    /// Whether posts go to the relay when it can send them (default yes).
    pub async fn relay_auto(&self) -> Result<bool> {
        Ok(self
            .db(|c| db::get_setting(c, AUTO_SETTING))?
            .is_none_or(|v| v != "0"))
    }

    pub async fn set_relay_auto(&self, on: bool) -> Result<()> {
        self.db(|c| db::set_setting(c, AUTO_SETTING, if on { "1" } else { "0" }))?;
        self.changed();
        self.inner.notify.notify_one();
        Ok(())
    }

    pub(crate) async fn relay_call(
        &self,
        path: &str,
        body: &Value,
    ) -> std::result::Result<Value, RelayError> {
        let Some(ep) = self.relay_endpoint() else {
            return Err(RelayError::Unreachable(Msg::RelayNotSetUp.to_string()));
        };
        let out = client::call(&client::http_client(), &ep, path, body, self.now()).await;
        let now = ts(self.now());
        let _ = self.db(|c| match &out {
            Ok(_) => {
                db::set_setting(c, LAST_CONTACT_SETTING, &now)?;
                c.execute(
                    "DELETE FROM settings WHERE key = ?1",
                    params![LAST_PROBLEM_SETTING],
                )?;
                Ok(())
            }
            Err(e) => db::set_setting(c, LAST_PROBLEM_SETTING, &e.to_string()),
        });
        out
    }

    /// The relay locks (in this process, then across processes).
    pub(crate) async fn relay_locks(
        &self,
    ) -> (tokio::sync::OwnedMutexGuard<()>, Option<std::fs::File>) {
        let g = self.refresh_lock(LOCK).lock_owned().await;
        let f = self.refresh_file_lock(LOCK).await;
        (g, f)
    }

    // ------------------------------------------------------------ routing

    /// Compiles the plan for the thread starting at `root_id`, or says why
    /// it stays on this computer.
    async fn relay_compile(
        &self,
        root_id: &str,
        resolve: bool,
    ) -> std::result::Result<Compiled, String> {
        let root = self.get_post(root_id).await.map_err(|e| e.to_string())?;
        let ch = self
            .get_channel(&root.channel_id)
            .await
            .map_err(|e| e.to_string())?;
        if ch.disabled {
            return Err(Msg::ChannelDisabled.to_string());
        }
        if ch.needs_reconnect {
            return Err(Msg::ChannelNeedsReconnect.to_string());
        }
        let Some(publish_at) = root.publish_at else {
            return Err(Msg::NeedsPublishAt.to_string());
        };
        if root.series_id.is_some() {
            return Err(Msg::RelayPlatformNotYet {
                platform: "recurring".into(),
            }
            .to_string());
        }
        let mut posts = vec![root.clone()];
        for id in self
            .db(|c| descendants(c, root_id))
            .map_err(|e| e.to_string())?
        {
            posts.push(self.get_post(&id).await.map_err(|e| e.to_string())?);
        }
        let thread: Vec<ThreadPost> = posts
            .into_iter()
            .map(|p| ThreadPost {
                id: p.id,
                content: p.content,
                settings: p.settings,
                media: p.media,
                delay_minutes: p.delay_minutes,
            })
            .collect();
        self.relay_compile_thread(&ch, &thread, publish_at, resolve)
            .await
    }

    /// Whether the relay would take a post that is not saved yet (the
    /// composer's "Sends from …" line): the same plan check as at hand-over,
    /// on `channel_id`'s version of `new`.
    pub(crate) async fn relay_would_take(
        &self,
        new: &crate::NewPost,
        channel_id: &str,
        publish_at: DateTime<Utc>,
    ) -> bool {
        let Ok(ch) = self.get_channel(channel_id).await else {
            return false;
        };
        if ch.disabled || ch.needs_reconnect {
            return false;
        }
        let ov = new.per_channel.get(channel_id).cloned().unwrap_or_default();
        let Ok(root_media) = self.media_refs(&new.media) else {
            return false;
        };
        let mut thread = vec![ThreadPost {
            id: "preview-0".into(),
            content: ov.content.unwrap_or_else(|| new.content.clone()),
            settings: ov
                .settings
                .unwrap_or_else(|| Value::Object(Default::default())),
            media: root_media,
            delay_minutes: 0,
        }];
        for (i, t) in new.thread.iter().enumerate() {
            let Ok(media) = self.media_refs(&t.media) else {
                return false;
            };
            thread.push(ThreadPost {
                id: format!("preview-{}", i + 1),
                content: t.content.clone(),
                settings: Value::Object(Default::default()),
                media,
                delay_minutes: t.delay_minutes.unwrap_or(0),
            });
        }
        self.relay_compile_thread(&ch, &thread, publish_at, false)
            .await
            .is_ok()
    }

    /// Compiles the plan for a thread (root first) on channel `ch`.
    async fn relay_compile_thread(
        &self,
        ch: &crate::Channel,
        thread: &[ThreadPost],
        publish_at: DateTime<Utc>,
        resolve: bool,
    ) -> std::result::Result<Compiled, String> {
        let p = self.provider(&ch.provider).map_err(|e| e.to_string())?;
        let secrets = self
            .inner
            .secrets
            .get(&ch.id)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        // A video's chosen cover picture, as the scheduler finds it for a
        // local send (only while its file is there).
        let mut covers: Vec<Vec<Option<crate::providers::MediaFile>>> = Vec::new();
        for post in thread {
            let mut row = Vec::new();
            for m in &post.media {
                row.push(self.media_thumbnail(m).await.0.map(|b| *b));
            }
            covers.push(row);
        }
        let posts: Vec<RelayPost> = thread
            .iter()
            .enumerate()
            .map(|(i, post)| RelayPost {
                post_id: post.id.clone(),
                content: crate::text::for_provider(
                    p.as_ref(),
                    &post.content,
                    &post.settings,
                    i == 0,
                ),
                media: post
                    .media
                    .iter()
                    .enumerate()
                    .map(|(k, m)| RelayMedia {
                        mime: m.mime.clone(),
                        size: std::fs::metadata(&m.path).map(|x| x.len()).unwrap_or(0),
                        alt: m.alt.clone(),
                        thumbnail_ms: m.thumbnail_ms,
                        cover: covers[i][k].as_ref().map(|c| c.mime.clone()),
                    })
                    .collect(),
                settings: post.settings.clone(),
                delay_minutes: post.delay_minutes,
            })
            .collect();
        // The person's own relay can't renew a sign-in made with Posta's
        // app: the app secret stays on Posta's broker.
        if crate::broker::uses_posta_app(&secrets) {
            return Err(crate::messages::Msg::RelayPostaApp {
                platform: p.info().name,
            }
            .into());
        }
        let has_media = posts.iter().any(|x| !x.media.is_empty());
        let media = if has_media {
            self.relay_media_gate().await
        } else {
            Ok(())
        };
        let public_media = if has_media {
            self.own_domain_media_base().await
        } else {
            None
        };
        // Looked up only when handing over (where a post is sent from does
        // not depend on it, and the composer asks that often).
        let handles = if resolve {
            p.relay_resolve(&posts, &secrets).await.unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let parts = p.relay_plan(&RelayInput {
            posts,
            secrets: &secrets,
            publish_at,
            now: self.now(),
            media,
            handles,
            public_media,
        })?;
        let window = self
            .late_window_minutes()
            .await
            .map_err(|e| e.to_string())?;
        let late_until = publish_at + Duration::minutes(window.max(1));
        // A static sign-in must outlast the late window and any waiting on
        // the platform after it (polling a video, say).
        let last_use = late_until + Duration::minutes(i64::from(parts.wait_minutes));
        if matches!(parts.auth, Auth::Static)
            && let Some(exp) = crate::oauth::expires_at(&secrets)
            && exp < last_use
        {
            return Err(Msg::RelaySignInRunsOut {
                platform: p.info().name,
            }
            .to_string());
        }
        let lease = matches!(parts.auth, Auth::Lease { .. });
        let mut uploads = Vec::new();
        for u in &parts.media {
            let post = thread
                .get(u.post)
                .ok_or("a plan names a post it does not have")?;
            let m = post
                .media
                .get(u.item)
                .ok_or("a plan names a file the post does not have")?;
            // The item itself, or the picture chosen as its cover.
            let (path, mime) = if u.cover {
                let c = covers[u.post][u.item]
                    .as_ref()
                    .ok_or("a plan names a cover the post does not have")?;
                (c.path.to_string_lossy().into_owned(), c.mime.clone())
            } else {
                (m.path.clone(), m.mime.clone())
            };
            uploads.push(Upload {
                post_id: post.id.clone(),
                size: std::fs::metadata(&path).map(|x| x.len()).unwrap_or(0),
                path,
                mime: match u.convert {
                    MediaConvert::Jpeg | MediaConvert::TiktokPhoto => "image/jpeg".into(),
                    MediaConvert::None | MediaConvert::BlueskyShrink => mime,
                    // GIF, PNG and JPEG keep their type; anything else becomes JPEG.
                    MediaConvert::LinkedinImage => {
                        if matches!(mime.as_str(), "image/gif" | "image/png" | "image/jpeg") {
                            mime
                        } else {
                            "image/jpeg".into()
                        }
                    }
                },
                convert: u.convert,
            });
        }
        let mut plan = Plan {
            v: PLAN_VERSION,
            plan_id: uuid::Uuid::new_v4().simple().to_string(),
            channel_id: ch.id.clone(),
            publish_at,
            late_until,
            auth: parts.auth,
            segments: parts.segments,
            secrets: parts.secrets,
            media: vec![],
            media_base: None,
        };
        if !uploads.is_empty() {
            plan.media_base = self.relay_endpoint().map(|e| e.url);
        }
        set_media_keys(&mut plan, &uploads);
        plan.v = plan::needed_version(&plan);
        plan::check(&plan)?;
        // A plan newer than the deployed relay reads (a TikTok upload needs
        // version 3) waits for "Update relay".
        if plan.v > PLAN_VERSION && plan.v > self.relay_deployed_version() {
            if plan.v >= crate::relay::plan::PLAN_VERSION_HEADERS {
                return Err(Msg::RelayNeedsUpdate {
                    platform: p.info().name,
                }
                .to_string());
            }
            return Err(Msg::RelayMediaNeedsUpdate.to_string());
        }
        Ok(Compiled {
            plan,
            thread: thread.iter().map(|p| p.id.clone()).collect(),
            lease,
            uploads,
        })
    }

    /// Puts a plan's files in the bucket (converted where the platform
    /// needs it). Each key is recorded against its post before the upload.
    async fn relay_upload_media(
        &self,
        plan: &mut Plan,
        uploads: &[Upload],
    ) -> std::result::Result<(), String> {
        if uploads.is_empty() {
            return Ok(());
        }
        let host = self
            .media_host()
            .ok_or_else(|| Msg::RelayMediaNeedsR2.to_string())?;
        for (m, u) in plan.media.iter_mut().zip(uploads) {
            let now = ts(self.now());
            self.db(|c| {
                c.execute(
                    "INSERT OR IGNORE INTO hosted_media (key, post_id, created_at) VALUES (?1, ?2, ?3)",
                    params![m.key, u.post_id, now],
                )?;
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            if u.convert == MediaConvert::None {
                // As it is, straight from the file: a large video goes in
                // parts, never whole in memory. Its size is the one the plan
                // was compiled with (a TikTok plan declares its chunks).
                let size = host
                    .upload_file(&m.key, std::path::Path::new(&u.path), &m.mime)
                    .await
                    .map_err(|e| e.to_string())?;
                if m.size.is_some_and(|s| s != size) {
                    return Err(format!("{} changed while it was handed over", u.path));
                }
                m.size = Some(size);
                continue;
            }
            let bytes = tokio::fs::read(&u.path)
                .await
                .map_err(|e| format!("{}: {e}", u.path))?;
            let src_mime = u.mime.clone();
            let (bytes, mime) = match u.convert {
                MediaConvert::None => (bytes, src_mime),
                MediaConvert::Jpeg => tokio::task::spawn_blocking(move || {
                    crate::providers::instagram::to_jpeg(&bytes).map(|b| (b, "image/jpeg".into()))
                })
                .await
                .map_err(|e| e.to_string())??,
                MediaConvert::BlueskyShrink => tokio::task::spawn_blocking(move || {
                    crate::providers::bluesky::shrink_image(bytes, &src_mime)
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())??,
                MediaConvert::LinkedinImage => {
                    let mime = m.mime.clone();
                    tokio::task::spawn_blocking(move || {
                        // The upload's type is already the target's (JPEG for
                        // WebP), so the file's own format is read from its bytes.
                        let src = image::guess_format(&bytes)
                            .map(|f| f.to_mime_type().to_string())
                            .unwrap_or(src_mime);
                        crate::providers::linkedin::prepare_image(bytes, &src)
                            .map(|b| (b, mime))
                            .map_err(|e| e.to_string())
                    })
                    .await
                    .map_err(|e| e.to_string())??
                }
                MediaConvert::TiktokPhoto => tokio::task::spawn_blocking(move || {
                    crate::providers::tiktok::to_jpeg(&bytes)
                        .map(|b| (b, "image/jpeg".into()))
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())??,
            };
            m.mime = mime;
            m.size = Some(bytes.len() as u64);
            host.upload(&m.key, bytes, &m.mime)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Deletes the relay's copies of these posts' files from the bucket
    /// (only keys under `posta/relay/`: a local publish of a post taken
    /// back may already be uploading its own).
    pub(crate) async fn relay_drop_media(&self, post_ids: &[String]) {
        let mut keys: Vec<String> = Vec::new();
        for id in post_ids {
            let found: Vec<String> = self
                .db(|c| {
                    let mut st = c.prepare(
                        "SELECT key FROM hosted_media WHERE post_id = ?1 AND key LIKE 'posta/relay/%'",
                    )?;
                    let v = st
                        .query_map(params![id], |r| r.get(0))?
                        .collect::<rusqlite::Result<Vec<String>>>()?;
                    Ok(v)
                })
                .unwrap_or_default();
            keys.extend(found);
        }
        if keys.is_empty() {
            return;
        }
        let Some(host) = self.media_host() else {
            return;
        };
        for key in keys {
            match host.delete(&key).await {
                Ok(()) => {
                    let _ = self.db(|c| {
                        c.execute("DELETE FROM hosted_media WHERE key = ?1", params![key])?;
                        Ok(())
                    });
                }
                Err(e) => tracing::warn!("could not delete {key} from the bucket: {e}"),
            }
        }
    }

    /// The deployed relay's version (0 when not known).
    pub(crate) fn relay_deployed_version(&self) -> u32 {
        self.relay_deployed()
            .and_then(|d| d["version"].as_u64())
            .unwrap_or(0) as u32
    }

    fn relay_deployed(&self) -> Option<Value> {
        self.db(|c| db::get_setting(c, super::cloudflare::DEPLOYED_SETTING))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
    }

    /// The media bucket's public address when it is on the person's own
    /// domain over HTTPS (an r2.dev address can't be verified with TikTok).
    async fn own_domain_media_base(&self) -> Option<String> {
        let base = self.media_bucket().await.ok().flatten()?.public_base_url?;
        let url = reqwest::Url::parse(base.trim()).ok()?;
        let host = url.host_str()?.to_ascii_lowercase();
        (url.scheme() == "https" && host != "r2.dev" && !host.ends_with(".r2.dev"))
            .then(|| base.trim().trim_end_matches('/').to_string())
    }

    /// Whether the relay can send media now: `Err` with the reason.
    async fn relay_media_gate(&self) -> std::result::Result<(), String> {
        let deployed = self.relay_deployed();
        let bound = deployed
            .as_ref()
            .and_then(|d| d["bucket"].as_str().map(String::from));
        let current = self.media_bucket().await.ok().flatten().map(|b| b.bucket);
        if self.media_host().is_none() || bound.is_none() || bound != current {
            return Err(Msg::RelayMediaNeedsR2.to_string());
        }
        let version = deployed
            .as_ref()
            .and_then(|d| d["version"].as_u64())
            .unwrap_or(0);
        if version < 2 {
            return Err(Msg::RelayMediaNeedsUpdate.to_string());
        }
        Ok(())
    }

    /// Where a saved post is sent from and why (for the composer and the
    /// calendar): `(send_from, reason)`.
    pub async fn relay_route(&self, post_id: &str) -> Result<(crate::SendFrom, Option<String>)> {
        let post = self.get_post(post_id).await?;
        let root = self.root_of(post_id)?;
        if post.send_from == crate::SendFrom::Platform {
            let ch = self.get_channel(&post.channel_id).await?;
            let p = self.provider(&ch.provider)?;
            return Ok((
                crate::SendFrom::Platform,
                Some(
                    Msg::RelayHeldByPlatform {
                        platform: p.info().name,
                    }
                    .to_string(),
                ),
            ));
        }
        if post.relay_state.is_some() {
            return Ok((crate::SendFrom::Relay, None));
        }
        if self.relay_endpoint().is_none() {
            return Ok((
                crate::SendFrom::ThisComputer,
                Some(Msg::RelayNotSetUp.to_string()),
            ));
        }
        if !self.relay_auto().await? {
            return Ok((
                crate::SendFrom::ThisComputer,
                Some(Msg::RelayAutoOff.to_string()),
            ));
        }
        if post.status != PostStatus::Scheduled {
            return Ok((crate::SendFrom::ThisComputer, None));
        }
        let reason = self.relay_compile(&root, false).await.err();
        Ok((crate::SendFrom::ThisComputer, reason.or(post.relay_note)))
    }

    fn root_of(&self, id: &str) -> Result<String> {
        self.db(|c| {
            let mut cur = id.to_string();
            loop {
                let parent: Option<String> = c
                    .query_row(
                        "SELECT parent_id FROM posts WHERE id = ?1",
                        params![cur],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                match parent {
                    Some(p) => cur = p,
                    None => return Ok(cur),
                }
            }
        })
    }

    // ------------------------------------------------------------ hand-over

    /// Hands the thread starting at `root_id` to the relay, or sends its
    /// hold again when the last one was not confirmed. `Ok(true)` when the
    /// relay confirmed it holds it.
    async fn relay_hand_over(&self, root_id: &str) -> Result<bool> {
        let compiled = match self.relay_compile(root_id, true).await {
            Ok(c) => c,
            Err(note) => {
                self.relay_set_note(root_id, Some(&note))?;
                return Ok(false);
            }
        };
        let channel_id = compiled.plan.channel_id.clone();
        // Lock order: the channel's sign-in first, then the relay.
        let _sign_in = if compiled.lease {
            Some((
                self.refresh_lock(&channel_id).lock_owned().await,
                self.refresh_file_lock(&channel_id).await,
            ))
        } else {
            None
        };
        let _relay = self.relay_locks().await;
        let mut plan = compiled.plan;
        let now = self.now();
        let lead = now + Duration::minutes(HAND_MIN_LEAD_MINUTES);
        // (new hand-over, the lease was moved to the relay by this call)
        let (fresh, bumped, gen_) = self.db(|c| {
            let tx = db::write_tx(c)?;
            let row: Option<HandRow> = tx
                .query_row(
                    "SELECT status, handed_off, relay_state, relay_plan, claim_owner, publish_at \
                     FROM posts WHERE id = ?1",
                    params![root_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()?;
            let Some((status, handed, state, stored_plan, claim, at)) = row else {
                return Ok(None);
            };
            let fresh = if handed == 0 {
                let due = at
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.with_timezone(&Utc));
                if status != "scheduled" || claim.is_some() || due.is_none_or(|d| d <= lead) {
                    return Ok(None);
                }
                let mut n = 0;
                for id in &compiled.thread {
                    n += tx.execute(
                        "UPDATE posts SET handed_off = 2, relay_state = 'handing', relay_plan = ?2, \
                         relay_handed_at = ?3, send_from = 'relay', relay_note = NULL \
                         WHERE id = ?1 AND handed_off = 0 AND status = 'scheduled' \
                         AND claim_owner IS NULL",
                        params![id, plan.plan_id, ts(now)],
                    )?;
                }
                if n != compiled.thread.len() {
                    // A post of the thread is being sent here or changed.
                    return Ok(None);
                }
                true
            } else if handed == 2 && state.as_deref() == Some("handing") {
                plan.plan_id = stored_plan.unwrap_or_default();
                false
            } else {
                return Ok(None);
            };
            let mut bumped = false;
            let mut gen_ = 0;
            if compiled.lease {
                let cur: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT owner, gen FROM relay_leases WHERE channel_id = ?1",
                        params![plan.channel_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                gen_ = match cur {
                    Some((o, g)) if o == "relay" => g,
                    Some((_, g)) => {
                        bumped = true;
                        g + 1
                    }
                    None => {
                        bumped = true;
                        1
                    }
                };
                // Written before the hold is sent: from now on this
                // computer does not use the refresh token.
                tx.execute(
                    "INSERT INTO relay_leases (channel_id, owner, gen, updated_at) \
                     VALUES (?1, 'relay', ?2, ?3) ON CONFLICT(channel_id) DO UPDATE SET \
                     owner = 'relay', gen = ?2, updated_at = ?3",
                    params![plan.channel_id, gen_, ts(now)],
                )?;
            }
            tx.commit()?;
            Ok(Some((fresh, bumped, gen_)))
        })?
        .unwrap_or((false, false, -1));
        if gen_ < 0 {
            return Ok(false);
        }
        self.changed();
        // The files go to the bucket under this plan's id (a hold sent
        // again keeps the id it was first sent with), recorded against
        // their posts first so they are deleted even after a crash.
        set_media_keys(&mut plan, &compiled.uploads);
        let base = self.own_domain_media_base().await;
        let upload_problem = match super::plan::fill_public_urls(&mut plan, base.as_deref()) {
            Err(e) => Some(e),
            Ok(()) => self
                .relay_upload_media(&mut plan, &compiled.uploads)
                .await
                .err(),
        };
        let mut body = json!({ "plan": plan });
        if compiled.lease {
            let s = self.inner.secrets.get(&channel_id)?.unwrap_or_default();
            body["lease"] = json!({
                "channelId": channel_id,
                "gen": gen_,
                "tokens": {
                    "accessToken": s.get("accessToken"),
                    "refreshToken": s.get("refreshToken"),
                    "expiresAt": s.get("expiresAt"),
                },
            });
        }
        crate::db::test_point("relay:before_hold");
        let plan_id = plan.plan_id.clone();
        let revert = |note: Option<String>| -> Result<()> {
            self.db(|c| {
                let tx = db::write_tx(c)?;
                tx.execute(
                    "UPDATE posts SET handed_off = 0, relay_state = NULL, relay_plan = NULL, \
                     relay_handed_at = NULL, send_from = 'this_computer', relay_note = ?2 \
                     WHERE relay_plan = ?1 AND handed_off = 2",
                    params![plan_id, note],
                )?;
                if bumped {
                    tx.execute(
                        "UPDATE relay_leases SET owner = 'desktop' WHERE channel_id = ?1 AND gen = ?2",
                        params![channel_id, gen_],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })?;
            self.changed();
            Ok(())
        };
        if let Some(problem) = upload_problem {
            tracing::warn!("relay media for plan {plan_id} not uploaded: {problem}");
            if fresh {
                // Nothing was sent to the relay: the post stays here.
                revert(Some(
                    Msg::RelayMediaUploadFailed {
                        detail: problem.into(),
                    }
                    .to_string(),
                ))?;
                self.relay_drop_media(&compiled.thread).await;
            }
            // Otherwise an earlier hold may have arrived: tried again later.
            return Ok(false);
        }
        match self.relay_call("/v1/hold", &body).await {
            Ok(v) if v["result"] == "held" => {
                self.db(|c| {
                    c.execute(
                        "UPDATE posts SET relay_state = 'held' WHERE relay_plan = ?1 \
                         AND relay_state = 'handing'",
                        params![plan_id],
                    )?;
                    Ok(())
                })?;
                self.changed();
                Ok(true)
            }
            Ok(v) if v["reason"] == "started" => {
                // An earlier hold of this plan arrived and it has started.
                self.db(|c| {
                    c.execute(
                        "UPDATE posts SET relay_state = 'held' WHERE relay_plan = ?1 \
                         AND relay_state = 'handing'",
                        params![plan_id],
                    )?;
                    Ok(())
                })?;
                Ok(true)
            }
            Ok(v) => {
                // Refused: the relay holds nothing of it (and no new lease).
                let reason = v["reason"]
                    .as_str()
                    .unwrap_or("no reason given")
                    .to_string();
                tracing::warn!("relay refused plan {plan_id}: {reason}");
                revert(Some(
                    Msg::RelayRefused {
                        detail: reason.into(),
                    }
                    .to_string(),
                ))?;
                self.relay_drop_media(&compiled.thread).await;
                Ok(false)
            }
            Err(RelayError::Unreachable(m)) if fresh => {
                // The request never left: nothing is at the relay.
                tracing::info!("relay unreachable, post {root_id} stays here: {m}");
                revert(None)?;
                self.relay_drop_media(&compiled.thread).await;
                Ok(false)
            }
            Err(e) => {
                // It may have arrived: the post stays with the relay,
                // "not yet confirmed", and the hold is sent again.
                tracing::warn!("relay hold of {plan_id} unclear: {e}");
                Ok(false)
            }
        }
    }

    fn relay_set_note(&self, root_id: &str, note: Option<&str>) -> Result<()> {
        let n = self.db(|c| {
            Ok(c.execute(
                "UPDATE posts SET relay_note = ?2 WHERE id = ?1 AND handed_off = 0 \
                 AND relay_note IS NOT ?2",
                params![root_id, note],
            )?)
        })?;
        if n > 0 {
            self.changed();
        }
        Ok(())
    }

    // ------------------------------------------------------------ take-back

    /// Takes the post (and its thread) back from the relay before it is
    /// changed or deleted here. `Ok` when this computer holds it now;
    /// refused when the relay started it or could not be reached.
    pub async fn relay_take_back(&self, post_id: &str) -> Result<()> {
        let plan: Option<String> = self.db(|c| {
            Ok(c.query_row(
                "SELECT relay_plan FROM posts WHERE id = ?1 AND handed_off = 2",
                params![post_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
        })?;
        let Some(plan) = plan else { return Ok(()) };
        let _relay = self.relay_locks().await;
        self.relay_take_locked(&plan).await
    }

    /// Takes back a plan; the caller holds the relay lock.
    async fn relay_take_locked(&self, plan_id: &str) -> Result<()> {
        let prev: Option<String> = self.db(|c| {
            let tx = db::write_tx(c)?;
            let prev: Option<String> = tx
                .query_row(
                    "SELECT relay_state FROM posts WHERE relay_plan = ?1 AND handed_off = 2 \
                     AND relay_state IN ('handing', 'held', 'taking') LIMIT 1",
                    params![plan_id],
                    |r| r.get(0),
                )
                .optional()?;
            if prev.is_some() {
                tx.execute(
                    "UPDATE posts SET relay_state = 'taking' WHERE relay_plan = ?1 AND handed_off = 2",
                    params![plan_id],
                )?;
            }
            tx.commit()?;
            Ok(prev)
        })?;
        let Some(prev) = prev else { return Ok(()) };
        // A take-back interrupted earlier (`taking`) was confirmed held.
        let prev = if prev == "taking" {
            "held".to_string()
        } else {
            prev
        };
        self.changed();
        let restore = |state: &str| -> Result<()> {
            self.db(|c| {
                c.execute(
                    "UPDATE posts SET relay_state = ?2 WHERE relay_plan = ?1 AND relay_state = 'taking'",
                    params![plan_id, state],
                )?;
                Ok(())
            })?;
            self.changed();
            Ok(())
        };
        match self
            .relay_call("/v1/take", &json!({ "planIds": [plan_id] }))
            .await
        {
            Ok(v) => match v["results"][plan_id].as_str() {
                Some("returned") | Some("unknown_post") => {
                    let ids = self.db(|c| {
                        let mut st = c.prepare(
                            "SELECT id FROM posts WHERE relay_plan = ?1 AND handed_off = 2",
                        )?;
                        let ids = st
                            .query_map(params![plan_id], |r| r.get(0))?
                            .collect::<rusqlite::Result<Vec<String>>>()?;
                        c.execute(
                            "UPDATE posts SET handed_off = 0, relay_state = NULL, relay_plan = NULL, \
                             relay_handed_at = NULL, send_from = 'this_computer' \
                             WHERE relay_plan = ?1 AND handed_off = 2",
                            params![plan_id],
                        )?;
                        Ok(ids)
                    })?;
                    // The relay deleted its copies too; this covers a relay
                    // without the bucket bound any more.
                    self.relay_drop_media(&ids).await;
                    self.changed();
                    self.inner.notify.notify_one();
                    Ok(())
                }
                _ => {
                    restore("held")?;
                    Err(Msg::RelayStartedChange.into())
                }
            },
            Err(e) => {
                tracing::warn!("taking plan {plan_id} back from the relay: {e}");
                restore(&prev)?;
                Err(Msg::RelayUnreachableChange.into())
            }
        }
    }

    /// Takes back every post of a channel the relay holds (before the
    /// channel is removed or paused).
    pub async fn relay_take_back_channel(&self, channel_id: &str) -> Result<()> {
        // Its comment replies too (0.24).
        self.relay_replies_take_back(channel_id).await?;
        let plans = self.relay_plans_of(channel_id)?;
        if plans.is_empty() {
            return Ok(());
        }
        let _relay = self.relay_locks().await;
        for p in plans {
            self.relay_take_locked(&p).await?;
        }
        Ok(())
    }

    /// Takes back every post the relay holds (before it is removed).
    pub(crate) async fn relay_take_back_all(&self) -> Result<usize> {
        self.relay_replies_take_back_all().await?;
        let plans: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT DISTINCT relay_plan FROM posts WHERE handed_off = 2 AND relay_plan IS NOT NULL",
            )?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(v)
        })?;
        let _relay = self.relay_locks().await;
        let mut started = 0;
        for p in &plans {
            match self.relay_take_locked(p).await {
                Ok(()) => {}
                Err(Error::Invalid(m)) if m == Msg::RelayStartedChange.to_string() => started += 1,
                Err(e) => return Err(e),
            }
        }
        Ok(started)
    }

    fn relay_plans_of(&self, channel_id: &str) -> Result<Vec<String>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT DISTINCT relay_plan FROM posts WHERE handed_off = 2 \
                 AND channel_id = ?1 AND relay_plan IS NOT NULL",
            )?;
            let v = st
                .query_map(params![channel_id], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(v)
        })
    }

    // ------------------------------------------------------------ leases

    /// Whether the relay holds this channel's refresh token.
    pub(crate) fn relay_has_lease(&self, channel_id: &str) -> Result<bool> {
        self.db(|c| {
            Ok(c.query_row(
                "SELECT owner FROM relay_leases WHERE channel_id = ?1",
                params![channel_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .is_some_and(|o| o == "relay"))
        })
    }

    /// Brings the channel's sign-in back from the relay: its posts there
    /// are taken back first (refused while one is being sent), then the
    /// lease, whose tokens are saved here. The caller holds the channel's
    /// refresh locks.
    pub(crate) async fn relay_reclaim_lease(
        &self,
        channel_id: &str,
    ) -> std::result::Result<(), String> {
        let _relay = self.relay_locks().await;
        for p in self.relay_plans_of(channel_id).map_err(|e| e.to_string())? {
            match self.relay_take_locked(&p).await {
                Ok(()) => {}
                Err(Error::Invalid(m)) if m == Msg::RelayStartedChange.to_string() => {
                    return Err(Msg::RelayLeaseBusy.to_string());
                }
                Err(_) => return Err(Msg::RelayLeaseUnreachable.to_string()),
            }
        }
        let gen_: Option<i64> = self
            .db(|c| {
                Ok(c.query_row(
                    "SELECT gen FROM relay_leases WHERE channel_id = ?1 AND owner = 'relay'",
                    params![channel_id],
                    |r| r.get(0),
                )
                .optional()?)
            })
            .map_err(|e| e.to_string())?;
        let Some(gen_) = gen_ else { return Ok(()) };
        let v = self
            .relay_call("/v1/lease/take", &json!({ "channelId": channel_id }))
            .await
            .map_err(|_| Msg::RelayLeaseUnreachable.to_string())?;
        match v["result"].as_str() {
            Some("returned") => {
                if v["gen"].as_i64() == Some(gen_) {
                    self.relay_save_tokens(channel_id, &v["tokens"])
                        .map_err(|e| e.to_string())?;
                }
            }
            Some("none") => {}
            Some("busy") => return Err(Msg::RelayLeaseBusy.to_string()),
            _ => return Err(Msg::RelayLeaseUnreachable.to_string()),
        }
        self.db(|c| {
            c.execute(
                "UPDATE relay_leases SET owner = 'desktop', updated_at = ?3 \
                 WHERE channel_id = ?1 AND gen = ?2",
                params![channel_id, gen_, ts(self.now())],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        // Saved here: the relay may forget it.
        let _ = self
            .relay_call(
                "/v1/ack",
                &json!({ "takenLeases": [{ "channelId": channel_id, "gen": gen_ }] }),
            )
            .await;
        Ok(())
    }

    /// Saves tokens the relay renewed into the channel's sign-in.
    fn relay_save_tokens(&self, channel_id: &str, tokens: &Value) -> Result<()> {
        let Some(access) = tokens["accessToken"].as_str() else {
            return Ok(());
        };
        let mut s = self.inner.secrets.get(channel_id)?.unwrap_or_default();
        s.insert("accessToken".into(), json!(access));
        if let Some(r) = tokens["refreshToken"].as_str() {
            s.insert("refreshToken".into(), json!(r));
        }
        match tokens["expiresAt"].as_i64() {
            Some(e) => {
                s.insert("expiresAt".into(), json!(e));
            }
            None => {
                s.remove("expiresAt");
            }
        }
        self.inner.secrets.set(channel_id, &s)?;
        Ok(())
    }

    // ------------------------------------------------------------ sync

    /// One exchange with the relay: results come home, unconfirmed holds
    /// are sent again, posts that the relay can send are handed over, and
    /// sign-ins the relay no longer needs come back. Does nothing when no
    /// relay is set up.
    pub async fn relay_sync(&self) -> Result<SyncReport> {
        let mut report = SyncReport::default();
        if self.relay_endpoint().is_none() {
            return Ok(report);
        }
        {
            let _relay = self.relay_locks().await;
            match self.relay_call("/v1/results", &json!({})).await {
                Ok(v) => self.relay_apply_results(&v, &mut report).await?,
                Err(e) => report.problem = Some(e.to_string()),
            }
        }
        // Comment replies: hand over, update, take back (each under the
        // relay lock).
        if report.problem.is_none() {
            self.relay_sync_replies().await?;
        }
        // Holds not confirmed, then new hand-overs.
        let handing = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id FROM posts WHERE handed_off = 2 AND relay_state = 'handing' \
                 AND parent_id IS NULL",
            )?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(v)
        })?;
        for id in handing {
            if self.relay_hand_over(&id).await? {
                report.confirmed += 1;
            }
        }
        if self.relay_auto().await? && report.problem.is_none() {
            let lead = ts(self.now() + Duration::minutes(HAND_MIN_LEAD_MINUTES));
            let (candidates, soon): (Vec<String>, Vec<String>) = self.db(|c| {
                let q = |sql: &str| -> Result<Vec<String>> {
                    let mut st = c.prepare(sql)?;
                    let v = st
                        .query_map(params![lead], |r| r.get(0))?
                        .collect::<rusqlite::Result<Vec<String>>>()?;
                    Ok(v)
                };
                Ok((
                    q(
                        "SELECT id FROM posts WHERE parent_id IS NULL AND status = 'scheduled' \
                       AND handed_off = 0 AND claim_owner IS NULL AND send_from = 'this_computer' \
                       AND retry_at IS NULL AND publish_at > ?1 ORDER BY publish_at",
                    )?,
                    q(
                        "SELECT id FROM posts WHERE parent_id IS NULL AND status = 'scheduled' \
                       AND handed_off = 0 AND send_from = 'this_computer' AND publish_at <= ?1 \
                       AND relay_note IS NULL",
                    )?,
                ))
            })?;
            for id in candidates {
                if self.relay_hand_over(&id).await? {
                    report.handed += 1;
                }
            }
            for id in soon {
                self.relay_set_note(&id, Some(&Msg::RelayTooSoon.to_string()))?;
            }
        }
        // Sign-ins the relay holds with nothing left to send come back.
        let idle: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT channel_id FROM relay_leases l WHERE owner = 'relay' AND NOT EXISTS \
                 (SELECT 1 FROM posts p WHERE p.channel_id = l.channel_id AND p.handed_off = 2)",
            )?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(v)
        })?;
        for ch in idle {
            let _g = self.refresh_lock(&ch).lock_owned().await;
            let _f = self.refresh_file_lock(&ch).await;
            if let Err(e) = self.relay_reclaim_lease(&ch).await {
                tracing::info!("relay: the sign-in of {ch} stays at the relay for now: {e}");
            }
        }
        Ok(report)
    }

    /// "Forget this relay", the part on this computer: every post the relay
    /// holds and every channel whose comments it answers come back here
    /// **without the relay confirming** (it could not be reached, or the
    /// person insisted). The relay may still be running and send what it
    /// holds, so publish-at-most-once can no longer be promised for those
    /// posts: a plan whose time has passed or comes within
    /// [`FORGET_REVIEW_MINUTES`] comes back `needs_review` (never sent here
    /// by itself), a later one comes back scheduled with a note that says
    /// the relay may send it too. Sign-in leases come back as they are
    /// (the tokens last brought home). Reply channels come back to this
    /// computer primed again (the next check marks every comment seen and
    /// answers none), and their replies the relay knew of and had not
    /// reported finished are `unknown`, never sent here. The caller holds
    /// the relay lock and has already deleted the relay's keys.
    pub(crate) fn relay_force_back(&self) -> Result<Forced> {
        let now_t = self.now();
        let now = ts(now_t);
        let soon = now_t + Duration::minutes(FORGET_REVIEW_MINUTES);
        let review_detail = Msg::RelayForgotten.to_string();
        let back_note = Msg::RelayForgottenBack.to_string();
        let reply_msg = Msg::PlugUnconfirmed {
            detail: Msg::RelayForgottenReply.to_string().into(),
        }
        .to_string();
        let forced = self.db(|c| {
            let tx = db::write_tx(c)?;
            let rows: Vec<(String, Option<String>, Option<String>, String)> = {
                let mut st = tx.prepare(
                    "SELECT p.id, p.relay_plan, p.publish_at, ch.name FROM posts p \
                     JOIN channels ch ON ch.id = p.channel_id WHERE p.handed_off = 2",
                )?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            // A plan goes at its first post's time: the earliest of its
            // posts (a post without a plan stands alone).
            let mut first: HashMap<String, Option<DateTime<Utc>>> = HashMap::new();
            for (id, plan, at, _) in &rows {
                let key = plan.clone().unwrap_or_else(|| id.clone());
                let at = at
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.with_timezone(&Utc));
                let e = first.entry(key).or_insert(at);
                *e = match (*e, at) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    _ => None,
                };
            }
            let mut out = Forced::default();
            for (id, plan, _, channel) in &rows {
                let key = plan.clone().unwrap_or_else(|| id.clone());
                let review = first[&key].is_none_or(|t| t <= soon);
                if review {
                    tx.execute(
                        "UPDATE posts SET status = 'needs_review', error = ?2, handed_off = 0, \
                         relay_state = NULL, relay_plan = NULL, relay_handed_at = NULL, \
                         send_from = 'this_computer', relay_note = NULL, claim_owner = NULL, \
                         updated_at = ?3 WHERE id = ?1",
                        params![id, needs_review_message(channel, &review_detail), now],
                    )?;
                    out.needs_review.push(id.clone());
                } else {
                    tx.execute(
                        "UPDATE posts SET handed_off = 0, relay_state = NULL, relay_plan = NULL, \
                         relay_handed_at = NULL, send_from = 'this_computer', relay_note = ?2, \
                         updated_at = ?3 WHERE id = ?1",
                        params![id, back_note, now],
                    )?;
                    out.scheduled.push(id.clone());
                }
            }
            tx.execute(
                "UPDATE relay_leases SET owner = 'desktop', updated_at = ?1 WHERE owner = 'relay'",
                params![now],
            )?;
            let channels: Vec<String> = {
                let mut st =
                    tx.prepare("SELECT channel_id FROM reply_relay WHERE answerer <> 'desktop'")?;
                st.query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for ch in &channels {
                // Not confirmed by the relay: whatever it had (and replies
                // a hold may have carried) is unknown, never sent here.
                out.replies_unknown += tx.execute(
                    "UPDATE reply_jobs SET state = 'unknown', message = ?2, next_at = NULL, \
                     updated_at = ?3 WHERE channel_id = ?1 AND state IN ('waiting', 'sending')",
                    params![ch, reply_msg, now],
                )?;
                crate::comment_replies::ensure_channel_row(&tx, ch, &now)?;
                // Primed again: the next check marks every comment seen and
                // answers none (the relay may have answered some already).
                tx.execute(
                    "UPDATE reply_channels SET primed_at = NULL, next_check_at = NULL, \
                     updated_at = ?2 WHERE channel_id = ?1",
                    params![ch, now],
                )?;
            }
            out.replies_unknown += tx.execute(
                "UPDATE reply_jobs SET state = 'unknown', message = ?1, next_at = NULL, \
                 updated_at = ?2 WHERE via = 'relay' AND state IN ('waiting', 'sending')",
                params![reply_msg, now],
            )?;
            tx.execute(
                "UPDATE reply_relay SET answerer = 'desktop', wanted = 0, rules_hash = NULL, \
                 token_fp = NULL, message = NULL, updated_at = ?1",
                params![now],
            )?;
            out.reply_channels = channels;
            tx.commit()?;
            Ok(out)
        })?;
        self.changed();
        self.inner.notify.notify_one();
        for id in &forced.needs_review {
            self.post_event(id, WebhookEvent::PostNeedsAttention);
        }
        Ok(forced)
    }

    /// Brings results home and nothing else (before the relay is removed).
    pub(crate) async fn relay_sync_results_only(&self) {
        let _relay = self.relay_locks().await;
        if let Ok(v) = self.relay_call("/v1/results", &json!({})).await {
            let mut report = SyncReport::default();
            if let Err(e) = self.relay_apply_results(&v, &mut report).await {
                tracing::warn!("relay results: {e}");
            }
        }
    }

    /// Applies what `/v1/results` returned; the caller holds the relay lock.
    async fn relay_apply_results(&self, v: &Value, report: &mut SyncReport) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let mut acked: Vec<String> = Vec::new();
        let mut events: Vec<(String, WebhookEvent)> = Vec::new();
        for plan in v["plans"].as_array().into_iter().flatten() {
            let Some(plan_id) = plan["planId"].as_str() else {
                continue;
            };
            let names: HashMap<String, String> = self.db(|c| {
                let mut st = c.prepare(
                    "SELECT p.id, ch.name FROM posts p JOIN channels ch ON ch.id = p.channel_id \
                     WHERE p.relay_plan = ?1 AND p.handed_off = 2",
                )?;
                let v = st
                    .query_map(params![plan_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<HashMap<String, String>>>()?;
                Ok(v)
            })?;
            let segs: Vec<Value> = plan["segments"].as_array().cloned().unwrap_or_default();
            self.db(|c| {
                let tx = db::write_tx(c)?;
                let mut before = "published";
                for seg in &segs {
                    let Some(id) = seg["postId"].as_str() else {
                        continue;
                    };
                    if !names.contains_key(id) {
                        continue;
                    }
                    let error = &seg["error"];
                    // Several creating steps for one post (Instagram
                    // stories, one publish each), some of them out: it is
                    // partly live, so it needs review whatever stopped the
                    // rest (a relay of version 7 says how many went out).
                    let partly = match (error["published"].as_u64(), error["publishes"].as_u64()) {
                        (Some(done), Some(total)) if done > 0 && done < total => Some((done, total)),
                        _ => None,
                    };
                    let state = match seg["state"].as_str().unwrap_or("unknown") {
                        "failed" if partly.is_some() && error["kind"] != "lease_back" => "unknown",
                        s => s,
                    };
                    let at = seg["at"].as_str().unwrap_or(&now).to_string();
                    let detail = error["message"]
                        .as_str()
                        .or(error["detail"].as_str())
                        .unwrap_or("no details")
                        .to_string();
                    let release_cols = "handed_off = 0, relay_state = NULL, relay_plan = NULL";
                    match state {
                        "published" => {
                            let r = &seg["release"];
                            tx.execute(
                                &format!(
                                    "UPDATE posts SET status = 'published', published_at = ?2, \
                                     release_id = ?3, release_url = ?4, release_meta = ?5, error = NULL, \
                                     retry_at = NULL, updated_at = ?6, {release_cols} WHERE id = ?1"
                                ),
                                params![
                                    id,
                                    at,
                                    r["id"].as_str(),
                                    r["url"].as_str().filter(|u| !u.is_empty()),
                                    r["meta"].to_string(),
                                    now
                                ],
                            )?;
                            // A provisional id (TikTok before it names the
                            // public post) is looked up later, as after a
                            // local send.
                            crate::remote::start_release_checks(
                                &tx,
                                id,
                                &r["meta"],
                                now_t,
                                &self.inner.config.release_checks,
                            )?;
                            events.push((id.to_string(), WebhookEvent::PostPublished));
                        }
                        "late" | "not_sent" if before == "published" || before == "late" => {
                            // Nothing went out for it: back to this
                            // computer, whose late rules apply.
                            tx.execute(
                                &format!(
                                    "UPDATE posts SET send_from = 'this_computer', relay_note = ?2, \
                                     updated_at = ?3, {release_cols} WHERE id = ?1"
                                ),
                                params![id, Msg::RelayLate.to_string(), now],
                            )?;
                        }
                        "failed" if error["kind"] == "lease_back" => {
                            tx.execute(
                                &format!(
                                    "UPDATE posts SET send_from = 'this_computer', updated_at = ?2, \
                                     {release_cols} WHERE id = ?1"
                                ),
                                params![id, now],
                            )?;
                        }
                        "failed" => {
                            let msg = Msg::RelayRefused {
                                detail: detail.clone().into(),
                            }
                            .to_string();
                            tx.execute(
                                &format!(
                                    "UPDATE posts SET status = 'failed', error = ?2, updated_at = ?3, \
                                     {release_cols} WHERE id = ?1"
                                ),
                                params![id, msg, now],
                            )?;
                            if error["kind"] == "disconnected" {
                                tx.execute(
                                    "UPDATE channels SET needs_reconnect = 1 \
                                     WHERE id = (SELECT channel_id FROM posts WHERE id = ?1)",
                                    params![id],
                                )?;
                            }
                            events.push((id.to_string(), WebhookEvent::PostFailed));
                        }
                        "not_sent" => {
                            let msg = if before == "unknown" {
                                Msg::ThreadEarlierNeedsReview.to_string()
                            } else {
                                Msg::ThreadEarlierFailed.to_string()
                            };
                            tx.execute(
                                &format!(
                                    "UPDATE posts SET status = 'failed', error = ?2, updated_at = ?3, \
                                     {release_cols} WHERE id = ?1"
                                ),
                                params![id, msg, now],
                            )?;
                        }
                        _ => {
                            // `unknown`: it may be live. Never sent again
                            // by either side; the person checks.
                            let why = match partly {
                                Some((published, total)) => Msg::RelayPartlyPublished {
                                    published,
                                    total,
                                    detail: detail.clone().into(),
                                },
                                None => Msg::RelayUnclear {
                                    detail: detail.clone().into(),
                                },
                            };
                            let msg = needs_review_message(&names[id], &why.to_string());
                            tx.execute(
                                &format!(
                                    "UPDATE posts SET status = 'needs_review', error = ?2, \
                                     updated_at = ?3, {release_cols} WHERE id = ?1"
                                ),
                                params![id, msg, now],
                            )?;
                            events.push((id.to_string(), WebhookEvent::PostNeedsAttention));
                        }
                    }
                    if state != "not_sent" {
                        before = match state {
                            "published" => "published",
                            "late" => "late",
                            "failed" if error["kind"] == "lease_back" => "late",
                            "failed" => "failed",
                            _ => "unknown",
                        };
                    }
                }
                tx.commit()?;
                Ok(())
            })?;
            // The plan is final: its files leave the bucket (the relay
            // deletes them as well; twice is harmless).
            let ids: Vec<String> = names.keys().cloned().collect();
            self.relay_drop_media(&ids).await;
            report.results += names.len();
            acked.push(plan_id.to_string());
        }
        // Holds confirmed by the relay's list; held posts it no longer knows.
        let states: BTreeMap<String, Value> = v["states"]
            .as_object()
            .map(|m| m.clone().into_iter().collect())
            .unwrap_or_default();
        let window = self.late_window_minutes().await?;
        let ours: Vec<(String, String, Option<String>, String)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.relay_plan, p.relay_state, p.publish_at, ch.name FROM posts p \
                 JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.handed_off = 2 AND p.parent_id IS NULL AND p.relay_plan IS NOT NULL",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(v)
        })?;
        for (plan_id, state, at, channel) in ours {
            if acked.contains(&plan_id) {
                continue;
            }
            let known = states.contains_key(&plan_id);
            if known && state == "handing" {
                self.db(|c| {
                    c.execute(
                        "UPDATE posts SET relay_state = 'held' WHERE relay_plan = ?1 \
                         AND relay_state = 'handing'",
                        params![plan_id],
                    )?;
                    Ok(())
                })?;
                report.confirmed += 1;
            } else if !known && state == "held" {
                // The relay lost it (removed and set up again).
                let passed = at
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .is_some_and(|d| d.with_timezone(&Utc) + Duration::minutes(window) < now_t);
                self.db(|c| {
                    if passed {
                        let msg = needs_review_message(&channel, &Msg::RelayLostPost.to_string());
                        c.execute(
                            "UPDATE posts SET status = 'needs_review', error = ?2, handed_off = 0, \
                             relay_state = NULL, relay_plan = NULL, updated_at = ?3 WHERE relay_plan = ?1",
                            params![plan_id, msg, now],
                        )?;
                    } else {
                        c.execute(
                            "UPDATE posts SET handed_off = 0, relay_state = NULL, relay_plan = NULL, \
                             send_from = 'this_computer', updated_at = ?2 WHERE relay_plan = ?1",
                            params![plan_id, now],
                        )?;
                    }
                    Ok(())
                })?;
                report.returned += 1;
            }
        }
        // Tokens the relay renewed are saved here (it keeps the lease).
        let mut leases = Vec::new();
        for l in v["leases"].as_array().into_iter().flatten() {
            let (Some(ch), Some(g)) = (l["channelId"].as_str(), l["gen"].as_i64()) else {
                continue;
            };
            let ours: Option<i64> = self.db(|c| {
                Ok(c.query_row(
                    "SELECT gen FROM relay_leases WHERE channel_id = ?1 AND owner = 'relay'",
                    params![ch],
                    |r| r.get(0),
                )
                .optional()?)
            })?;
            if ours == Some(g) {
                self.relay_save_tokens(ch, &l["tokens"])?;
                leases.push(json!({ "channelId": ch, "gen": g }));
            }
        }
        // Comment replies the relay answered come home.
        let replies = self.relay_apply_reply_results(v).await?;
        if !acked.is_empty() || !leases.is_empty() || !replies.is_empty() {
            // Saved first, acknowledged after: a lost ack means the same
            // results again, which change nothing the second time.
            let _ = self
                .relay_call(
                    "/v1/ack",
                    &json!({ "planIds": acked, "leases": leases, "replies": replies }),
                )
                .await;
        }
        self.changed();
        self.inner.notify.notify_one();
        for (id, e) in events {
            self.post_event(&id, e);
        }
        Ok(())
    }
}
