//! Plugs (Additions 0.16; see `docs/CONTRACT.md`): actions on a platform
//! that follow a published post.
//!
//! Two kinds, as in Postiz:
//!
//! - **Like rules** (Postiz "global plugs", `@Plug`: `x-autoRepostPost`,
//!   `x-autoPlugPost`, `bluesky-autoRepostPost`, `bluesky-autoPlugPost`,
//!   `threads-autoPlugPost`). Per channel: once one of its posts reaches a
//!   number of likes, repost it or reply to it with a given text. Postiz's
//!   post workflow (`post.workflow.v1.1.2.ts:608-700`) checks the likes
//!   `totalRuns` (3) times, `runEveryMilliseconds` (6 hours) apart, and stops
//!   at the first check that fires (`processPlugs`,
//!   `integration.service.ts:1128-1163`). Posta does the same by polling
//!   while it runs: [`CHECK_EVERY_HOURS`], [`MAX_CHECKS_PER_POST`], at most
//!   [`MAX_POSTS_PER_RUN`] posts per run, one statistics read per post per
//!   check, shared by the post's rules. A check missed while Posta was
//!   closed runs once when it opens; posts older than [`WATCH_DAYS`] are not
//!   checked. Rules apply to posts published after they are turned on.
//! - **Other accounts** (Postiz "internal plugs", `@PostPlug`:
//!   `x-repost-post-users`, `linkedin-add-comment`,
//!   `linkedin-repost-post-users`). Per post, in its settings (`plugs`):
//!   after a delay, other channels of the same platform repost it or
//!   comment on it (`checkInternalPlug`, `posts.service.ts:927-967`; the
//!   delay menu of `internal.channels.tsx`: 0 to 24 hours). Each becomes a
//!   job tied to the post once it is published, due at its publish time
//!   plus the delay.
//!
//! **At most once.** Every action is a row (`plug_watch` for a rule and a
//! post, unique per post and action; `plug_jobs`, unique per post, action
//! and channel). It is claimed by one compare-and-set `UPDATE` (`watching`
//! or `waiting` → `sending`) that commits before the platform is called; the
//! claim is the record. Only the process whose update changed the row calls
//! the platform. A row left in `sending` (Posta stopped, the call timed out)
//! becomes `unknown` and is never sent again. A failure that the platform
//! says sent nothing (`Retryable`) is tried again, at most
//! [`MAX_ATTEMPTS`] times. Likes checks are claimed the same way, so the
//! check count is the cap across restarts and processes.
//!
//! Remote text is not stored: only the like count and Posta's own sentences.
//! Requests go through the providers (no other outbound fetching).

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::Posta;
use crate::analytics::{AnalyticsStatus, PermissionHint};
use crate::db::ts;
use crate::error::{Error, Result};
use crate::messages::Msg;
use crate::providers::{
    OutgoingPost, PendingCheck, Provider, ProviderError, PublishResult, Release, ReplyTo,
    ValidationContext,
};
use crate::types::PostStatus;

/// Hours between likes checks (Postiz `runEveryMilliseconds: 21600000`).
pub const CHECK_EVERY_HOURS: i64 = 6;
/// Likes checks per post and action (Postiz `totalRuns: 3`).
pub const MAX_CHECKS_PER_POST: u32 = 3;
/// Posts whose likes are read in one run (one read each).
pub const MAX_POSTS_PER_RUN: usize = 10;
/// Actions sent in one run.
pub const MAX_ACTIONS_PER_RUN: usize = 10;
/// Posts older than this are not watched (Postiz: "1 week old posts").
pub const WATCH_DAYS: i64 = 7;
/// Tries of an action the platform refused without doing anything.
pub const MAX_ATTEMPTS: u32 = 3;
/// Wait before trying such an action again.
pub const RETRY_MINUTES: i64 = 10;
/// Likes reads that may be put off ("try later") before a post is dropped.
pub const MAX_READ_ERRORS: u32 = 3;
/// Wait after a read the platform put off.
pub const READ_RETRY_MINUTES: i64 = 60;
/// Longest delay of an other-account action (Postiz offers up to 24 hours).
pub const MAX_DELAY_MINUTES: u32 = 7 * 24 * 60;
/// An other-account action this late (Posta was closed) is cancelled.
pub const MAX_LATE_HOURS: i64 = 24;
/// A `sending` row older than this was interrupted.
pub const STALE_SENDING_MINUTES: i64 = 30;
/// Longest wait for one platform call.
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Status checks of a reply the platform processes (Threads), and the
/// waits before them.
const PENDING_WAITS: [u64; 8] = [2, 3, 5, 8, 13, 20, 20, 20];
/// Settings key of the per-post choices.
pub const SETTINGS_KEY: &str = "plugs";

/// Migration `plugs` (see `db::MIGRATIONS`): rules, watched posts and
/// other-account jobs.
pub(crate) const PLUGS_MIGRATION: &str = r#"
-- Like rules, one per channel and action ('repost' or 'reply'). `since`:
-- posts published from then on are watched (reset when turned back on).
CREATE TABLE IF NOT EXISTS plug_rules (
    id         TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL,
    plug       TEXT NOT NULL,
    likes      INTEGER NOT NULL,
    text       TEXT,
    enabled    INTEGER NOT NULL DEFAULT 1,
    since      TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (channel_id, plug)
);
-- A published post watched by a rule. Unique per post and action, so an
-- action fires at most once per post even if the rule is made again.
-- `claim` marks the rows of one likes check.
CREATE TABLE IF NOT EXISTS plug_watch (
    id            TEXT PRIMARY KEY,
    rule_id       TEXT NOT NULL,
    post_id       TEXT NOT NULL,
    plug          TEXT NOT NULL,
    channel_id    TEXT NOT NULL,
    state         TEXT NOT NULL,
    checks        INTEGER NOT NULL DEFAULT 0,
    read_errors   INTEGER NOT NULL DEFAULT 0,
    attempts      INTEGER NOT NULL DEFAULT 0,
    next_at       TEXT,
    likes         INTEGER,
    threshold     INTEGER,
    message       TEXT,
    result_url    TEXT,
    claim         TEXT,
    claimed_at    TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    UNIQUE (post_id, plug)
);
CREATE INDEX IF NOT EXISTS plug_watch_due ON plug_watch(state, next_at);
-- An other account's action on a post ('repost' or 'comment').
CREATE TABLE IF NOT EXISTS plug_jobs (
    id            TEXT PRIMARY KEY,
    post_id       TEXT NOT NULL,
    plug          TEXT NOT NULL,
    channel_id    TEXT NOT NULL,
    delay_minutes INTEGER NOT NULL,
    text          TEXT,
    state         TEXT NOT NULL,
    due_at        TEXT,
    attempts      INTEGER NOT NULL DEFAULT 0,
    message       TEXT,
    result_url    TEXT,
    claimed_at    TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    UNIQUE (post_id, plug, channel_id)
);
CREATE INDEX IF NOT EXISTS plug_jobs_due ON plug_jobs(state, due_at);
"#;

// ------------------------------------------------------------------ types

/// What a platform offers. Set by the provider ([`Provider::plugs`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugCaps {
    /// Repost a post of the channel once it has enough likes.
    pub like_repost: bool,
    /// Reply to a post of the channel once it has enough likes.
    pub like_reply: bool,
    /// Another channel of the platform reposts the post.
    pub others_repost: bool,
    /// Another channel of the platform comments on the post.
    pub others_comment: bool,
    /// A sentence when reading likes costs money (X).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_cost: Option<String>,
}

