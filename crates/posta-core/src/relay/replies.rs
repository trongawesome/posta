//! Comment replies at the relay (`docs/CONTRACT.md`, "Comment replies at
//! the relay (0.24)"): a channel's keyword replies answered by the relay,
//! also while this computer is off, when the person turns it on.
//!
//! Exactly one side answers a channel at a time. `reply_relay.answerer`:
//!
//! - `desktop`: this computer's loop (`comment_replies.rs`) checks and
//!   sends. Its check claim, its record transaction and its send claim all
//!   require this, in the same write transactions.
//! - `handing`: a hold was sent and not confirmed. Nobody here checks or
//!   sends; the hold is sent again (same generation) until the relay says
//!   `held` (then `relay`) or refuses (then `desktop`).
//! - `relay`: the relay answers. Rule changes and new sign-ins are pushed
//!   (`/v1/replies/update`); results come home at every sync.
//!
//! The hand-over is a compare-and-set from `desktop` that is refused while
//! a reply of the channel is being sent, in one write transaction, so a
//! send claimed here finishes first and a send not yet claimed is never
//! claimed. Going back, only the relay's answer to `/v1/replies/take` (the
//! seen comments and every reply it knows) returns the channel to
//! `desktop`; the relay deletes the sign-in and rules at once and keeps
//! nothing once the desktop acknowledges. A comment is answered at most
//! once across both: its reply has one row here (`comment_id` unique) and
//! one key there, and each side's claim is recorded before it sends.
//!
//! Lock order as in `sync.rs`: the relay lock around every hold, update
//! and take.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::comment_replies::{MAX_COMMENT_AGE_HOURS, MAX_REPLIES_PER_DAY, MAX_REPLIES_PER_HOUR};
use crate::db::{ts, write_tx};
use crate::messages::Msg;
use crate::{Error, Posta, Result};

/// The relay version that answers comments.
pub const MIN_RELAY_VERSION: u32 = 5;

/// Seen comments handed over: older ones are never answered anyway
/// (72 hours, and a day to spare).
const SEEN_HANDED_HOURS: i64 = MAX_COMMENT_AGE_HOURS + 24;

/// Who answers each channel's comments (addition 0.24), and which replies
/// the relay reported (`via`).
pub(crate) const REPLY_RELAY_MIGRATION: &str = "CREATE TABLE IF NOT EXISTS reply_relay (
    channel_id TEXT PRIMARY KEY,
    wanted     INTEGER NOT NULL DEFAULT 0,
    answerer   TEXT NOT NULL DEFAULT 'desktop',
    gen        INTEGER NOT NULL DEFAULT 0,
    rules_hash TEXT,
    token_fp   TEXT,
    message    TEXT,
    synced_at  TEXT,
    updated_at TEXT NOT NULL
);
ALTER TABLE reply_jobs ADD COLUMN via TEXT;";

/// A channel's comment replies at the relay, as the fronts show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRelay {
    pub channel_id: String,
    /// The person turned "Also answer while this computer is off" on.
    pub wanted: bool,
    /// `desktop`, `handing` or `relay`: who answers now.
    pub answerer: String,
    /// The switch can be turned on (a relay is set up, new enough, and the
    /// platform is supported). When not, `reason` says why.
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_coded: Option<crate::messages::Coded>,
    /// The last problem handing over or taking back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_coded: Option<crate::messages::Coded>,
}

/// The `reply_relay` row.
struct Row {
    wanted: bool,
    answerer: String,
    generation: i64,
    rules_hash: Option<String>,
    token_fp: Option<String>,
    message: Option<String>,
}

fn row(c: &rusqlite::Connection, channel_id: &str) -> rusqlite::Result<Option<Row>> {
    c.query_row(
        "SELECT wanted, answerer, gen, rules_hash, token_fp, message FROM reply_relay \
         WHERE channel_id = ?1",
        params![channel_id],
        |r| {
            Ok(Row {
                wanted: r.get(0)?,
                answerer: r.get(1)?,
                generation: r.get(2)?,
                rules_hash: r.get(3)?,
                token_fp: r.get(4)?,
                message: r.get(5)?,
            })
        },
    )
    .optional()
}

