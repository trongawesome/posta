//! Posts that are partly or wholly on the platform already, and can still be
//! changed: one being uploaded in pieces ([`Provider::upload_progress`]), and
//! one the platform holds until its time ([`Provider::manages_held`]).
//!
//! Every step here holds the post's claim (`posts.claim_owner`), as a send
//! does, so an edit, a check and an upload never cross, also between two
//! programs on one folder.

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::Posta;
use crate::automation::WebhookEvent;
use crate::confirm::HeldBy;
use crate::db::ts;
use crate::error::{Error, Result};
use crate::messages::Msg;
use crate::providers::{Abandoned, HeldResult, HeldState, ProviderError, Release};
use crate::scheduler::{CLAIM_STALE, Outcome};
use crate::types::{Post, PostStatus, SendFrom};

/// How long an edit waits for a piece that is being sent.
const STOP_WAIT: Duration = Duration::from_secs(90);
/// A request to stop older than this is from a program that stopped.
const STOP_STALE_SECS: i64 = 120;

/// A claim on a post, given back when dropped. An upload that was claimed
/// goes on then.
pub(crate) struct Held {
    posta: Posta,
    id: String,
    settled: bool,
    _heartbeat: crate::scheduler::ClaimHeartbeat,
}

impl Held {
    /// The update that saved the result gave the claim back too. From then
    /// on the post may be claimed again, also by this program, so dropping
    /// this must not touch it.
    pub(crate) fn settled(mut self) {
        self.settled = true;
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let now = ts(self.posta.now());
        let what = format!("post {}: the end of its claim", self.id);
        let _ = self.posta.db_record(&what, |c| {
            c.execute(
                "UPDATE posts SET claim_owner = NULL, claimed_at = NULL, stop_requested = 0, \
                 pending_next_at = CASE WHEN status = 'publishing' AND pending_data IS NOT NULL \
                   THEN ?3 ELSE pending_next_at END \
                 WHERE id = ?1 AND claim_owner = ?2",
                params![self.id, self.posta.inner.owner, now],
            )?;
            Ok(())
        });
        self.posta.inner.notify.notify_one();
    }
}

/// A stopped upload: nothing of it is on the platform. The post stays
/// `publishing` under this claim until the edit is saved, so nobody sends it
/// in between.
pub(crate) struct Stopped(Held);

impl Stopped {
    /// The row's part of an edit: an ordinary scheduled post again. Gives
    /// the claim back.
    pub(crate) fn save(&self, c: &Connection, now: &str) -> Result<()> {
        c.execute(
            "UPDATE posts SET status = 'scheduled', send_from = 'this_computer', \
             handoff_at = NULL, attempts = 0, error = NULL, retry_at = NULL, \
             pending_data = NULL, pending_next_at = NULL, upload_sent = NULL, \
             upload_total = NULL, stop_requested = 0, claim_owner = NULL, \
             claimed_at = NULL, updated_at = ?2 WHERE id = ?1",
            params![self.0.id, now],
        )?;
        c.execute(
            "UPDATE jobs SET finished_at = ?2, outcome = 'stopped' \
             WHERE post_id = ?1 AND finished_at IS NULL",
            params![self.0.id, now],
        )?;
        Ok(())
    }
    pub(crate) fn settled(self) {
        self.0.settled();
    }
}

/// How an upload that was to be stopped ended.
pub(crate) enum StopResult {
    Stopped(Stopped),
    /// It was done first: the post is held, or an ordinary scheduled one.
    Ended(Box<Post>),
}

/// The wait before asking again about a post whose time came: while the
/// platform is publishing it, and when it couldn't be asked.
const HELD_SOON: chrono::Duration = chrono::Duration::minutes(1);
const HELD_RETRY: chrono::Duration = chrono::Duration::minutes(5);

/// `posts` rows the platform holds.
pub(crate) const HELD: &str = "status = 'scheduled' AND handed_off = 1";

