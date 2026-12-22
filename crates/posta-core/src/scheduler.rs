//! The durable scheduler. State lives in the `posts` table; the loop only
//! decides when to look again. Rules (see `tests/scheduler.rs`):
//!
//! 1. A post is claimed (`scheduled` -> `publishing`) in the database before
//!    the provider is called. Once the call may have reached the platform
//!    (timeout, `Unknown`, panic) the post is never retried automatically:
//!    it becomes `needs_review` with a message to check the account.
//! 2. `Retryable` failures go back to `scheduled` with a backoff, at most
//!    `max_attempts` attempts in total; then `failed`.
//! 3. `BadBody` -> `failed` with the platform's message. `Disconnected` ->
//!    `failed` and the channel gets `needsReconnect`. `RefreshToken` -> one
//!    refresh and an immediate retry; if that fails, as `Disconnected`.
//! 4. Thread replies become due only after their parent is published, at the
//!    parent's publish time plus the reply's delay. A failed reply leaves the
//!    earlier posts published; the replies after it are marked `failed`.
//! 5. Catch-up: a due post at most `late_window_minutes` late is sent; a later
//!    one waits in `late_posts()` until `resolve_late(id, Send)`.
//! 6. A post found in `publishing` when the scheduler starts was interrupted
//!    mid-send (crash, quit, power loss): it becomes `needs_review`.
//! 7. Each provider has a concurrency limit (`Provider::max_concurrent`).
//! 8. `RefreshToken` refreshes through `Posta::refreshed_secrets`: one refresh
//!    per channel at a time, rotated tokens saved at once. Tokens with a known
//!    `expiresAt` are refreshed before the call when they expire within five
//!    minutes.
//! 9. Content is converted with the provider's editor (`text::for_provider`)
//!    right before the call.
//! 10. Asynchronous publishing: `PublishResult::Pending(data)` keeps the post
//!     `publishing` with its data stored. `check_status` is polled on a ramp
//!     (`pending_ramp`: 2, 3, 5, 8, 13 s), then every `pending_interval`
//!     (Postiz: 20 s), or after the wait the provider asks for
//!     (`Provider::pending_check_after`). Polling stops after
//!     `max_pending_checks × pending_interval` of waiting (Postiz: 90 × 20 s,
//!     30 minutes); `Ready` runs `finalize`. Five failed checks in a row, or
//!     the budget, give `needs_review`. A restart resumes polling at the same
//!     step of the ramp and does not count against the budget: a pending
//!     post is never marked `needs_review` for being interrupted.
//! 11. Platform scheduling: a post with `sendFrom: platform` is sent at its
//!     `handoff_at` with `ctx.scheduled_for()` set, then stays `scheduled`
//!     (handed off) until its time, when it is marked `published`. If the
//!     hand-off comes too late for the platform's window it is sent from this
//!     computer at its time instead.
//! 12. Media uploaded to the user's bucket is deleted once the post is final.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use crate::Posta;
use crate::automation::WebhookEvent;
use crate::db::{self, ts};
use crate::error::{Error, Result};
use crate::messages::Msg;
use crate::providers::{
    MediaFile, OutgoingPost, PendingCheck, Provider, ProviderContext, ProviderError, PublishResult,
    Release, ReplyTo, Secrets, UploadProgress,
};
use crate::types::{LateAction, MediaRef, Post, PostStatus, SchedulerStatus, SendFrom};

const HEARTBEAT_KEY: &str = "scheduler_heartbeat";

/// Migration "claim_owner": who claimed a post that is being sent or
/// checked, and when that claim was last confirmed. A claim another live
/// process holds is never taken for an interrupted send.
pub(crate) const CLAIM_OWNER_MIGRATION: &str = "ALTER TABLE posts ADD COLUMN claim_owner TEXT;
ALTER TABLE posts ADD COLUMN claimed_at TEXT;";

/// Uploads in pieces, and posts a platform holds: how far the upload is, a
/// request to stop it, and when to ask the platform about a held post next.
pub(crate) const HELD_POSTS_MIGRATION: &str = "ALTER TABLE posts ADD COLUMN upload_sent INTEGER;
ALTER TABLE posts ADD COLUMN upload_total INTEGER;
ALTER TABLE posts ADD COLUMN stop_requested INTEGER NOT NULL DEFAULT 0;
ALTER TABLE posts ADD COLUMN held_next_at TEXT;";

/// How long an upload sent from this computer may go without progress.
pub const UPLOAD_PATIENCE: chrono::Duration = chrono::Duration::minutes(30);
/// The wait after an upload lost its connection.
const UPLOAD_RETRY: chrono::Duration = chrono::Duration::seconds(30);

/// How often a process confirms the claims it holds.
pub const CLAIM_HEARTBEAT: Duration = Duration::from_secs(30);
/// A claim not confirmed for this long belongs to a process that stopped.
pub const CLAIM_STALE: Duration = Duration::from_secs(120);

/// Confirms a claim every [`CLAIM_HEARTBEAT`] until dropped.
pub(crate) struct ClaimHeartbeat(JoinHandle<()>);
impl Drop for ClaimHeartbeat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Debug, Clone)]
pub struct SchedulerConfig {
    /// Total attempts for `Retryable` failures (Postiz: 3).
    pub max_attempts: u32,
    /// Wait before retrying a `Retryable` failure (Postiz: 2 minutes).
    pub retry_backoff: chrono::Duration,
    /// A provider call taking longer than this has an unknown outcome.
    pub publish_timeout: Duration,
    /// Longest the loop sleeps before looking at the table again.
    pub poll_interval: Duration,
    /// Wait between status checks of a pending post once the ramp is over,
    /// and the longest wait of the ramp (Postiz: 20 s).
    pub pending_interval: chrono::Duration,
    /// With `pending_interval`, the time budget of a pending post: polling
    /// stops after `max_pending_checks × pending_interval` of waiting
    /// (Postiz: 90 checks 20 s apart, 30 minutes). The ramp fits a few more,
    /// earlier checks into the same time.
    pub max_pending_checks: u32,
    /// Failed checks in a row before giving up (Postiz: 5).
    pub max_pending_errors: u32,
    /// Waits before the first status checks, in order, each at most
    /// `pending_interval`; then `pending_interval`. Text and pictures are
    /// usually ready within seconds; video takes longer.
    pub pending_ramp: Vec<chrono::Duration>,
    /// For a published post whose platform id is provisional (TikTok until
    /// moderation gives the video its id): the wait before each lookup of
    /// the final id, in order. After the last lookup Posta gives up (the
    /// post stays published with its provisional address). Addition 0.18.
    pub release_checks: Vec<chrono::Duration>,
}

/// Bounds of a provider's `pending_check_after`.
const MIN_CHECK_AFTER: Duration = Duration::from_secs(1);
const MAX_CHECK_AFTER: Duration = Duration::from_secs(5 * 60);

/// The wait before status check number `step` (0: the first) of a pending
/// post: the provider's wish if it has one, else the ramp, then the interval.
fn pending_delay(cfg: &SchedulerConfig, hint: Option<Duration>, step: i64) -> chrono::Duration {
    if let Some(h) = hint {
        let h = h.clamp(MIN_CHECK_AFTER, MAX_CHECK_AFTER);
        return chrono::Duration::from_std(h).unwrap_or(cfg.pending_interval);
    }
    usize::try_from(step)
        .ok()
        .and_then(|i| cfg.pending_ramp.get(i))
        .map(|r| (*r).min(cfg.pending_interval))
        .unwrap_or(cfg.pending_interval)
}

/// The waiting a pending post may be given, in milliseconds.
fn pending_budget_ms(cfg: &SchedulerConfig) -> i64 {
    cfg.pending_interval
        .num_milliseconds()
        .saturating_mul(cfg.max_pending_checks as i64)
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            retry_backoff: chrono::Duration::minutes(2),
            publish_timeout: Duration::from_secs(30 * 60),
            poll_interval: Duration::from_secs(15),
            pending_interval: chrono::Duration::seconds(20),
            max_pending_checks: 90,
            max_pending_errors: 5,
            pending_ramp: [2, 3, 5, 8, 13]
                .into_iter()
                .map(chrono::Duration::seconds)
                .collect(),
            // About four and a half days in all: moderation can take hours.
            release_checks: [2, 10, 30, 60, 180, 360, 720, 1440, 1440, 1440]
                .into_iter()
                .map(chrono::Duration::minutes)
                .collect(),
        }
    }
}