impl PlugCaps {
    pub fn any(&self) -> bool {
        self.like_repost || self.like_reply || self.others_repost || self.others_comment
    }
    fn likes(&self, plug: PlugKind) -> bool {
        match plug {
            PlugKind::Repost => self.like_repost,
            PlugKind::Reply => self.like_reply,
            PlugKind::Comment => false,
        }
    }
    fn others(&self, plug: PlugKind) -> bool {
        match plug {
            PlugKind::Repost => self.others_repost,
            PlugKind::Comment => self.others_comment,
            PlugKind::Reply => false,
        }
    }
}

/// One platform's plugs, for the fronts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformPlugs {
    pub provider: String,
    pub name: String,
    #[serde(flatten)]
    pub caps: PlugCaps,
    /// Checks per post and the hours between them.
    pub max_checks: u32,
    pub check_every_hours: i64,
    /// The sign-in choice reading likes needs (Threads), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub likes_permission: Option<PermissionHint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlugKind {
    /// Repost the post.
    Repost,
    /// Reply to the post as the same account (like rules).
    Reply,
    /// Comment on the post as another account.
    Comment,
}

impl PlugKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PlugKind::Repost => "repost",
            PlugKind::Reply => "reply",
            PlugKind::Comment => "comment",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "repost" => Some(PlugKind::Repost),
            "reply" => Some(PlugKind::Reply),
            "comment" => Some(PlugKind::Comment),
            _ => None,
        }
    }
    fn takes_text(self) -> bool {
        !matches!(self, PlugKind::Repost)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugRule {
    pub id: String,
    pub channel_id: String,
    pub plug: PlugKind,
    pub likes: u32,
    /// The reply's text (plain text), for `reply`.
    pub text: Option<String>,
    pub enabled: bool,
    /// Posts published from then on are watched.
    pub since: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugRuleInput {
    pub channel_id: String,
    pub plug: PlugKind,
    pub likes: u32,
    #[serde(default)]
    pub text: Option<String>,
    /// Absent: on.
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// One choice in a post's settings (`settings.plugs`, first post of the
/// thread).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostPlug {
    /// `repost` or `comment`.
    pub plug: PlugKind,
    /// The other channels (same platform) that act.
    pub channel_ids: Vec<String>,
    /// Minutes after the post is published.
    #[serde(default)]
    pub delay_minutes: u32,
    /// The comment's text (plain text), for `comment`.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlugState {
    /// The post is not published yet.
    Planned,
    /// Likes are being checked.
    Watching,
    /// Waiting for its time.
    Waiting,
    /// Being sent now.
    Sending,
    /// Sent.
    Done,
    /// The platform refused it, or it could not be sent.
    Failed,
    /// It may have been sent: Posta could not confirm it. Never sent again.
    Unknown,
    /// The checks ended without reaching the likes.
    Ended,
    /// Likes could not be read (permission, sign-in, not available).
    Stopped,
    /// Cancelled (post deleted or not published, rule removed, by hand).
    Cancelled,
}

impl PlugState {
    pub fn as_str(self) -> &'static str {
        match self {
            PlugState::Planned => "planned",
            PlugState::Watching => "watching",
            PlugState::Waiting => "waiting",
            PlugState::Sending => "sending",
            PlugState::Done => "done",
            PlugState::Failed => "failed",
            PlugState::Unknown => "unknown",
            PlugState::Ended => "ended",
            PlugState::Stopped => "stopped",
            PlugState::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "planned" => PlugState::Planned,
            "watching" | "retry" => PlugState::Watching,
            "waiting" => PlugState::Waiting,
            "sending" => PlugState::Sending,
            "done" => PlugState::Done,
            "failed" => PlugState::Failed,
            "unknown" => PlugState::Unknown,
            "ended" => PlugState::Ended,
            "stopped" => PlugState::Stopped,
            _ => PlugState::Cancelled,
        }
    }
    /// Still to happen.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            PlugState::Planned | PlugState::Watching | PlugState::Waiting | PlugState::Sending
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlugSource {
    /// A like rule of the post's channel.
    Likes,
    /// A choice made on the post (other accounts).
    Post,
}

/// One action, planned, under way or past.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugActivity {
    /// Empty for a planned action (not stored yet).
    pub id: String,
    pub source: PlugSource,
    pub plug: PlugKind,
    pub post_id: String,
    /// The channel that acts.
    pub channel_id: String,
    pub state: PlugState,
    /// Like rules: the rule, the likes needed and the last count read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub likes: Option<u64>,
    pub checks: u32,
    pub max_checks: u32,
    /// Other accounts: the delay after publishing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_minutes: Option<u32>,
    /// The text of a reply or comment (plain text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The next check or the time it is due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<DateTime<Utc>>,
    /// A sentence from Posta about the outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `message` as a coded message for the app's translation
    /// ([`crate::messages`]). Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_coded: Option<crate::messages::Coded>,
    /// The reply or comment on the platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugQuery {
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub post_id: Option<String>,
    /// Only actions still to happen.
    #[serde(default)]
    pub open_only: bool,
    /// Default 100.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// What one run did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlugRun {
    /// Likes reads made.
    pub checked: usize,
    /// Actions sent (whatever the outcome).
    pub sent: usize,
}

// ------------------------------------------------------------- validation

/// Reads `settings.plugs`. Absent or null: none.
pub fn post_plugs_of(settings: &Value) -> std::result::Result<Vec<PostPlug>, String> {
    match settings.get(SETTINGS_KEY) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| {
            Msg::PlugChoicesUnreadable {
                error: e.to_string(),
            }
            .to_string()
        }),
    }
}

/// The checks of a post's `plugs` setting that need no database:
/// supported actions, a text for comments that fits, a delay in range.
/// The channels are checked when the action runs.
pub fn check_post_plugs(p: &dyn Provider, settings: &Value) -> std::result::Result<(), String> {
    let plugs = post_plugs_of(settings)?;
    let caps = p.plugs();
    let name = p.info().name;
    for pl in &plugs {
        if !caps.others(pl.plug) {
            return Err(Msg::others_cant(pl.plug, name).to_string());
        }
        if pl.channel_ids.is_empty() {
            return Err(Msg::PlugChooseAccount.to_string());
        }
        if pl.delay_minutes > MAX_DELAY_MINUTES {
            return Err(Msg::PlugDelayTooLong.to_string());
        }
        if pl.plug.takes_text() {
            check_text(p, pl.text.as_deref())?;
        }
    }
    Ok(())
}

/// A reply or comment text: not blank, within the platform's limit for
/// replies.
fn check_text(p: &dyn Provider, text: Option<&str>) -> std::result::Result<String, String> {
    let text = text.map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Err(Msg::PlugWriteText.to_string());
    }
    let post = OutgoingPost {
        post_id: String::new(),
        content: text.to_string(),
        media: Vec::new(),
        settings: Value::Null,
    };
    let ctx = ValidationContext {
        is_reply: true,
        ..Default::default()
    };
    crate::providers::check_length(p, &ctx, &post)?;
    Ok(text.to_string())
}

// ------------------------------------------------------------------- rows

const RULE_COLS: &str = "id, channel_id, plug, likes, text, enabled, since, created_at, updated_at";

fn parse_t(s: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })
}

fn opt_t(s: Option<String>) -> Option<DateTime<Utc>> {
    s.and_then(|s| parse_t(&s).ok())
}