fn sha(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The channel's rules as the relay reads them.
fn rules_json(rules: &[crate::ReplyRule]) -> Value {
    Value::Array(
        rules
            .iter()
            .map(|r| {
                json!({
                    "id": r.id,
                    "position": r.position,
                    "createdAt": ts(r.created_at),
                    "enabled": r.enabled,
                    "since": ts(r.since),
                    "keywords": r.keywords,
                    "reply": r.reply,
                })
            })
            .collect(),
    )
}

/// What a channel's watch needs from here.
struct Watch {
    watch: Value,
    token: String,
    token_expires_at: Option<String>,
    rules: Value,
    rules_hash: String,
    token_fp: String,
}

/// An answer that says to try again later (the relay is reachable).
enum Step {
    Done,
    Later(String),
}

impl Posta {
    /// Whether this channel's comment replies are answered by the relay.
    pub async fn reply_relay(&self, channel_id: &str) -> Result<ReplyRelay> {
        let ch = self.get_channel(channel_id).await?;
        let reason = self.reply_relay_unavailable(&ch);
        let r = self.db(|c| Ok(row(c, channel_id)?))?;
        let (wanted, answerer, message) = match r {
            Some(r) => (r.wanted, r.answerer, r.message),
            None => (false, "desktop".to_string(), None),
        };
        let message = message.or_else(|| match answerer.as_str() {
            "handing" => Some(Msg::RepliesRelayHanding.to_string()),
            "relay" if !wanted => Some(Msg::RepliesRelayTakingBack.to_string()),
            "relay" => Some(Msg::RepliesAtRelay.to_string()),
            _ => None,
        });
        Ok(ReplyRelay {
            channel_id: ch.id,
            wanted,
            answerer,
            available: reason.is_none(),
            reason_coded: crate::messages::recognise_opt(reason.as_deref()),
            reason,
            message_coded: crate::messages::recognise_opt(message.as_deref()),
            message,
        })
    }

    /// Why the relay can't answer this channel's comments, or `None`.
    fn reply_relay_unavailable(&self, ch: &crate::types::Channel) -> Option<String> {
        let Ok(p) = self.provider(&ch.provider) else {
            return Some(Msg::PlatformNotInThisBuild.to_string());
        };
        if p.comment_replies().is_none() {
            return Some(
                Msg::RepliesNotOnPlatform {
                    platform: p.info().name,
                }
                .to_string(),
            );
        }
        let secrets = self
            .inner
            .secrets
            .get(&ch.id)
            .ok()
            .flatten()
            .unwrap_or_default();
        if p.relay_watch(&secrets).is_none() {
            return Some(
                Msg::RepliesRelayNotOnPlatform {
                    platform: p.info().name,
                }
                .to_string(),
            );
        }
        if self.relay_endpoint().is_none() {
            return Some(Msg::RelayNotSetUp.to_string());
        }
        if self.relay_deployed_version() < MIN_RELAY_VERSION {
            return Some(Msg::RepliesRelayNeedsUpdate.to_string());
        }
        None
    }

    /// Turns "Also answer while this computer is off" on or off, and hands
    /// the channel over or takes it back now when the relay can be reached
    /// (otherwise at the next sync; the answer's `message` says so).
    pub async fn set_reply_relay(&self, channel_id: &str, on: bool) -> Result<ReplyRelay> {
        let ch = self.get_channel(channel_id).await?;
        if on {
            if let Some(r) = self.reply_relay_unavailable(&ch) {
                return Err(Error::Invalid(r));
            }
            let any_on = self
                .reply_rules(Some(channel_id))?
                .iter()
                .any(|r| r.enabled);
            if !any_on {
                return Err(Msg::RepliesRelayNeedsRule.into());
            }
        }
        let now = ts(self.now());
        self.db(|c| {
            let tx = write_tx(c)?;
            tx.execute(
                "INSERT INTO reply_relay (channel_id, wanted, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(channel_id) DO UPDATE SET wanted = ?2, message = NULL, updated_at = ?3",
                params![channel_id, on, now],
            )?;
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        {
            let _relay = self.relay_locks().await;
            if let Err(e) = self.relay_replies_settle(channel_id).await {
                tracing::info!("relay replies of {channel_id}: {e}");
            }
        }
        self.reply_relay(channel_id).await
    }

    /// Who answers this channel's comments (`desktop` when not recorded).
    pub(crate) fn reply_answerer(&self, channel_id: &str) -> Result<String> {
        Ok(self
            .db(|c| Ok(row(c, channel_id)?))?
            .map(|r| r.answerer)
            .unwrap_or_else(|| "desktop".into()))
    }

    /// Hands over, updates or takes back every channel as wanted (part of
    /// a sync).
    pub(crate) async fn relay_sync_replies(&self) -> Result<()> {
        let channels: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT channel_id FROM reply_relay WHERE wanted = 1 OR answerer <> 'desktop'",
            )?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(v)
        })?;
        for ch in channels {
            let _relay = self.relay_locks().await;
            if let Err(e) = self.relay_replies_settle(&ch).await {
                tracing::info!("relay replies of {ch}: {e}");
            }
        }
        Ok(())
    }

    /// One step for a channel toward what is wanted; the caller holds the
    /// relay lock. `Err` when the relay could not be reached or refused.
    async fn relay_replies_settle(&self, channel_id: &str) -> std::result::Result<(), String> {
        let Some(r) = self
            .db(|c| Ok(row(c, channel_id)?))
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        let ch = self.get_channel(channel_id).await.ok();
        let keep = match &ch {
            Some(ch) => {
                r.wanted
                    && !ch.disabled
                    && self.reply_relay_unavailable(ch).is_none()
                    && self
                        .reply_rules(Some(channel_id))
                        .map_err(|e| e.to_string())?
                        .iter()
                        .any(|x| x.enabled)
            }
            None => false,
        };
        // A newer Posta needs "Update relay" first: said once, here.
        if r.wanted
            && let Some(ch) = &ch
            && let Some(why) = self.reply_relay_unavailable(ch)
            && r.answerer == "desktop"
        {
            self.reply_relay_note(channel_id, Some(&why))
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        match (r.answerer.as_str(), keep) {
            ("desktop", true) => self.relay_replies_hand(channel_id).await,
            ("desktop", false) => Ok(()),
            ("handing", true) => self.relay_replies_hand(channel_id).await,
            ("relay", true) => match self.relay_replies_push(channel_id, None).await? {
                Step::Done => Ok(()),
                Step::Later(m) => Err(m),
            },
            (_, _) => match self.relay_replies_take(channel_id).await? {
                Step::Done => Ok(()),
                Step::Later(m) => Err(m),
            },
        }
    }

    fn reply_relay_note(&self, channel_id: &str, message: Option<&str>) -> Result<()> {
        let now = ts(self.now());
        self.db(|c| {
            c.execute(
                "UPDATE reply_relay SET message = ?2, updated_at = ?3 WHERE channel_id = ?1 \
                 AND message IS NOT ?2",
                params![channel_id, message, now],
            )?;
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    /// The watch, rules and their hashes for the channel as it is now.
    async fn reply_watch(&self, channel_id: &str) -> std::result::Result<Watch, String> {
        let ch = self
            .get_channel(channel_id)
            .await
            .map_err(|e| e.to_string())?;
        let p = self.provider(&ch.provider).map_err(|e| e.to_string())?;
        let secrets = self
            .inner
            .secrets
            .get(channel_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                Msg::ChannelSignInMissing {
                    channel: ch.name.clone(),
                }
                .to_string()
            })?;
        let w = p.relay_watch(&secrets).ok_or_else(|| {
            Msg::RepliesRelayNotOnPlatform {
                platform: p.info().name,
            }
            .to_string()
        })??;
        let mut watch = w.watch;
        watch["channelUsername"] = json!(ch.username);
        let rules = rules_json(
            &self
                .reply_rules(Some(channel_id))
                .map_err(|e| e.to_string())?,
        );
        let expires = w.token_expires_at.map(ts);
        Ok(Watch {
            rules_hash: sha(&rules.to_string()),
            token_fp: sha(&format!(
                "{}\n{}\n{}",
                w.token,
                watch,
                expires.as_deref().unwrap_or("")
            )),
            watch,
            token: w.token,
            token_expires_at: expires,
            rules,
        })
    }

    /// Hands the channel to the relay (or sends an unconfirmed hold again).
    async fn relay_replies_hand(&self, channel_id: &str) -> std::result::Result<(), String> {
        let w = match self.reply_watch(channel_id).await {
            Ok(w) => w,
            Err(m) => {
                let _ = self.reply_relay_note(channel_id, Some(&m));
                return Err(m);
            }
        };
        let now_t = self.now();
        let now = ts(now_t);
        let seen_from = ts(now_t - chrono::Duration::hours(SEEN_HANDED_HOURS));
        let day = ts(now_t - chrono::Duration::hours(24));
        // The compare-and-set (or the generation already handed), and what
        // goes with it, in one transaction.
        type Payload = (i64, Vec<String>, bool, Vec<String>, Vec<Value>);
        let payload: Option<Payload> = self
            .db(|c| {
                let tx = write_tx(c)?;
                let n = tx.execute(
                    "UPDATE reply_relay SET answerer = 'handing', gen = gen + 1, message = NULL, \
                     updated_at = ?2 WHERE channel_id = ?1 AND answerer = 'desktop' AND wanted = 1 \
                     AND NOT EXISTS (SELECT 1 FROM reply_jobs j WHERE j.channel_id = ?1 \
                     AND j.state = 'sending')",
                    params![channel_id, now],
                )?;
                let Some(r) = row(&tx, channel_id)? else {
                    return Ok(None);
                };
                if n == 0 && r.answerer != "handing" {
                    tx.commit()?;
                    return Ok(None);
                }
                let mut seen: Vec<String> = {
                    let mut st = tx.prepare(
                        "SELECT comment_id FROM reply_seen WHERE channel_id = ?1 AND seen_at >= ?2",
                    )?;
                    st.query_map(params![channel_id, seen_from], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                {
                    let mut st = tx.prepare(
                        "SELECT comment_id FROM reply_jobs WHERE channel_id = ?1 AND created_at >= ?2",
                    )?;
                    for id in st.query_map(params![channel_id, seen_from], |r| r.get(0))? {
                        seen.push(id?);
                    }
                }
                let primed: bool = tx
                    .query_row(
                        "SELECT primed_at IS NOT NULL FROM reply_channels WHERE channel_id = ?1",
                        params![channel_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(false);
                let claims: Vec<String> = {
                    let mut st = tx.prepare(
                        "SELECT claimed_at FROM reply_jobs WHERE channel_id = ?1 AND claimed_at >= ?2",
                    )?;
                    st.query_map(params![channel_id, day], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let jobs: Vec<Value> = {
                    let mut st = tx.prepare(
                        "SELECT comment_id, media_id, media_url, author, comment_text, commented_at, \
                         rule_id, reply, attempts, next_at FROM reply_jobs \
                         WHERE channel_id = ?1 AND state = 'waiting'",
                    )?;
                    st.query_map(params![channel_id], |r| {
                        Ok(json!({
                            "commentId": r.get::<_, String>(0)?,
                            "mediaId": r.get::<_, String>(1)?,
                            "mediaUrl": r.get::<_, Option<String>>(2)?,
                            "author": r.get::<_, Option<String>>(3)?,
                            "text": r.get::<_, Option<String>>(4)?,
                            "commentedAt": r.get::<_, Option<String>>(5)?,
                            "ruleId": r.get::<_, Option<String>>(6)?,
                            "reply": r.get::<_, String>(7)?,
                            "attempts": r.get::<_, u32>(8)?,
                            "nextAt": r.get::<_, Option<String>>(9)?,
                        }))
                    })?
                    .collect::<rusqlite::Result<_>>()?
                };
                tx.commit()?;
                Ok(Some((r.generation, seen, primed, claims, jobs)))
            })
            .map_err(|e| e.to_string())?;
        let Some((generation, seen, primed, claims, jobs)) = payload else {
            return Ok(());
        };
        self.changed();
        let body = json!({
            "channelId": channel_id,
            "gen": generation,
            "watch": w.watch,
            "rules": w.rules,
            "token": w.token,
            "tokenExpiresAt": w.token_expires_at,
            "seen": seen,
            "primed": primed,
            "claims": claims,
            "jobs": jobs,
        });
        let now = ts(self.now());
        match self.relay_call("/v1/replies/hold", &body).await {
            Ok(v) if v["result"] == "held" => {
                self.db(|c| {
                    let tx = write_tx(c)?;
                    let n = tx.execute(
                        "UPDATE reply_relay SET answerer = 'relay', rules_hash = ?3, token_fp = ?4, \
                         message = NULL, synced_at = ?5, updated_at = ?5 \
                         WHERE channel_id = ?1 AND gen = ?2 AND answerer = 'handing'",
                        params![channel_id, generation, w.rules_hash, w.token_fp, now],
                    )?;
                    if n > 0 {
                        // The replies this computer had not sent yet are the
                        // relay's now (it reports them back by comment).
                        tx.execute(
                            "UPDATE reply_jobs SET via = 'relay', message = ?2, updated_at = ?3 \
                             WHERE channel_id = ?1 AND state = 'waiting'",
                            params![channel_id, Msg::ReplyAtRelay.to_string(), now],
                        )?;
                    }
                    tx.commit()?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                self.changed();
                Ok(())
            }
            Ok(v) => {
                let reason = v["reason"]
                    .as_str()
                    .unwrap_or("no reason given")
                    .to_string();
                // "busy": the relay is mid-run; the same hold goes again.
                if reason == "busy" {
                    return Err(Msg::RepliesRelayBusy.to_string());
                }
                // Refused: nothing is held there, so this computer answers
                // (a hold refused as taken back goes again with the next
                // generation).
                let note = (reason != "taken back").then(|| {
                    Msg::RepliesRelayRefused {
                        detail: reason.clone().into(),
                    }
                    .to_string()
                });
                self.db(|c| {
                    c.execute(
                        "UPDATE reply_relay SET answerer = 'desktop', message = ?3, updated_at = ?4 \
                         WHERE channel_id = ?1 AND gen = ?2 AND answerer = 'handing'",
                        params![channel_id, generation, note, now],
                    )?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                self.changed();
                Err(note.unwrap_or(reason))
            }
            // Unclear: it may be held. Stays `handing`; sent again.
            Err(e) => Err(e.to_string()),
        }
    }

    /// Sends new rules and a new sign-in to the relay when they changed.
    async fn relay_replies_push(
        &self,
        channel_id: &str,
        rules: Option<Value>,
    ) -> std::result::Result<Step, String> {
        let Some(r) = self
            .db(|c| Ok(row(c, channel_id)?))
            .map_err(|e| e.to_string())?
        else {
            return Ok(Step::Done);
        };
        if r.answerer != "relay" {
            return Ok(Step::Done);
        }
        let mut w = self.reply_watch(channel_id).await?;
        if let Some(rules) = rules {
            w.rules_hash = sha(&rules.to_string());
            w.rules = rules;
        }
        if r.rules_hash.as_deref() == Some(w.rules_hash.as_str())
            && r.token_fp.as_deref() == Some(w.token_fp.as_str())
        {
            return Ok(Step::Done);
        }
        let body = json!({
            "channelId": channel_id,
            "gen": r.generation,
            "watch": w.watch,
            "rules": w.rules,
            "token": w.token,
            "tokenExpiresAt": w.token_expires_at,
        });
        let v = self
            .relay_call("/v1/replies/update", &body)
            .await
            .map_err(|_| Msg::RepliesRelayUnreachable.to_string())?;
        let now = ts(self.now());
        match (v["result"].as_str(), v["reason"].as_str()) {
            (Some("updated"), _) => {
                self.db(|c| {
                    c.execute(
                        "UPDATE reply_relay SET rules_hash = ?3, token_fp = ?4, synced_at = ?5, \
                         updated_at = ?5 WHERE channel_id = ?1 AND gen = ?2",
                        params![channel_id, r.generation, w.rules_hash, w.token_fp, now],
                    )?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                Ok(Step::Done)
            }
            (_, Some("busy")) => Ok(Step::Later(Msg::RepliesRelayBusy.to_string())),
            (_, Some("not held")) => {
                // The relay no longer holds it (removed and set up again):
                // nobody answers there, so this computer does, and hands it
                // over again with the next generation.
                self.db(|c| {
                    c.execute(
                        "UPDATE reply_relay SET answerer = 'desktop', updated_at = ?3 \
                         WHERE channel_id = ?1 AND gen = ?2",
                        params![channel_id, r.generation, now],
                    )?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                Ok(Step::Done)
            }
            (_, reason) => Err(Msg::RepliesRelayRefused {
                detail: reason.unwrap_or("no reason given").to_string().into(),
            }
            .to_string()),
        }
    }

    /// Takes the channel's replies back from the relay; the caller holds
    /// the relay lock. `Done` when this computer answers again.
    async fn relay_replies_take(&self, channel_id: &str) -> std::result::Result<Step, String> {
        let Some(r) = self
            .db(|c| Ok(row(c, channel_id)?))
            .map_err(|e| e.to_string())?
        else {
            return Ok(Step::Done);
        };
        if r.answerer == "desktop" {
            return Ok(Step::Done);
        }
        let v = self
            .relay_call(
                "/v1/replies/take",
                &json!({ "channelId": channel_id, "gen": r.generation }),
            )
            .await
            .map_err(|_| Msg::RepliesRelayUnreachable.to_string())?;
        match v["result"].as_str() {
            Some("returned") => {
                let platform = self.reply_platform_name(channel_id).await;
                let now = ts(self.now());
                let jobs: Vec<Value> = v["jobs"].as_array().cloned().unwrap_or_default();
                let seen: Vec<String> = v["seen"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect();
                let primed = v["primed"].as_bool() == Some(true);
                self.db(|c| {
                    let tx = write_tx(c)?;
                    for id in &seen {
                        tx.execute(
                            "INSERT OR IGNORE INTO reply_seen (channel_id, comment_id, seen_at) \
                             VALUES (?1, ?2, ?3)",
                            params![channel_id, id, now],
                        )?;
                    }
                    for j in &jobs {
                        merge_job(&tx, channel_id, j, &platform, &now)?;
                    }
                    crate::comment_replies::ensure_channel_row(&tx, channel_id, &now)?;
                    if primed {
                        tx.execute(
                            "UPDATE reply_channels SET primed_at = COALESCE(primed_at, ?2), \
                             next_check_at = NULL, updated_at = ?2 WHERE channel_id = ?1",
                            params![channel_id, now],
                        )?;
                    }
                    // Replies the relay never knew (a hold lost on the
                    // way) are this computer's again.
                    tx.execute(
                        "UPDATE reply_jobs SET via = NULL, message = NULL, updated_at = ?2 \
                         WHERE channel_id = ?1 AND state = 'waiting' AND message = ?3",
                        params![channel_id, now, Msg::ReplyAtRelay.to_string()],
                    )?;
                    tx.execute(
                        "UPDATE reply_relay SET answerer = 'desktop', message = NULL, synced_at = ?3, \
                         updated_at = ?3 WHERE channel_id = ?1 AND gen = ?2",
                        params![channel_id, r.generation, now],
                    )?;
                    tx.commit()?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                self.changed();
                // Saved here: the relay may forget it.
                let _ = self
                    .relay_call(
                        "/v1/ack",
                        &json!({ "takenReplies": [{ "channelId": channel_id, "gen": r.generation }] }),
                    )
                    .await;
                self.inner.notify.notify_one();
                Ok(Step::Done)
            }
            Some("none") => {
                // Never held there (a hold still on its way is refused).
                let now = ts(self.now());
                self.db(|c| {
                    c.execute(
                        "UPDATE reply_relay SET answerer = 'desktop', updated_at = ?3 \
                         WHERE channel_id = ?1 AND gen = ?2",
                        params![channel_id, r.generation, now],
                    )?;
                    c.execute(
                        "UPDATE reply_jobs SET via = NULL, message = NULL, updated_at = ?2 \
                         WHERE channel_id = ?1 AND state = 'waiting' AND message = ?3",
                        params![channel_id, now, Msg::ReplyAtRelay.to_string()],
                    )?;
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                self.changed();
                Ok(Step::Done)
            }
            Some("busy") => Ok(Step::Later(Msg::RepliesRelayBusy.to_string())),
            _ => Err(Msg::RepliesRelayRefused {
                detail: v["reason"]
                    .as_str()
                    .unwrap_or("no reason given")
                    .to_string()
                    .into(),
            }
            .to_string()),
        }
    }

    async fn reply_platform_name(&self, channel_id: &str) -> String {
        match self.get_channel(channel_id).await {
            Ok(ch) => self
                .provider(&ch.provider)
                .map(|p| p.info().name)
                .unwrap_or(ch.provider),
            Err(_) => "the platform".into(),
        }
    }

    /// Takes a channel's replies back before it is turned off or removed:
    /// an error when the relay could not confirm it.
    pub(crate) async fn relay_replies_take_back(&self, channel_id: &str) -> Result<()> {
        if self.reply_answerer(channel_id)? == "desktop" {
            return Ok(());
        }
        let _relay = self.relay_locks().await;
        match self.relay_replies_take(channel_id).await {
            Ok(Step::Done) => Ok(()),
            Ok(Step::Later(m)) | Err(m) => Err(Error::Invalid(m)),
        }
    }

    /// Takes every channel's replies back (before the relay is removed).
    pub(crate) async fn relay_replies_take_back_all(&self) -> Result<()> {
        let channels: Vec<String> = self.db(|c| {
            let mut st =
                c.prepare("SELECT channel_id FROM reply_relay WHERE answerer <> 'desktop'")?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(v)
        })?;
        for ch in channels {
            self.relay_replies_take_back(&ch).await?;
        }
        // Nothing is wanted at a relay that is going away.
        self.db(|c| {
            c.execute("UPDATE reply_relay SET wanted = 0", [])?;
            Ok(())
        })?;
        Ok(())
    }

    /// A rule change on a channel the relay answers: the new rules go to
    /// the relay first; when it can't be reached the change is refused.
    pub(crate) async fn relay_replies_before_change(
        &self,
        channel_id: &str,
        rules: Vec<crate::ReplyRule>,
    ) -> Result<()> {
        let answerer = self.reply_answerer(channel_id)?;
        if answerer == "desktop" {
            return Ok(());
        }
        let _relay = self.relay_locks().await;
        let answerer = self.reply_answerer(channel_id)?;
        if answerer == "handing" {
            // Confirmed or refused first; the rules go with the next sync.
            return Err(Msg::RepliesRelayBusy.into());
        }
        if answerer != "relay" {
            return Ok(());
        }
        match self
            .relay_replies_push(channel_id, Some(rules_json(&rules)))
            .await
        {
            Ok(Step::Done) => Ok(()),
            Ok(Step::Later(m)) | Err(m) => Err(Error::Invalid(m)),
        }
    }

    /// Applies the `replies` of `/v1/results`; the caller holds the relay
    /// lock. Returns the acknowledgements to send.
    pub(crate) async fn relay_apply_reply_results(&self, v: &Value) -> Result<Vec<Value>> {
        let mut acks = Vec::new();
        for r in v["replies"].as_array().into_iter().flatten() {
            let (Some(ch), Some(generation)) = (r["channelId"].as_str(), r["gen"].as_i64()) else {
                continue;
            };
            let ours = self.db(|c| Ok(row(c, ch)?))?;
            let Some(ours) = ours.filter(|o| o.generation == generation) else {
                continue;
            };
            if ours.answerer == "handing" {
                // Listed: the hold arrived.
                let w = self.reply_watch(ch).await.ok();
                let now = ts(self.now());
                self.db(|c| {
                    let tx = write_tx(c)?;
                    let n = tx.execute(
                        "UPDATE reply_relay SET answerer = 'relay', rules_hash = ?3, token_fp = ?4, \
                         updated_at = ?5 WHERE channel_id = ?1 AND gen = ?2 AND answerer = 'handing'",
                        params![
                            ch,
                            generation,
                            w.as_ref().map(|w| w.rules_hash.clone()),
                            w.as_ref().map(|w| w.token_fp.clone()),
                            now
                        ],
                    )?;
                    if n > 0 {
                        tx.execute(
                            "UPDATE reply_jobs SET via = 'relay', message = ?2, updated_at = ?3 \
                             WHERE channel_id = ?1 AND state = 'waiting'",
                            params![ch, Msg::ReplyAtRelay.to_string(), now],
                        )?;
                    }
                    tx.commit()?;
                    Ok(())
                })?;
            } else if ours.answerer != "relay" {
                continue;
            }
            let platform = self.reply_platform_name(ch).await;
            let fp = self
                .inner
                .secrets
                .get(ch)
                .ok()
                .flatten()
                .map(|s| crate::comment_replies::fingerprint(&s));
            let now = ts(self.now());
            let jobs: Vec<Value> = r["jobs"].as_array().cloned().unwrap_or_default();
            let (state, message, paused): (&str, Option<String>, Option<String>) =
                channel_state(r, &platform);
            let disconnected =
                matches!(r["stop"]["kind"].as_str(), Some("signin" | "disconnected"));
            self.db(|c| {
                let tx = write_tx(c)?;
                for j in &jobs {
                    merge_job(&tx, ch, j, &platform, &now)?;
                }
                crate::comment_replies::ensure_channel_row(&tx, ch, &now)?;
                tx.execute(
                    "UPDATE reply_channels SET state = ?2, message = ?3, paused_until = ?4, \
                     checked_at = COALESCE(?5, checked_at), next_check_at = ?6, \
                     primed_at = CASE WHEN ?7 THEN COALESCE(primed_at, ?8) ELSE primed_at END, \
                     stopped_for = CASE WHEN ?2 IN ('permission', 'signin') THEN ?9 ELSE NULL END, \
                     updated_at = ?8 WHERE channel_id = ?1",
                    params![
                        ch,
                        state,
                        message,
                        paused,
                        r["checkedAt"].as_str(),
                        r["nextCheckAt"].as_str(),
                        r["primed"].as_bool() == Some(true),
                        now,
                        fp
                    ],
                )?;
                tx.execute(
                    "UPDATE reply_relay SET synced_at = ?2 WHERE channel_id = ?1",
                    params![ch, now],
                )?;
                tx.commit()?;
                Ok(())
            })?;
            if disconnected {
                let _ = self.mark_reconnect(ch);
            }
            acks.push(json!({ "channelId": ch, "gen": generation, "version": r["version"] }));
        }
        if !acks.is_empty() {
            self.changed();
        }
        Ok(acks)
    }
}

/// The channel's state as the desktop records it, from the relay's report.
fn channel_state(r: &Value, platform: &str) -> (&'static str, Option<String>, Option<String>) {
    let detail = |v: &Value| v["detail"].as_str().unwrap_or("no details").to_string();
    let stop = &r["stop"];
    if let Some(kind) = stop["kind"].as_str() {
        return match kind {
            "permission" => (
                "permission",
                Some(
                    Msg::RepliesPermissionRefused {
                        platform: platform.into(),
                        detail: detail(stop).into(),
                    }
                    .to_string(),
                ),
                None,
            ),
            _ => (
                "signin",
                Some(
                    Msg::ChannelSignInExpired {
                        channel: platform.into(),
                    }
                    .to_string(),
                ),
                None,
            ),
        };
    }
    let hold = &r["hold"];
    let paused = r["pausedUntil"].as_str().map(String::from);
    match hold["kind"].as_str() {
        Some("rate") => (
            "paused",
            Some(
                Msg::RepliesRateLimited {
                    platform: platform.into(),
                    minutes: hold["minutes"].as_i64().unwrap_or(60),
                }
                .to_string(),
            ),
            paused,
        ),
        Some("blocked") => (
            "paused",
            Some(
                Msg::RepliesBlocked {
                    platform: platform.into(),
                    hours: hold["hours"].as_i64().unwrap_or(24),
                    detail: detail(hold).into(),
                }
                .to_string(),
            ),
            paused,
        ),
        Some("read") => (
            "watching",
            Some(
                Msg::RepliesReadFailed {
                    detail: detail(hold).into(),
                }
                .to_string(),
            ),
            None,
        ),
        _ => ("watching", None, None),
    }
}

/// A reply as the relay reported it, saved by its comment (one row per
/// comment, ever): a reply this computer handed over is updated, a new one
/// added.
fn merge_job(
    tx: &rusqlite::Transaction,
    channel_id: &str,
    j: &Value,
    platform: &str,
    now: &str,
) -> rusqlite::Result<()> {
    let Some(comment_id) = j["commentId"].as_str() else {
        return Ok(());
    };
    let state = match j["state"].as_str() {
        Some(s @ ("waiting" | "done" | "failed" | "unknown" | "cancelled")) => s,
        // `sending` comes back as unknown from a take; in results it is
        // under way at the relay.
        Some("sending") => "waiting",
        _ => "unknown",
    };
    let o = &j["outcome"];
    let detail = o["detail"].as_str().unwrap_or("no details").to_string();
    let message: Option<String> = match (state, o["kind"].as_str()) {
        ("done", _) => None,
        ("cancelled", Some("too_old")) => Some(
            Msg::ReplyTooOld {
                hours: MAX_COMMENT_AGE_HOURS,
            }
            .to_string(),
        ),
        ("cancelled", _) => Some(Msg::RuleTurnedOff.to_string()),
        ("unknown", _) => Some(
            Msg::PlugUnconfirmed {
                detail: detail.into(),
            }
            .to_string(),
        ),
        ("failed", Some("gone")) => Some(
            Msg::ReplyCommentGone {
                platform: platform.into(),
                detail: detail.into(),
            }
            .to_string(),
        ),
        ("failed", _) => Some(
            Msg::ReplyRefused {
                platform: platform.into(),
                detail: detail.into(),
            }
            .to_string(),
        ),
        (_, Some("retry")) => Some(
            Msg::PlugTryFailed {
                attempt: o["attempt"].as_u64().unwrap_or(1) as u32,
                max: o["max"].as_u64().unwrap_or(3) as u32,
                detail: detail.into(),
            }
            .to_string(),
        ),
        (_, Some("account")) => Some(Msg::ReplyWaitsForAccount.to_string()),
        (_, Some("cap_hour")) => Some(
            Msg::RepliesHourCap {
                max: MAX_REPLIES_PER_HOUR,
            }
            .to_string(),
        ),
        (_, Some("cap_day")) => Some(
            Msg::RepliesDayCap {
                max: MAX_REPLIES_PER_DAY,
            }
            .to_string(),
        ),
        _ => Some(Msg::ReplyAtRelay.to_string()),
    };
    let created = j["createdAt"].as_str().unwrap_or(now);
    tx.execute(
        "INSERT INTO reply_jobs (id, channel_id, rule_id, comment_id, media_id, media_url, author, \
         comment_text, commented_at, reply, state, attempts, next_at, message, reply_id, \
         claimed_at, created_at, updated_at, via) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 'relay') \
         ON CONFLICT(comment_id) DO UPDATE SET state = excluded.state, \
         attempts = excluded.attempts, next_at = excluded.next_at, message = excluded.message, \
         reply_id = excluded.reply_id, claimed_at = COALESCE(excluded.claimed_at, reply_jobs.claimed_at), \
         updated_at = excluded.updated_at, via = 'relay' \
         WHERE reply_jobs.channel_id = excluded.channel_id \
         AND reply_jobs.state NOT IN ('done', 'failed', 'unknown')",
        params![
            Uuid::new_v4().to_string(),
            channel_id,
            j["ruleId"].as_str(),
            comment_id,
            j["mediaId"].as_str().unwrap_or_default(),
            j["mediaUrl"].as_str(),
            j["author"].as_str(),
            j["text"].as_str(),
            j["commentedAt"].as_str(),
            j["reply"].as_str().unwrap_or_default(),
            state,
            j["attempts"].as_u64().unwrap_or(0) as u32,
            j["nextAt"].as_str(),
            message,
            j["replyId"].as_str(),
            j["claimedAt"].as_str(),
            created,
            now,
        ],
    )?;
    Ok(())
}