pub fn needs_review_message(channel: &str, detail: &str) -> String {
    Msg::NeedsReview {
        channel: channel.into(),
        detail: detail.into(),
    }
    .to_string()
}

/// Builds the provider view of a post for validation at create time.
pub(crate) fn outgoing_preview(content: &str, media: &[MediaRef]) -> OutgoingPost {
    OutgoingPost {
        post_id: String::new(),
        content: content.into(),
        media: media
            .iter()
            .map(|m| MediaFile {
                path: PathBuf::from(&m.path),
                mime: m.mime.clone(),
                alt: m.alt.clone(),
                thumbnail_ms: m.thumbnail_ms,
                ..Default::default()
            })
            .collect(),
        settings: Value::Null,
    }
}

/// Ids of the replies after `id` in its thread, in order.
pub(crate) fn descendants(c: &Connection, id: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = id.to_string();
    loop {
        let next: Option<String> = c
            .query_row(
                "SELECT id FROM posts WHERE parent_id = ?1 ORDER BY thread_index LIMIT 1",
                params![cur],
                |r| r.get(0),
            )
            .optional()?;
        match next {
            Some(n) => {
                out.push(n.clone());
                cur = n;
            }
            None => return Ok(out),
        }
    }
}

/// A scheduled post that may be due.
struct Candidate {
    id: String,
    provider: String,
    /// When it should be sent (retry time, hand-off time or publish time).
    due: DateTime<Utc>,
    /// The time lateness is measured from (retry or publish time).
    late_ref: DateTime<Utc>,
    late_ok: bool,
}

#[derive(Clone)]
pub(crate) enum Outcome {
    Published(Release),
    /// The platform holds the post until its time.
    HandedOff(Release),
    /// The platform accepted the post and is processing it; the first
    /// status check comes after the wait.
    Pending(Value, chrono::Duration),
    Failed(String),
    Disconnected(String),
    Retry(String),
    NeedsReview(String),
    /// A held post's upload was still unfinished long after its time: it is
    /// stopped, and the person decides (as any late post).
    Late,
}

impl Outcome {
    /// Its words, when it has any.
    pub(crate) fn message(&self) -> Option<&str> {
        match self {
            Outcome::Failed(m)
            | Outcome::Disconnected(m)
            | Outcome::Retry(m)
            | Outcome::NeedsReview(m) => Some(m),
            _ => None,
        }
    }
}

/// A send's result that could not be saved yet (see `finish`).
pub(crate) struct UnsavedResult {
    id: String,
    attempt: i64,
    outcome: Outcome,
}

/// Where a pending post's polling stands.
struct Polled {
    checks: i64,
    errors: i64,
    /// The waiting scheduled so far, the wait before this check included.
    waited_ms: i64,
}

/// One more status check is needed.
struct NextCheck {
    data: Value,
    checks: i64,
    errors: i64,
    /// The wait before it.
    delay: chrono::Duration,
    /// The waiting scheduled so far, this wait included.
    waited_ms: i64,
}

impl Posta {
    // ------------------------------------------------------------ public API

    pub async fn scheduler_status(&self) -> Result<SchedulerStatus> {
        let now = self.now();
        let window = chrono::Duration::minutes(self.late_window_minutes().await?);
        let cands = self.candidates(None)?;
        let late_count = cands
            .iter()
            .filter(|c| !c.late_ok && c.late_ref < now - window)
            .count();
        let next_post_at = cands
            .iter()
            .filter(|c| c.late_ok || c.late_ref >= now - window)
            .map(|c| c.due)
            .min();
        let heartbeat = self.db(|c| db::get_setting(c, HEARTBEAT_KEY))?;
        let running = self.inner.running.load(Ordering::SeqCst)
            || heartbeat
                .and_then(|h| DateTime::parse_from_rfc3339(&h).ok())
                .map(|h| {
                    (Utc::now() - h.with_timezone(&Utc)).num_seconds().abs()
                        < (self.inner.config.poll_interval.as_secs() as i64 * 3).max(60)
                })
                .unwrap_or(false);
        Ok(SchedulerStatus {
            running,
            next_post_at,
            late_count,
        })
    }

    /// Scheduled posts more than the catch-up window late, waiting for the
    /// user to decide.
    pub async fn late_posts(&self) -> Result<Vec<Post>> {
        let now = self.now();
        let window = chrono::Duration::minutes(self.late_window_minutes().await?);
        let mut out = Vec::new();
        for c in self.candidates(None)? {
            if !c.late_ok && c.late_ref < now - window {
                out.push(self.get_post(&c.id).await?);
            }
        }
        Ok(out)
    }

    /// `Send`: publish the late post now. `Skip`: turn it (and the rest of
    /// its thread) back into a draft.
    pub async fn resolve_late(&self, id: &str, action: LateAction) -> Result<Post> {
        let post = self.get_post(id).await?;
        if post.status != PostStatus::Scheduled {
            return Err(Error::Invalid(format!(
                "the post is {}, not scheduled",
                post.status.as_str()
            )));
        }
        let now = ts(self.now());
        self.db(|c| {
            match action {
                LateAction::Send => {
                    c.execute(
                        "UPDATE posts SET late_ok = 1, updated_at = ?2 WHERE id = ?1",
                        params![id, now],
                    )?;
                }
                LateAction::Skip => {
                    let mut chain = vec![id.to_string()];
                    chain.extend(descendants(c, id)?);
                    for pid in chain {
                        c.execute(
                            "UPDATE posts SET status = 'draft', updated_at = ?2 \
                             WHERE id = ?1 AND status = 'scheduled'",
                            params![pid, now],
                        )?;
                    }
                }
            }
            Ok(())
        })?;
        self.changed();
        self.inner.notify.notify_one();
        self.get_post(id).await
    }

    /// Marks posts left in `publishing` by a process that stopped as
    /// `needs_review`. Pending posts (accepted by the platform, being
    /// processed) are not interrupted sends: their polling resumes. A claim
    /// is abandoned when it has no owner (made before claims were recorded)
    /// or its owner has not confirmed it for [`CLAIM_STALE`]; claims of this
    /// `Posta` and fresh claims of another process (`posta post --now`, the
    /// app) are left alone. Called when the scheduler starts and at every
    /// turn of its loop. Returns how many were marked.
    pub async fn recover_interrupted(&self) -> Result<usize> {
        let now_t = self.now();
        let now = ts(now_t);
        let stale = ts(now_t - chrono::Duration::from_std(CLAIM_STALE).expect("small"));
        let me = self.inner.owner.clone();
        const ABANDONED: &str = "(claim_owner IS NULL OR (claim_owner <> ?2 \
             AND (claimed_at IS NULL OR claimed_at < ?3)))";
        let n = self.db(|c| {
            // One write transaction: a claim's owner finishing between the
            // read and the writes below must not have its result replaced.
            let tx = crate::db::write_tx(c)?;
            let c: &rusqlite::Connection = &tx;
            c.execute(
                &format!(
                    "UPDATE posts SET pending_next_at = ?1, claim_owner = NULL, claimed_at = NULL \
                     WHERE status = 'publishing' AND pending_data IS NOT NULL \
                     AND pending_next_at IS NULL AND {ABANDONED}"
                ),
                params![now, me, stale],
            )?;
            let mut st = c.prepare(&format!(
                "SELECT p.id, ch.name FROM posts p JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.status = 'publishing' AND p.pending_data IS NULL AND {ABANDONED}"
            ))?;
            let rows: Vec<(String, String)> = st
                .query_map(params![now, me, stale], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, name) in &rows {
                c.execute(
                    "UPDATE posts SET status = 'needs_review', error = ?2, updated_at = ?3, \
                     claim_owner = NULL, claimed_at = NULL WHERE id = ?1",
                    params![
                        id,
                        needs_review_message(name, &Msg::StoppedWhileSending.to_string()),
                        now
                    ],
                )?;
                c.execute(
                    "UPDATE jobs SET finished_at = ?2, outcome = 'needs_review', \
                     message = 'interrupted' WHERE post_id = ?1 AND finished_at IS NULL",
                    params![id, now],
                )?;
                fail_rest_of_thread(c, id, &Msg::ThreadEarlierNeedsReview.to_string(), &now)?;
            }
            drop(st);
            tx.commit()?;
            Ok(rows.into_iter().map(|(id, _)| id).collect::<Vec<_>>())
        })?;
        for id in &n {
            self.post_event(id, WebhookEvent::PostNeedsAttention);
        }
        if !n.is_empty() {
            self.changed();
        }
        Ok(n.len())
    }

