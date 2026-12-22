//! Posts that are partly or wholly on the platform already, and can still be
//! changed: one being uploaded in pieces ([`Provider::upload_progress`]).
//!
//! Every step here holds the post's claim (`posts.claim_owner`), as a send
//! does, so an edit, a check and an upload never cross, also between two
//! programs on one folder.

use std::time::Duration;

use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::Posta;
use crate::db::ts;
use crate::error::Result;
use crate::messages::Msg;
use crate::providers::Abandoned;
use crate::scheduler::{CLAIM_STALE, Outcome};

/// How long an edit waits for a piece that is being sent.
const STOP_WAIT: Duration = Duration::from_secs(90);
/// A request to stop older than this is from a program that stopped.
const STOP_STALE_SECS: i64 = 120;

/// A claim on a post, given back when dropped.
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
        let _ = self.posta.db(|c| {
            c.execute(
                "UPDATE posts SET claim_owner = NULL, claimed_at = NULL \
                 WHERE id = ?1 AND claim_owner = ?2",
                params![self.id, self.posta.inner.owner],
            )?;
            Ok(())
        });
    }
}

impl Posta {
    /// Whether this post is being uploaded in pieces: `publishing`, but it
    /// can still be stopped.
    pub(crate) fn is_uploading(&self, id: &str) -> Result<bool> {
        self.db(|c| {
            Ok(c.query_row(
                "SELECT 1 FROM posts WHERE id = ?1 AND status = 'publishing' \
                 AND pending_data IS NOT NULL AND upload_total IS NOT NULL",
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
    /// it. `None` when `wait` passes, or the post no longer matches.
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
                        "UPDATE posts SET claim_owner = ?2, claimed_at = ?3 \
                         WHERE id = ?1 AND {state} AND (claim_owner IS NULL \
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

    /// Stops the upload of this post, so it can be changed or deleted. The
    /// caller reads the post again: it is `scheduled` with nothing of it on
    /// the platform, or the upload ended first and the post is whatever that
    /// made it.
    pub(crate) async fn stop_upload(&self, id: &str) -> Result<()> {
        const UPLOADING: &str =
            "status = 'publishing' AND pending_data IS NOT NULL AND upload_total IS NOT NULL";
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
            return Ok(()); // it ended by itself
        };
        match self.abandon(id).await {
            Ok(Abandoned::Nothing) => {
                self.db_record(&format!("post {id}: its upload was stopped"), |c| {
                    c.execute(
                        "UPDATE posts SET status = 'scheduled', send_from = 'this_computer', \
                         handoff_at = NULL, attempts = 0, error = NULL, retry_at = NULL, \
                         pending_data = NULL, pending_next_at = NULL, upload_sent = NULL, \
                         upload_total = NULL, stop_requested = 0, claim_owner = NULL, \
                         claimed_at = NULL, updated_at = ?2 WHERE id = ?1",
                        params![id, ts(self.now())],
                    )?;
                    c.execute(
                        "UPDATE jobs SET finished_at = ?2, outcome = 'stopped' \
                         WHERE post_id = ?1 AND finished_at IS NULL",
                        params![id, ts(self.now())],
                    )?;
                    Ok(())
                })?;
                claim.settled();
                self.changed();
                Ok(())
            }
            Ok(Abandoned::AlreadyPublic(r)) => {
                self.finish(id, self.attempts_of(id)?, Outcome::Published(r))?;
                claim.settled();
                Err(Msg::AlreadyPublic.into())
            }
            Err(e) => {
                self.db(|c| {
                    c.execute(
                        "UPDATE posts SET stop_requested = 0, pending_next_at = ?2, \
                         claim_owner = NULL, claimed_at = NULL \
                         WHERE id = ?1 AND status = 'publishing'",
                        params![id, ts(self.now())],
                    )?;
                    Ok(())
                })?;
                claim.settled();
                self.inner.notify.notify_one();
                Err(Msg::UploadNotStopped {
                    detail: e.to_string().into(),
                }
                .into())
            }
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
