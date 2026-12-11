//! Keyword replies to comments (Additions 0.23; see `docs/CONTRACT.md`).
//!
//! Per Instagram channel, a list of rules: keywords and a reply. While
//! Posta runs, every [`CHECK_EVERY_MINUTES`] minutes it reads the account's
//! latest posts (posts not made with Posta too) with their newest top-level
//! comments in one request, and answers a new comment by someone else whose
//! text has one of a rule's keywords, with that rule's reply, publicly.
//!
//! The parts, kept apart so that another runner (a relay) can do the same
//! checks later:
//!
//! - **What to fetch**: [`CommentWindow`] and the provider
//!   ([`crate::providers::Provider::recent_comments`]).
//! - **How to match**: [`keyword_matches`], [`first_match`] and
//!   [`plan_check`], pure functions of the rules, the comments read, what was
//!   seen before and the time.
//! - **What to send**: one [`crate::providers::Provider::reply_to_comment`]
//!   per job.
//! - The loop, rows and caps: [`Posta::run_replies_once`].
//!
//! **Matching.** A rule matches a comment when the comment contains *any*
//! of the rule's keywords as whole words: case is ignored (Unicode lower
//! case), words are Unicode words (UAX #29, so "price" does not match
//! "priceless" and "café" is one word), and a keyword of several words
//! matches those words next to each other. A keyword with no letters or
//! digits (an emoji) matches anywhere in the text. Rules are tried in their
//! list order (oldest first); the first rule that matches answers, and a
//! comment gets one reply at most.
//!
//! **Safety.**
//! - A comment that existed before a rule was created or last turned on is
//!   never answered by it: the comment's time on the platform must be no
//!   earlier than the rule's `since`, and the first check of a channel (or
//!   the first after every rule of it was off) marks every comment it sees
//!   as seen without answering, as feeds do.
//! - At most one reply per comment, ever: a job row per comment (the
//!   comment id is unique) is written in the same transaction that marks
//!   the comment seen, and is claimed (`waiting` → `sending`) by a
//!   compare-and-set update that commits before the platform is called. An
//!   unclear outcome becomes `unknown` and is never sent again; so does a
//!   `sending` row older than [`STALE_SENDING_MINUTES`].
//! - Only top-level comments by others: replies (`parent_id`) and the
//!   account's own comments are never answered.
//! - Caps: [`MAX_REPLIES_PER_RUN`] per run, [`MAX_REPLIES_PER_HOUR`] and
//!   [`MAX_REPLIES_PER_DAY`] per channel; the rest wait. A comment more than
//!   [`MAX_COMMENT_AGE_HOURS`] old is not answered.
//! - A missing permission, an expired sign-in or a "slow down" answer stops
//!   or pauses the channel's checks with a sentence; nothing is tried in a
//!   tight loop.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::Posta;
use crate::analytics::PermissionHint;
use crate::db::{ts, write_tx};
use crate::error::{Error, Result};
use crate::messages::Msg;
use crate::providers::{Provider, ProviderError, Secrets};

/// Minutes between two checks of a channel. One read per check (the posts
/// with their comments nested), so 288 reads a day per channel, far below
/// Instagram's limit of 4800 calls per impression in 24 hours.
pub const CHECK_EVERY_MINUTES: i64 = 5;
/// Posts read per check (the latest ones).
pub const MAX_POSTS: usize = 10;
/// Posts older than this are left alone.
pub const POST_DAYS: i64 = 14;
/// Newest comments read per post (Meta: at most 50 per query).
pub const COMMENTS_PER_POST: usize = 50;
/// A comment older than this gets no reply (Posta was closed meanwhile).
pub const MAX_COMMENT_AGE_HOURS: i64 = 72;
/// Replies sent in one run, every channel together.
pub const MAX_REPLIES_PER_RUN: usize = 10;
/// Replies per channel in any hour.
pub const MAX_REPLIES_PER_HOUR: u32 = 20;
/// Replies per channel in any 24 hours.
pub const MAX_REPLIES_PER_DAY: u32 = 100;
/// Rules per channel.
pub const MAX_RULES_PER_CHANNEL: usize = 20;
/// Keywords per rule.
pub const MAX_KEYWORDS: usize = 20;
/// Characters per keyword.
pub const MAX_KEYWORD_CHARS: usize = 100;
/// Characters per reply. Meta's pages give no limit for a comment; Posta
/// keeps automatic replies short.
pub const MAX_REPLY_CHARS: usize = 300;
/// Pause after a "slow down" answer.
pub const RATE_LIMIT_PAUSE_MINUTES: i64 = 60;
/// Pause after the platform restricted the account's activity.
pub const BLOCKED_PAUSE_HOURS: i64 = 24;
/// Longest wait after failed reads (the wait doubles with each failure).
pub const MAX_BACKOFF_MINUTES: i64 = 6 * 60;
/// Tries of a reply the platform refused without posting it.
pub const MAX_ATTEMPTS: u32 = 3;
/// Wait before such a try.
pub const RETRY_MINUTES: i64 = 10;
/// A `sending` row older than this was interrupted: `unknown`.
pub const STALE_SENDING_MINUTES: i64 = 30;
/// Seen comments are forgotten after this (their posts are no longer read).
pub const SEEN_KEEP_DAYS: i64 = 30;
/// Longest wait for one platform call.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// Migration `comment_replies` (see `db::MIGRATIONS`): only new tables.
pub(crate) const COMMENT_REPLIES_MIGRATION: &str = r#"
-- Keyword rules, in list order per channel. `since`: comments made from
-- then on may be answered (reset when the rule is turned back on).
CREATE TABLE IF NOT EXISTS reply_rules (
    id         TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL,
    keywords   TEXT NOT NULL,
    reply      TEXT NOT NULL,
    enabled    INTEGER NOT NULL DEFAULT 1,
    position   INTEGER NOT NULL,
    since      TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS reply_rules_channel ON reply_rules(channel_id, position);
-- Per channel: whether its first check (marks everything seen) ran, when
-- it is due, and why it is paused or stopped. `state`: 'watching',
-- 'paused', 'permission' or 'signin' (stopped until the sign-in changes:
-- `stopped_for` is a hash of the sign-in that was refused).
CREATE TABLE IF NOT EXISTS reply_channels (
    channel_id    TEXT PRIMARY KEY,
    primed_at     TEXT,
    checked_at    TEXT,
    next_check_at TEXT,
    failures      INTEGER NOT NULL DEFAULT 0,
    state         TEXT NOT NULL DEFAULT 'watching',
    message       TEXT,
    paused_until  TEXT,
    stopped_for   TEXT,
    updated_at    TEXT NOT NULL
);
-- Comments already looked at, answered or not.
CREATE TABLE IF NOT EXISTS reply_seen (
    channel_id TEXT NOT NULL,
    comment_id TEXT NOT NULL,
    seen_at    TEXT NOT NULL,
    PRIMARY KEY (channel_id, comment_id)
);
CREATE INDEX IF NOT EXISTS reply_seen_age ON reply_seen(seen_at);
-- One reply per comment, ever (the comment id is unique).
CREATE TABLE IF NOT EXISTS reply_jobs (
    id           TEXT PRIMARY KEY,
    channel_id   TEXT NOT NULL,
    rule_id      TEXT,
    comment_id   TEXT NOT NULL UNIQUE,
    media_id     TEXT NOT NULL,
    media_url    TEXT,
    author       TEXT,
    comment_text TEXT,
    commented_at TEXT,
    reply        TEXT NOT NULL,
    state        TEXT NOT NULL,
    attempts     INTEGER NOT NULL DEFAULT 0,
    next_at      TEXT,
    message      TEXT,
    reply_id     TEXT,
    claimed_at   TEXT,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS reply_jobs_due ON reply_jobs(state, next_at);
CREATE INDEX IF NOT EXISTS reply_jobs_claims ON reply_jobs(channel_id, claimed_at);
"#;

// ---------------------------------------------------------- provider types

/// A platform's comment replies ([`Provider::comment_replies`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentReplyCaps {
    /// The permission reading and answering comments needs.
    pub permission: String,
    /// The sign-in choice (`optionalScopes` key) that asks for it.
    pub option: String,
}

/// How much one check reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentWindow {
    pub max_posts: usize,
    pub comments_per_post: usize,
}

impl Default for CommentWindow {
    fn default() -> Self {
        Self {
            max_posts: MAX_POSTS,
            comments_per_post: COMMENTS_PER_POST,
        }
    }
}

/// One post of the account with its newest comments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMedia {
    pub id: String,
    /// The post's address (may be empty).
    pub url: String,
    pub created_at: Option<DateTime<Utc>>,
    pub comments: Vec<RemoteComment>,
}

/// A comment as the platform gave it. Its text is someone else's words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteComment {
    pub id: String,
    pub text: String,
    /// The commenter's user name.
    pub author: Option<String>,
    pub author_id: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
    /// Set for a reply to another comment.
    pub parent_id: Option<String>,
    /// Written by the account itself.
    pub own: bool,
}

/// Why reading comments or replying did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommentError {
    /// The sign-in lacks the permission.
    Permission(String),
    /// The sign-in expired: renew it and try once more.
    SignIn,
    /// The sign-in is no longer valid: reconnect.
    Disconnected(String),
    /// "Slow down": pause.
    RateLimited(String),
    /// The platform restricted the account's activity: pause longer.
    Blocked(String),
    /// The comment can't be answered (deleted, hidden). Nothing was sent.
    Gone(String),
    /// Any other refusal. Nothing was sent.
    Refused(String),
    /// Nothing was sent; may be tried again.
    Retry(String),
    /// A reply may have been posted: never sent again.
    Unknown(String),
}