    /// Starts every due post and waits for all of them to finish. Tests and
    /// one-shot callers (the CLI's `--now`) use this; the loop does not wait.
    pub async fn tick(&self) -> Result<usize> {
        let handles = self.dispatch_due().await?;
        let n = handles.len();
        for h in handles {
            let _ = h.await;
        }
        Ok(n)
    }

    /// Runs the scheduler until `shutdown` resolves.
    pub async fn run_scheduler<F>(&self, shutdown: F) -> Result<()>
    where
        F: Future<Output = ()> + Send,
    {
        self.inner.running.store(true, Ordering::SeqCst);
        let result = self.run_loop(shutdown).await;
        self.inner.running.store(false, Ordering::SeqCst);
        let _ = self.db(|c| {
            c.execute(
                "DELETE FROM settings WHERE key = ?1",
                params![HEARTBEAT_KEY],
            )?;
            Ok(())
        });
        result
    }

    async fn run_loop<F>(&self, shutdown: F) -> Result<()>
    where
        F: Future<Output = ()> + Send,
    {
        self.recover_interrupted().await?;
        self.cleanup_hosted(None).await;
        // Channel pictures still kept as platform links are saved while they work.
        {
            let this = self.clone();
            tokio::spawn(async move { this.keep_channel_pictures().await });
        }
        // Feeds are read while the scheduler runs (`automation::feeds`).
        let feeds = {
            let this = self.clone();
            tokio::spawn(async move { this.run_feeds(std::future::pending::<()>()).await })
        };
        // Plugs are checked while the scheduler runs (`plugs`).
        let plugs = {
            let this = self.clone();
            tokio::spawn(async move { this.run_plugs(std::future::pending::<()>()).await })
        };
        // Comments are checked and answered while the scheduler runs
        // (`comment_replies`).
        let replies = {
            let this = self.clone();
            tokio::spawn(async move { this.run_replies(std::future::pending::<()>()).await })
        };
        // The relay (when one is set up) is talked to every minute: results
        // come home, posts it can send are handed over (`relay::sync`).
        let relay = {
            let this = self.clone();
            tokio::spawn(async move {
                loop {
                    if let Err(e) = this.relay_sync().await {
                        tracing::warn!("relay: {e}");
                    }
                    tokio::time::sleep(crate::relay::sync::SYNC_INTERVAL).await;
                }
            })
        };
        // Channels nothing uses keep their sign-in.
        let idle = {
            let this = self.clone();
            tokio::spawn(async move {
                loop {
                    this.renew_idle_sign_ins().await;
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            })
        };
        tokio::pin!(shutdown);
        let mut running: Vec<JoinHandle<()>> = Vec::new();
        loop {
            self.db(|c| db::set_setting(c, HEARTBEAT_KEY, &ts(Utc::now())))?;
            // Claims of a process that stopped since (a `--now` that was
            // killed) become reviews.
            if let Err(e) = self.recover_interrupted().await {
                tracing::error!("scheduler: {e}");
            }
            running.retain(|h| !h.is_finished());
            match self.dispatch_due().await {
                Ok(hs) => running.extend(hs),
                Err(e) => tracing::error!("scheduler: {e}"),
            }
            let wait = self.next_wait()?;
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tokio::time::sleep(wait) => {}
                _ = self.inner.notify.notified() => {}
            }
        }
        feeds.abort();
        plugs.abort();
        replies.abort();
        relay.abort();
        idle.abort();
        // Let sends in progress finish so they are not left unconfirmed.
        let _ = tokio::time::timeout(Duration::from_secs(30), async {
            for h in running {
                let _ = h.await;
            }
        })
        .await;
        Ok(())
    }

    fn next_wait(&self) -> Result<Duration> {
        let poll = self.inner.config.poll_interval;
        let next = self.db(|c| {
            Ok(c.query_row(
                "SELECT MIN(t) FROM ( \
                   SELECT COALESCE(retry_at, handoff_at, publish_at) AS t FROM posts \
                     WHERE status = 'scheduled' AND handed_off = 0 \
                   UNION ALL SELECT COALESCE(held_next_at, publish_at) FROM posts \
                     WHERE status = 'scheduled' AND handed_off = 1 \
                   UNION ALL SELECT pending_next_at FROM posts \
                     WHERE status = 'publishing' AND pending_next_at IS NOT NULL \
                   UNION ALL SELECT resolve_next_at FROM posts \
                     WHERE status = 'published' AND resolve_state = 'pending' \
                   UNION ALL SELECT last_at FROM series WHERE stopped_at IS NULL)",
                [],
                |r| r.get::<_, Option<String>>(0),
            )?)
        })?;
        let Some(next) = next.and_then(|s| DateTime::parse_from_rfc3339(&s).ok()) else {
            return Ok(poll);
        };
        let until = (next.with_timezone(&Utc) - self.now())
            .to_std()
            .unwrap_or(Duration::ZERO);
        Ok(until.clamp(Duration::from_millis(50), poll))
    }

    // -------------------------------------------------------------- internals