fn kind_of(s: &str) -> PlugKind {
    PlugKind::parse(s).unwrap_or(PlugKind::Repost)
}

fn rule_row(r: &Row) -> rusqlite::Result<PlugRule> {
    Ok(PlugRule {
        id: r.get(0)?,
        channel_id: r.get(1)?,
        plug: kind_of(&r.get::<_, String>(2)?),
        likes: r.get(3)?,
        text: r.get(4)?,
        enabled: r.get(5)?,
        since: parse_t(&r.get::<_, String>(6)?)?,
        created_at: parse_t(&r.get::<_, String>(7)?)?,
        updated_at: parse_t(&r.get::<_, String>(8)?)?,
    })
}

const WATCH_COLS: &str = "w.id, w.rule_id, w.post_id, w.plug, w.channel_id, w.state, w.checks, \
     w.next_at, w.likes, w.threshold, w.message, w.result_url, w.updated_at, r.text";

fn watch_row(r: &Row) -> rusqlite::Result<PlugActivity> {
    Ok(PlugActivity {
        id: r.get(0)?,
        source: PlugSource::Likes,
        rule_id: Some(r.get(1)?),
        post_id: r.get(2)?,
        plug: kind_of(&r.get::<_, String>(3)?),
        channel_id: r.get(4)?,
        state: PlugState::parse(&r.get::<_, String>(5)?),
        checks: r.get(6)?,
        max_checks: MAX_CHECKS_PER_POST,
        next_at: opt_t(r.get(7)?),
        likes: r.get::<_, Option<i64>>(8)?.map(|n| n.max(0) as u64),
        threshold: r.get(9)?,
        message_coded: crate::messages::recognise_opt(r.get::<_, Option<String>>(10)?.as_deref()),
        message: r.get(10)?,
        result_url: r.get(11)?,
        updated_at: opt_t(r.get(12)?),
        text: r.get(13)?,
        delay_minutes: None,
    })
}

const JOB_COLS: &str = "id, post_id, plug, channel_id, delay_minutes, text, state, due_at, \
     message, result_url, updated_at";

fn job_row(r: &Row) -> rusqlite::Result<PlugActivity> {
    Ok(PlugActivity {
        id: r.get(0)?,
        source: PlugSource::Post,
        post_id: r.get(1)?,
        plug: kind_of(&r.get::<_, String>(2)?),
        channel_id: r.get(3)?,
        delay_minutes: Some(r.get(4)?),
        text: r.get(5)?,
        state: PlugState::parse(&r.get::<_, String>(6)?),
        next_at: opt_t(r.get(7)?),
        message_coded: crate::messages::recognise_opt(r.get::<_, Option<String>>(8)?.as_deref()),
        message: r.get(8)?,
        result_url: r.get(9)?,
        updated_at: opt_t(r.get(10)?),
        rule_id: None,
        threshold: None,
        likes: None,
        checks: 0,
        max_checks: 0,
    })
}

/// The stored platform address of a post.
fn release_of(c: &Connection, post_id: &str) -> Result<Option<Release>> {
    let row: Option<(Option<String>, Option<String>, Option<String>)> = c
        .query_row(
            "SELECT release_id, release_url, release_meta FROM posts WHERE id = ?1",
            params![post_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(id, url, meta)| {
        id.map(|id| Release {
            id,
            url: url.unwrap_or_default(),
            meta: meta
                .and_then(|m| serde_json::from_str(&m).ok())
                .unwrap_or(Value::Null),
        })
    }))
}

/// The time of the next likes check after `done` checks.
fn next_check(published: DateTime<Utc>, done: u32, now: DateTime<Utc>) -> DateTime<Utc> {
    let every = chrono::Duration::hours(CHECK_EVERY_HOURS);
    let slot = published + every * (done as i32 + 1);
    slot.max(now + every)
}

/// The like count among a post's statistics.
fn likes_in(metrics: &[crate::analytics::AnalyticsMetric]) -> Option<u64> {
    let m = metrics.iter().find(|m| {
        m.label.eq_ignore_ascii_case("likes") || m.label.eq_ignore_ascii_case("favorites")
    })?;
    let v = m.total.or_else(|| m.data.last().map(|p| p.value))?;
    Some(v.max(0.0) as u64)
}

/// What one action came to.
enum Acted {
    Done(Option<String>),
    Failed(String),
    Unknown(String),
    Retry(String),
}

/// What to do.
#[derive(Clone)]
enum Action {
    Repost,
    Reply(String),
}

// ------------------------------------------------------------------ facade

impl Posta {
    /// Every platform with at least one plug.
    pub fn plug_support(&self) -> Vec<PlatformPlugs> {
        self.inner
            .registry
            .all()
            .filter_map(|p| {
                let caps = p.plugs();
                if !caps.any() {
                    return None;
                }
                let info = p.info();
                let likes_permission = if caps.like_repost || caps.like_reply {
                    likes_permission(p.as_ref())
                } else {
                    None
                };
                Some(PlatformPlugs {
                    provider: info.id,
                    name: info.name,
                    caps,
                    max_checks: MAX_CHECKS_PER_POST,
                    check_every_hours: CHECK_EVERY_HOURS,
                    likes_permission,
                })
            })
            .collect()
    }