impl From<ProviderError> for CommentError {
    fn from(e: ProviderError) -> Self {
        match e {
            ProviderError::RefreshToken => CommentError::SignIn,
            ProviderError::Disconnected(m) => CommentError::Disconnected(m),
            ProviderError::Retryable(m) => CommentError::Retry(m),
            ProviderError::Unknown(m) => CommentError::Unknown(m),
            ProviderError::BadBody(m) | ProviderError::MediaHostRequired(m) => {
                CommentError::Refused(m)
            }
        }
    }
}

impl CommentError {
    fn detail(&self) -> String {
        match self {
            CommentError::SignIn => "the sign-in expired".into(),
            CommentError::Permission(m)
            | CommentError::Disconnected(m)
            | CommentError::RateLimited(m)
            | CommentError::Blocked(m)
            | CommentError::Gone(m)
            | CommentError::Refused(m)
            | CommentError::Retry(m)
            | CommentError::Unknown(m) => m.clone(),
        }
    }
}

// ------------------------------------------------------------------ types

/// One keyword rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRule {
    pub id: String,
    pub channel_id: String,
    pub keywords: Vec<String>,
    /// The reply (plain text).
    pub reply: String,
    pub enabled: bool,
    /// List order in the channel (lower first): the first matching rule
    /// answers.
    pub position: u32,
    /// Comments made from then on may be answered.
    pub since: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRuleInput {
    /// Absent: a new rule (added at the end of the list).
    #[serde(default)]
    pub id: Option<String>,
    pub channel_id: String,
    pub keywords: Vec<String>,
    pub reply: String,
    /// Absent: on.
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplyState {
    /// Waiting to be sent (its turn, a cap, or a try again later).
    Waiting,
    /// Being sent now.
    Sending,
    /// Sent.
    Done,
    /// Not sent: the platform refused it, or it could not be sent.
    Failed,
    /// It may have been sent: Posta could not confirm it. Never sent again.
    Unknown,
    /// Not sent: the rule was turned off or removed, or it was too late.
    Cancelled,
}

impl ReplyState {
    pub fn as_str(self) -> &'static str {
        match self {
            ReplyState::Waiting => "waiting",
            ReplyState::Sending => "sending",
            ReplyState::Done => "done",
            ReplyState::Failed => "failed",
            ReplyState::Unknown => "unknown",
            ReplyState::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "waiting" => ReplyState::Waiting,
            "sending" => ReplyState::Sending,
            "done" => ReplyState::Done,
            "failed" => ReplyState::Failed,
            "unknown" => ReplyState::Unknown,
            _ => ReplyState::Cancelled,
        }
    }
}

/// One reply, waiting, under way or past.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyActivity {
    pub id: String,
    pub channel_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    pub comment_id: String,
    pub media_id: String,
    /// The post on the platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    /// The commenter's user name (someone else's words).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The comment (someone else's words).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commented_at: Option<DateTime<Utc>>,
    /// The reply Posta sends or sent.
    pub reply: String,
    pub state: ReplyState,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<DateTime<Utc>>,
    /// Posta's sentence about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_coded: Option<crate::messages::Coded>,
    /// The reply's id on the platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// `relay` when the relay answered it (0.24); absent: this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyQuery {
    #[serde(default)]
    pub channel_id: Option<String>,
    /// Only replies still to be sent.
    #[serde(default)]
    pub open_only: bool,
    /// Default 50, at most 500.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// The fixed limits, for the fronts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyLimits {
    pub check_every_minutes: i64,
    pub max_posts: usize,
    pub post_days: i64,
    pub max_comment_age_hours: i64,
    pub per_run: usize,
    pub per_hour: u32,
    pub per_day: u32,
    pub max_rules: usize,
    pub max_keywords: usize,
    pub max_keyword_chars: usize,
    pub max_reply_chars: usize,
}

impl ReplyLimits {
    pub fn current() -> Self {
        Self {
            check_every_minutes: CHECK_EVERY_MINUTES,
            max_posts: MAX_POSTS,
            post_days: POST_DAYS,
            max_comment_age_hours: MAX_COMMENT_AGE_HOURS,
            per_run: MAX_REPLIES_PER_RUN,
            per_hour: MAX_REPLIES_PER_HOUR,
            per_day: MAX_REPLIES_PER_DAY,
            max_rules: MAX_RULES_PER_CHANNEL,
            max_keywords: MAX_KEYWORDS,
            max_keyword_chars: MAX_KEYWORD_CHARS,
            max_reply_chars: MAX_REPLY_CHARS,
        }
    }
}

/// A platform that has comment replies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformReplies {
    pub provider: String,
    pub name: String,
    /// The sign-in choice and permission needed.
    pub permission: PermissionHint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplySupport {
    pub platforms: Vec<PlatformReplies>,
    pub limits: ReplyLimits,
}

/// A channel's checks, as the fronts show them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyStatus {
    pub channel_id: String,
    /// `unsupported`, `off` (no rule on), `watching`, `paused` or `stopped`.
    pub state: String,
    /// Rules turned on.
    pub rules_on: usize,
    /// The sign-in lacks the permission (known from the sign-in, or the
    /// platform refused).
    pub needs_permission: bool,
    pub needs_reconnect: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_coded: Option<crate::messages::Coded>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_check_at: Option<DateTime<Utc>>,
    pub limits: ReplyLimits,
    /// "Also answer while this computer is off" (0.24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<crate::relay::ReplyRelay>,
}

/// What one run did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRun {
    /// Channels read.
    pub checked: usize,
    /// New comments seen.
    pub seen: usize,
    /// Replies queued.
    pub queued: usize,
    /// Replies sent (whatever the outcome).
    pub sent: usize,
}

// ---------------------------------------------------------------- matching

/// Lower-cased Unicode words of `text`.
fn words(text: &str) -> Vec<String> {
    text.unicode_words().map(str::to_lowercase).collect()
}

/// Whether `keyword` is in `text` as whole words (see the module docs).
pub fn keyword_matches(keyword: &str, text: &str) -> bool {
    let k = words(keyword);
    if k.is_empty() {
        let k = keyword.trim().to_lowercase();
        return !k.is_empty() && text.to_lowercase().contains(&k);
    }
    let t = words(text);
    t.windows(k.len()).any(|w| w == k.as_slice())
}

/// Whether any of `keywords` is in `text`.
pub fn any_keyword(keywords: &[String], text: &str) -> bool {
    keywords.iter().any(|k| keyword_matches(k, text))
}

/// The first rule, in list order, that is on, was on when the comment was
/// made, and has a keyword in it.
pub fn first_match<'a>(rules: &'a [ReplyRule], comment: &RemoteComment) -> Option<&'a ReplyRule> {
    let made = comment.created_at?;
    let mut sorted: Vec<&ReplyRule> = rules.iter().collect();
    sorted.sort_by_key(|r| (r.position, r.created_at));
    sorted
        .into_iter()
        .find(|r| r.enabled && made >= r.since && any_keyword(&r.keywords, &comment.text))
}

/// A reply to queue.
#[derive(Debug, Clone, PartialEq)]
pub struct NewReply {
    pub comment_id: String,
    pub media_id: String,
    pub media_url: String,
    pub author: Option<String>,
    pub text: String,
    pub commented_at: DateTime<Utc>,
    pub rule_id: String,
    pub reply: String,
}

/// What one check decided.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckPlan {
    /// Comments to mark seen (every new one, answered or not).
    pub seen: Vec<String>,
    pub replies: Vec<NewReply>,
}

/// Decides one check: every comment not seen before is marked seen; on a
/// primed channel, a top-level comment by someone else, at most
/// [`MAX_COMMENT_AGE_HOURS`] old, on a post at most [`POST_DAYS`] old, that
/// a rule matches, gets that rule's reply. A first (unprimed) check
/// answers nothing.
pub fn plan_check(
    rules: &[ReplyRule],
    media: &[RemoteMedia],
    is_seen: impl Fn(&str) -> bool,
    primed: bool,
    now: DateTime<Utc>,
    own_username: Option<&str>,
) -> CheckPlan {
    let mut plan = CheckPlan::default();
    let mut taken: HashSet<&str> = HashSet::new();
    let oldest_post = now - chrono::Duration::days(POST_DAYS);
    let oldest_comment = now - chrono::Duration::hours(MAX_COMMENT_AGE_HOURS);
    for m in media {
        for c in &m.comments {
            if is_seen(&c.id) || !taken.insert(c.id.as_str()) {
                continue;
            }
            plan.seen.push(c.id.clone());
            if !primed || c.parent_id.is_some() || c.own {
                continue;
            }
            if let (Some(own), Some(a)) = (own_username, c.author.as_deref())
                && !own.is_empty()
                && own.trim_start_matches('@').eq_ignore_ascii_case(a)
            {
                continue;
            }
            if m.created_at.is_none_or(|t| t < oldest_post) {
                continue;
            }
            let Some(made) = c.created_at else { continue };
            if made < oldest_comment {
                continue;
            }
            if let Some(rule) = first_match(rules, c) {
                plan.replies.push(NewReply {
                    comment_id: c.id.clone(),
                    media_id: m.id.clone(),
                    media_url: m.url.clone(),
                    author: c.author.clone(),
                    text: c.text.clone(),
                    commented_at: made,
                    rule_id: rule.id.clone(),
                    reply: rule.reply.clone(),
                });
            }
        }
    }
    plan
}