/// `posts` rows being uploaded in pieces.
const UPLOADING: &str =
    "status = 'publishing' AND pending_data IS NOT NULL AND upload_total IS NOT NULL";

/// A held post's edit, done on the platform and not saved here yet. The post
/// stays claimed until [`HeldEdit::settled`].
pub(crate) struct HeldEdit {
    what: Edited,
    claim: Held,
}

enum Edited {
    /// Changed there; it is still held.
    Changed(Release),
    /// Made public there.
    PublishedNow(Release),
    /// Removed there: it is an ordinary scheduled post or draft again.
    TakenBack,
}

impl HeldEdit {
    /// The platform still has the post.
    pub(crate) fn stays(&self) -> bool {
        !matches!(self.what, Edited::TakenBack)
    }
    pub(crate) fn published(&self) -> bool {
        matches!(self.what, Edited::PublishedNow(_))
    }
    /// The row's part of the edit. Gives the claim back.
    pub(crate) fn save(&self, c: &Connection, id: &str, now: &str) -> Result<()> {
        let release = match &self.what {
            Edited::Changed(r) | Edited::PublishedNow(r) => Some(r),
            Edited::TakenBack => None,
        };
        c.execute(
            "UPDATE posts SET handed_off = ?2, release_id = ?3, release_url = ?4, \
             release_meta = ?5, held_next_at = NULL, error = NULL, attempts = 0, \
             claim_owner = NULL, claimed_at = NULL WHERE id = ?1",
            params![
                id,
                release.is_some(),
                release.map(|r| &r.id),
                release.map(|r| &r.url),
                release.map(|r| r.meta.to_string()),
            ],
        )?;
        if self.published() {
            c.execute(
                "UPDATE posts SET status = 'published', published_at = ?2 WHERE id = ?1",
                params![id, now],
            )?;
        }
        Ok(())
    }
    pub(crate) fn settled(self) {
        self.claim.settled();
    }
}

impl Posta {
    /// Which platform holds this scheduled post, and whether deleting it here
    /// deletes it there.
    pub async fn held_by(&self, id: &str) -> Result<HeldBy> {
        let post = self.get_post(id).await?;
        // Not `is_handed_off`: a post at the relay is Posta's to stop.
        let held = self.db(|c| {
            Ok(c.query_row(
                &format!("SELECT COUNT(*) FROM posts WHERE id = ?1 AND {HELD}"),
                params![id],
                |r| r.get::<_, i64>(0),
            )?)
        })?;
        if held == 0 {
            return Ok(HeldBy::Nobody);
        }
        let ch = self.get_channel(&post.channel_id).await?;
        Ok(match self.provider(&ch.provider) {
            Ok(p) if p.manages_held() => HeldBy::PlatformCancels(p.info().name),
            Ok(p) => HeldBy::PlatformKeeps(p.info().name),
            Err(_) => HeldBy::PlatformKeeps(ch.provider),
        })
    }

    /// Posta uploads this scheduled post ahead of its time, and the platform
    /// then holds it.
    pub async fn uploads_ahead(&self, post: &Post) -> Result<bool> {
        Ok(post.status == PostStatus::Scheduled
            && post.send_from == SendFrom::Platform
            && self.holds_for_us(post).await?)
    }

