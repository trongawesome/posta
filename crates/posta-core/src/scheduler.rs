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
use crate::db::{self, ts};
use crate::error::{Error, Result};
use crate::providers::{MediaFile, OutgoingPost, Provider, ProviderError, Release, ReplyTo};
use crate::types::{LateAction, MediaRef, Post, PostStatus, SchedulerStatus};

const HEARTBEAT_KEY: &str = "scheduler_heartbeat";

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
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            retry_backoff: chrono::Duration::minutes(2),
            publish_timeout: Duration::from_secs(30 * 60),
            poll_interval: Duration::from_secs(15),
        }
    }
}

pub fn needs_review_message(channel: &str, detail: &str) -> String {
    format!(
        "This post was sent to {channel}, but Posta couldn't confirm it was published. \
         Check the account before posting again, to avoid a duplicate. ({detail})"
    )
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
                width: None,
                height: None,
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

/// A due candidate: (post id, provider, due time, late_ok).
type Candidate = (String, String, DateTime<Utc>, bool);

enum Outcome {
    Published(Release),
    Failed(String),
    Disconnected(String),
    Retry(String),
    NeedsReview(String),
}

impl Posta {
    // ------------------------------------------------------------ public API

    pub async fn scheduler_status(&self) -> Result<SchedulerStatus> {
        let now = self.now();
        let window = chrono::Duration::minutes(self.late_window_minutes().await?);
        let cands = self.candidates(None)?;
        let late_count = cands
            .iter()
            .filter(|(_, _, due, ok)| !ok && *due < now - window)
            .count();
        let next_post_at = cands
            .iter()
            .filter(|(_, _, due, ok)| *ok || *due >= now - window)
            .map(|c| c.2)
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
        for (id, _, due, ok) in self.candidates(None)? {
            if !ok && due < now - window {
                out.push(self.get_post(&id).await?);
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
        self.inner.notify.notify_one();
        self.get_post(id).await
    }

    /// Marks posts left in `publishing` by a previous run as `needs_review`.
    /// Called when the scheduler starts. Returns how many were found.
    pub async fn recover_interrupted(&self) -> Result<usize> {
        let now = ts(self.now());
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, ch.name FROM posts p JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.status = 'publishing'",
            )?;
            let rows: Vec<(String, String)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, name) in &rows {
                c.execute(
                    "UPDATE posts SET status = 'needs_review', error = ?2, updated_at = ?3 \
                     WHERE id = ?1",
                    params![
                        id,
                        needs_review_message(name, "Posta stopped while sending it"),
                        now
                    ],
                )?;
                c.execute(
                    "UPDATE jobs SET finished_at = ?2, outcome = 'needs_review', \
                     message = 'interrupted' WHERE post_id = ?1 AND finished_at IS NULL",
                    params![id, now],
                )?;
                fail_rest_of_thread(
                    c,
                    id,
                    "Not sent: an earlier post in this thread needs review",
                    &now,
                )?;
            }
            Ok(rows.len())
        })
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
        tokio::pin!(shutdown);
        let mut running: Vec<JoinHandle<()>> = Vec::new();
        loop {
            self.db(|c| db::set_setting(c, HEARTBEAT_KEY, &ts(Utc::now())))?;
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
                "SELECT MIN(COALESCE(retry_at, publish_at)) FROM posts WHERE status = 'scheduled'",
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

    /// Scheduled posts whose parent (if any) is published. With `now`, only
    /// those already due.
    fn candidates(&self, now: Option<DateTime<Utc>>) -> Result<Vec<Candidate>> {
        let limit = now.map(ts).unwrap_or_else(|| "9999".into());
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, ch.provider, COALESCE(p.retry_at, p.publish_at) AS due, p.late_ok \
                 FROM posts p \
                 JOIN channels ch ON ch.id = p.channel_id \
                 LEFT JOIN posts parent ON parent.id = p.parent_id \
                 WHERE p.status = 'scheduled' \
                   AND COALESCE(p.retry_at, p.publish_at) IS NOT NULL \
                   AND COALESCE(p.retry_at, p.publish_at) <= ?1 \
                   AND (p.parent_id IS NULL OR parent.status = 'published') \
                 ORDER BY due",
            )?;
            let rows = st.query_map(params![limit], |r| {
                let due: String = r.get(2)?;
                Ok((r.get(0)?, r.get(1)?, due, r.get(3)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (id, provider, due, ok): (String, String, String, bool) = row?;
                if let Ok(d) = DateTime::parse_from_rfc3339(&due) {
                    out.push((id, provider, d.with_timezone(&Utc), ok));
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

    /// Starts a task for every due post not already in flight.
    pub async fn dispatch_due(&self) -> Result<Vec<JoinHandle<()>>> {
        let now = self.now();
        let window = chrono::Duration::minutes(self.late_window_minutes().await?);
        let mut handles = Vec::new();
        for (id, provider, due, late_ok) in self.candidates(Some(now))? {
            if !late_ok && due < now - window {
                continue; // late: waits for resolve_late
            }
            if !self.inner.in_flight.lock().unwrap().insert(id.clone()) {
                continue;
            }
            let this = self.clone();
            handles.push(tokio::spawn(async move {
                if let Err(e) = this.process(&id, &provider).await {
                    tracing::error!("scheduler: post {id}: {e}");
                }
                this.inner.in_flight.lock().unwrap().remove(&id);
            }));
        }
        Ok(handles)
    }

    async fn process(&self, id: &str, provider_id: &str) -> Result<()> {
        let provider = self.inner.registry.get(provider_id);
        let limit = provider.as_ref().map(|p| p.max_concurrent()).unwrap_or(1);
        let sem = self.semaphore(provider_id, limit);
        let _permit = sem.acquire_owned().await.expect("semaphore open");

        // Claim. Only one claimer wins, even across processes.
        let now = ts(self.now());
        let claimed = self.db(|c| {
            Ok(c.execute(
                "UPDATE posts SET status = 'publishing', attempts = attempts + 1, updated_at = ?2 \
                 WHERE id = ?1 AND status = 'scheduled'",
                params![id, now],
            )?)
        })?;
        if claimed == 0 {
            return Ok(());
        }
        let attempt: i64 = self.db(|c| {
            let a = c.query_row(
                "SELECT attempts FROM posts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?;
            c.execute(
                "INSERT INTO jobs (post_id, attempt, started_at) VALUES (?1, ?2, ?3)",
                params![id, a, now],
            )?;
            Ok(a)
        })?;

        let outcome = self.attempt(id, provider).await;
        self.finish(id, attempt, outcome)
    }

    /// Everything between claim and result. Never returns Err: every failure
    /// is an outcome.
    async fn attempt(&self, id: &str, provider: Option<Arc<dyn Provider>>) -> Outcome {
        let Some(provider) = provider else {
            return Outcome::Failed(
                "this channel's platform is not available in this build".into(),
            );
        };
        let prepared = match self.prepare(id).await {
            Ok(p) => p,
            Err(o) => return o,
        };
        let Prepared {
            channel_id,
            channel_name,
            mut secrets,
            post,
            reply,
        } = prepared;

        let mut refreshed = false;
        loop {
            let result = self
                .call(
                    provider.clone(),
                    secrets.clone(),
                    post.clone(),
                    reply.clone(),
                )
                .await;
            return match result {
                Ok(release) => Outcome::Published(release),
                Err(CallError::Timeout) => Outcome::NeedsReview(needs_review_message(
                    &channel_name,
                    "the platform did not answer in time",
                )),
                Err(CallError::Panic) => Outcome::NeedsReview(needs_review_message(
                    &channel_name,
                    "internal error while sending",
                )),
                Err(CallError::Provider(e)) => match e {
                    ProviderError::RefreshToken if !refreshed => {
                        refreshed = true;
                        match provider.refresh(&secrets).await {
                            Ok(new) => {
                                if let Err(e) = self.inner.secrets.set(&channel_id, &new) {
                                    return Outcome::Retry(format!(
                                        "could not save the new sign-in: {e}"
                                    ));
                                }
                                secrets = new;
                                continue;
                            }
                            Err(ProviderError::Retryable(m)) => Outcome::Retry(m),
                            Err(e) => Outcome::Disconnected(format!(
                                "The sign-in expired and could not be renewed; reconnect the channel ({e})"
                            )),
                        }
                    }
                    ProviderError::RefreshToken => Outcome::Disconnected(
                        "The sign-in expired and could not be renewed; reconnect the channel"
                            .into(),
                    ),
                    ProviderError::BadBody(m) => Outcome::Failed(m),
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
        secrets: crate::providers::Secrets,
        post: OutgoingPost,
        reply: Option<ReplyTo>,
    ) -> std::result::Result<Release, CallError> {
        let task = tokio::spawn(async move {
            match reply {
                None => provider.publish(&secrets, &post).await,
                Some(r) => provider.comment(&secrets, &post, &r).await,
            }
        });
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
    async fn prepare(&self, id: &str) -> std::result::Result<Prepared, Outcome> {
        let retry = |e: Error| Outcome::Retry(format!("could not prepare the post: {e}"));
        let post = self.get_post(id).await.map_err(retry)?;
        let channel = self.get_channel(&post.channel_id).await.map_err(retry)?;
        if channel.disabled {
            return Err(Outcome::Failed("The channel is disabled".into()));
        }
        if channel.needs_reconnect {
            return Err(Outcome::Failed(
                "The channel needs to be reconnected before it can post".into(),
            ));
        }
        let secrets = match self.inner.secrets.get(&channel.id) {
            Ok(Some(s)) => s,
            Ok(None) => {
                return Err(Outcome::Disconnected(
                    "The channel's sign-in is missing; reconnect it".into(),
                ));
            }
            Err(e) => return Err(Outcome::Retry(format!("could not read the sign-in: {e}"))),
        };
        let mut media = Vec::new();
        for m in &post.media {
            if !std::path::Path::new(&m.path).exists() {
                return Err(Outcome::Failed(format!(
                    "A media file of this post is missing ({})",
                    m.path
                )));
            }
            let (width, height) = self
                .get_media(&m.id)
                .await
                .map(|x| (x.width, x.height))
                .unwrap_or((None, None));
            media.push(MediaFile {
                path: PathBuf::from(&m.path),
                mime: m.mime.clone(),
                alt: m.alt.clone(),
                width,
                height,
            });
        }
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
                        return Err(Outcome::Failed(
                            "The post this replies to has no platform address".into(),
                        ));
                    }
                }
            }
        };
        Ok(Prepared {
            channel_id: channel.id,
            channel_name: channel.name,
            secrets,
            post: OutgoingPost {
                post_id: post.id,
                content: post.content,
                media,
                settings: post.settings,
            },
            reply,
        })
    }

    fn release_of(&self, id: &str) -> Result<Option<Release>> {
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

    fn finish(&self, id: &str, attempt: i64, outcome: Outcome) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let max = self.inner.config.max_attempts as i64;
        let backoff = self.inner.config.retry_backoff;
        self.db(|c| {
            let tx = c.unchecked_transaction()?;
            let (job_outcome, msg): (&str, Option<String>) = match outcome {
                Outcome::Published(r) => {
                    tx.execute(
                        "UPDATE posts SET status = 'published', published_at = ?2, release_id = ?3, \
                         release_url = ?4, release_meta = ?5, error = NULL, retry_at = NULL, \
                         updated_at = ?2 WHERE id = ?1",
                        params![id, now, r.id, r.url, r.meta.to_string()],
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
                Outcome::Failed(m) => {
                    set_final(&tx, id, "failed", &m, &now)?;
                    fail_rest_of_thread(&tx, id, "Not sent: an earlier post in this thread failed", &now)?;
                    ("failed", Some(m))
                }
                Outcome::Disconnected(m) => {
                    set_final(&tx, id, "failed", &m, &now)?;
                    tx.execute(
                        "UPDATE channels SET needs_reconnect = 1 \
                         WHERE id = (SELECT channel_id FROM posts WHERE id = ?1)",
                        params![id],
                    )?;
                    fail_rest_of_thread(&tx, id, "Not sent: an earlier post in this thread failed", &now)?;
                    ("disconnected", Some(m))
                }
                Outcome::Retry(m) if attempt < max => {
                    tx.execute(
                        "UPDATE posts SET status = 'scheduled', retry_at = ?2, error = ?3, \
                         updated_at = ?4 WHERE id = ?1",
                        params![
                            id,
                            ts(now_t + backoff),
                            format!("Attempt {attempt} of {max} failed, will retry: {m}"),
                            now
                        ],
                    )?;
                    ("retry", Some(m))
                }
                Outcome::Retry(m) => {
                    let msg = format!("{m} (gave up after {attempt} attempts)");
                    set_final(&tx, id, "failed", &msg, &now)?;
                    fail_rest_of_thread(&tx, id, "Not sent: an earlier post in this thread failed", &now)?;
                    ("failed", Some(msg))
                }
                Outcome::NeedsReview(m) => {
                    set_final(&tx, id, "needs_review", &m, &now)?;
                    fail_rest_of_thread(
                        &tx,
                        id,
                        "Not sent: an earlier post in this thread needs review",
                        &now,
                    )?;
                    ("needs_review", Some(m))
                }
            };
            tx.execute(
                "UPDATE jobs SET finished_at = ?3, outcome = ?4, message = ?5 \
                 WHERE post_id = ?1 AND attempt = ?2 AND finished_at IS NULL",
                params![id, attempt, now, job_outcome, msg],
            )?;
            tx.commit()?;
            Ok(())
        })?;
        self.inner.notify.notify_one();
        Ok(())
    }
}

struct Prepared {
    channel_id: String,
    channel_name: String,
    secrets: crate::providers::Secrets,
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
        "UPDATE posts SET status = ?2, error = ?3, retry_at = NULL, updated_at = ?4 WHERE id = ?1",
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