/// Checks and tidies a rule's keywords and reply.
pub fn clean_rule(
    keywords: &[String],
    reply: &str,
) -> std::result::Result<(Vec<String>, String), Msg> {
    let mut out: Vec<String> = Vec::new();
    for k in keywords {
        let k = k.trim();
        if k.is_empty() {
            continue;
        }
        if k.chars().count() > MAX_KEYWORD_CHARS {
            return Err(Msg::ReplyKeywordTooLong {
                max: MAX_KEYWORD_CHARS,
            });
        }
        if !out.iter().any(|o| o.to_lowercase() == k.to_lowercase()) {
            out.push(k.to_string());
        }
    }
    if out.is_empty() {
        return Err(Msg::ReplyRuleNeedsKeyword);
    }
    if out.len() > MAX_KEYWORDS {
        return Err(Msg::ReplyRuleTooManyKeywords { max: MAX_KEYWORDS });
    }
    let reply = reply.trim();
    if reply.is_empty() {
        return Err(Msg::ReplyRuleNeedsText);
    }
    let count = reply.chars().count();
    if count > MAX_REPLY_CHARS {
        return Err(Msg::ReplyTextTooLong {
            max: MAX_REPLY_CHARS,
            count,
        });
    }
    Ok((out, reply.to_string()))
}

// ------------------------------------------------------------------- rows

const RULE_COLS: &str =
    "id, channel_id, keywords, reply, enabled, position, since, created_at, updated_at";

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

fn rule_row(r: &Row) -> rusqlite::Result<ReplyRule> {
    let keywords: String = r.get(2)?;
    Ok(ReplyRule {
        id: r.get(0)?,
        channel_id: r.get(1)?,
        keywords: serde_json::from_str(&keywords).unwrap_or_default(),
        reply: r.get(3)?,
        enabled: r.get(4)?,
        position: r.get(5)?,
        since: parse_t(&r.get::<_, String>(6)?)?,
        created_at: parse_t(&r.get::<_, String>(7)?)?,
        updated_at: parse_t(&r.get::<_, String>(8)?)?,
    })
}

const JOB_COLS: &str = "id, channel_id, rule_id, comment_id, media_id, media_url, author, \
     comment_text, commented_at, reply, state, attempts, next_at, message, reply_id, created_at, \
     updated_at, via";

fn job_row(r: &Row) -> rusqlite::Result<ReplyActivity> {
    let message: Option<String> = r.get(13)?;
    Ok(ReplyActivity {
        id: r.get(0)?,
        channel_id: r.get(1)?,
        rule_id: r.get(2)?,
        comment_id: r.get(3)?,
        media_id: r.get(4)?,
        media_url: r.get::<_, Option<String>>(5)?.filter(|u| !u.is_empty()),
        author: r.get(6)?,
        comment_text: r.get(7)?,
        commented_at: opt_t(r.get(8)?),
        reply: r.get(9)?,
        state: ReplyState::parse(&r.get::<_, String>(10)?),
        attempts: r.get(11)?,
        next_at: opt_t(r.get(12)?),
        message_coded: crate::messages::recognise_opt(message.as_deref()),
        message,
        reply_id: r.get(14)?,
        created_at: parse_t(&r.get::<_, String>(15)?)?,
        updated_at: parse_t(&r.get::<_, String>(16)?)?,
        via: r.get(17)?,
    })
}

fn rules_of(c: &Connection, channel_id: &str) -> rusqlite::Result<Vec<ReplyRule>> {
    let mut st = c.prepare(&format!(
        "SELECT {RULE_COLS} FROM reply_rules WHERE channel_id = ?1 ORDER BY position, created_at"
    ))?;
    let rows = st.query_map(params![channel_id], rule_row)?;
    rows.collect()
}

/// A hash of a stored sign-in (to tell when it changed).
pub(crate) fn fingerprint(s: &Secrets) -> String {
    let text = serde_json::to_string(s).unwrap_or_default();
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The channel's checks row, made if missing.
pub(crate) fn ensure_channel_row(
    c: &Connection,
    channel_id: &str,
    now: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO reply_channels (channel_id, updated_at) VALUES (?1, ?2)",
        params![channel_id, now],
    )?;
    Ok(())
}

struct ChannelRow {
    primed: bool,
    checked_at: Option<DateTime<Utc>>,
    next_check_at: Option<DateTime<Utc>>,
    failures: u32,
    state: String,
    message: Option<String>,
    paused_until: Option<DateTime<Utc>>,
    stopped_for: Option<String>,
}

fn channel_row(c: &Connection, channel_id: &str) -> rusqlite::Result<Option<ChannelRow>> {
    c.query_row(
        "SELECT primed_at, checked_at, next_check_at, failures, state, message, paused_until, \
         stopped_for FROM reply_channels WHERE channel_id = ?1",
        params![channel_id],
        |r| {
            Ok(ChannelRow {
                primed: r.get::<_, Option<String>>(0)?.is_some(),
                checked_at: opt_t(r.get(1)?),
                next_check_at: opt_t(r.get(2)?),
                failures: r.get(3)?,
                state: r.get(4)?,
                message: r.get(5)?,
                paused_until: opt_t(r.get(6)?),
                stopped_for: r.get(7)?,
            })
        },
    )
    .optional()
}

/// How a reply attempt ended.
enum Sent {
    Done(String),
    /// Nothing was sent and the account can't reply now (permission,
    /// sign-in, slow down): back to waiting, the try not counted.
    Hold,
    Failed(String),
    Retry(String),
    Unknown(String),
}

// ------------------------------------------------------------------ facade

impl Posta {
    /// Platforms with comment replies, and the limits.
    pub fn reply_support(&self) -> ReplySupport {
        let platforms = self
            .inner
            .registry
            .all()
            .filter_map(|p| {
                let caps = p.comment_replies()?;
                let info = p.info();
                Some(PlatformReplies {
                    provider: info.id,
                    name: info.name,
                    permission: permission_hint(p.as_ref(), &caps),
                })
            })
            .collect();
        ReplySupport {
            platforms,
            limits: ReplyLimits::current(),
        }
    }