    /// How many of a channel's posts its platform holds, or may have already
    /// from an upload that isn't settled. They go out even when the channel
    /// is removed from Posta.
    pub async fn held_count(&self, channel_id: &str) -> Result<usize> {
        let (held, uploads): (usize, Vec<String>) = self.db(|c| {
            let held = c.query_row(
                &format!("SELECT COUNT(*) FROM posts WHERE channel_id = ?1 AND {HELD}"),
                params![channel_id],
                |r| r.get(0),
            )?;
            let mut st = c.prepare(&format!(
                "SELECT pending_data FROM posts WHERE channel_id = ?1 AND {UPLOADING}"
            ))?;
            let rows = st.query_map(params![channel_id], |r| r.get(0))?;
            Ok((held, rows.collect::<rusqlite::Result<_>>()?))
        })?;
        if uploads.is_empty() {
            return Ok(held);
        }
        let ch = self.get_channel(channel_id).await?;
        let Some(p) = self.inner.registry.get(&ch.provider) else {
            return Ok(held);
        };
        let may_exist = |data: &&String| {
            serde_json::from_str(data)
                .ok()
                .and_then(|d| p.upload_progress(&d))
                .is_some_and(|u| u.may_exist)
        };
        Ok(held + uploads.iter().filter(may_exist).count())
    }

    /// Whether this post's platform lets Posta change what it holds.
    pub(crate) async fn holds_for_us(&self, post: &Post) -> Result<bool> {
        let ch = self.get_channel(&post.channel_id).await?;
        Ok(self
            .inner
            .registry
            .get(&ch.provider)
            .is_some_and(|p| p.manages_held()))
    }

    /// Makes `new` of the held `post` on the platform: changed there, or
    /// removed when the platform can't hold the new version.
    pub(crate) async fn edit_held(&self, post: &Post, new: Post) -> Result<HeldEdit> {
        let claim = self.claim_held_post(&post.id).await?;
        let (id, now) = (post.id.as_str(), self.now());
        let ch = self.get_channel(&post.channel_id).await?;
        let provider = self.provider(&ch.provider)?;
        let platform = provider.info().name;
        let files = |p: &Post| p.media.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let can_hold = provider
            .platform_scheduling_for(&new.settings)
            .zip(new.publish_at)
            .is_some_and(|(ps, at)| at - now <= chrono::Duration::minutes(ps.max_lead_minutes));
        if new.status != PostStatus::Scheduled
            || files(post) != files(&new)
            || !can_hold
            || !provider.can_change_held(&post.settings, &new.settings)
        {
            self.cancel_there(post, &platform).await?;
            return Ok(HeldEdit {
                what: Edited::TakenBack,
                claim,
            });
        }
        let at = new.publish_at.filter(|t| *t > now);
        let was = self.outgoing(post.clone(), provider.as_ref(), true).await;
        let out = self.outgoing(new, provider.as_ref(), true).await;
        let (was, out) = match (was, out) {
            (Ok(was), Ok(out)) => (was, out),
            (Err(o), _) | (_, Err(o)) => {
                let detail = o.message().unwrap_or_default().into();
                return Err(Msg::HeldChangeFailed { platform, detail }.into());
            }
        };
        let release = self.held_release(id)?;
        let r = self
            .with_sign_in(&provider, &ch.id, |ctx, s| {
                let (p, c) = (provider.clone(), ctx.with_post_id(id));
                let (release, was, out) = (release.clone(), was.clone(), out.clone());
                async move { p.change_held(&c, &s, &release, &was, &out, at).await }
            })
            .await;
        let what = match self.held_result(id, &platform, r)? {
            r if at.is_none() => Edited::PublishedNow(r),
            r => Edited::Changed(r),
        };
        Ok(HeldEdit { what, claim })
    }

    /// Removes the held post from the platform, before it is deleted here.
    pub(crate) async fn cancel_held_post(&self, post: &Post) -> Result<()> {
        let _claim = self.claim_held_post(&post.id).await?;
        let ch = self.get_channel(&post.channel_id).await?;
        let platform = self.provider(&ch.provider)?.info().name;
        self.cancel_there(post, &platform).await
    }

    async fn claim_held_post(&self, id: &str) -> Result<Held> {
        if let Some(claim) = self.claim_held(id, HELD, STOP_WAIT).await? {
            return Ok(claim);
        }
        Err(match self.get_post(id).await?.status {
            PostStatus::Published => Msg::AlreadyPublic.into(),
            _ => Msg::PostBeingSent.into(),
        })
    }