    /// Like rules, of one channel or every channel.
    pub fn plug_rules(&self, channel_id: Option<&str>) -> Result<Vec<PlugRule>> {
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {RULE_COLS} FROM plug_rules WHERE (?1 IS NULL OR channel_id = ?1) \
                 ORDER BY channel_id, plug"
            ))?;
            let rows = st.query_map(params![channel_id], rule_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Creates or changes the channel's rule for this action (one per
    /// channel and action). Turning a rule off cancels the checks under
    /// way; turning it on watches posts published from then on.
    pub async fn save_plug_rule(&self, input: PlugRuleInput) -> Result<PlugRule> {
        let ch = self.get_channel(&input.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let name = p.info().name;
        if !p.plugs().likes(input.plug) {
            return Err(Msg::posta_cant(input.plug, name).into());
        }
        if input.likes == 0 || input.likes > 10_000_000 {
            return Err(Msg::PlugLikesRange.into());
        }
        let text = if input.plug.takes_text() {
            Some(check_text(p.as_ref(), input.text.as_deref()).map_err(Error::Invalid)?)
        } else {
            None
        };
        let enabled = input.enabled.unwrap_or(true);
        let now = ts(self.now());
        let id = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let old: Option<(String, bool)> = tx
                .query_row(
                    "SELECT id, enabled FROM plug_rules WHERE channel_id = ?1 AND plug = ?2",
                    params![input.channel_id, input.plug.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let id = match old {
                Some((id, was_on)) => {
                    tx.execute(
                        "UPDATE plug_rules SET likes = ?2, text = ?3, enabled = ?4, \
                         since = CASE WHEN ?5 THEN ?6 ELSE since END, updated_at = ?6 WHERE id = ?1",
                        params![id, input.likes, text, enabled, enabled && !was_on, now],
                    )?;
                    id
                }
                None => {
                    let id = Uuid::new_v4().to_string();
                    tx.execute(
                        "INSERT INTO plug_rules (id, channel_id, plug, likes, text, enabled, since, \
                         created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7)",
                        params![id, input.channel_id, input.plug.as_str(), input.likes, text, enabled, now],
                    )?;
                    id
                }
            };
            if !enabled {
                cancel_watching(&tx, &id, &Msg::RuleTurnedOff.to_string(), &now)?;
            } else {
                tx.execute(
                    "UPDATE plug_watch SET threshold = ?2 WHERE rule_id = ?1 AND state = 'watching'",
                    params![id, input.likes],
                )?;
            }
            tx.commit()?;
            Ok(id)
        })?;
        self.changed();
        self.get_plug_rule(&id)
    }

    pub fn get_plug_rule(&self, id: &str) -> Result<PlugRule> {
        self.db(|c| {
            c.query_row(
                &format!("SELECT {RULE_COLS} FROM plug_rules WHERE id = ?1"),
                params![id],
                rule_row,
            )
            .optional()?
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "Could not find rule {id}. It may have been removed."
                ))
            })
        })
    }

    /// Removes a rule. Checks under way are cancelled; actions already
    /// sent stay in the history.
    pub fn remove_plug_rule(&self, id: &str) -> Result<()> {
        let now = ts(self.now());
        let n = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let n = tx.execute("DELETE FROM plug_rules WHERE id = ?1", params![id])?;
            cancel_watching(&tx, id, &Msg::RuleRemoved.to_string(), &now)?;
            tx.commit()?;
            Ok(n)
        })?;
        if n == 0 {
            return Err(Error::NotFound(format!(
                "Could not find rule {id}. It may have been removed."
            )));
        }
        self.changed();
        Ok(())
    }

    /// Cancels an action that has not been sent (a likes check under way
    /// or an other-account action waiting for its time).
    pub fn cancel_plug(&self, id: &str) -> Result<PlugActivity> {
        let now = ts(self.now());
        let n = self.db(|c| {
            let a = c.execute(
                "UPDATE plug_watch SET state = 'cancelled', message = 'Cancelled', updated_at = ?2 \
                 WHERE id = ?1 AND state IN ('watching', 'retry')",
                params![id, now],
            )?;
            let b = c.execute(
                "UPDATE plug_jobs SET state = 'cancelled', message = 'Cancelled', updated_at = ?2 \
                 WHERE id = ?1 AND state = 'waiting'",
                params![id, now],
            )?;
            Ok(a + b)
        })?;
        let found = self.plug_by_id(id)?;
        match found {
            None => Err(Error::NotFound(format!("Could not find action {id}."))),
            Some(a) if n == 0 => Err(Error::Invalid(format!(
                "this action can't be cancelled: it is {}",
                a.state.as_str()
            ))),
            Some(a) => {
                self.changed();
                Ok(a)
            }
        }
    }

    fn plug_by_id(&self, id: &str) -> Result<Option<PlugActivity>> {
        self.db(|c| {
            let w = c
                .query_row(
                    &format!(
                        "SELECT {WATCH_COLS} FROM plug_watch w LEFT JOIN plug_rules r ON r.id = w.rule_id \
                         WHERE w.id = ?1"
                    ),
                    params![id],
                    watch_row,
                )
                .optional()?;
            if w.is_some() {
                return Ok(w);
            }
            Ok(c.query_row(
                &format!("SELECT {JOB_COLS} FROM plug_jobs WHERE id = ?1"),
                params![id],
                job_row,
            )
            .optional()?)
        })
    }

    /// Actions, newest change first.
    pub fn plug_activity(&self, q: &PlugQuery) -> Result<Vec<PlugActivity>> {
        let limit = q.limit.unwrap_or(100).clamp(1, 1000) as usize;
        let mut out: Vec<PlugActivity> = self.db(|c| {
            let mut out = Vec::new();
            let mut st = c.prepare(&format!(
                "SELECT {WATCH_COLS} FROM plug_watch w LEFT JOIN plug_rules r ON r.id = w.rule_id \
                 WHERE (?1 IS NULL OR w.channel_id = ?1) AND (?2 IS NULL OR w.post_id = ?2) \
                 AND (?3 = 0 OR w.state IN ('watching', 'retry', 'sending')) \
                 ORDER BY w.updated_at DESC LIMIT ?4"
            ))?;
            let rows = st.query_map(
                params![q.channel_id, q.post_id, q.open_only, limit as i64],
                watch_row,
            )?;
            for r in rows {
                out.push(r?);
            }
            let mut st = c.prepare(&format!(
                "SELECT {JOB_COLS} FROM plug_jobs \
                 WHERE (?1 IS NULL OR channel_id = ?1 OR post_id IN \
                        (SELECT id FROM posts WHERE channel_id = ?1)) \
                 AND (?2 IS NULL OR post_id = ?2) \
                 AND (?3 = 0 OR state IN ('waiting', 'sending')) \
                 ORDER BY updated_at DESC LIMIT ?4"
            ))?;
            let rows = st.query_map(
                params![q.channel_id, q.post_id, q.open_only, limit as i64],
                job_row,
            )?;
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })?;
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        out.truncate(limit);
        Ok(out)
    }

    /// Every action of one post: what is stored, plus the post's own
    /// choices not stored yet (`planned` until it is published, then
    /// `waiting`; `cancelled` when it failed).
    pub async fn post_plugs(&self, post_id: &str) -> Result<Vec<PlugActivity>> {
        let post = self.get_post(post_id).await?;
        let mut out = self.plug_activity(&PlugQuery {
            post_id: Some(post.id.clone()),
            limit: Some(1000),
            ..Default::default()
        })?;
        if post.parent_id.is_some() {
            return Ok(out);
        }
        let choices = post_plugs_of(&post.settings).unwrap_or_default();
        for pl in choices {
            for ch in &pl.channel_ids {
                let stored = out.iter().any(|a| {
                    a.source == PlugSource::Post && a.plug == pl.plug && &a.channel_id == ch
                });
                if stored {
                    continue;
                }
                let (state, message, next_at) = match post.status {
                    PostStatus::Published => (
                        PlugState::Waiting,
                        None,
                        post.published_at
                            .map(|t| t + chrono::Duration::minutes(pl.delay_minutes as i64)),
                    ),
                    PostStatus::Failed | PostStatus::NeedsReview => (
                        PlugState::Cancelled,
                        Some(Msg::PostNotPublished.to_string()),
                        None,
                    ),
                    _ => (PlugState::Planned, None, None),
                };
                out.push(PlugActivity {
                    id: String::new(),
                    source: PlugSource::Post,
                    plug: pl.plug,
                    post_id: post.id.clone(),
                    channel_id: ch.clone(),
                    state,
                    rule_id: None,
                    threshold: None,
                    likes: None,
                    checks: 0,
                    max_checks: 0,
                    delay_minutes: Some(pl.delay_minutes),
                    text: pl.text.clone().filter(|_| pl.plug.takes_text()),
                    next_at,
                    message_coded: crate::messages::recognise_opt(message.as_deref()),
                    message,
                    result_url: None,
                    updated_at: None,
                });
            }
        }
        Ok(out)
    }

    /// Checks the plugs every minute until `shutdown` resolves (started by
    /// the scheduler, so they run while Posta runs).
    pub async fn run_plugs<F>(&self, shutdown: F)
    where
        F: std::future::Future<Output = ()> + Send,
    {
        tokio::pin!(shutdown);
        loop {
            if let Err(e) = self.run_plugs_once().await {
                tracing::error!("plugs: {e}");
            }
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            }
        }
    }

    /// One run: tidy up, find newly published posts, read the likes of the
    /// posts that are due (at most [`MAX_POSTS_PER_RUN`]) and send the
    /// actions that are due (at most [`MAX_ACTIONS_PER_RUN`]).
    pub async fn run_plugs_once(&self) -> Result<PlugRun> {
        let mut run = PlugRun::default();
        self.plug_sweep()?;
        self.plug_materialize()?;
        let now = ts(self.now());
        let posts: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT post_id FROM plug_watch WHERE state = 'watching' AND next_at IS NOT NULL \
                 AND next_at <= ?1 GROUP BY post_id ORDER BY MIN(next_at) LIMIT ?2",
            )?;
            let rows = st.query_map(params![now, MAX_POSTS_PER_RUN as i64], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for post_id in posts {
            match self.check_likes(&post_id).await {
                Ok((read, sent)) => {
                    run.checked += read as usize;
                    run.sent += sent;
                }
                Err(e) => tracing::warn!("plugs: post {post_id}: {e}"),
            }
        }
        // Actions to try again, then other-account actions.
        let retries: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id FROM plug_watch WHERE state = 'retry' AND next_at <= ?1 \
                 ORDER BY next_at LIMIT ?2",
            )?;
            let rows = st.query_map(params![now, MAX_ACTIONS_PER_RUN as i64], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for id in retries {
            if self.fire_watch(&id, "retry", None).await? {
                run.sent += 1;
            }
        }
        let jobs: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id FROM plug_jobs WHERE state = 'waiting' AND due_at <= ?1 \
                 ORDER BY due_at LIMIT ?2",
            )?;
            let rows = st.query_map(params![now, MAX_ACTIONS_PER_RUN as i64], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for id in jobs {
            match self.run_job(&id).await {
                Ok(true) => run.sent += 1,
                Ok(false) => {}
                Err(e) => tracing::warn!("plugs: action {id}: {e}"),
            }
        }
        if run.checked > 0 || run.sent > 0 {
            self.changed();
        }
        Ok(run)
    }

    // ------------------------------------------------------------ internals

    /// Interrupted sends become `unknown`; actions of posts that are gone
    /// or were not published are cancelled; a likes check interrupted
    /// after its claim is due again.
    fn plug_sweep(&self) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let stale = ts(now_t - chrono::Duration::minutes(STALE_SENDING_MINUTES));
        let msg = &Msg::PlugStoppedWhileSending.to_string();
        let n = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let mut n = 0;
            for table in ["plug_watch", "plug_jobs"] {
                n += tx.execute(
                    &format!(
                        "UPDATE {table} SET state = 'unknown', message = ?3, updated_at = ?2 \
                         WHERE state = 'sending' AND claimed_at < ?1"
                    ),
                    params![stale, now, msg],
                )?;
            }
            n += tx.execute(
                "UPDATE plug_watch SET state = 'cancelled', message = 'The post was deleted', \
                 updated_at = ?1 WHERE state IN ('watching', 'retry') \
                 AND NOT EXISTS (SELECT 1 FROM posts p WHERE p.id = plug_watch.post_id)",
                params![now],
            )?;
            n += tx.execute(
                "UPDATE plug_jobs SET state = 'cancelled', message = 'The post was deleted', \
                 updated_at = ?1 WHERE state = 'waiting' \
                 AND NOT EXISTS (SELECT 1 FROM posts p WHERE p.id = plug_jobs.post_id)",
                params![now],
            )?;
            n += tx.execute(
                "UPDATE plug_jobs SET state = 'cancelled', \
                 message = 'The post is no longer published', updated_at = ?1 \
                 WHERE state = 'waiting' AND EXISTS (SELECT 1 FROM posts p \
                   WHERE p.id = plug_jobs.post_id AND p.status <> 'published')",
                params![now],
            )?;
            tx.execute(
                "UPDATE plug_watch SET next_at = ?1, claim = NULL WHERE state = 'watching' \
                 AND next_at IS NULL AND claimed_at < ?2",
                params![now, stale],
            )?;
            tx.commit()?;
            Ok(n)
        })?;
        if n > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Rows for posts published since the last run: one per post and rule
    /// action, and one per post, action and other channel.
    fn plug_materialize(&self) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let oldest = ts(now_t - chrono::Duration::days(WATCH_DAYS));
        let first = chrono::Duration::hours(CHECK_EVERY_HOURS);
        // Like rules.
        let added = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let rules: Vec<PlugRule> = {
                let mut st = tx.prepare(&format!(
                    "SELECT {RULE_COLS} FROM plug_rules WHERE enabled = 1"
                ))?;
                let rows = st.query_map([], rule_row)?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut added = 0;
            for rule in rules {
                let posts: Vec<(String, String)> = {
                    let mut st = tx.prepare(
                        "SELECT id, published_at FROM posts WHERE channel_id = ?1 \
                         AND parent_id IS NULL AND status = 'published' AND release_id IS NOT NULL \
                         AND published_at >= ?2 AND published_at >= ?3",
                    )?;
                    let rows = st
                        .query_map(params![rule.channel_id, ts(rule.since), oldest], |r| {
                            Ok((r.get(0)?, r.get(1)?))
                        })?;
                    rows.collect::<rusqlite::Result<_>>()?
                };
                for (post_id, published) in posts {
                    let Ok(published) = parse_t(&published) else {
                        continue;
                    };
                    added += tx.execute(
                        "INSERT OR IGNORE INTO plug_watch (id, rule_id, post_id, plug, channel_id, \
                         state, next_at, threshold, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, 'watching', ?6, ?7, ?8, ?8)",
                        params![
                            Uuid::new_v4().to_string(),
                            rule.id,
                            post_id,
                            rule.plug.as_str(),
                            rule.channel_id,
                            ts(published + first),
                            rule.likes,
                            now
                        ],
                    )?;
                }
            }
            tx.commit()?;
            Ok(added)
        })?;
        // Choices made on posts.
        let posts: Vec<(String, String, String, String, String)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, p.channel_id, ch.provider, p.settings, p.published_at FROM posts p \
                 JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.parent_id IS NULL AND p.status = 'published' \
                 AND p.published_at >= ?1 AND p.settings LIKE '%\"plugs\"%' \
                 AND NOT EXISTS (SELECT 1 FROM plug_jobs j WHERE j.post_id = p.id)",
            )?;
            let rows = st.query_map(params![oldest], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut jobs = 0;
        for (post_id, channel_id, provider, settings, published) in posts {
            let settings: Value = serde_json::from_str(&settings).unwrap_or(Value::Null);
            let Ok(published) = parse_t(&published) else {
                continue;
            };
            let choices = match post_plugs_of(&settings) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("plugs: post {post_id}: {e}");
                    continue;
                }
            };
            let p = self.inner.registry.get(&provider);
            let channels = self.channels_by_id()?;
            jobs += self.db(|c| {
                let tx = crate::db::write_tx(c)?;
                let mut n = 0;
                for pl in &choices {
                    for other in &pl.channel_ids {
                        let problem =
                            job_problem(p.as_deref(), &provider, &channel_id, other, pl, &channels);
                        let (state, message) = match &problem {
                            None => ("waiting", None),
                            Some(m) => ("failed", Some(m.clone())),
                        };
                        let due = published + chrono::Duration::minutes(pl.delay_minutes as i64);
                        n += tx.execute(
                            "INSERT OR IGNORE INTO plug_jobs (id, post_id, plug, channel_id, \
                             delay_minutes, text, state, due_at, message, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                            params![
                                Uuid::new_v4().to_string(),
                                post_id,
                                pl.plug.as_str(),
                                other,
                                pl.delay_minutes,
                                pl.text
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|_| pl.plug.takes_text()),
                                state,
                                ts(due),
                                message,
                                now
                            ],
                        )?;
                    }
                }
                tx.commit()?;
                Ok(n)
            })?;
        }
        if added + jobs > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Channel id → provider id.
    fn channels_by_id(&self) -> Result<std::collections::HashMap<String, String>> {
        self.db(|c| {
            let mut st = c.prepare("SELECT id, provider FROM channels")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// One likes check of a post, shared by its rules. Returns whether the
    /// platform was read and how many actions were sent.
    async fn check_likes(&self, post_id: &str) -> Result<(bool, usize)> {
        let now_t = self.now();
        let now = ts(now_t);
        let claim = Uuid::new_v4().to_string();
        // Claim the check: only one process reads, and the count is kept.
        let n = self.db(|c| {
            Ok(c.execute(
                "UPDATE plug_watch SET next_at = NULL, checks = checks + 1, claim = ?3, \
                 claimed_at = ?2, updated_at = ?2 WHERE post_id = ?1 AND state = 'watching' \
                 AND next_at IS NOT NULL AND next_at <= ?2",
                params![post_id, now, claim],
            )?)
        })?;
        if n == 0 {
            return Ok((false, 0));
        }
        let claimed: Vec<(String, String, u32, u32)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id, rule_id, checks, read_errors FROM plug_watch WHERE claim = ?1",
            )?;
            let rows = st.query_map(params![claim], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let published: Option<DateTime<Utc>> = self.db(|c| {
            Ok(c.query_row(
                "SELECT published_at FROM posts WHERE id = ?1 AND status = 'published'",
                params![post_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten()
            .and_then(|s| parse_t(&s).ok()))
        })?;
        let Some(published) = published else {
            self.close_claimed(&claim, "cancelled", &Msg::PostNoLongerPublished.to_string())?;
            return Ok((false, 0));
        };
        let stats = match self.post_analytics(post_id, true).await {
            Ok(s) => s,
            Err(e) => {
                self.close_claimed(
                    &claim,
                    "cancelled",
                    &Msg::PlugPostUnreadable {
                        detail: e.to_string().into(),
                    }
                    .to_string(),
                )?;
                return Ok((false, 0));
            }
        };
        let likes = match stats.status {
            AnalyticsStatus::Ok => likes_in(&stats.metrics),
            AnalyticsStatus::TryLater => {
                // Put off by the platform: not counted, tried again later.
                let reason = stats.reason.unwrap_or_default();
                for (id, _, _, errors) in &claimed {
                    let errors = errors + 1;
                    self.db(|c| {
                        if errors >= MAX_READ_ERRORS {
                            c.execute(
                                "UPDATE plug_watch SET state = 'stopped', read_errors = ?2, \
                                 checks = checks - 1, message = ?3, claim = NULL, updated_at = ?4 \
                                 WHERE id = ?1",
                                params![
                                    id,
                                    errors,
                                    Msg::LikesUnreadable {
                                        reason: (&reason).into()
                                    }
                                    .to_string(),
                                    now
                                ],
                            )?;
                        } else {
                            c.execute(
                                "UPDATE plug_watch SET read_errors = ?2, checks = checks - 1, \
                                 next_at = ?3, message = ?4, claim = NULL, updated_at = ?5 WHERE id = ?1",
                                params![
                                    id,
                                    errors,
                                    ts(now_t + chrono::Duration::minutes(READ_RETRY_MINUTES)),
                                    reason,
                                    now
                                ],
                            )?;
                        }
                        Ok(())
                    })?;
                }
                return Ok((true, 0));
            }
            _ => {
                let reason = stats
                    .reason
                    .unwrap_or_else(|| Msg::NoStatistics.to_string());
                self.close_claimed(
                    &claim,
                    "stopped",
                    &Msg::LikesUnreadable {
                        reason: reason.into(),
                    }
                    .to_string(),
                )?;
                return Ok((true, 0));
            }
        };
        let Some(likes) = likes else {
            self.close_claimed(&claim, "stopped", &Msg::NoLikeCount.to_string())?;
            return Ok((true, 0));
        };
        let mut sent = 0;
        for (id, rule_id, checks, _) in claimed {
            let rule = self.get_plug_rule(&rule_id).ok();
            let Some(rule) = rule.filter(|r| r.enabled) else {
                self.db(|c| {
                    c.execute(
                        "UPDATE plug_watch SET state = 'cancelled', message = 'The rule was turned off', \
                         likes = ?2, claim = NULL, updated_at = ?3 WHERE id = ?1",
                        params![id, likes as i64, now],
                    )?;
                    Ok(())
                })?;
                continue;
            };
            if likes >= rule.likes as u64 {
                if self.fire_watch(&id, "watching", Some(likes)).await? {
                    sent += 1;
                }
                continue;
            }
            let next = next_check(published, checks, now_t);
            let over = checks >= MAX_CHECKS_PER_POST
                || next > published + chrono::Duration::days(WATCH_DAYS);
            self.db(|c| {
                if over {
                    c.execute(
                        "UPDATE plug_watch SET state = 'ended', likes = ?2, threshold = ?3, \
                         message = ?4, claim = NULL, updated_at = ?5 WHERE id = ?1",
                        params![
                            id,
                            likes as i64,
                            rule.likes,
                            Msg::LikesBelowThreshold {
                                likes,
                                needed: rule.likes,
                                count: checks,
                            }
                            .to_string(),
                            now
                        ],
                    )?;
                } else {
                    c.execute(
                        "UPDATE plug_watch SET likes = ?2, threshold = ?3, next_at = ?4, \
                         message = NULL, claim = NULL, updated_at = ?5 WHERE id = ?1 AND state = 'watching'",
                        params![id, likes as i64, rule.likes, ts(next), now],
                    )?;
                }
                Ok(())
            })?;
        }
        Ok((true, sent))
    }

    /// Ends every row of a claim with `state` and `message`.
    fn close_claimed(&self, claim: &str, state: &str, message: &str) -> Result<()> {
        let now = ts(self.now());
        self.db(|c| {
            c.execute(
                "UPDATE plug_watch SET state = ?2, message = ?3, claim = NULL, updated_at = ?4 \
                 WHERE claim = ?1",
                params![claim, state, message, now],
            )?;
            Ok(())
        })
    }

    /// Claims a watched post's action (`from` → `sending`) and sends it.
    /// Returns whether this call sent it.
    async fn fire_watch(&self, id: &str, from: &str, likes: Option<u64>) -> Result<bool> {
        let now = ts(self.now());
        // The claim is the record: committed before the platform is called.
        let claimed = self.db(|c| {
            Ok(c.execute(
                "UPDATE plug_watch SET state = 'sending', attempts = attempts + 1, \
                 likes = COALESCE(?3, likes), claim = NULL, claimed_at = ?4, updated_at = ?4 \
                 WHERE id = ?1 AND state = ?2 \
                 AND EXISTS (SELECT 1 FROM posts p WHERE p.id = plug_watch.post_id \
                             AND p.status = 'published')",
                params![id, from, likes.map(|n| n as i64), now],
            )?)
        })?;
        if claimed == 0 {
            return Ok(false);
        }
        self.changed();
        let row: (String, String, String, u32, Option<String>) = self.db(|c| {
            Ok(c.query_row(
                "SELECT w.post_id, w.plug, w.channel_id, w.attempts, r.text FROM plug_watch w \
                 LEFT JOIN plug_rules r ON r.id = w.rule_id WHERE w.id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?)
        })?;
        let (post_id, plug, channel_id, attempts, text) = row;
        let action = match kind_of(&plug) {
            PlugKind::Repost => Some(Action::Repost),
            _ => text.map(Action::Reply),
        };
        let acted = match action {
            None => Acted::Failed(Msg::RuleNoText.to_string()),
            Some(a) => {
                self.act(&post_id, &channel_id, a, &format!("plug-watch-{id}"))
                    .await
            }
        };
        self.record("plug_watch", id, attempts, acted)?;
        Ok(true)
    }

    /// Sends an other-account action whose time came. Returns whether this
    /// call sent it.
    async fn run_job(&self, id: &str) -> Result<bool> {
        let now_t = self.now();
        let now = ts(now_t);
        let late = ts(now_t - chrono::Duration::hours(MAX_LATE_HOURS));
        let claimed = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            tx.execute(
                "UPDATE plug_jobs SET state = 'cancelled', updated_at = ?3, \
                 message = 'Posta was not running at the time, so this was not sent' \
                 WHERE id = ?1 AND state = 'waiting' AND due_at < ?2",
                params![id, late, now],
            )?;
            // The claim is the record: committed before the platform is called.
            let n = tx.execute(
                "UPDATE plug_jobs SET state = 'sending', attempts = attempts + 1, claimed_at = ?2, \
                 updated_at = ?2 WHERE id = ?1 AND state = 'waiting' AND due_at <= ?2 \
                 AND EXISTS (SELECT 1 FROM posts p WHERE p.id = plug_jobs.post_id \
                             AND p.status = 'published')",
                params![id, now],
            )?;
            tx.commit()?;
            Ok(n)
        })?;
        if claimed == 0 {
            return Ok(false);
        }
        self.changed();
        let (post_id, plug, channel_id, attempts, text): (
            String,
            String,
            String,
            u32,
            Option<String>,
        ) = self.db(|c| {
            Ok(c.query_row(
                "SELECT post_id, plug, channel_id, attempts, text FROM plug_jobs WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?)
        })?;
        let action = match kind_of(&plug) {
            PlugKind::Repost => Some(Action::Repost),
            _ => text.map(Action::Reply),
        };
        let acted = match action {
            None => Acted::Failed(Msg::NoCommentText.to_string()),
            Some(a) => {
                self.act(&post_id, &channel_id, a, &format!("plug-job-{id}"))
                    .await
            }
        };
        self.record("plug_jobs", id, attempts, acted)?;
        Ok(true)
    }

    /// Saves an action's outcome.
    fn record(&self, table: &str, id: &str, attempts: u32, acted: Acted) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let again = ts(now_t + chrono::Duration::minutes(RETRY_MINUTES));
        let (waiting, time_col) = if table == "plug_jobs" {
            ("waiting", "due_at")
        } else {
            ("retry", "next_at")
        };
        // The platform already acted (or refused): kept through a busy
        // database. If it still can't be saved, the row stays `sending`;
        // `plug_sweep` makes it `unknown` after `STALE_SENDING_MINUTES`, so
        // it is never sent again.
        self.db_record(&format!("plug action {id}: its result"), |c| {
            match &acted {
                Acted::Done(url) => c.execute(
                    &format!(
                        "UPDATE {table} SET state = 'done', result_url = ?2, message = NULL, \
                         updated_at = ?3 WHERE id = ?1 AND state = 'sending'"
                    ),
                    params![id, url, now],
                )?,
                Acted::Retry(m) if attempts < MAX_ATTEMPTS => c.execute(
                    &format!(
                        "UPDATE {table} SET state = '{waiting}', {time_col} = ?2, message = ?3, \
                         updated_at = ?4 WHERE id = ?1 AND state = 'sending'"
                    ),
                    params![
                        id,
                        again,
                        Msg::PlugTryFailed {
                            attempt: attempts,
                            max: MAX_ATTEMPTS,
                            detail: m.clone().into(),
                        }
                        .to_string(),
                        now
                    ],
                )?,
                Acted::Retry(m) => c.execute(
                    &format!(
                        "UPDATE {table} SET state = 'failed', message = ?2, updated_at = ?3 \
                         WHERE id = ?1 AND state = 'sending'"
                    ),
                    params![id, format!("{m} (gave up after {attempts} tries)"), now],
                )?,
                Acted::Failed(m) => c.execute(
                    &format!(
                        "UPDATE {table} SET state = 'failed', message = ?2, updated_at = ?3 \
                         WHERE id = ?1 AND state = 'sending'"
                    ),
                    params![id, m, now],
                )?,
                Acted::Unknown(m) => c.execute(
                    &format!(
                        "UPDATE {table} SET state = 'unknown', message = ?2, updated_at = ?3 \
                         WHERE id = ?1 AND state = 'sending'"
                    ),
                    params![id, m, now],
                )?,
            };
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    /// Does one action on the post as `channel_id`. Never returns an
    /// error: every failure is an outcome. `key` names this action (its
    /// row): a reply is sent with it as its post id, so the platform's
    /// repeat detection (Mastodon's `Idempotency-Key`, Bluesky's record
    /// key) tells it apart from the post it answers and from other actions.
    async fn act(&self, post_id: &str, channel_id: &str, action: Action, key: &str) -> Acted {
        let release = match self.db(|c| release_of(c, post_id)) {
            Ok(Some(r)) => r,
            Ok(None) => return Acted::Failed(Msg::PostNoAddress.to_string()),
            Err(e) => {
                return Acted::Retry(
                    Msg::PostUnreadable {
                        detail: e.to_string().into(),
                    }
                    .to_string(),
                );
            }
        };
        let post_channel: Option<String> = self
            .db(|c| {
                Ok(c.query_row(
                    "SELECT ch.provider FROM posts p JOIN channels ch ON ch.id = p.channel_id \
                     WHERE p.id = ?1",
                    params![post_id],
                    |r| r.get(0),
                )
                .optional()?)
            })
            .ok()
            .flatten();
        let ch = match self.get_channel(channel_id).await {
            Ok(c) => c,
            Err(_) => {
                return Acted::Failed(Msg::ActorRemoved.to_string());
            }
        };
        if post_channel.as_deref() != Some(ch.provider.as_str()) {
            return Acted::Failed(Msg::ActorOtherPlatform.to_string());
        }
        if ch.disabled {
            return Acted::Failed(
                Msg::ChannelTurnedOff {
                    channel: ch.name.clone(),
                }
                .to_string(),
            );
        }
        if ch.needs_reconnect {
            return Acted::Failed(
                Msg::ChannelReconnectFirst {
                    channel: ch.name.clone(),
                }
                .to_string(),
            );
        }
        let Some(p) = self.inner.registry.get(&ch.provider) else {
            return Acted::Failed(Msg::PlatformNotInThisBuild.to_string());
        };
        let secrets = match self.inner.secrets.get(&ch.id) {
            Ok(Some(s)) => s,
            Ok(None) => {
                let _ = self.mark_reconnect(&ch.id);
                return Acted::Failed(
                    Msg::ChannelSignInMissing {
                        channel: ch.name.clone(),
                    }
                    .to_string(),
                );
            }
            Err(e) => {
                return Acted::Retry(
                    Msg::SignInUnreadable {
                        detail: e.to_string().into(),
                    }
                    .to_string(),
                );
            }
        };
        let mut secrets = match self.fresh_secrets(&p, &ch.id, secrets).await {
            Ok(s) => s,
            Err(ProviderError::Retryable(m)) => return Acted::Retry(m),
            Err(e) => {
                let _ = self.mark_reconnect(&ch.id);
                return Acted::Failed(
                    Msg::ChannelSignInNotRenewed {
                        channel: ch.name.clone(),
                        detail: e.to_string().into(),
                    }
                    .to_string(),
                );
            }
        };
        let text = match &action {
            Action::Reply(t) => match check_text(p.as_ref(), Some(t)) {
                Ok(t) => Some(t),
                Err(m) => return Acted::Failed(crate::error::sentence(&m)),
            },
            Action::Repost => None,
        };
        let ctx = self.provider_ctx(p.as_ref()).with_post_id(post_id);
        let mut refreshed = false;
        loop {
            let call = async {
                match &text {
                    None => p.repost(&ctx, &secrets, &release).await.map(|_| None),
                    Some(t) => {
                        let out = OutgoingPost {
                            post_id: key.to_string(),
                            content: t.clone(),
                            media: Vec::new(),
                            settings: Value::Null,
                        };
                        let reply = ReplyTo {
                            root: release.clone(),
                            parent: release.clone(),
                        };
                        match p.comment_with(&ctx, &secrets, &out, &reply).await? {
                            PublishResult::Done(r) => Ok(Some(r.url)),
                            PublishResult::Pending(d) => {
                                self.finish_pending(p.as_ref(), &ctx, &secrets, d).await
                            }
                        }
                    }
                }
            };
            let result = match tokio::time::timeout(ACTION_TIMEOUT, call).await {
                Err(_) => {
                    return Acted::Unknown(Msg::PlugNoAnswer.to_string());
                }
                Ok(r) => r,
            };
            return match result {
                Ok(url) => Acted::Done(url.filter(|u| !u.is_empty())),
                Err(ProviderError::RefreshToken) if !refreshed => {
                    refreshed = true;
                    match self.refreshed_secrets(&p, &ch.id, &secrets).await {
                        Ok(s) => {
                            secrets = s;
                            continue;
                        }
                        Err(ProviderError::Retryable(m)) => Acted::Retry(m),
                        Err(e) => {
                            let _ = self.mark_reconnect(&ch.id);
                            Acted::Failed(
                                Msg::ChannelSignInNotRenewed {
                                    channel: ch.name.clone(),
                                    detail: e.to_string().into(),
                                }
                                .to_string(),
                            )
                        }
                    }
                }
                Err(ProviderError::RefreshToken) => {
                    let _ = self.mark_reconnect(&ch.id);
                    Acted::Failed(
                        Msg::ChannelSignInExpired {
                            channel: ch.name.clone(),
                        }
                        .to_string(),
                    )
                }
                Err(ProviderError::BadBody(m)) | Err(ProviderError::MediaHostRequired(m)) => {
                    Acted::Failed(crate::error::sentence(&m))
                }
                Err(ProviderError::Disconnected(m)) => {
                    let _ = self.mark_reconnect(&ch.id);
                    Acted::Failed(crate::error::sentence(&m))
                }
                Err(ProviderError::Retryable(m)) => Acted::Retry(m),
                Err(ProviderError::Unknown(m)) => {
                    Acted::Unknown(Msg::PlugUnconfirmed { detail: m.into() }.to_string())
                }
            };
        }
    }

    /// Waits for a reply the platform processes (Threads): status checks
    /// on a short ramp, then `finalize`. Anything unclear is `Unknown`.
    async fn finish_pending(
        &self,
        p: &dyn Provider,
        ctx: &crate::providers::ProviderContext,
        secrets: &crate::providers::Secrets,
        mut data: Value,
    ) -> std::result::Result<Option<String>, ProviderError> {
        let sleeper = self.automation_sleeper();
        for wait in PENDING_WAITS {
            sleeper.sleep(Duration::from_secs(wait)).await;
            let checked = match p.check_status(ctx, secrets, &data).await {
                Ok(PendingCheck::Ready(d)) => p.finalize(ctx, secrets, &d).await,
                other => other,
            };
            match checked {
                Ok(PendingCheck::Completed(r)) => return Ok(Some(r.url)),
                Ok(PendingCheck::Pending(d)) | Ok(PendingCheck::Ready(d)) => data = d,
                Ok(PendingCheck::Failed(m)) => return Err(ProviderError::BadBody(m)),
                Err(e @ ProviderError::BadBody(_)) => return Err(e),
                Err(e) => return Err(ProviderError::Unknown(e.to_string())),
            }
        }
        Err(ProviderError::Unknown(
            Msg::ReplyStillProcessing.to_string(),
        ))
    }
}

/// Cancels a rule's checks under way.
fn cancel_watching(c: &Connection, rule_id: &str, msg: &str, now: &str) -> Result<()> {
    c.execute(
        "UPDATE plug_watch SET state = 'cancelled', message = ?2, updated_at = ?3 \
         WHERE rule_id = ?1 AND state IN ('watching', 'retry')",
        params![rule_id, msg, now],
    )?;
    Ok(())
}

/// Why an other-account action can't run, if it can't.
fn job_problem(
    p: Option<&dyn Provider>,
    provider: &str,
    post_channel: &str,
    other: &str,
    pl: &PostPlug,
    channels: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let Some(p) = p else {
        return Some(Msg::PlatformNotInThisBuild.to_string());
    };
    if !p.plugs().others(pl.plug) {
        return Some(crate::error::sentence(
            &Msg::others_cant(pl.plug, p.info().name).to_string(),
        ));
    }
    if other == post_channel {
        return Some(Msg::OwnPost.to_string());
    }
    match channels.get(other) {
        None => Some(Msg::ActorRemoved.to_string()),
        Some(prov) if prov != provider => Some(Msg::ActorOtherPlatform.to_string()),
        Some(_)
            if pl.plug.takes_text() && pl.text.as_deref().is_none_or(|t| t.trim().is_empty()) =>
        {
            Some(Msg::NoCommentText.to_string())
        }
        Some(_) => None,
    }
}

/// The sign-in choice reading likes needs, from the provider's statistics
/// support (Threads: "analytics").
fn likes_permission(p: &dyn Provider) -> Option<PermissionHint> {
    let support = p.analytics()?;
    if support.permissions.is_empty() {
        return None;
    }
    let key = support.option.clone()?;
    let label = p
        .oauth()
        .and_then(|s| s.optional_scopes.into_iter().find(|o| o.key == key))
        .map(|o| o.label)
        .unwrap_or_default();
    Some(PermissionHint {
        option: key,
        label,
        permissions: support.permissions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn checks_follow_postiz_six_hours_apart() {
        let p = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
        let h = |n| p + chrono::Duration::hours(n);
        assert_eq!(next_check(p, 1, h(6)), h(12));
        assert_eq!(next_check(p, 2, h(12)), h(18));
        // A check run late (Posta was closed) waits a full interval.
        assert_eq!(next_check(p, 1, h(30)), h(36));
    }

    #[test]
    fn settings_choices_parse_and_absent_is_none() {
        assert!(post_plugs_of(&serde_json::json!({})).unwrap().is_empty());
        let v = serde_json::json!({"plugs": [{"plug": "comment", "channelIds": ["a"], "delayMinutes": 60, "text": "Nice"}]});
        let p = post_plugs_of(&v).unwrap();
        assert_eq!(p[0].plug, PlugKind::Comment);
        assert_eq!(p[0].delay_minutes, 60);
        assert!(post_plugs_of(&serde_json::json!({"plugs": "x"})).is_err());
    }
}