    /// Rules, of one channel or every channel, in list order.
    pub fn reply_rules(&self, channel_id: Option<&str>) -> Result<Vec<ReplyRule>> {
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {RULE_COLS} FROM reply_rules WHERE (?1 IS NULL OR channel_id = ?1) \
                 ORDER BY channel_id, position, created_at"
            ))?;
            let rows = st.query_map(params![channel_id], rule_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn get_reply_rule(&self, id: &str) -> Result<ReplyRule> {
        self.db(|c| {
            c.query_row(
                &format!("SELECT {RULE_COLS} FROM reply_rules WHERE id = ?1"),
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

    /// Creates a rule (at the end of the channel's list) or changes one.
    /// Turning a rule on (or creating it) sets its `since` to now, so only
    /// comments made from then on are answered; when it is the channel's
    /// only rule on, the next check marks every comment as seen first.
    /// Turning a rule off cancels its replies not sent yet.
    pub async fn save_reply_rule(&self, input: ReplyRuleInput) -> Result<ReplyRule> {
        let ch = self.get_channel(&input.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        if p.comment_replies().is_none() {
            return Err(Msg::RepliesNotOnPlatform {
                platform: p.info().name,
            }
            .into());
        }
        let (keywords, reply) = clean_rule(&input.keywords, &input.reply).map_err(Error::from)?;
        let keywords_json = serde_json::to_string(&keywords).unwrap_or_else(|_| "[]".into());
        let enabled = input.enabled.unwrap_or(true);
        let now = ts(self.now());
        let new_id = Uuid::new_v4().to_string();
        let apply = |tx: &rusqlite::Transaction| -> Result<String> {
            let any_on_before: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM reply_rules WHERE channel_id = ?1 AND enabled = 1)",
                params![input.channel_id],
                |r| r.get(0),
            )?;
            let id = match &input.id {
                Some(id) => {
                    let old: Option<(String, bool)> = tx
                        .query_row(
                            "SELECT channel_id, enabled FROM reply_rules WHERE id = ?1",
                            params![id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    let Some((channel, was_on)) = old else {
                        return Err(Error::NotFound(format!(
                            "Could not find rule {id}. It may have been removed."
                        )));
                    };
                    if channel != input.channel_id {
                        return Err(Msg::ReplyRuleOtherChannel.into());
                    }
                    tx.execute(
                        "UPDATE reply_rules SET keywords = ?2, reply = ?3, enabled = ?4, \
                     since = CASE WHEN ?5 THEN ?6 ELSE since END, updated_at = ?6 WHERE id = ?1",
                        params![id, keywords_json, reply, enabled, enabled && !was_on, now],
                    )?;
                    if !enabled {
                        cancel_waiting(tx, Some(id), None, &Msg::RuleTurnedOff.to_string(), &now)?;
                    }
                    id.clone()
                }
                None => {
                    let n: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM reply_rules WHERE channel_id = ?1",
                        params![input.channel_id],
                        |r| r.get(0),
                    )?;
                    if n as usize >= MAX_RULES_PER_CHANNEL {
                        return Err(Msg::ReplyRulesFull {
                            max: MAX_RULES_PER_CHANNEL,
                        }
                        .into());
                    }
                    let position: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM reply_rules WHERE channel_id = ?1",
                    params![input.channel_id],
                    |r| r.get(0),
                )?;
                    let id = new_id.clone();
                    tx.execute(
                        "INSERT INTO reply_rules (id, channel_id, keywords, reply, enabled, \
                     position, since, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7)",
                        params![
                            id,
                            input.channel_id,
                            keywords_json,
                            reply,
                            enabled,
                            position,
                            now
                        ],
                    )?;
                    id
                }
            };
            if enabled {
                ensure_channel_row(tx, &input.channel_id, &now)?;
                // The person acted: a stop is lifted and the channel is
                // checked at the next run. A channel that was not watched
                // starts with a check that marks everything seen.
                tx.execute(
                "UPDATE reply_channels SET next_check_at = NULL, failures = 0, \
                 state = CASE WHEN state IN ('permission', 'signin') THEN 'watching' ELSE state END, \
                 message = CASE WHEN state IN ('permission', 'signin') THEN NULL ELSE message END, \
                 stopped_for = NULL, primed_at = CASE WHEN ?2 THEN primed_at ELSE NULL END, \
                 updated_at = ?3 WHERE channel_id = ?1",
                params![input.channel_id, any_on_before, now],
            )?;
            }
            Ok(id)
        };
        // A channel the relay answers: the relay gets the new rules first
        // (worked out in a transaction that is then rolled back); when it
        // can't be reached nothing changes.
        if self.reply_answerer(&input.channel_id)? != "desktop" {
            let rules = self.db(|c| {
                let tx = write_tx(c)?;
                apply(&tx)?;
                Ok(rules_of(&tx, &input.channel_id)?)
            })?;
            self.relay_replies_before_change(&input.channel_id, rules)
                .await?;
        }
        let id = self.db(|c| {
            let tx = write_tx(c)?;
            let id = apply(&tx)?;
            tx.commit()?;
            Ok(id)
        })?;
        self.changed();
        self.get_reply_rule(&id)
    }

    /// Removes a rule; its replies not sent yet are cancelled, the rest
    /// stays in the activity.
    pub async fn remove_reply_rule(&self, id: &str) -> Result<()> {
        let now = ts(self.now());
        // A channel the relay answers: the relay gets the rules without this
        // one first; when it can't be reached nothing changes.
        if let Ok(rule) = self.get_reply_rule(id)
            && self.reply_answerer(&rule.channel_id)? != "desktop"
        {
            let rest: Vec<ReplyRule> = self
                .reply_rules(Some(&rule.channel_id))?
                .into_iter()
                .filter(|r| r.id != id)
                .collect();
            self.relay_replies_before_change(&rule.channel_id, rest)
                .await?;
        }
        let n = self.db(|c| {
            let tx = write_tx(c)?;
            let n = tx.execute("DELETE FROM reply_rules WHERE id = ?1", params![id])?;
            cancel_waiting(&tx, Some(id), None, &Msg::RuleRemoved.to_string(), &now)?;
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

    /// Replies, newest first.
    pub fn reply_activity(&self, q: &ReplyQuery) -> Result<Vec<ReplyActivity>> {
        let limit = q.limit.unwrap_or(50).clamp(1, 500) as i64;
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {JOB_COLS} FROM reply_jobs WHERE (?1 IS NULL OR channel_id = ?1) \
                 AND (?2 = 0 OR state IN ('waiting', 'sending')) \
                 ORDER BY created_at DESC, id LIMIT ?3"
            ))?;
            let rows = st.query_map(params![q.channel_id, q.open_only, limit], job_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// The state of a channel's checks, with the reason when they are
    /// paused or stopped.
    pub async fn reply_status(&self, channel_id: &str) -> Result<ReplyStatus> {
        let ch = self.get_channel(channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let limits = ReplyLimits::current();
        let Some(caps) = p.comment_replies() else {
            return Ok(ReplyStatus {
                channel_id: ch.id,
                state: "unsupported".into(),
                rules_on: 0,
                needs_permission: false,
                needs_reconnect: ch.needs_reconnect,
                permission: None,
                message_coded: None,
                message: Some(
                    Msg::RepliesNotOnPlatform {
                        platform: p.info().name,
                    }
                    .to_string(),
                ),
                paused_until: None,
                checked_at: None,
                next_check_at: None,
                limits,
                relay: None,
            });
        };
        let hint = permission_hint(p.as_ref(), &caps);
        let (rules_on, row): (usize, Option<ChannelRow>) = self.db(|c| {
            let n: i64 = c.query_row(
                "SELECT COUNT(*) FROM reply_rules WHERE channel_id = ?1 AND enabled = 1",
                params![channel_id],
                |r| r.get(0),
            )?;
            Ok((n as usize, channel_row(c, channel_id)?))
        })?;
        let lacks = self
            .inner
            .secrets
            .get(channel_id)
            .ok()
            .flatten()
            .and_then(|s| p.granted_scopes(&s))
            .is_some_and(|g| !g.iter().any(|x| x == &caps.permission));
        let now = self.now();
        let mut state = "watching".to_string();
        let mut message: Option<String> = None;
        let mut needs_permission = lacks;
        let mut paused_until = None;
        if let Some(r) = &row {
            match r.state.as_str() {
                "permission" => {
                    state = "stopped".into();
                    needs_permission = true;
                    message = r.message.clone();
                }
                "signin" => {
                    state = "stopped".into();
                    message = r.message.clone();
                }
                _ => {
                    if let Some(u) = r.paused_until.filter(|u| *u > now) {
                        state = "paused".into();
                        paused_until = Some(u);
                    }
                    message = r.message.clone();
                }
            }
        }
        if lacks {
            state = "stopped".into();
            message = Some(
                Msg::RepliesNeedPermission {
                    channel: ch.name.clone(),
                    permission: caps.permission.clone(),
                }
                .to_string(),
            );
        }
        if ch.needs_reconnect {
            state = "stopped".into();
            message = Some(
                Msg::ChannelReconnectFirst {
                    channel: ch.name.clone(),
                }
                .to_string(),
            );
        }
        if ch.disabled {
            state = "stopped".into();
            message = Some(
                Msg::ChannelTurnedOff {
                    channel: ch.name.clone(),
                }
                .to_string(),
            );
        }
        if rules_on == 0 {
            state = "off".into();
        }
        Ok(ReplyStatus {
            channel_id: ch.id,
            state,
            rules_on,
            needs_permission,
            needs_reconnect: ch.needs_reconnect,
            permission: Some(hint),
            message_coded: crate::messages::recognise_opt(message.as_deref()),
            message,
            paused_until,
            checked_at: row.as_ref().and_then(|r| r.checked_at),
            next_check_at: row.as_ref().and_then(|r| r.next_check_at),
            limits,
            relay: self.reply_relay(channel_id).await.ok(),
        })
    }

    /// Checks comments and sends replies every minute until `shutdown`
    /// resolves (started by the scheduler, so it runs while Posta runs).
    pub async fn run_replies<F>(&self, shutdown: F)
    where
        F: std::future::Future<Output = ()> + Send,
    {
        tokio::pin!(shutdown);
        loop {
            if let Err(e) = self.run_replies_once().await {
                tracing::error!("comment replies: {e}");
            }
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            }
        }
    }

    /// One run: tidy up, read the channels that are due, send the replies
    /// that are due (within the caps).
    pub async fn run_replies_once(&self) -> Result<ReplyRun> {
        let mut run = ReplyRun::default();
        self.replies_sweep()?;
        let channels: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT DISTINCT channel_id FROM reply_rules WHERE enabled = 1 \
                 AND NOT EXISTS (SELECT 1 FROM reply_relay x \
                 WHERE x.channel_id = reply_rules.channel_id AND x.answerer <> 'desktop') \
                 ORDER BY channel_id",
            )?;
            let rows = st.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for ch in &channels {
            match self.check_comments(ch).await {
                Ok(Some((seen, queued))) => {
                    run.checked += 1;
                    run.seen += seen;
                    run.queued += queued;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("comment replies: channel {ch}: {e}"),
            }
        }
        let now = ts(self.now());
        let due: Vec<String> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id FROM reply_jobs WHERE state = 'waiting' \
                 AND (next_at IS NULL OR next_at <= ?1) AND NOT EXISTS (SELECT 1 FROM reply_relay x \
                 WHERE x.channel_id = reply_jobs.channel_id AND x.answerer <> 'desktop') \
                 ORDER BY created_at, id LIMIT ?2",
            )?;
            let rows =
                st.query_map(params![now, (MAX_REPLIES_PER_RUN * 5) as i64], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for id in due {
            if run.sent >= MAX_REPLIES_PER_RUN {
                break;
            }
            match self.send_reply(&id).await {
                Ok(true) => run.sent += 1,
                Ok(false) => {}
                Err(e) => tracing::warn!("comment replies: reply {id}: {e}"),
            }
        }
        if run.checked > 0 || run.sent > 0 {
            self.changed();
        }
        Ok(run)
    }

    // ------------------------------------------------------------ internals

    /// Interrupted sends become `unknown`; waiting replies of rules that
    /// are off or gone, or of comments that got too old, are cancelled;
    /// old seen comments are forgotten.
    fn replies_sweep(&self) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let stale = ts(now_t - chrono::Duration::minutes(STALE_SENDING_MINUTES));
        let too_old = ts(now_t - chrono::Duration::hours(MAX_COMMENT_AGE_HOURS));
        let forget = ts(now_t - chrono::Duration::days(SEEN_KEEP_DAYS));
        let n = self.db(|c| {
            let tx = write_tx(c)?;
            let mut n = tx.execute(
                "UPDATE reply_jobs SET state = 'unknown', message = ?3, updated_at = ?2 \
                 WHERE state = 'sending' AND claimed_at < ?1",
                params![stale, now, Msg::PlugStoppedWhileSending.to_string()],
            )?;
            n += tx.execute(
                "UPDATE reply_jobs SET state = 'cancelled', message = ?2, updated_at = ?1 \
                 WHERE state = 'waiting' AND rule_id IS NOT NULL AND NOT EXISTS \
                 (SELECT 1 FROM reply_rules r WHERE r.id = reply_jobs.rule_id)",
                params![now, Msg::RuleRemoved.to_string()],
            )?;
            n += tx.execute(
                "UPDATE reply_jobs SET state = 'cancelled', message = ?2, updated_at = ?1 \
                 WHERE state = 'waiting' AND EXISTS (SELECT 1 FROM reply_rules r \
                 WHERE r.id = reply_jobs.rule_id AND r.enabled = 0)",
                params![now, Msg::RuleTurnedOff.to_string()],
            )?;
            n += tx.execute(
                "UPDATE reply_jobs SET state = 'cancelled', message = ?3, updated_at = ?2 \
                 WHERE state = 'waiting' AND commented_at < ?1",
                params![
                    too_old,
                    now,
                    Msg::ReplyTooOld {
                        hours: MAX_COMMENT_AGE_HOURS
                    }
                    .to_string()
                ],
            )?;
            tx.execute("DELETE FROM reply_seen WHERE seen_at < ?1", params![forget])?;
            tx.commit()?;
            Ok(n)
        })?;
        if n > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Sets the channel's checks state.
    #[allow(clippy::too_many_arguments)]
    fn set_reply_channel(
        &self,
        channel_id: &str,
        state: &str,
        message: Option<String>,
        paused_until: Option<DateTime<Utc>>,
        next_check: Option<DateTime<Utc>>,
        failures: Option<u32>,
        stopped_for: Option<String>,
    ) -> Result<()> {
        let now = ts(self.now());
        self.db(|c| {
            let tx = write_tx(c)?;
            ensure_channel_row(&tx, channel_id, &now)?;
            tx.execute(
                "UPDATE reply_channels SET state = ?2, message = ?3, paused_until = ?4, \
                 next_check_at = COALESCE(?5, next_check_at), failures = COALESCE(?6, failures), \
                 stopped_for = ?7, updated_at = ?8 WHERE channel_id = ?1",
                params![
                    channel_id,
                    state,
                    message,
                    paused_until.map(ts),
                    next_check.map(ts),
                    failures,
                    stopped_for,
                    now
                ],
            )?;
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    /// One check of a channel, if it is due and can be read. Returns the
    /// comments seen and replies queued.
    async fn check_comments(&self, channel_id: &str) -> Result<Option<(usize, usize)>> {
        let Ok(ch) = self.get_channel(channel_id).await else {
            return Ok(None);
        };
        if ch.disabled || ch.needs_reconnect {
            return Ok(None);
        }
        let Some(p) = self.inner.registry.get(&ch.provider) else {
            return Ok(None);
        };
        let Some(caps) = p.comment_replies() else {
            return Ok(None);
        };
        let now_t = self.now();
        let now = ts(now_t);
        let row = self.db(|c| Ok(channel_row(c, channel_id)?))?;
        if let Some(r) = &row {
            if r.paused_until.is_some_and(|u| u > now_t) {
                return Ok(None);
            }
            if r.next_check_at.is_some_and(|t| t > now_t) {
                return Ok(None);
            }
        }
        let secrets = match self.inner.secrets.get(channel_id) {
            Ok(Some(s)) => s,
            Ok(None) => {
                let _ = self.mark_reconnect(channel_id);
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let fp = fingerprint(&secrets);
        let stopped_here = row.as_ref().is_some_and(|r| {
            matches!(r.state.as_str(), "permission" | "signin")
                && r.stopped_for.as_deref() == Some(fp.as_str())
        });
        // Known from the sign-in: no request at all.
        if p.granted_scopes(&secrets)
            .is_some_and(|g| !g.iter().any(|x| x == &caps.permission))
        {
            if stopped_here {
                return Ok(None);
            }
            self.set_reply_channel(
                channel_id,
                "permission",
                Some(
                    Msg::RepliesNeedPermission {
                        channel: ch.name.clone(),
                        permission: caps.permission.clone(),
                    }
                    .to_string(),
                ),
                None,
                None,
                None,
                Some(fp),
            )?;
            return Ok(None);
        }
        // Stopped on this very sign-in: wait for a new one.
        if stopped_here {
            return Ok(None);
        }
        // Claim the check (one process reads; the next one is due later).
        let next = ts(now_t + chrono::Duration::minutes(CHECK_EVERY_MINUTES));
        let claimed = self.db(|c| {
            let tx = write_tx(c)?;
            ensure_channel_row(&tx, channel_id, &now)?;
            let n = tx.execute(
                "UPDATE reply_channels SET next_check_at = ?2, checked_at = ?3, updated_at = ?3 \
                 WHERE channel_id = ?1 AND (next_check_at IS NULL OR next_check_at <= ?3) \
                 AND NOT EXISTS (SELECT 1 FROM reply_relay x WHERE x.channel_id = ?1 \
                 AND x.answerer <> 'desktop')",
                params![channel_id, next, now],
            )?;
            tx.commit()?;
            Ok(n)
        })?;
        if claimed == 0 {
            return Ok(None);
        }
        let failures = row.as_ref().map(|r| r.failures).unwrap_or(0);
        let read = self.read_comments(&p, &ch, secrets).await;
        let media = match read {
            Ok(m) => m,
            Err((e, used)) => {
                self.hold_channel(&p, &ch, &e, &used, failures)?;
                return Ok(Some((0, 0)));
            }
        };
        // Decide and record in one transaction: seen comments and the
        // replies to send (one per comment, ever).
        let own = ch.username.clone();
        let (seen, queued) = self.db(|c| {
            let tx = write_tx(c)?;
            // Handed to the relay while this read was out: the relay answers
            // these comments (it has not seen them), so nothing is recorded.
            let elsewhere: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM reply_relay WHERE channel_id = ?1 \
                 AND answerer <> 'desktop')",
                params![channel_id],
                |r| r.get(0),
            )?;
            if elsewhere {
                return Ok((0, 0));
            }
            let rules = rules_of(&tx, channel_id)?;
            let primed = channel_row(&tx, channel_id)?.is_some_and(|r| r.primed);
            let ids: Vec<&str> = media
                .iter()
                .flat_map(|m| m.comments.iter().map(|c| c.id.as_str()))
                .collect();
            let mut known: HashSet<String> = HashSet::new();
            {
                let mut st = tx.prepare(
                    "SELECT 1 FROM reply_seen WHERE channel_id = ?1 AND comment_id = ?2",
                )?;
                let mut job = tx.prepare("SELECT 1 FROM reply_jobs WHERE comment_id = ?1")?;
                for id in ids {
                    if st.exists(params![channel_id, id])? || job.exists(params![id])? {
                        known.insert(id.to_string());
                    }
                }
            }
            let plan = plan_check(
                &rules,
                &media,
                |id| known.contains(id),
                primed,
                now_t,
                own.as_deref(),
            );
            for id in &plan.seen {
                tx.execute(
                    "INSERT OR IGNORE INTO reply_seen (channel_id, comment_id, seen_at) \
                     VALUES (?1, ?2, ?3)",
                    params![channel_id, id, now],
                )?;
            }
            let mut queued = 0;
            for r in &plan.replies {
                queued += tx.execute(
                    "INSERT OR IGNORE INTO reply_jobs (id, channel_id, rule_id, comment_id, \
                     media_id, media_url, author, comment_text, commented_at, reply, state, \
                     created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'waiting', ?11, ?11)",
                    params![
                        Uuid::new_v4().to_string(),
                        channel_id,
                        r.rule_id,
                        r.comment_id,
                        r.media_id,
                        r.media_url,
                        r.author,
                        r.text,
                        ts(r.commented_at),
                        r.reply,
                        now
                    ],
                )?;
            }
            tx.execute(
                "UPDATE reply_channels SET primed_at = COALESCE(primed_at, ?2), failures = 0, \
                 state = 'watching', message = NULL, paused_until = NULL, stopped_for = NULL, \
                 updated_at = ?2 WHERE channel_id = ?1",
                params![channel_id, now],
            )?;
            tx.commit()?;
            Ok((plan.seen.len(), queued))
        })?;
        self.changed();
        Ok(Some((seen, queued)))
    }

    /// Reads the comments, renewing the sign-in once if it expired. On an
    /// error, also the sign-in that was used.
    async fn read_comments(
        &self,
        p: &std::sync::Arc<dyn Provider>,
        ch: &crate::types::Channel,
        secrets: Secrets,
    ) -> std::result::Result<Vec<RemoteMedia>, (CommentError, Secrets)> {
        let mut secrets = match self.fresh_secrets(p, &ch.id, secrets.clone()).await {
            Ok(s) => s,
            Err(e) => return Err((CommentError::from(e).after_refresh(), secrets)),
        };
        let ctx = self.provider_ctx(p.as_ref());
        let window = CommentWindow::default();
        let mut refreshed = false;
        loop {
            let r = tokio::time::timeout(CALL_TIMEOUT, p.recent_comments(&ctx, &secrets, &window))
                .await
                .unwrap_or_else(|_| {
                    Err(CommentError::Retry(
                        "the platform did not answer in time".into(),
                    ))
                });
            match r {
                Ok(m) => return Ok(m),
                Err(CommentError::SignIn) if !refreshed => {
                    refreshed = true;
                    match self.refreshed_secrets(p, &ch.id, &secrets).await {
                        Ok(s) => secrets = s,
                        Err(e) => return Err((CommentError::from(e).after_refresh(), secrets)),
                    }
                }
                Err(e) => return Err((e, secrets)),
            }
        }
    }

    /// Pauses or stops a channel's checks after a failed read.
    fn hold_channel(
        &self,
        p: &std::sync::Arc<dyn Provider>,
        ch: &crate::types::Channel,
        e: &CommentError,
        used: &Secrets,
        failures: u32,
    ) -> Result<()> {
        let now = self.now();
        let platform = p.info().name;
        match e {
            CommentError::Permission(m) => self.set_reply_channel(
                &ch.id,
                "permission",
                Some(
                    Msg::RepliesPermissionRefused {
                        platform,
                        detail: m.into(),
                    }
                    .to_string(),
                ),
                None,
                None,
                None,
                Some(fingerprint(used)),
            ),
            CommentError::SignIn | CommentError::Disconnected(_) => {
                let _ = self.mark_reconnect(&ch.id);
                self.set_reply_channel(
                    &ch.id,
                    "signin",
                    Some(
                        Msg::ChannelSignInExpired {
                            channel: ch.name.clone(),
                        }
                        .to_string(),
                    ),
                    None,
                    None,
                    None,
                    Some(fingerprint(used)),
                )
            }
            CommentError::RateLimited(_) => {
                let until = now + chrono::Duration::minutes(RATE_LIMIT_PAUSE_MINUTES);
                self.set_reply_channel(
                    &ch.id,
                    "paused",
                    Some(
                        Msg::RepliesRateLimited {
                            platform,
                            minutes: RATE_LIMIT_PAUSE_MINUTES,
                        }
                        .to_string(),
                    ),
                    Some(until),
                    Some(until),
                    None,
                    None,
                )
            }
            CommentError::Blocked(m) => {
                let until = now + chrono::Duration::hours(BLOCKED_PAUSE_HOURS);
                self.set_reply_channel(
                    &ch.id,
                    "paused",
                    Some(
                        Msg::RepliesBlocked {
                            platform,
                            hours: BLOCKED_PAUSE_HOURS,
                            detail: m.into(),
                        }
                        .to_string(),
                    ),
                    Some(until),
                    Some(until),
                    None,
                    None,
                )
            }
            other => {
                let failures = failures + 1;
                let wait = (CHECK_EVERY_MINUTES << failures.min(10)).min(MAX_BACKOFF_MINUTES);
                self.set_reply_channel(
                    &ch.id,
                    "watching",
                    Some(
                        Msg::RepliesReadFailed {
                            detail: other.detail().into(),
                        }
                        .to_string(),
                    ),
                    None,
                    Some(now + chrono::Duration::minutes(wait)),
                    Some(failures),
                    None,
                )
            }
        }
    }

    /// Claims one waiting reply (within the caps) and sends it. Returns
    /// whether this call sent it.
    async fn send_reply(&self, id: &str) -> Result<bool> {
        let now_t = self.now();
        let now = ts(now_t);
        let job: Option<(String, Option<String>)> = self.db(|c| {
            Ok(c.query_row(
                "SELECT channel_id, rule_id FROM reply_jobs WHERE id = ?1 AND state = 'waiting'",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })?;
        let Some((channel_id, _)) = job else {
            return Ok(false);
        };
        let Ok(ch) = self.get_channel(&channel_id).await else {
            return Ok(false);
        };
        let Some(p) = self.inner.registry.get(&ch.provider) else {
            return Ok(false);
        };
        let platform = p.info().name;
        // An account that can't reply now keeps its replies waiting.
        let row = self.db(|c| Ok(channel_row(c, &channel_id)?))?;
        let held = ch.disabled
            || ch.needs_reconnect
            || row.as_ref().is_some_and(|r| {
                matches!(r.state.as_str(), "permission" | "signin")
                    || r.paused_until.is_some_and(|u| u > now_t)
            });
        if held {
            self.note_waiting(id, &Msg::ReplyWaitsForAccount.to_string())?;
            return Ok(false);
        }
        let hour = ts(now_t - chrono::Duration::hours(1));
        let day = ts(now_t - chrono::Duration::hours(24));
        // The claim is the record: committed before the platform is called,
        // with the caps counted in the same transaction.
        enum Claim {
            Claimed(u32, String, String),
            Capped,
            Gone,
        }
        let claim = self.db(|c| {
            let tx = write_tx(c)?;
            let in_hour: i64 = tx.query_row(
                "SELECT COUNT(*) FROM reply_jobs WHERE channel_id = ?1 AND claimed_at >= ?2",
                params![channel_id, hour],
                |r| r.get(0),
            )?;
            let in_day: i64 = tx.query_row(
                "SELECT COUNT(*) FROM reply_jobs WHERE channel_id = ?1 AND claimed_at >= ?2",
                params![channel_id, day],
                |r| r.get(0),
            )?;
            let capped = if in_day >= MAX_REPLIES_PER_DAY as i64 {
                Some(
                    Msg::RepliesDayCap {
                        max: MAX_REPLIES_PER_DAY,
                    }
                    .to_string(),
                )
            } else if in_hour >= MAX_REPLIES_PER_HOUR as i64 {
                Some(
                    Msg::RepliesHourCap {
                        max: MAX_REPLIES_PER_HOUR,
                    }
                    .to_string(),
                )
            } else {
                None
            };
            if let Some(m) = capped {
                tx.execute(
                    "UPDATE reply_jobs SET message = ?2, updated_at = ?3 WHERE id = ?1 \
                     AND state = 'waiting' AND (message IS NULL OR message <> ?2)",
                    params![id, m, now],
                )?;
                tx.commit()?;
                return Ok(Claim::Capped);
            }
            let n = tx.execute(
                "UPDATE reply_jobs SET state = 'sending', attempts = attempts + 1, \
                 claimed_at = ?2, message = NULL, updated_at = ?2 \
                 WHERE id = ?1 AND state = 'waiting' AND (next_at IS NULL OR next_at <= ?2) \
                 AND (rule_id IS NULL OR EXISTS (SELECT 1 FROM reply_rules r \
                      WHERE r.id = reply_jobs.rule_id AND r.enabled = 1)) \
                 AND NOT EXISTS (SELECT 1 FROM reply_relay x \
                      WHERE x.channel_id = reply_jobs.channel_id AND x.answerer <> 'desktop')",
                params![id, now],
            )?;
            if n == 0 {
                tx.commit()?;
                return Ok(Claim::Gone);
            }
            let (attempts, comment_id, reply): (u32, String, String) = tx.query_row(
                "SELECT attempts, comment_id, reply FROM reply_jobs WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            tx.commit()?;
            Ok(Claim::Claimed(attempts, comment_id, reply))
        })?;
        let (attempts, comment_id, reply) = match claim {
            Claim::Claimed(a, c, r) => (a, c, r),
            Claim::Capped => {
                self.changed();
                return Ok(false);
            }
            Claim::Gone => return Ok(false),
        };
        self.changed();
        let sent = self.post_reply(&p, &ch, &comment_id, &reply).await;
        self.record_reply(id, &channel_id, attempts, &platform, &p, &ch, sent)?;
        Ok(true)
    }

    /// Sets a waiting reply's note (once).
    fn note_waiting(&self, id: &str, message: &str) -> Result<()> {
        let now = ts(self.now());
        let n = self.db(|c| {
            let tx = write_tx(c)?;
            let n = tx.execute(
                "UPDATE reply_jobs SET message = ?2, updated_at = ?3 WHERE id = ?1 \
                 AND state = 'waiting' AND (message IS NULL OR message <> ?2)",
                params![id, message, now],
            )?;
            tx.commit()?;
            Ok(n)
        })?;
        if n > 0 {
            self.changed();
        }
        Ok(())
    }

    /// Sends one reply. Never an error: every failure is an outcome.
    async fn post_reply(
        &self,
        p: &std::sync::Arc<dyn Provider>,
        ch: &crate::types::Channel,
        comment_id: &str,
        text: &str,
    ) -> std::result::Result<String, CommentError> {
        let secrets = match self.inner.secrets.get(&ch.id) {
            Ok(Some(s)) => s,
            Ok(None) => return Err(CommentError::Disconnected("the sign-in is missing".into())),
            Err(e) => return Err(CommentError::Retry(e.to_string())),
        };
        let mut secrets = self
            .fresh_secrets(p, &ch.id, secrets)
            .await
            .map_err(|e| CommentError::from(e).after_refresh())?;
        let ctx = self.provider_ctx(p.as_ref());
        let mut refreshed = false;
        loop {
            let r = match tokio::time::timeout(
                CALL_TIMEOUT,
                p.reply_to_comment(&ctx, &secrets, comment_id, text),
            )
            .await
            {
                Err(_) => {
                    return Err(CommentError::Unknown(Msg::PlugNoAnswer.to_string()));
                }
                Ok(r) => r,
            };
            match r {
                Err(CommentError::SignIn) if !refreshed => {
                    refreshed = true;
                    secrets = self
                        .refreshed_secrets(p, &ch.id, &secrets)
                        .await
                        .map_err(|e| CommentError::from(e).after_refresh())?;
                }
                other => return other,
            }
        }
    }

    /// Saves a reply's outcome, and pauses or stops the channel when the
    /// platform said so.
    #[allow(clippy::too_many_arguments)]
    fn record_reply(
        &self,
        id: &str,
        channel_id: &str,
        attempts: u32,
        platform: &str,
        p: &std::sync::Arc<dyn Provider>,
        ch: &crate::types::Channel,
        sent: std::result::Result<String, CommentError>,
    ) -> Result<()> {
        let now_t = self.now();
        let now = ts(now_t);
        let outcome = match &sent {
            Ok(reply_id) => Sent::Done(reply_id.clone()),
            Err(
                e @ (CommentError::Permission(_)
                | CommentError::SignIn
                | CommentError::Disconnected(_)
                | CommentError::RateLimited(_)),
            ) => {
                tracing::info!("comment reply {id}: held ({})", e.detail());
                Sent::Hold
            }
            Err(CommentError::Blocked(m)) => Sent::Failed(
                Msg::ReplyRefused {
                    platform: platform.into(),
                    detail: m.into(),
                }
                .to_string(),
            ),
            Err(CommentError::Gone(m)) => Sent::Failed(
                Msg::ReplyCommentGone {
                    platform: platform.into(),
                    detail: m.into(),
                }
                .to_string(),
            ),
            Err(CommentError::Refused(m)) => Sent::Failed(
                Msg::ReplyRefused {
                    platform: platform.into(),
                    detail: m.into(),
                }
                .to_string(),
            ),
            Err(CommentError::Retry(m)) => Sent::Retry(m.clone()),
            Err(CommentError::Unknown(m)) => {
                Sent::Unknown(Msg::PlugUnconfirmed { detail: m.into() }.to_string())
            }
        };
        let again = ts(now_t + chrono::Duration::minutes(RETRY_MINUTES));
        // The platform already acted (or refused): kept through a busy
        // database. If it still can't be saved, the row stays `sending`
        // and the sweep makes it `unknown`: never sent again.
        self.db_record(&format!("comment reply {id}: its result"), |c| {
            let tx = write_tx(c)?;
            match &outcome {
                Sent::Done(rid) => tx.execute(
                    "UPDATE reply_jobs SET state = 'done', reply_id = ?2, message = NULL, \
                     updated_at = ?3 WHERE id = ?1 AND state = 'sending'",
                    params![id, rid, now],
                )?,
                Sent::Hold => tx.execute(
                    "UPDATE reply_jobs SET state = 'waiting', attempts = MAX(attempts - 1, 0), \
                     claimed_at = NULL, message = ?2, updated_at = ?3 \
                     WHERE id = ?1 AND state = 'sending'",
                    params![id, Msg::ReplyWaitsForAccount.to_string(), now],
                )?,
                Sent::Retry(m) if attempts < MAX_ATTEMPTS => tx.execute(
                    "UPDATE reply_jobs SET state = 'waiting', next_at = ?2, message = ?3, \
                     updated_at = ?4 WHERE id = ?1 AND state = 'sending'",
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
                Sent::Retry(m) | Sent::Failed(m) => tx.execute(
                    "UPDATE reply_jobs SET state = 'failed', message = ?2, updated_at = ?3 \
                     WHERE id = ?1 AND state = 'sending'",
                    params![id, m, now],
                )?,
                Sent::Unknown(m) => tx.execute(
                    "UPDATE reply_jobs SET state = 'unknown', message = ?2, updated_at = ?3 \
                     WHERE id = ?1 AND state = 'sending'",
                    params![id, m, now],
                )?,
            };
            tx.commit()?;
            Ok(())
        })?;
        // What the answer says about the account.
        if let Err(e) = &sent {
            let used = self
                .inner
                .secrets
                .get(channel_id)
                .ok()
                .flatten()
                .unwrap_or_default();
            match e {
                CommentError::Permission(_)
                | CommentError::SignIn
                | CommentError::Disconnected(_)
                | CommentError::RateLimited(_)
                | CommentError::Blocked(_) => {
                    let failures = self
                        .db(|c| Ok(channel_row(c, channel_id)?))?
                        .map(|r| r.failures)
                        .unwrap_or(0);
                    self.hold_channel(p, ch, e, &used, failures)?;
                }
                _ => {}
            }
        }
        self.changed();
        Ok(())
    }
}

impl CommentError {
    /// A failed renewal of the sign-in: anything but a passing problem
    /// means the channel must be reconnected.
    fn after_refresh(self) -> Self {
        match self {
            CommentError::Retry(m) => CommentError::Retry(m),
            CommentError::Unknown(m) => CommentError::Retry(m),
            CommentError::SignIn => CommentError::Disconnected("the sign-in expired".into()),
            CommentError::Refused(m) | CommentError::Permission(m) => CommentError::Disconnected(m),
            other => other,
        }
    }
}

/// Cancels the replies not sent yet of a rule (or of a channel).
fn cancel_waiting(
    c: &Connection,
    rule_id: Option<&str>,
    channel_id: Option<&str>,
    msg: &str,
    now: &str,
) -> Result<()> {
    c.execute(
        "UPDATE reply_jobs SET state = 'cancelled', message = ?3, updated_at = ?4 \
         WHERE state = 'waiting' AND (?1 IS NULL OR rule_id = ?1) \
         AND (?2 IS NULL OR channel_id = ?2)",
        params![rule_id, channel_id, msg, now],
    )?;
    Ok(())
}

/// The sign-in choice and permission comment replies need.
fn permission_hint(p: &dyn Provider, caps: &CommentReplyCaps) -> PermissionHint {
    let label = p
        .oauth()
        .and_then(|s| s.optional_scopes.into_iter().find(|o| o.key == caps.option))
        .map(|o| o.label)
        .unwrap_or_default();
    PermissionHint {
        option: caps.option.clone(),
        label,
        permissions: vec![caps.permission.clone()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(h: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap() + chrono::Duration::hours(h)
    }

    fn rule(id: &str, pos: u32, keywords: &[&str], since: DateTime<Utc>) -> ReplyRule {
        ReplyRule {
            id: id.into(),
            channel_id: "ch".into(),
            keywords: keywords.iter().map(|s| s.to_string()).collect(),
            reply: format!("reply {id}"),
            enabled: true,
            position: pos,
            since,
            created_at: since,
            updated_at: since,
        }
    }

    fn comment(id: &str, text: &str, at: DateTime<Utc>) -> RemoteComment {
        RemoteComment {
            id: id.into(),
            text: text.into(),
            author: Some("someone".into()),
            author_id: Some("99".into()),
            created_at: Some(at),
            parent_id: None,
            own: false,
        }
    }

    fn media(comments: Vec<RemoteComment>) -> Vec<RemoteMedia> {
        vec![RemoteMedia {
            id: "m1".into(),
            url: "https://www.instagram.com/p/x/".into(),
            created_at: Some(t(-24)),
            comments,
        }]
    }

    #[test]
    fn whole_words_case_and_unicode() {
        assert!(keyword_matches("price", "What's the PRICE?"));
        assert!(!keyword_matches("price", "priceless"));
        assert!(keyword_matches("café", "Love this Café!"));
        assert!(keyword_matches("ÉTÉ", "cet été arrive"));
        assert!(keyword_matches("how much", "Hi, how   much is it"));
        assert!(!keyword_matches("how much", "how is it, much?"));
        assert!(keyword_matches("価格", "この価格は?"));
        assert!(keyword_matches("цена", "Какая ЦЕНА?"));
        assert!(keyword_matches("🔥", "so good🔥🔥"));
        assert!(keyword_matches("#sale", "is the sale on"));
        assert!(!keyword_matches("   ", "anything"));
        assert!(any_keyword(
            &["link".into(), "price".into()],
            "price please"
        ));
    }

    #[test]
    fn first_rule_in_list_order_wins_and_since_counts() {
        let rules = vec![
            rule("b", 1, &["price"], t(-10)),
            rule("a", 0, &["price", "cost"], t(-10)),
        ];
        let c = comment("c1", "price?", t(-1));
        assert_eq!(first_match(&rules, &c).unwrap().id, "a");
        // Made before the rule: never.
        let old = comment("c0", "price?", t(-11));
        assert!(first_match(&rules, &old).is_none());
        // No time: never.
        let mut none = comment("cn", "price", t(0));
        none.created_at = None;
        assert!(first_match(&rules, &none).is_none());
        // Off rules are skipped.
        let mut off = rules.clone();
        off[1].enabled = false;
        assert_eq!(first_match(&off, &c).unwrap().id, "b");
    }

    #[test]
    fn first_check_answers_nothing_and_marks_everything_seen() {
        let rules = vec![rule("a", 0, &["price"], t(-10))];
        let m = media(vec![
            comment("c1", "price", t(-1)),
            comment("c2", "hi", t(-1)),
        ]);
        let plan = plan_check(&rules, &m, |_| false, false, t(0), Some("me"));
        assert_eq!(plan.seen, ["c1", "c2"]);
        assert!(plan.replies.is_empty());
        let plan = plan_check(&rules, &m, |_| false, true, t(0), Some("me"));
        assert_eq!(plan.replies.len(), 1);
        assert_eq!(plan.replies[0].comment_id, "c1");
        // Seen before: nothing.
        let plan = plan_check(&rules, &m, |_| true, true, t(0), Some("me"));
        assert!(plan.seen.is_empty() && plan.replies.is_empty());
    }

    #[test]
    fn own_comments_replies_and_old_ones_are_never_answered() {
        let rules = vec![rule("a", 0, &["price"], t(-200))];
        let mut own = comment("own", "price", t(-1));
        own.own = true;
        let mut by_name = comment("byname", "price", t(-1));
        by_name.author = Some("Me".into());
        let mut reply = comment("reply", "price", t(-1));
        reply.parent_id = Some("c1".into());
        let old = comment("old", "price", t(-(MAX_COMMENT_AGE_HOURS + 1)));
        let ok = comment("ok", "price", t(-1));
        let m = media(vec![own, by_name, reply, old, ok]);
        let plan = plan_check(&rules, &m, |_| false, true, t(0), Some("@me"));
        assert_eq!(plan.seen.len(), 5);
        let ids: Vec<&str> = plan.replies.iter().map(|r| r.comment_id.as_str()).collect();
        assert_eq!(ids, ["ok"]);
        // A post older than the window is left alone.
        let mut m = media(vec![comment("c", "price", t(-1))]);
        m[0].created_at = Some(t(-24 * (POST_DAYS + 1)));
        assert!(
            plan_check(&rules, &m, |_| false, true, t(0), None)
                .replies
                .is_empty()
        );
    }

    #[test]
    fn a_comment_listed_twice_is_planned_once() {
        let rules = vec![rule("a", 0, &["price"], t(-10))];
        let c = comment("c1", "price", t(-1));
        let mut m = media(vec![c.clone()]);
        m.push(RemoteMedia {
            id: "m2".into(),
            url: String::new(),
            created_at: Some(t(-2)),
            comments: vec![c],
        });
        let plan = plan_check(&rules, &m, |_| false, true, t(0), None);
        assert_eq!(plan.seen.len(), 1);
        assert_eq!(plan.replies.len(), 1);
    }

    #[test]
    fn rules_are_checked_and_tidied() {
        let k = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (kw, r) =
            clean_rule(&k(&[" price ", "Price", "", "link"]), "  Check your DMs ").unwrap();
        assert_eq!(kw, ["price", "link"]);
        assert_eq!(r, "Check your DMs");
        assert_eq!(clean_rule(&k(&[" "]), "x"), Err(Msg::ReplyRuleNeedsKeyword));
        assert_eq!(clean_rule(&k(&["a"]), " "), Err(Msg::ReplyRuleNeedsText));
        let long = "x".repeat(MAX_REPLY_CHARS + 1);
        assert!(matches!(
            clean_rule(&k(&["a"]), &long),
            Err(Msg::ReplyTextTooLong { .. })
        ));
        let many: Vec<String> = (0..=MAX_KEYWORDS).map(|i| format!("k{i}")).collect();
        assert!(matches!(
            clean_rule(&many, "x"),
            Err(Msg::ReplyRuleTooManyKeywords { .. })
        ));
    }

    /// The matching fixture shared with the relay's Worker test
    /// (`relay/test/replies.test.mjs`): both must give these answers.
    /// `POSTA_WRITE_FIXTURES=1` writes the desktop's answers into it.
    #[test]
    fn comment_matching_fixture() {
        use serde_json::{Value, json};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/comment_matching.json");
        let mut fx: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let limits = json!({
            "checkEveryMinutes": CHECK_EVERY_MINUTES,
            "maxPosts": MAX_POSTS,
            "postDays": POST_DAYS,
            "commentsPerPost": COMMENTS_PER_POST,
            "maxCommentAgeHours": MAX_COMMENT_AGE_HOURS,
            "perRun": MAX_REPLIES_PER_RUN,
            "perHour": MAX_REPLIES_PER_HOUR,
            "perDay": MAX_REPLIES_PER_DAY,
            "rateLimitPauseMinutes": RATE_LIMIT_PAUSE_MINUTES,
            "blockedPauseHours": BLOCKED_PAUSE_HOURS,
            "maxBackoffMinutes": MAX_BACKOFF_MINUTES,
            "maxAttempts": MAX_ATTEMPTS,
            "retryMinutes": RETRY_MINUTES,
        });
        let time = |v: &Value| v.as_str().map(|s| s.parse::<DateTime<Utc>>().unwrap());
        let mut got = fx.clone();
        got["limits"] = limits;
        for w in got["words"].as_array_mut().unwrap() {
            w["words"] = json!(words(w["text"].as_str().unwrap()));
        }
        for k in got["keywords"].as_array_mut().unwrap() {
            k["matches"] = json!(keyword_matches(
                k["keyword"].as_str().unwrap(),
                k["text"].as_str().unwrap()
            ));
        }
        for c in got["checks"].as_array_mut().unwrap() {
            let media = crate::providers::instagram::parse_media_comments(
                &c["answer"],
                c["ownId"].as_str().unwrap(),
                c["ownUsername"].as_str().unwrap(),
            );
            let rules: Vec<ReplyRule> = c["rules"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| ReplyRule {
                    id: r["id"].as_str().unwrap().into(),
                    channel_id: "ch".into(),
                    keywords: serde_json::from_value(r["keywords"].clone()).unwrap(),
                    reply: r["reply"].as_str().unwrap().into(),
                    enabled: r["enabled"].as_bool().unwrap(),
                    position: r["position"].as_u64().unwrap() as u32,
                    since: time(&r["since"]).unwrap(),
                    created_at: time(&r["createdAt"]).unwrap(),
                    updated_at: time(&r["createdAt"]).unwrap(),
                })
                .collect();
            let seen: HashSet<String> = serde_json::from_value(c["seen"].clone()).unwrap();
            let plan = plan_check(
                &rules,
                &media,
                |id| seen.contains(id),
                c["primed"].as_bool().unwrap(),
                time(&c["now"]).unwrap(),
                c["channelUsername"].as_str(),
            );
            c["expect"] = json!({
                "seen": plan.seen,
                "replies": plan.replies.iter().map(|r| json!([r.comment_id, r.rule_id])).collect::<Vec<_>>(),
            });
        }
        if std::env::var("POSTA_WRITE_FIXTURES").is_ok() {
            std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
            fx = got.clone();
        }
        assert_eq!(
            fx, got,
            "run with POSTA_WRITE_FIXTURES=1 and review the change"
        );
    }

    /// The relay's word splitting (`words` in `relay/worker.js`, run by
    /// Node) against the desktop's, on many random texts mixing scripts,
    /// marks, joiners, emoji, flags and punctuation. Skipped, with a note,
    /// without Node.
    #[test]
    fn relay_words_match_the_desktop_on_random_texts() {
        use std::io::Write;
        let node = std::process::Command::new("node").arg("--version").output();
        if node.is_err() {
            eprintln!("note: Node is not installed; the relay word comparison is skipped");
            return;
        }
        let pool: Vec<char> =
            "aZé ñ1 9.,:;'\"_-!?#@\t\n\r\u{301}\u{308}\u{200d}\u{200b}\u{feff}\u{a0}\
             ΣσςΌ İıß ǅ Ꭰ אב׳״ مرحبا٫١ ไทยภา ກາ ခမ ក្ខ 中文価格 ひらがなー カタカナ ｶﾀ 한국어 \
             😀👍🏽❤️🇫🇷🇩🇪🏳️‍🌈 ¼½ ⅣⅫ ０９ｐ ﹐﹒ ‘’․‧ \u{2028}\u{85}\u{600}\u{6dd}"
                .chars()
                .collect();
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let texts: Vec<String> = (0..20_000)
            .map(|_| {
                let n = (next() % 24) as usize;
                (0..n)
                    .map(|_| pool[(next() % pool.len() as u64) as usize])
                    .collect()
            })
            .collect();
        let worker = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("relay/worker.js");
        let script = format!(
            "import({:?}).then((m) => {{ let s = ''; process.stdin.setEncoding('utf8'); process.stdin.on('data', (d) => (s += d)); \
             process.stdin.on('end', () => process.stdout.write(JSON.stringify(JSON.parse(s).map(m.words)))); }});",
            format!("file://{}", worker.display())
        );
        let mut child = std::process::Command::new("node")
            .arg("--input-type=module")
            .arg("-e")
            .arg(&script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&texts).unwrap().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let theirs: Vec<Vec<String>> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(theirs.len(), texts.len());
        let mut differ = Vec::new();
        for (t, w) in texts.iter().zip(&theirs) {
            if &words(t) != w {
                differ.push(format!(
                    "{t:?} ({}): desktop {:?}, relay {w:?}",
                    t.escape_unicode(),
                    words(t)
                ));
            }
        }
        assert!(
            differ.is_empty(),
            "{} of {} differ:\n{}",
            differ.len(),
            texts.len(),
            differ[..differ.len().min(20)].join("\n")
        );
    }
}