    async fn cancel_there(&self, post: &Post, platform: &str) -> Result<()> {
        let ch = self.get_channel(&post.channel_id).await?;
        let provider = self.provider(&ch.provider)?;
        let release = self.held_release(&post.id)?;
        let r = self
            .with_sign_in(&provider, &ch.id, |ctx, s| {
                let (p, c) = (provider.clone(), ctx.with_post_id(&post.id));
                let release = release.clone();
                async move { p.cancel_held(&c, &s, &release).await }
            })
            .await;
        self.held_result(&post.id, platform, r).map(drop)
    }

    fn held_release(&self, id: &str) -> Result<Release> {
        Ok(self.release_of(id)?.unwrap_or_else(|| Release {
            id: String::new(),
            url: String::new(),
            meta: Value::Null,
        }))
    }

    /// The release when the platform did what was asked. Otherwise the error
    /// to show; a post that was public already is recorded as sent.
    fn held_result(&self, id: &str, platform: &str, r: Result<HeldResult>) -> Result<Release> {
        let platform = platform.to_string();
        match r {
            Ok(HeldResult::Done(r)) => Ok(r),
            Ok(HeldResult::AlreadyPublic(r)) => {
                self.record_went_out(id, &r, None)?;
                Err(Msg::AlreadyPublic.into())
            }
            Err(Error::Provider(ProviderError::Unknown(_))) => {
                Err(Msg::HeldChangeUnclear { platform }.into())
            }
            Err(e) => Err(Msg::HeldChangeFailed {
                platform,
                detail: e.to_string().into(),
            }
            .into()),
        }
    }

    /// A held post's time came: asks the platform what became of it.
    pub(crate) async fn check_held(&self, id: &str) -> Result<()> {
        // Another program may be asking, or an edit is being made.
        let Some(claim) = self.claim_held(id, HELD, Duration::ZERO).await? else {
            return Ok(());
        };
        let post = self.get_post(id).await?;
        let now = self.now();
        if post.publish_at.is_none_or(|t| t > now) {
            return Ok(()); // moved in the meantime
        }
        let ch = self.get_channel(&post.channel_id).await?;
        let provider = self.provider(&ch.provider)?;
        let platform = provider.info().name;
        let release = self.held_release(id)?;
        let state = self
            .with_sign_in(&provider, &ch.id, |ctx, s| {
                let (p, c) = (provider.clone(), ctx.with_post_id(id));
                let release = release.clone();
                async move { p.held_state(&c, &s, &release).await }
            })
            .await;
        let ask_again = |at: DateTime<Utc>| {
            self.db(|c| {
                c.execute(
                    &format!("UPDATE posts SET held_next_at = ?2 WHERE id = ?1 AND {HELD}"),
                    params![id, ts(at)],
                )?;
                Ok(())
            })
        };
        match state {
            Ok(HeldState::Public { release, at }) => self.record_went_out(id, &release, at)?,
            Ok(HeldState::Held(at)) if at > now => {
                self.db(|c| {
                    c.execute(
                        &format!(
                            "UPDATE posts SET publish_at = ?2, held_next_at = NULL, \
                             updated_at = ?3 WHERE id = ?1 AND {HELD}"
                        ),
                        params![id, ts(at), ts(now)],
                    )?;
                    Ok(())
                })?;
                self.changed();
            }
            Ok(HeldState::Held(_)) => ask_again(now + HELD_SOON)?,
            Ok(HeldState::Unscheduled) => self.record_not_out(
                id,
                PostStatus::NeedsReview,
                &Msg::HeldUnscheduled { platform }.to_string(),
            )?,
            Ok(HeldState::Gone) => self.record_not_out(
                id,
                PostStatus::Failed,
                &Msg::HeldGone { platform }.to_string(),
            )?,
            Ok(HeldState::Rejected(m)) => self.record_not_out(id, PostStatus::Failed, &m)?,
            Err(e) => {
                tracing::warn!("post {id}: {platform} could not be asked about it: {e}");
                ask_again(now + HELD_RETRY)?;
            }
        }
        drop(claim);
        self.inner.notify.notify_one();
        Ok(())
    }