    /// Scheduled posts whose parent (if any) is published and that are not
    /// held by the platform. With `now`, only those already due.
    fn candidates(&self, now: Option<DateTime<Utc>>) -> Result<Vec<Candidate>> {
        let limit = now.map(ts).unwrap_or_else(|| "9999".into());
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, ch.provider, COALESCE(p.retry_at, p.handoff_at, p.publish_at) AS due, \
                        COALESCE(p.retry_at, p.publish_at), p.late_ok \
                 FROM posts p \
                 JOIN channels ch ON ch.id = p.channel_id \
                 LEFT JOIN posts parent ON parent.id = p.parent_id \
                 WHERE p.status = 'scheduled' AND p.handed_off = 0 \
                   AND COALESCE(p.retry_at, p.handoff_at, p.publish_at) IS NOT NULL \
                   AND COALESCE(p.retry_at, p.handoff_at, p.publish_at) <= ?1 \
                   AND (p.parent_id IS NULL OR parent.status = 'published') \
                 ORDER BY due",
            )?;
            let rows = st.query_map(params![limit], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            })?;
            let parse = |s: &str| DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc));
            let mut out = Vec::new();
            for row in rows {
                let (id, provider, due, late_ref, late_ok) = row?;
                if let (Some(due), Some(late_ref)) = (parse(&due), parse(&late_ref)) {
                    out.push(Candidate {
                        id,
                        provider,
                        due,
                        late_ref,
                        late_ok,
                    });
                }
            }
            Ok(out)
        })
    }

    fn semaphore(&self, provider: &str, limit: usize) -> Arc<Semaphore> {
        self.inner
            .semaphores
            .lock()
            .unwrap()
            .entry(provider.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(limit.max(1))))
            .clone()
    }

    /// Starts a task for every due post (and every due status check) not
    /// already in flight, after marking handed-off posts whose time came as
    /// published.
    pub async fn dispatch_due(&self) -> Result<Vec<JoinHandle<()>>> {
        // Results of earlier sends that the database refused to save.
        self.save_unsaved_results();
        // Recurring posts whose turn came get their next occurrence first.
        if let Err(e) = self.materialize_series().await {
            tracing::error!("scheduler: recurring posts: {e}");
        }
        let now = self.now();
        let window = chrono::Duration::minutes(self.late_window_minutes().await?);
        // Posts a platform held until now. One that can be asked is asked
        // (`held::check_held`); the others are taken as gone out.
        let due: Vec<(String, String)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, ch.provider FROM posts p JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.status = 'scheduled' AND p.handed_off = 1 \
                   AND COALESCE(p.held_next_at, p.publish_at) <= ?1",
            )?;
            let rows = st.query_map(params![ts(now)], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let (to_ask, ids): (Vec<_>, Vec<_>) = due.into_iter().partition(|(_, provider)| {
            self.inner
                .registry
                .get(provider)
                .is_some_and(|p| p.manages_held())
        });
        let went_out: Vec<String> = self.db(|c| {
            // Only the posts this call moved: another program moving the
            // same post at once sends its webhook itself.
            let mut moved = Vec::new();
            for (id, _) in &ids {
                let n = c.execute(
                    "UPDATE posts SET status = 'published', published_at = publish_at, \
                     updated_at = ?2 WHERE id = ?1 AND status = 'scheduled' AND handed_off = 1",
                    params![id, ts(now)],
                )?;
                if n == 1 {
                    moved.push(id.clone());
                }
            }
            Ok(moved)
        })?;
        if !went_out.is_empty() {
            self.changed();
        }
        for id in &went_out {
            self.post_event(id, WebhookEvent::PostPublished);
        }
        let mut handles = Vec::new();
        for (id, _) in to_ask {
            if !self.inner.in_flight.lock().unwrap().insert(id.clone()) {
                continue;
            }
            let this = self.clone();
            handles.push(tokio::spawn(async move {
                if let Err(e) = this.check_held(&id).await {
                    tracing::error!("scheduler: held post {id}: {e}");
                }
                this.inner.in_flight.lock().unwrap().remove(&id);
            }));
        }
        for c in self.candidates(Some(now))? {
            if !c.late_ok && c.late_ref < now - window {
                continue; // late: waits for resolve_late
            }
            if !self.inner.in_flight.lock().unwrap().insert(c.id.clone()) {
                continue;
            }
            let this = self.clone();
            handles.push(tokio::spawn(async move {
                if let Err(e) = this.process(&c.id, &c.provider).await {
                    tracing::error!("scheduler: post {}: {e}", c.id);
                }
                this.inner.in_flight.lock().unwrap().remove(&c.id);
            }));
        }
        let pending: Vec<(String, String)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, ch.provider FROM posts p JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.status = 'publishing' AND p.pending_data IS NOT NULL \
                   AND p.pending_next_at IS NOT NULL AND p.pending_next_at <= ?1",
            )?;
            let rows = st.query_map(params![ts(now)], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for (id, provider) in pending {
            if !self.inner.in_flight.lock().unwrap().insert(id.clone()) {
                continue;
            }
            let this = self.clone();
            handles.push(tokio::spawn(async move {
                if let Err(e) = this.process_pending(&id, &provider).await {
                    tracing::error!("scheduler: pending post {id}: {e}");
                }
                this.inner.in_flight.lock().unwrap().remove(&id);
            }));
        }
        // Published posts whose final platform id is due to be asked for
        // (reads only).
        match self.check_releases().await {
            Ok(hs) => handles.extend(hs),
            Err(e) => tracing::error!("scheduler: release lookups: {e}"),
        }
        Ok(handles)
    }

    async fn process(&self, id: &str, provider_id: &str) -> Result<()> {
        let provider = self.inner.registry.get(provider_id);
        let limit = provider.as_ref().map(|p| p.max_concurrent()).unwrap_or(1);
        let sem = self.semaphore(provider_id, limit);
        let _permit = sem.acquire_owned().await.expect("semaphore open");

        // A hand-off that comes too late for the platform's window is sent
        // from this computer at the post's time instead.
        let now_t = self.now();
        let (send_from, publish_at, handoff): (String, Option<String>, Option<String>) =
            self.db(|c| {
                Ok(c.query_row(
                    "SELECT send_from, publish_at, handoff_at FROM posts WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })?;
        let publish_at = publish_at
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|d| d.with_timezone(&Utc));
        let mut scheduled_for = None;
        if SendFrom::parse(&send_from) == SendFrom::Platform && handoff.is_some() {
            let min = provider
                .as_ref()
                .and_then(|p| p.platform_scheduling())
                .map(|ps| chrono::Duration::minutes(ps.min_lead_minutes));
            match (min, publish_at) {
                (Some(min), Some(at)) if at - now_t >= min => scheduled_for = Some(at),
                _ => {
                    self.db(|c| {
                        c.execute(
                            "UPDATE posts SET send_from = 'this_computer', handoff_at = NULL \
                             WHERE id = ?1 AND status = 'scheduled'",
                            params![id],
                        )?;
                        Ok(())
                    })?;
                    self.changed();
                    if publish_at.is_some_and(|at| at > now_t) {
                        return Ok(()); // due again at its time
                    }
                }
            }
        }

        // Claim. Only one claimer wins, even across processes.
        let now = ts(now_t);
        let claimed = self.db(|c| {
            Ok(c.execute(
                "UPDATE posts SET status = 'publishing', attempts = attempts + 1, updated_at = ?2, \
                 claim_owner = ?3, claimed_at = ?2 \
                 WHERE id = ?1 AND status = 'scheduled' AND handed_off = 0",
                params![id, now, self.inner.owner],
            )?)
        })?;
        if claimed == 0 {
            return Ok(());
        }
        let _heartbeat = self.claim_heartbeat(id);
        self.changed();
        // Kept through a busy database: the claim is already taken, and a
        // claim left behind only goes to review once this program stops.
        let attempt: i64 =
            self.db_record(&format!("post {id}: the start of its attempt"), |c| {
                let tx = crate::db::write_tx(c)?;
                let a = tx.query_row(
                    "SELECT attempts FROM posts WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO jobs (post_id, attempt, started_at) VALUES (?1, ?2, ?3)",
                    params![id, a, now],
                )?;
                tx.commit()?;
                Ok(a)
            })?;

        let outcome = self.attempt(id, provider.clone(), scheduled_for).await;
        let pending = matches!(outcome, Outcome::Pending(..));
        if let (Outcome::Pending(data, _), Some(p)) = (&outcome, &provider) {
            self.record_progress(id, p.upload_progress(data));
        }
        self.finish(id, attempt, outcome)?;
        if !pending {
            self.cleanup_hosted(Some(id)).await;
        }
        Ok(())
    }

    /// The context for one publish: uploads to the bucket are recorded
    /// against the post at once, so they are deleted even after a crash.
    pub(crate) fn publish_ctx(&self, p: &dyn Provider, post_id: &str) -> ProviderContext {
        let this = self.clone();
        let pid = post_id.to_string();
        let (stop, stop_id) = (self.clone(), post_id.to_string());
        let (up, up_id) = (self.clone(), post_id.to_string());
        self.provider_ctx(p)
            .with_post_id(post_id)
            .on_stop(Arc::new(move || stop.stop_requested(&stop_id)))
            .on_uploaded(Arc::new(move |sent, total| {
                up.record_upload(&up_id, sent, total);
            }))
            .on_hosted(Arc::new(move |key: &str| {
            let _ = this.db(|c| {
                c.execute(
                    "INSERT OR IGNORE INTO hosted_media (key, post_id, created_at) VALUES (?1, ?2, ?3)",
                    params![key, pid, ts(this.now())],
                )?;
                Ok(())
            });
        }))
    }

    /// Everything between claim and result. Never returns Err: every failure
    /// is an outcome.
    async fn attempt(
        &self,
        id: &str,
        provider: Option<Arc<dyn Provider>>,
        scheduled_for: Option<DateTime<Utc>>,
    ) -> Outcome {
        let Some(provider) = provider else {
            return Outcome::Failed(Msg::PlatformNotInBuild.into());
        };
        let prepared = match self.prepare(id, provider.as_ref()).await {
            Ok(p) => p,
            Err(o) => return o,
        };
        let Prepared {
            channel_id,
            channel_name,
            secrets,
            post,
            reply,
        } = prepared;
        let mut secrets = match self.fresh_secrets(&provider, &channel_id, secrets).await {
            Ok(s) => s,
            Err(e) => return refresh_failure(e),
        };
        let ctx = self
            .publish_ctx(provider.as_ref(), id)
            .with_scheduled_for(scheduled_for);

        let mut refreshed = false;
        loop {
            let result = self
                .call(
                    provider.clone(),
                    ctx.clone(),
                    secrets.clone(),
                    post.clone(),
                    reply.clone(),
                )
                .await;
            return match result {
                Ok(PublishResult::Done(release)) if scheduled_for.is_some() => {
                    Outcome::HandedOff(release)
                }
                Ok(PublishResult::Done(release)) => Outcome::Published(release),
                Ok(PublishResult::Pending(data)) => {
                    let hint = provider.pending_check_after(&data);
                    let delay = pending_delay(&self.inner.config, hint, 0);
                    Outcome::Pending(data, delay)
                }
                Err(CallError::Timeout) => Outcome::NeedsReview(needs_review_message(
                    &channel_name,
                    &Msg::NoAnswerInTime.to_string(),
                )),
                Err(CallError::Panic) => Outcome::NeedsReview(needs_review_message(
                    &channel_name,
                    &Msg::InternalErrorSending.to_string(),
                )),
                Err(CallError::Provider(e)) => match e {
                    ProviderError::RefreshToken if !refreshed => {
                        refreshed = true;
                        match self
                            .refreshed_secrets(&provider, &channel_id, &secrets)
                            .await
                        {
                            Ok(new) => {
                                secrets = new;
                                continue;
                            }
                            Err(e) => refresh_failure(e),
                        }
                    }
                    ProviderError::RefreshToken => {
                        Outcome::Disconnected(Msg::SignInNotRenewed.into())
                    }
                    ProviderError::BadBody(m) => Outcome::Failed(m),
                    ProviderError::MediaHostRequired(m) => {
                        Outcome::Failed(crate::error::sentence(&m))
                    }
                    ProviderError::Retryable(m) => Outcome::Retry(m),
                    ProviderError::Disconnected(m) => Outcome::Disconnected(m),
                    ProviderError::Unknown(m) => {
                        Outcome::NeedsReview(needs_review_message(&channel_name, &m))
                    }
                },
            };
        }
    }

    async fn call(
        &self,
        provider: Arc<dyn Provider>,
        ctx: ProviderContext,
        secrets: Secrets,
        post: OutgoingPost,
        reply: Option<ReplyTo>,
    ) -> std::result::Result<PublishResult, CallError> {
        let task = tokio::spawn(async move {
            match reply {
                None => provider.publish_with(&ctx, &secrets, &post).await,
                Some(r) => provider.comment_with(&ctx, &secrets, &post, &r).await,
            }
        });
        self.timed(task).await
    }

    async fn timed<T: Send + 'static>(
        &self,
        task: JoinHandle<std::result::Result<T, ProviderError>>,
    ) -> std::result::Result<T, CallError> {
        let abort = task.abort_handle();
        match tokio::time::timeout(self.inner.config.publish_timeout, task).await {
            Err(_) => {
                abort.abort();
                Err(CallError::Timeout)
            }
            Ok(Err(_join)) => Err(CallError::Panic),
            Ok(Ok(r)) => r.map_err(CallError::Provider),
        }
    }

    /// Loads what the provider needs. Failures here happen before anything
    /// is sent.
    async fn prepare(
        &self,
        id: &str,
        provider: &dyn Provider,
    ) -> std::result::Result<Prepared, Outcome> {
        let retry = |e: Error| {
            Outcome::Retry(
                Msg::PrepareFailed {
                    detail: e.to_string().into(),
                }
                .into(),
            )
        };
        let post = self.get_post(id).await.map_err(retry)?;
        let (channel, secrets) = self.channel_secrets(&post.channel_id).await?;
        let reply = match &post.parent_id {
            None => None,
            Some(parent_id) => {
                let parent = self.release_of(parent_id).map_err(retry)?;
                let root = self
                    .db(|c| {
                        Ok(c.query_row(
                            "SELECT id FROM posts WHERE group_id = ?1 AND channel_id = ?2 \
                             AND parent_id IS NULL",
                            params![post.group_id, post.channel_id],
                            |r| r.get::<_, String>(0),
                        )?)
                    })
                    .map_err(retry)?;
                let root = self.release_of(&root).map_err(retry)?;
                match (root, parent) {
                    (Some(root), Some(parent)) => Some(ReplyTo { root, parent }),
                    _ => {
                        return Err(Outcome::Failed(Msg::ReplyParentNoAddress.into()));
                    }
                }
            }
        };
        let post = self.outgoing(post, provider, reply.is_none()).await?;
        Ok(Prepared {
            channel_id: channel.id,
            channel_name: channel.name,
            secrets,
            post,
            reply,
        })
    }

    /// What the provider gets of a post: its text converted for the
    /// platform, its files with their size and cover, its settings.
    pub(crate) async fn outgoing(
        &self,
        post: Post,
        provider: &dyn Provider,
        first: bool,
    ) -> std::result::Result<OutgoingPost, Outcome> {
        let mut media = Vec::new();
        for m in &post.media {
            if !std::path::Path::new(&m.path).exists() {
                return Err(Outcome::Failed(
                    Msg::MediaFileMissing {
                        path: m.path.clone(),
                    }
                    .into(),
                ));
            }
            let (width, height) = self
                .get_media(&m.id)
                .await
                .map(|x| (x.width, x.height))
                .unwrap_or((None, None));
            let (thumbnail, thumbnail_ms) = self.media_thumbnail(m).await;
            media.push(MediaFile {
                path: PathBuf::from(&m.path),
                mime: m.mime.clone(),
                alt: m.alt.clone(),
                width,
                height,
                thumbnail,
                thumbnail_ms,
            });
        }
        let content = crate::text::for_provider(provider, &post.content, &post.settings, first);
        let content = self.with_short_links(&post, content).await;
        Ok(OutgoingPost {
            post_id: post.id,
            content,
            media,
            settings: post.settings,
        })
    }

    /// The channel and its secrets, if it can post.
    async fn channel_secrets(
        &self,
        channel_id: &str,
    ) -> std::result::Result<(crate::types::Channel, Secrets), Outcome> {
        let channel = self.get_channel(channel_id).await.map_err(|e| {
            Outcome::Retry(
                Msg::PrepareFailed {
                    detail: e.to_string().into(),
                }
                .into(),
            )
        })?;
        if channel.disabled {
            return Err(Outcome::Failed(Msg::ChannelDisabled.into()));
        }
        if channel.needs_reconnect {
            return Err(Outcome::Failed(Msg::ChannelNeedsReconnect.into()));
        }
        match self.inner.secrets.get(&channel.id) {
            Ok(Some(s)) => Ok((channel, s)),
            Ok(None) => Err(Outcome::Disconnected(Msg::SignInMissing.into())),
            Err(e) => Err(Outcome::Retry(
                Msg::SignInUnreadable {
                    detail: e.to_string().into(),
                }
                .into(),
            )),
        }
    }

    // ----------------------------------------------------- pending posts

    /// One status check of a pending post (and `finalize` when it is ready).
    async fn process_pending(&self, id: &str, provider_id: &str) -> Result<()> {
        let now = ts(self.now());
        // Claim this check.
        let claimed = self.db(|c| {
            Ok(c.execute(
                "UPDATE posts SET pending_next_at = NULL, claim_owner = ?3, claimed_at = ?2 \
                 WHERE id = ?1 AND status = 'publishing' \
                 AND pending_data IS NOT NULL AND pending_next_at IS NOT NULL AND pending_next_at <= ?2 \
                 AND stop_requested <= ?4",
                params![id, now, self.inner.owner, self.stop_stale()],
            )?)
        })?;
        if claimed == 0 {
            return Ok(());
        }
        let _heartbeat = self.claim_heartbeat(id);
        let r = self.process_claimed_check(id, provider_id).await;
        if r.is_err() {
            // Not lost: the check is due again (a database error after the
            // claim used to leave it unclaimable until a restart).
            let now = ts(self.now());
            let _ = self.db(|c| {
                c.execute(
                    "UPDATE posts SET pending_next_at = ?2, claim_owner = NULL, claimed_at = NULL \
                     WHERE id = ?1 AND status = 'publishing' AND pending_data IS NOT NULL \
                     AND pending_next_at IS NULL AND claim_owner = ?3",
                    params![id, now, self.inner.owner],
                )?;
                Ok(())
            });
        }
        r
    }

    /// Confirms the claim on `id` while the returned guard lives.
    pub(crate) fn claim_heartbeat(&self, id: &str) -> ClaimHeartbeat {
        let this = self.clone();
        let id = id.to_string();
        ClaimHeartbeat(tokio::spawn(async move {
            loop {
                tokio::time::sleep(CLAIM_HEARTBEAT).await;
                let now = ts(this.now());
                let owner = this.inner.owner.clone();
                let _ = this.db(|c| {
                    c.execute(
                        "UPDATE posts SET claimed_at = ?3 WHERE id = ?1 AND claim_owner = ?2",
                        params![id, owner, now],
                    )?;
                    Ok(())
                });
            }
        }))
    }

    async fn process_claimed_check(&self, id: &str, provider_id: &str) -> Result<()> {
        let (data, checks, errors, waited_ms, attempt): (String, i64, i64, i64, i64) =
            self.db(|c| {
                Ok(c.query_row(
                    "SELECT pending_data, pending_checks, pending_errors, pending_waited_ms, \
                     attempts FROM posts WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?)
            })?;
        let data: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
        let so_far = Polled {
            checks,
            errors,
            waited_ms,
        };
        let result = self.check_once(id, provider_id, data, so_far).await;
        match result {
            Ok(next) => {
                if let Some(p) = self.inner.registry.get(provider_id) {
                    self.record_progress(id, p.upload_progress(&next.data));
                }
                self.reschedule_check(id, next)
            }
            Err(outcome) => {
                self.finish(id, attempt, outcome)?;
                self.cleanup_hosted(Some(id)).await;
                Ok(())
            }
        }
    }

    /// `Ok`: check again later. `Err`: the final outcome.
    async fn check_once(
        &self,
        id: &str,
        provider_id: &str,
        mut data: Value,
        so_far: Polled,
    ) -> std::result::Result<NextCheck, Outcome> {
        let cfg = &self.inner.config;
        let Polled {
            checks,
            errors,
            waited_ms,
        } = so_far;
        let post = self.get_post(id).await.map_err(|e| {
            Outcome::NeedsReview(
                Msg::PostUnreadable {
                    detail: e.to_string().into(),
                }
                .into(),
            )
        })?;
        let channel_name = self
            .get_channel(&post.channel_id)
            .await
            .map(|c| c.name)
            .unwrap_or_else(|_| "the platform".into());
        let review =
            |detail: &str| Outcome::NeedsReview(needs_review_message(&channel_name, detail));
        let Some(provider) = self.inner.registry.get(provider_id) else {
            return Err(review(&Msg::PlatformNotInBuild.to_string()));
        };
        let mut secrets = match self.inner.secrets.get(&post.channel_id) {
            Ok(Some(s)) => s,
            _ => return Err(review(&Msg::SignInMissingChecking.to_string())),
        };
        if let Ok(s) = self
            .fresh_secrets(&provider, &post.channel_id, secrets.clone())
            .await
        {
            secrets = s;
        }
        let scheduled_for = self.held_until(id).map_err(|e| {
            review(
                &Msg::PostUnreadable {
                    detail: e.to_string().into(),
                }
                .to_string(),
            )
        })?;
        let ctx = self
            .publish_ctx(provider.as_ref(), id)
            .with_scheduled_for(scheduled_for);
        let window = chrono::Duration::minutes(self.late_window_minutes().await.unwrap_or(0));
        let overdue = scheduled_for.is_some_and(|at| self.now() > at + window);
        let sent_before = provider.upload_progress(&data).map(|p| p.sent);
        // An upload goes on for as long as it makes progress, whatever the
        // connection does. Its waiting starts again with every piece.
        let keep_uploading = |data: Value,
                              up: UploadProgress,
                              delay: chrono::Duration|
         -> std::result::Result<NextCheck, Outcome> {
            let waited = if sent_before == Some(up.sent) {
                waited_ms
            } else {
                0
            };
            if scheduled_for.is_some() {
                // Nothing can be there yet, so nothing has to be asked first.
                if overdue && !up.may_exist {
                    return Err(Outcome::Late);
                }
            } else if waited >= UPLOAD_PATIENCE.num_milliseconds() {
                return Err(if up.may_exist {
                    review(&Msg::UploadUnsettled.to_string())
                } else {
                    Outcome::Failed(Msg::UploadNoProgress.into())
                });
            }
            Ok(NextCheck {
                data,
                checks: checks + 1,
                errors: 0,
                delay,
                waited_ms: waited.saturating_add(delay.num_milliseconds()),
            })
        };
        // The budget counts the waiting the scheduler asked for, not the
        // time the app was closed.
        let next = |data: Value, errors: i64| -> std::result::Result<NextCheck, Outcome> {
            if let Some(up) = provider.upload_progress(&data) {
                let delay = pending_delay(cfg, provider.pending_check_after(&data), checks + 1);
                return keep_uploading(data, up, delay);
            }
            if waited_ms >= pending_budget_ms(cfg) {
                return Err(review(
                    &Msg::StillProcessing { count: checks + 1 }.to_string(),
                ));
            }
            let delay = pending_delay(cfg, provider.pending_check_after(&data), checks + 1);
            Ok(NextCheck {
                data,
                checks: checks + 1,
                errors,
                delay,
                waited_ms: waited_ms.saturating_add(delay.num_milliseconds()),
            })
        };
        let mut refreshed = false;
        loop {
            let (p, c, s, d) = (provider.clone(), ctx.clone(), secrets.clone(), data.clone());
            let checked = self
                .timed(tokio::spawn(
                    async move { p.check_status(&c, &s, &d).await },
                ))
                .await;
            let checked = match checked {
                // The platform says the upload is incomplete, and its time has
                // passed by more than the person's window: ask before going on.
                Ok(PendingCheck::Ready(d))
                    if overdue
                        && provider
                            .upload_progress(&d)
                            .is_some_and(|p| p.sent < p.total) =>
                {
                    return Err(Outcome::Late);
                }
                Ok(PendingCheck::Ready(d)) => {
                    // Store what the check authorized before running the
                    // mutation, so an interrupted finalize is detectable.
                    data = d.clone();
                    let _ = self.db(|c| {
                        c.execute(
                            "UPDATE posts SET pending_data = ?2 WHERE id = ?1",
                            params![id, d.to_string()],
                        )?;
                        Ok(())
                    });
                    let (p, c, s) = (provider.clone(), ctx.clone(), secrets.clone());
                    self.timed(tokio::spawn(async move { p.finalize(&c, &s, &d).await }))
                        .await
                }
                other => other,
            };
            let upload = provider.upload_progress(&data);
            return match checked {
                // Held: the check at its time says when it went out.
                Ok(PendingCheck::Completed(r)) if scheduled_for.is_some() => {
                    Err(Outcome::HandedOff(r))
                }
                Ok(PendingCheck::Completed(r)) => Err(Outcome::Published(r)),
                Ok(PendingCheck::Pending(d)) | Ok(PendingCheck::Ready(d)) => next(d, 0),
                Ok(PendingCheck::Failed(m)) => Err(Outcome::Failed(m)),
                Err(CallError::Provider(ProviderError::RefreshToken)) if !refreshed => {
                    refreshed = true;
                    match self
                        .refreshed_secrets(&provider, &post.channel_id, &secrets)
                        .await
                    {
                        Ok(new) => {
                            secrets = new;
                            continue;
                        }
                        Err(ProviderError::Retryable(_)) if upload.is_some() => {
                            keep_uploading(data, upload.expect("checked"), UPLOAD_RETRY)
                        }
                        Err(e) if upload.is_some() => self.upload_signed_out(
                            &post.channel_id,
                            scheduled_for.is_some(),
                            upload.expect("checked"),
                            &e.to_string(),
                            &review,
                            || keep_uploading(data, upload.expect("checked"), UPLOAD_RETRY),
                        ),
                        Err(e) => Err(review(
                            &Msg::SignInExpiredCheckingBecause {
                                detail: e.to_string().into(),
                            }
                            .to_string(),
                        )),
                    }
                }
                // The question was refused, not the post, which may be on the
                // platform: asked again. "Failed" would invite the person to
                // send it a second time.
                Err(CallError::Provider(ProviderError::BadBody(m)))
                    if upload.is_some_and(|up| up.may_exist) =>
                {
                    let up = upload.expect("checked");
                    match keep_uploading(data, up, UPLOAD_RETRY) {
                        Ok(_) if overdue => Err(review(&m)),
                        Err(_) => Err(review(&m)),
                        next => next,
                    }
                }
                Err(CallError::Provider(ProviderError::BadBody(m)))
                | Err(CallError::Provider(ProviderError::MediaHostRequired(m))) => {
                    Err(Outcome::Failed(m))
                }
                Err(CallError::Provider(
                    e @ (ProviderError::Disconnected(_) | ProviderError::RefreshToken),
                )) if upload.is_some() => {
                    let up = upload.expect("checked");
                    self.upload_signed_out(
                        &post.channel_id,
                        scheduled_for.is_some(),
                        up,
                        &e.to_string(),
                        &review,
                        || keep_uploading(data, up, UPLOAD_RETRY),
                    )
                }
                Err(CallError::Provider(ProviderError::Disconnected(m))) => {
                    let _ = self.mark_reconnect(&post.channel_id);
                    Err(review(
                        &Msg::DisconnectedChecking { detail: m.into() }.to_string(),
                    ))
                }
                Err(CallError::Provider(ProviderError::RefreshToken)) => {
                    Err(review(&Msg::SignInExpiredChecking.to_string()))
                }
                // A finalize that may have published (a 5xx, a broken
                // connection) is settled now, not retried at the next check.
                Err(CallError::Provider(ProviderError::Unknown(m))) => Err(review(&m)),
                // No connection: an upload waits and goes on where it stopped.
                Err(_) if upload.is_some() => {
                    keep_uploading(data, upload.expect("checked"), UPLOAD_RETRY)
                }
                Err(e) => {
                    let detail = match e {
                        CallError::Timeout => Msg::CheckNoAnswer.to_string(),
                        CallError::Panic => Msg::InternalErrorChecking.to_string(),
                        CallError::Provider(p) => p.to_string(),
                    };
                    if errors + 1 >= cfg.max_pending_errors as i64 {
                        Err(review(
                            &Msg::ChecksKeptFailing {
                                detail: detail.into(),
                            }
                            .to_string(),
                        ))
                    } else {
                        next(data, errors + 1)
                    }
                }
            };
        }
    }

    /// When the platform is to publish this post, if it was handed over.
    fn held_until(&self, id: &str) -> Result<Option<DateTime<Utc>>> {
        let at: Option<String> = self.db(|c| {
            Ok(c.query_row(
                "SELECT publish_at FROM posts WHERE id = ?1 AND send_from = 'platform' \
                 AND handoff_at IS NOT NULL",
                params![id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
        })?;
        Ok(at
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|d| d.with_timezone(&Utc)))
    }

    /// The sign-in was refused in the middle of an upload. A held post waits
    /// for the person to reconnect; one sent from this computer fails.
    fn upload_signed_out(
        &self,
        channel_id: &str,
        held: bool,
        up: UploadProgress,
        detail: &str,
        review: &dyn Fn(&str) -> Outcome,
        wait: impl FnOnce() -> std::result::Result<NextCheck, Outcome>,
    ) -> std::result::Result<NextCheck, Outcome> {
        let _ = self.mark_reconnect(channel_id);
        if held {
            wait()
        } else if up.may_exist {
            Err(review(
                &Msg::DisconnectedChecking {
                    detail: detail.into(),
                }
                .to_string(),
            ))
        } else {
            Err(Outcome::Disconnected(detail.to_string()))
        }
    }

    /// Keeps how far an upload is with its post, for the app. Only shown, so
    /// a busy database here never gets in the way of the send's own result.
    fn record_progress(&self, id: &str, p: Option<UploadProgress>) {
        if let Some(p) = p {
            self.record_upload(id, p.sent, p.total);
        }
    }

    fn record_upload(&self, id: &str, sent: u64, total: u64) {
        let saved = self.db(|c| {
            c.execute(
                "UPDATE posts SET upload_sent = ?2, upload_total = ?3 \
                 WHERE id = ?1 AND status = 'publishing'",
                params![id, sent as i64, total as i64],
            )?;
            Ok(())
        });
        match saved {
            Ok(()) => self.changed(),
            Err(e) => tracing::warn!("post {id}: its upload progress was not saved: {e}"),
        }
    }

    fn reschedule_check(&self, id: &str, n: NextCheck) -> Result<()> {
        let now = self.now();
        self.db(|c| {
            c.execute(
                "UPDATE posts SET pending_data = ?2, pending_checks = ?3, pending_errors = ?4, \
                 pending_waited_ms = ?5, pending_next_at = ?6, claim_owner = NULL, claimed_at = NULL \
                 WHERE id = ?1 AND status = 'publishing' AND (claim_owner IS NULL OR claim_owner = ?7)",
                params![
                    id,
                    n.data.to_string(),
                    n.checks,
                    n.errors,
                    n.waited_ms,
                    ts(now + n.delay),
                    self.inner.owner
                ],
            )?;
            Ok(())
        })?;
        self.changed();
        self.inner.notify.notify_one();
        Ok(())
    }

    // ------------------------------------------------------- hosted media

    /// Deletes bucket objects of `post_id` (or, with `None`, of every post
    /// that is no longer being sent). Objects that can't be deleted now are
    /// kept in the table and tried again later.
    pub(crate) async fn cleanup_hosted(&self, post_id: Option<&str>) {
        let rows: Vec<String> = self
            .db(|c| {
                let mut st = c.prepare(
                    "SELECT h.key FROM hosted_media h LEFT JOIN posts p ON p.id = h.post_id \
                     WHERE (?1 IS NULL OR h.post_id = ?1) \
                       AND (p.id IS NULL OR p.status <> 'publishing' OR ?1 IS NOT NULL) \
                       AND (p.id IS NULL OR p.handed_off <> 2 OR h.key NOT LIKE 'posta/relay/%')",
                )?;
                let rows = st.query_map(params![post_id], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap_or_default();
        if rows.is_empty() {
            return;
        }
        let Some(host) = self.media_host() else {
            return;
        };
        for key in rows {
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

    pub(crate) fn release_of(&self, id: &str) -> Result<Option<Release>> {
        self.db(|c| {
            let row: Option<(Option<String>, Option<String>, Option<String>)> = c
                .query_row(
                    "SELECT release_id, release_url, release_meta FROM posts WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            Ok(row.and_then(|(rid, url, meta)| {
                rid.map(|rid| Release {
                    id: rid,
                    url: url.unwrap_or_default(),
                    meta: meta
                        .and_then(|m| serde_json::from_str(&m).ok())
                        .unwrap_or(Value::Null),
                })
            }))
        })
    }

    pub(crate) fn finish(&self, id: &str, attempt: i64, outcome: Outcome) -> Result<()> {
        self.finish_with(id, attempt, outcome, &db::RECORD_RETRY_WAITS)
    }

    /// Saves again the results kept by [`Posta::finish`] when the database
    /// stayed locked (one try each; kept again if it is still locked).
    pub(crate) fn save_unsaved_results(&self) {
        let kept = std::mem::take(&mut *self.inner.unsaved_results.lock().unwrap());
        for r in kept {
            match self.finish_with(&r.id, r.attempt, r.outcome, &[]) {
                Ok(()) => tracing::warn!("post {}: its result was saved late", r.id),
                Err(e) => tracing::error!("post {}: its result is still not saved: {e}", r.id),
            }
        }
    }

    fn finish_with(
        &self,
        id: &str,
        attempt: i64,
        outcome: Outcome,
        waits: &[std::time::Duration],
    ) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let max = self.inner.config.max_attempts as i64;
        let backoff = self.inner.config.retry_backoff;
        // Webhooks hear about the outcome once it is saved.
        let event = match &outcome {
            Outcome::Published(_) => Some(WebhookEvent::PostPublished),
            Outcome::Failed(_) | Outcome::Disconnected(_) => Some(WebhookEvent::PostFailed),
            Outcome::Retry(_) if attempt >= max => Some(WebhookEvent::PostFailed),
            Outcome::NeedsReview(_) => Some(WebhookEvent::PostNeedsAttention),
            _ => None,
        };
        let me = self.inner.owner.clone();
        let mut lost: Option<String> = None;
        let what = format!("post {id}: the result ({})", outcome_word(&outcome));
        // The result of something already sent: tried again while another
        // program keeps the database locked. If it still can't be saved the
        // post stays `publishing` under this claim, which stops being
        // confirmed; after `CLAIM_STALE` it is taken as interrupted and
        // goes to review. It is never sent again.
        let saved = self.db_record_with(&what, waits, |c| {
            lost = None;
            // IMMEDIATE (`write_tx`): the transaction reads the claim, then
            // writes. A deferred one that has read cannot wait for another
            // process's write (SQLite answers "database is locked" at once
            // instead of using the busy timeout), which left a sent post in
            // `publishing` when two processes finished at the same moment.
            let tx = crate::db::write_tx(c)?;
            // Only the claim's holder records the outcome: a post another
            // process took over (marked for review as interrupted, deleted,
            // sent by hand) keeps what that process decided.
            let held: Option<(String, Option<String>)> = tx
                .query_row(
                    "SELECT status, claim_owner FROM posts WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            crate::db::test_point("finish:read");
            let mine = matches!(&held, Some((s, o)) if s == "publishing"
                && o.as_deref().is_none_or(|o| o == me));
            if !mine {
                let what = outcome_word(&outcome);
                let note = format!(
                    "the post changed while this attempt was running; its result ({what}) was not recorded"
                );
                tx.execute(
                    "UPDATE jobs SET finished_at = ?3, outcome = 'superseded', message = ?4 \
                     WHERE post_id = ?1 AND attempt = ?2 AND finished_at IS NULL",
                    params![id, attempt, now, note],
                )?;
                tx.commit()?;
                lost = Some(what.to_string());
                return Ok(());
            }
            tx.execute(
                "UPDATE posts SET claim_owner = NULL, claimed_at = NULL WHERE id = ?1",
                params![id],
            )?;
            if !matches!(outcome, Outcome::Pending(..)) {
                tx.execute(
                    "UPDATE posts SET upload_sent = NULL, upload_total = NULL, stop_requested = 0 \
                     WHERE id = ?1",
                    params![id],
                )?;
            }
            let (job_outcome, msg): (&str, Option<String>) = match outcome.clone() {
                Outcome::Published(r) => {
                    tx.execute(
                        "UPDATE posts SET status = 'published', published_at = ?2, release_id = ?3, \
                         release_url = ?4, release_meta = ?5, error = NULL, retry_at = NULL, \
                         pending_data = NULL, pending_next_at = NULL, updated_at = ?2 WHERE id = ?1",
                        params![id, now, r.id, r.url, r.meta.to_string()],
                    )?;
                    // A provisional id is looked up again later.
                    crate::remote::start_release_checks(
                        &tx,
                        id,
                        &r.meta,
                        now_t,
                        &self.inner.config.release_checks,
                    )?;
                    // The next reply is due after its delay from now.
                    let next: Option<(String, i64)> = tx
                        .query_row(
                            "SELECT id, delay_minutes FROM posts WHERE parent_id = ?1 \
                             AND status = 'scheduled'",
                            params![id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    if let Some((cid, delay)) = next {
                        tx.execute(
                            "UPDATE posts SET publish_at = ?2, updated_at = ?3 WHERE id = ?1",
                            params![cid, ts(now_t + chrono::Duration::minutes(delay)), now],
                        )?;
                    }
                    ("published", None)
                }
                Outcome::HandedOff(r) => {
                    tx.execute(
                        "UPDATE posts SET status = 'scheduled', handed_off = 1, release_id = ?2, \
                         release_url = ?3, release_meta = ?4, error = NULL, retry_at = NULL, \
                         pending_data = NULL, pending_next_at = NULL, held_next_at = NULL, \
                         updated_at = ?5 WHERE id = ?1",
                        params![id, r.id, r.url, r.meta.to_string(), now],
                    )?;
                    ("handed_off", None)
                }
                Outcome::Late => {
                    tx.execute(
                        "UPDATE posts SET status = 'scheduled', send_from = 'this_computer', \
                         handoff_at = NULL, late_ok = 0, error = NULL, retry_at = NULL, \
                         pending_data = NULL, pending_next_at = NULL, updated_at = ?2 \
                         WHERE id = ?1",
                        params![id, now],
                    )?;
                    ("late", None)
                }
                Outcome::Pending(data, delay) => {
                    tx.execute(
                        "UPDATE posts SET pending_data = ?2, pending_checks = 0, pending_errors = 0, \
                         pending_waited_ms = ?3, pending_next_at = ?4, error = NULL, updated_at = ?5 \
                         WHERE id = ?1",
                        params![
                            id,
                            data.to_string(),
                            delay.num_milliseconds(),
                            ts(now_t + delay),
                            now
                        ],
                    )?;
                    ("pending", None)
                }
                Outcome::Failed(m) => {
                    set_final(&tx, id, "failed", &m, &now)?;
                    fail_rest_of_thread(&tx, id, &Msg::ThreadEarlierFailed.to_string(), &now)?;
                    ("failed", Some(m))
                }
                Outcome::Disconnected(m) => {
                    set_final(&tx, id, "failed", &m, &now)?;
                    tx.execute(
                        "UPDATE channels SET needs_reconnect = 1 \
                         WHERE id = (SELECT channel_id FROM posts WHERE id = ?1)",
                        params![id],
                    )?;
                    fail_rest_of_thread(&tx, id, &Msg::ThreadEarlierFailed.to_string(), &now)?;
                    ("disconnected", Some(m))
                }
                Outcome::Retry(m) if attempt < max => {
                    tx.execute(
                        "UPDATE posts SET status = 'scheduled', retry_at = ?2, error = ?3, \
                         updated_at = ?4 WHERE id = ?1",
                        params![
                            id,
                            ts(now_t + backoff),
                            Msg::AttemptFailedWillRetry {
                                attempt,
                                max,
                                detail: (&m).into(),
                            }
                            .to_string(),
                            now
                        ],
                    )?;
                    ("retry", Some(m))
                }
                Outcome::Retry(m) => {
                    let msg = Msg::GaveUp {
                        detail: m.into(),
                        count: attempt,
                    }
                    .to_string();
                    set_final(&tx, id, "failed", &msg, &now)?;
                    fail_rest_of_thread(&tx, id, &Msg::ThreadEarlierFailed.to_string(), &now)?;
                    ("failed", Some(msg))
                }
                Outcome::NeedsReview(m) => {
                    set_final(&tx, id, "needs_review", &m, &now)?;
                    fail_rest_of_thread(
                        &tx,
                        id,
                        &Msg::ThreadEarlierNeedsReview.to_string(),
                        &now,
                    )?;
                    ("needs_review", Some(m))
                }
            };
            let updated = tx.execute(
                "UPDATE jobs SET finished_at = ?3, outcome = ?4, message = ?5 \
                 WHERE post_id = ?1 AND attempt = ?2 AND finished_at IS NULL",
                params![id, attempt, now, job_outcome, msg],
            )?;
            if updated == 0 {
                // The end of a pending post: its publish row is closed.
                tx.execute(
                    "INSERT INTO jobs (post_id, attempt, started_at, finished_at, outcome, message) \
                     VALUES (?1, ?2, ?3, ?3, ?4, ?5)",
                    params![id, attempt, now, job_outcome, msg],
                )?;
            }
            tx.commit()?;
            Ok(())
        });
        if let Err(e) = saved {
            // The post stays `publishing` under this claim, so it is never
            // claimed and sent again. The result is kept and saved at the
            // next turns; if this program stops first, the claim goes stale
            // and the post goes to review ("check the account").
            tracing::error!(
                "post {id}: its result ({}) was NOT saved: {e}. It is not sent again; \
                 saving it is tried again at the next turns.",
                outcome_word(&outcome)
            );
            if e.is_busy() {
                self.inner
                    .unsaved_results
                    .lock()
                    .unwrap()
                    .push(UnsavedResult {
                        id: id.to_string(),
                        attempt,
                        outcome,
                    });
            }
            return Err(e);
        }
        if let Some(what) = lost {
            tracing::warn!(
                "post {id}: the claim was taken over while it was being sent ({what}); not recorded"
            );
            self.changed();
            return Ok(());
        }
        self.changed();
        self.inner.notify.notify_one();
        if let Some(e) = event {
            self.post_event(id, e);
        }
        Ok(())
    }
}

/// One word for an outcome, for the job log.
fn outcome_word(o: &Outcome) -> &'static str {
    match o {
        Outcome::Published(_) => "published",
        Outcome::HandedOff(_) => "handed off",
        Outcome::Pending(..) => "accepted, processing",
        Outcome::Failed(_) | Outcome::Disconnected(_) => "failed",
        Outcome::Retry(_) => "retry",
        Outcome::NeedsReview(_) => "needs review",
        Outcome::Late => "late",
    }
}

/// A refresh that failed before anything was sent.
fn refresh_failure(e: ProviderError) -> Outcome {
    match e {
        ProviderError::Retryable(m) => Outcome::Retry(m),
        e => Outcome::Disconnected(
            Msg::SignInNotRenewedBecause {
                detail: e.to_string().into(),
            }
            .into(),
        ),
    }
}

struct Prepared {
    channel_id: String,
    channel_name: String,
    secrets: Secrets,
    post: OutgoingPost,
    reply: Option<ReplyTo>,
}

enum CallError {
    Timeout,
    Panic,
    Provider(ProviderError),
}

fn set_final(c: &Connection, id: &str, status: &str, msg: &str, now: &str) -> Result<()> {
    c.execute(
        "UPDATE posts SET status = ?2, error = ?3, retry_at = NULL, pending_data = NULL, \
         pending_next_at = NULL, updated_at = ?4 WHERE id = ?1",
        params![id, status, msg, now],
    )?;
    Ok(())
}

fn fail_rest_of_thread(c: &Connection, id: &str, msg: &str, now: &str) -> Result<()> {
    for d in descendants(c, id)? {
        c.execute(
            "UPDATE posts SET status = 'failed', error = ?2, updated_at = ?3 \
             WHERE id = ?1 AND status IN ('scheduled', 'draft')",
            params![d, msg, now],
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;