    /// A held post did not go out, with the reason. It is Posta's again.
    fn record_not_out(&self, id: &str, status: PostStatus, reason: &str) -> Result<()> {
        let now = ts(self.now());
        // A video that is still there keeps its link, to open it.
        let keep = status == PostStatus::NeedsReview;
        let n = self.db_record(&format!("post {id}: it did not go out"), |c| {
            Ok(c.execute(
                &format!(
                    "UPDATE posts SET status = ?2, error = ?3, handed_off = 0, \
                     send_from = 'this_computer', handoff_at = NULL, held_next_at = NULL, \
                     release_id = CASE WHEN ?4 THEN release_id END, \
                     release_url = CASE WHEN ?4 THEN release_url END, \
                     release_meta = CASE WHEN ?4 THEN release_meta END, \
                     updated_at = ?5 WHERE id = ?1 AND {HELD}"
                ),
                params![id, status.as_str(), reason, keep, now],
            )?)
        })?;
        if n == 1 {
            self.changed();
            self.post_event(
                id,
                if keep {
                    WebhookEvent::PostNeedsAttention
                } else {
                    WebhookEvent::PostFailed
                },
            );
        }
        Ok(())
    }

    /// A held post is public on the platform: since `at`, or its own time
    /// when that has passed, or now. The caller holds the claim.
    pub(crate) fn record_went_out(
        &self,
        id: &str,
        r: &Release,
        at: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let now = ts(self.now());
        let moved = self.db_record(&format!("post {id}: it went out"), |c| {
            Ok(c.execute(
                &format!(
                    "UPDATE posts SET status = 'published', \
                     published_at = COALESCE(?2, MIN(publish_at, ?3), ?3), release_id = ?4, \
                     release_url = ?5, release_meta = ?6, error = NULL, held_next_at = NULL, \
                     updated_at = ?3 WHERE id = ?1 AND {HELD}"
                ),
                params![id, at.map(ts), now, r.id, r.url, r.meta.to_string()],
            )?)
        })?;
        if moved == 1 {
            self.changed();
            self.post_event(id, WebhookEvent::PostPublished);
        }
        Ok(())
    }

    /// Whether this post is being uploaded in pieces: `publishing`, but it
    /// can still be stopped.
    pub(crate) fn is_uploading(&self, id: &str) -> Result<bool> {
        self.db(|c| {
            Ok(c.query_row(
                &format!("SELECT 1 FROM posts WHERE id = ?1 AND {UPLOADING}"),
                params![id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
        })
    }

    /// Whether someone asked to stop this post's upload just now.
    pub(crate) fn stop_requested(&self, id: &str) -> bool {
        let since = self.stop_stale();
        self.db(|c| {
            Ok(c.query_row(
                "SELECT stop_requested > ?2 FROM posts WHERE id = ?1",
                params![id, since],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
        })
        .unwrap_or(false)
    }

    /// Stop requests made before this (unix seconds) no longer count.
    pub(crate) fn stop_stale(&self) -> i64 {
        self.now().timestamp() - STOP_STALE_SECS
    }

    /// Takes the claim of a post that matches `state`, once nobody else has
    /// it. `None` when `wait` passes, or the post no longer matches. An
    /// upload has no next turn while it is claimed, however long that is.
    pub(crate) async fn claim_held(
        &self,
        id: &str,
        state: &str,
        wait: Duration,
    ) -> Result<Option<Held>> {
        let until = tokio::time::Instant::now() + wait;
        loop {
            let now = self.now();
            let stale = ts(now - chrono::Duration::from_std(CLAIM_STALE).expect("small"));
            let (there, got) = self.db(|c| {
                let tx = crate::db::write_tx(c)?;
                let there = tx
                    .query_row(
                        &format!("SELECT 1 FROM posts WHERE id = ?1 AND {state}"),
                        params![id],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                let n = tx.execute(
                    &format!(
                        "UPDATE posts SET claim_owner = ?2, claimed_at = ?3, \
                         pending_next_at = NULL WHERE id = ?1 AND {state} AND (claim_owner IS NULL \
                           OR (claim_owner <> ?2 AND (claimed_at IS NULL OR claimed_at < ?4)))"
                    ),
                    params![id, self.inner.owner, ts(now), stale],
                )?;
                tx.commit()?;
                Ok((there, n == 1))
            })?;
            if got {
                return Ok(Some(Held {
                    posta: self.clone(),
                    id: id.to_string(),
                    settled: false,
                    _heartbeat: self.claim_heartbeat(id),
                }));
            }
            if !there || tokio::time::Instant::now() >= until {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Stops the upload of this post, so it can be changed or deleted. When
    /// it ends by itself first, the post is whatever that made it: public
    /// (refused), unclear or failed (refused: the person should see it
    /// first), or scheduled.
    pub(crate) async fn stop_upload(&self, id: &str) -> Result<StopResult> {
        let ask = |at: i64| {
            self.db(|c| {
                c.execute(
                    "UPDATE posts SET stop_requested = ?2 WHERE id = ?1 AND status = 'publishing'",
                    params![id, at],
                )?;
                Ok(())
            })
        };
        ask(self.now().timestamp())?;
        let Some(claim) = self.claim_held(id, UPLOADING, STOP_WAIT).await? else {
            if self.is_uploading(id)? {
                ask(0)?;
                return Err(Msg::PostBeingSent.into());
            }
            let post = self.get_post(id).await?;
            return match post.status {
                PostStatus::Scheduled => Ok(StopResult::Ended(Box::new(post))),
                PostStatus::Published => Err(Msg::AlreadyPublic.into()),
                _ => Err(Msg::UploadEnded.into()),
            };
        };
        match self.abandon(id).await {
            Ok(Abandoned::Nothing) => Ok(StopResult::Stopped(Stopped(claim))),
            Ok(Abandoned::AlreadyPublic(r)) => {
                self.finish(id, self.attempts_of(id)?, Outcome::Published(r))?;
                claim.settled();
                Err(Msg::AlreadyPublic.into())
            }
            // The upload goes on.
            Err(e) => Err(Msg::UploadNotStopped {
                detail: e.to_string().into(),
            }
            .into()),
        }
    }

    fn attempts_of(&self, id: &str) -> Result<i64> {
        self.db(|c| {
            Ok(c.query_row(
                "SELECT attempts FROM posts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?)
        })
    }

    /// Asks the provider to leave nothing of this upload behind. Before the
    /// last piece nothing can be there, so a failure to reach the platform
    /// doesn't matter.
    async fn abandon(&self, id: &str) -> Result<Abandoned> {
        let post = self.get_post(id).await?;
        let data: String = self.db(|c| {
            Ok(c.query_row(
                "SELECT pending_data FROM posts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?)
        })?;
        let data: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
        let ch = self.get_channel(&post.channel_id).await?;
        let provider = self.provider(&ch.provider)?;
        let r = self
            .with_sign_in(&provider, &ch.id, |ctx, s| {
                let (p, c, d) = (provider.clone(), ctx.with_post_id(id), data.clone());
                async move { p.abandon_upload(&c, &s, &d).await }
            })
            .await;
        match r {
            Err(e)
                if provider
                    .upload_progress(&data)
                    .is_some_and(|u| !u.may_exist) =>
            {
                tracing::info!("post {id}: its unfinished upload was left to expire: {e}");
                Ok(Abandoned::Nothing)
            }
            r => r,
        }
    }
}
