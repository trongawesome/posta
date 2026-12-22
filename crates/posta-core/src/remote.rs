//! Posts on the platform (addition 0.18), built on each provider listing
//! the account's recent posts (`Provider::recent_posts`, Postiz `missing`):
//!
//! - **Finding a post** ([`Posta::platform_posts`]): the account's latest
//!   posts, with the one that looks like this post marked as a suggestion
//!   (same start of text, made after the last send attempt began). Posta
//!   never decides on its own: the person confirms.
//! - **Connecting it** ([`Posta::link_platform_post`], Postiz
//!   `updateReleaseId`): the post becomes `published` with the platform's
//!   id and address, and the job log says it was connected by hand. Nothing
//!   is sent.
//! - **"It did not go out"** ([`Posta::mark_not_published`]): a
//!   `needs_review` post goes back to draft or scheduled (the existing
//!   rules decide what needs confirming).
//! - **Changing a live post's text** ([`Posta::edit_live_post`]) where the
//!   platform's API allows it; refused with the reason elsewhere.
//! - **Provisional ids** ([`Posta::check_releases`], Postiz
//!   `resolveReleaseId`): a published post whose stored id is provisional
//!   (TikTok, until moderation gives the video its id) is looked up again
//!   later, a bounded number of times, by the scheduler.
//!
//! Every request here reads, except the live edit (`Effect::Edit`, sent
//! once). None of these paths publishes anything.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task::JoinHandle;

use crate::Posta;
use crate::automation::WebhookEvent;
use crate::db::ts;
use crate::error::{Error, Result};
use crate::providers::{
    self, OutgoingPost, Provider, ProviderContext, ProviderError, ReleaseCheck, RemotePost,
    Secrets, is_provisional,
};
use crate::types::{Post, PostPatch, PostStatus};

/// Migration "release_resolution": the scheduler's lookups of a published
/// post's final id (`resolve_state`: `pending`, `resolved`, `unavailable`
/// or `gave_up`; `resolve_tries` made so far; `resolve_next_at` the next).
pub(crate) const RELEASE_RESOLUTION_MIGRATION: &str =
    "ALTER TABLE posts ADD COLUMN resolve_next_at TEXT;
ALTER TABLE posts ADD COLUMN resolve_tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE posts ADD COLUMN resolve_state TEXT;";

/// Posts listed when no limit is given (Postiz `missing`: TikTok's 20).
pub const DEFAULT_LIST_LIMIT: usize = 20;
/// The most posts listed at once.
pub const MAX_LIST_LIMIT: usize = 100;
/// A listing is reused this long (connecting a post right after listing
/// reads nothing again).
pub const LIST_CACHE_MINUTES: i64 = 15;
/// A platform's clock and this computer's may differ: a post made up to
/// this long before the attempt began still counts as after it.
pub const MATCH_SLACK_MINUTES: i64 = 2;
/// How much of the start of the text is compared.
const MATCH_PREFIX_CHARS: usize = 40;
/// Texts shorter than this (after cleaning) are not matched.
const MIN_MATCH_CHARS: usize = 4;

/// Job log outcomes written here (besides the scheduler's).
pub const OUTCOME_LINKED: &str = "linked";
pub const OUTCOME_NOT_SENT: &str = "not_sent";
pub const OUTCOME_EDITED: &str = "edited";
pub const OUTCOME_EDIT_UNKNOWN: &str = "edit_unknown";
pub const OUTCOME_RESOLVED: &str = "resolved";

/// What a listing found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PlatformPostsStatus {
    /// `posts` holds the account's latest posts.
    #[default]
    Ok,
    /// The platform can't be listed (see `reason`).
    NotAvailable,
    /// The channel was connected without the permission the listing needs
    /// (`permissions`, `option`); reconnect with it.
    NeedsPermission,
    /// Every listing costs money on this platform (`costNote`); nothing was
    /// read. Ask again with `goAhead` once the person agreed.
    NeedsGoAhead,
}

/// One post of the listing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformPost {
    #[serde(flatten)]
    pub post: RemotePost,
    /// Its text starts like this post's and it was made after the last
    /// send attempt began.
    pub matches: bool,
    /// The Posta post it is already connected to (published by Posta, or
    /// connected by hand).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_post_id: Option<String>,
}

/// The account's latest posts on the platform of a post's channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlatformPostList {
    pub post_id: String,
    pub channel_id: String,
    pub provider: String,
    /// The platform's name.
    pub platform: String,
    pub status: PlatformPostsStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_note: Option<String>,
    pub posts: Vec<PlatformPost>,
    /// The id of the one post that matches, when exactly one does. Shown
    /// as "Is this it?"; never connected without the person's yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// Whether the post can be connected to one of these (its status
    /// allows it).
    pub can_link: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// How a listing is asked for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindOptions {
    /// At most this many posts (default [`DEFAULT_LIST_LIMIT`], at most
    /// [`MAX_LIST_LIMIT`]).
    #[serde(default)]
    pub limit: Option<usize>,
    /// The person asked for this listing on a platform that bills reads
    /// (`costNote`). Without it nothing is read there.
    #[serde(default)]
    pub go_ahead: bool,
    /// Read again even when a listing from the last
    /// [`LIST_CACHE_MINUTES`] minutes is kept.
    #[serde(default)]
    pub refresh: bool,
}

/// What connecting a post would do, for the confirmation question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSummary {
    pub platform: String,
    /// The platform post's address, when it is in a kept listing.
    pub url: String,
    /// Scheduled replies of the thread that go out after their delays once
    /// the post counts as published.
    pub replies_follow: usize,
}

/// Where the lookup of a post's final id stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseStatus {
    /// The stored id is provisional.
    pub provisional: bool,
    /// `pending`, `resolved`, `unavailable`, `gave_up`, or absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub tries: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_check_at: Option<DateTime<Utc>>,
}

/// Text as compared: tags and links removed, lower case, spaces collapsed.
pub fn match_text(s: &str) -> String {
    let plain = crate::text::to_preview_text(s);
    plain
        .split_whitespace()
        .filter(|w| !(w.starts_with("http://") || w.starts_with("https://")))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether `remote` starts like `ours` (both through [`match_text`]).
pub fn same_start(ours: &str, remote: &str) -> bool {
    let a = match_text(ours);
    let b = match_text(remote);
    let n = a.chars().count().min(MATCH_PREFIX_CHARS);
    if n < MIN_MATCH_CHARS {
        return false;
    }
    let prefix: String = a.chars().take(n).collect();
    b.starts_with(&prefix)
}

/// The posts of `list` that look like `post`: same start of text, made no
/// earlier than [`MATCH_SLACK_MINUTES`] before `since` (when known), not
/// connected to another post.
pub fn matching<'a>(
    content: &str,
    since: Option<DateTime<Utc>>,
    list: &'a [PlatformPost],
    own_id: &str,
) -> Vec<&'a PlatformPost> {
    let slack = chrono::Duration::minutes(MATCH_SLACK_MINUTES);
    list.iter()
        .filter(|p| p.linked_post_id.as_deref().is_none_or(|l| l == own_id))
        .filter(|p| match (since, p.post.created_at) {
            (Some(since), Some(at)) => at >= since - slack,
            (Some(_), None) => false,
            (None, _) => true,
        })
        .filter(|p| same_start(content, &p.post.text))
        .collect()
}

/// Whether a post in this state may be connected to a platform post.
fn linkable(post: &Post, handed_off: bool, provisional: bool) -> std::result::Result<(), String> {
    match post.status {
        PostStatus::Publishing => {
            Err("Posta is sending this post right now. Wait until it is done".into())
        }
        PostStatus::Published if !provisional => {
            Err("this post is already published and has its platform address".into())
        }
        PostStatus::Scheduled if handed_off => Err(
            "this post is already scheduled on the platform, which publishes it at its time".into(),
        ),
        _ => Ok(()),
    }
}

/// The cache of listings, per channel.
/// When each listing was read, how many posts were asked for, and the
/// posts.
pub(crate) type ListCache =
    std::sync::Mutex<HashMap<String, (DateTime<Utc>, usize, Vec<RemotePost>)>>;

impl Posta {
    // ------------------------------------------------------------ helpers

    /// Runs `f` with the channel's sign-in: renewed first when it is about
    /// to expire, once more after `RefreshToken`; `Disconnected` marks the
    /// channel for reconnecting.
    pub(crate) async fn with_sign_in<T, F, Fut>(
        &self,
        p: &Arc<dyn Provider>,
        channel_id: &str,
        f: F,
    ) -> Result<T>
    where
        F: Fn(ProviderContext, Secrets) -> Fut,
        Fut: std::future::Future<Output = std::result::Result<T, ProviderError>>,
    {
        let secrets = self.inner.secrets.get(channel_id)?.ok_or_else(|| {
            Error::Invalid("the channel's sign-in is missing; reconnect it".into())
        })?;
        let mut secrets = self.fresh_secrets(p, channel_id, secrets).await?;
        let ctx = self.provider_ctx(p.as_ref());
        let mut refreshed = false;
        loop {
            match f(ctx.clone(), secrets.clone()).await {
                Err(ProviderError::RefreshToken) if !refreshed => {
                    refreshed = true;
                    secrets = self.refreshed_secrets(p, channel_id, &secrets).await?;
                }
                Err(ProviderError::Disconnected(m)) => {
                    self.mark_reconnect(channel_id)?;
                    return Err(ProviderError::Disconnected(m).into());
                }
                r => return Ok(r?),
            }
        }
    }

    /// `(release_id, release_meta, handed_off)` of a post.
    fn release_row(&self, id: &str) -> Result<(Option<String>, Value, bool)> {
        self.db(|c| {
            let (rid, meta, handed): (Option<String>, Option<String>, bool) = c.query_row(
                "SELECT release_id, release_meta, handed_off FROM posts WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let meta = meta
                .and_then(|m| serde_json::from_str(&m).ok())
                .unwrap_or(Value::Null);
            Ok((rid, meta, handed))
        })
    }

    /// When the last send attempt of a post began, if it had one.
    fn last_attempt_start(&self, id: &str) -> Result<Option<DateTime<Utc>>> {
        let at: Option<String> = self.db(|c| {
            Ok(c.query_row(
                "SELECT MAX(started_at) FROM jobs WHERE post_id = ?1 \
                 AND (outcome IS NULL OR outcome NOT IN ('linked', 'not_sent', 'edited', 'edit_unknown', 'resolved'))",
                params![id],
                |r| r.get(0),
            )?)
        })?;
        Ok(at
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|d| d.with_timezone(&Utc)))
    }

    /// Release id -> Posta post id, for the channel's posts that have one.
    fn linked_ids(&self, channel_id: &str) -> Result<HashMap<String, String>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT release_id, id FROM posts WHERE channel_id = ?1 AND release_id IS NOT NULL",
            )?;
            let rows = st.query_map(params![channel_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<HashMap<String, String>>>()?)
        })
    }

    /// One job log row that is not a send attempt.
    fn log_job(&self, id: &str, outcome: &str, message: &str) -> Result<()> {
        let now = ts(self.now());
        self.db(|c| {
            c.execute(
                "INSERT INTO jobs (post_id, attempt, started_at, finished_at, outcome, message) \
                 SELECT id, attempts, ?2, ?2, ?3, ?4 FROM posts WHERE id = ?1",
                params![id, now, outcome, message],
            )?;
            Ok(())
        })
    }

    /// The channel's latest posts, read (or reused from the last
    /// [`LIST_CACHE_MINUTES`]); no gating.
    async fn read_platform_posts(
        &self,
        p: &Arc<dyn Provider>,
        channel_id: &str,
        limit: usize,
        refresh: bool,
    ) -> Result<(DateTime<Utc>, Vec<RemotePost>)> {
        let now = self.now();
        if !refresh {
            let cache = self.inner.platform_posts.lock().unwrap();
            // Enough posts kept: as many as asked for, or all there were.
            if let Some((at, asked, posts)) = cache.get(channel_id)
                && now - *at < chrono::Duration::minutes(LIST_CACHE_MINUTES)
                && (*asked >= limit || posts.len() < *asked)
            {
                return Ok((*at, posts.iter().take(limit).cloned().collect()));
            }
        }
        let posts = self
            .with_sign_in(p, channel_id, |ctx, s| {
                let p = p.clone();
                async move { p.recent_posts(&ctx, &s, limit).await }
            })
            .await?;
        let posts: Vec<RemotePost> = posts.into_iter().take(limit).collect();
        self.inner
            .platform_posts
            .lock()
            .unwrap()
            .insert(channel_id.to_string(), (now, limit, posts.clone()));
        Ok((now, posts))
    }

    /// A kept listing's entry for `remote_id` on `channel_id`, if any.
    fn cached_platform_post(&self, channel_id: &str, remote_id: &str) -> Option<RemotePost> {
        let now = self.now();
        let cache = self.inner.platform_posts.lock().unwrap();
        cache
            .get(channel_id)
            .filter(|(at, _, _)| now - *at < chrono::Duration::minutes(LIST_CACHE_MINUTES))
            .and_then(|(_, _, posts)| posts.iter().find(|p| p.id == remote_id).cloned())
    }

    // --------------------------------------------------------- public API

    /// The latest posts of the account of `post_id`'s channel on its
    /// platform, with the one that looks like this post as `suggestion`.
    /// Reads only. On a platform that bills reads (X) nothing is read
    /// unless `opts.go_ahead` (status `needsGoAhead` with the cost note).
    pub async fn platform_posts(
        &self,
        post_id: &str,
        opts: FindOptions,
    ) -> Result<PlatformPostList> {
        let post = self.get_post(post_id).await?;
        let ch = self.get_channel(&post.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let info = p.platform_posts();
        let name = p.info().name;
        let (_, meta, handed_off) = self.release_row(&post.id)?;
        let mut out = PlatformPostList {
            post_id: post.id.clone(),
            channel_id: ch.id.clone(),
            provider: ch.provider.clone(),
            platform: name.clone(),
            permissions: info.permissions.clone(),
            option: info.option.clone(),
            cost_note: info.cost_note.clone(),
            can_link: linkable(&post, handed_off, is_provisional(&meta)).is_ok(),
            ..Default::default()
        };
        if !info.available {
            out.status = PlatformPostsStatus::NotAvailable;
            out.reason = info
                .reason
                .or_else(|| Some(format!("Posta can't list your posts on {name}")));
            return Ok(out);
        }
        if ch.needs_reconnect {
            return Err(Error::Invalid(format!(
                "reconnect the {name} channel first: its sign-in no longer works"
            )));
        }
        let limit = opts
            .limit
            .unwrap_or(DEFAULT_LIST_LIMIT)
            .clamp(1, MAX_LIST_LIMIT);
        let kept = {
            let cache = self.inner.platform_posts.lock().unwrap();
            cache
                .get(&ch.id)
                .filter(|(at, _, _)| {
                    self.now() - *at < chrono::Duration::minutes(LIST_CACHE_MINUTES)
                })
                .is_some()
        };
        if info.cost_note.is_some() && !opts.go_ahead && (opts.refresh || !kept) {
            out.status = PlatformPostsStatus::NeedsGoAhead;
            out.reason = Some(format!(
                "{name} charges for reading your posts, so Posta looks only when you ask"
            ));
            return Ok(out);
        }
        let stored = self.inner.secrets.get(&ch.id)?.unwrap_or_default();
        let lacking = crate::analytics::lacking_granted(&stored, &info.permissions);
        if !lacking.is_empty() {
            out.status = PlatformPostsStatus::NeedsPermission;
            let label = info.option.as_deref().and_then(|key| {
                p.oauth().and_then(|s| {
                    s.optional_scopes
                        .iter()
                        .find(|o| o.key == key)
                        .map(|o| o.label.clone())
                })
            });
            out.reason = Some(match label {
                Some(l) => format!(
                    "{name} lets Posta see your posts only with the {} permission. Reconnect the channel with “{l}” turned on",
                    lacking.join(", ")
                ),
                None => format!(
                    "{name} lets Posta see your posts only with the {} permission. Reconnect the channel to grant it",
                    lacking.join(", ")
                ),
            });
            return Ok(out);
        }
        let (at, posts) = self
            .read_platform_posts(&p, &ch.id, limit, opts.refresh)
            .await?;
        let linked = self.linked_ids(&ch.id)?;
        out.posts = posts
            .into_iter()
            .map(|r| PlatformPost {
                linked_post_id: linked.get(&r.id).cloned(),
                matches: false,
                post: r,
            })
            .collect();
        let since = if post.status == PostStatus::NeedsReview {
            self.last_attempt_start(&post.id)?
        } else {
            None
        };
        let found: Vec<String> = matching(&post.content, since, &out.posts, &post.id)
            .into_iter()
            .map(|p| p.post.id.clone())
            .collect();
        for p in out.posts.iter_mut() {
            p.matches = found.contains(&p.post.id);
        }
        if found.len() == 1 && out.can_link {
            out.suggestion = found.into_iter().next();
        }
        out.fetched_at = Some(at);
        Ok(out)
    }

    /// What connecting `post_id` to `remote_id` would do (read-only; uses
    /// a kept listing for the address).
    pub async fn link_summary(&self, post_id: &str, remote_id: &str) -> Result<LinkSummary> {
        let post = self.get_post(post_id).await?;
        let ch = self.get_channel(&post.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let url = self
            .cached_platform_post(&ch.id, remote_id)
            .map(|r| r.url)
            .unwrap_or_default();
        let replies_follow = self.db(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM posts WHERE parent_id = ?1 AND status = 'scheduled'",
                params![post_id],
                |r| r.get::<_, i64>(0),
            )?)
        })? as usize;
        Ok(LinkSummary {
            platform: p.info().name,
            url,
            replies_follow,
        })
    }

    /// Connects `post_id` to the post `remote_id` already on the platform
    /// (Postiz `updateReleaseId`): the post becomes `published` with that
    /// id and address, and the job log says it was connected by hand.
    /// Nothing is sent. The post must not be being sent or held by the
    /// platform; a published post only while its stored id is provisional.
    /// `remote_id` must be among the account's latest posts (a kept
    /// listing, or read now, at most [`MAX_LIST_LIMIT`]).
    pub async fn link_platform_post(&self, post_id: &str, remote_id: &str) -> Result<Post> {
        let post = self.get_post(post_id).await?;
        let ch = self.get_channel(&post.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let name = p.info().name;
        let (old_release, meta, handed_off) = self.release_row(&post.id)?;
        let provisional = is_provisional(&meta);
        linkable(&post, handed_off, provisional).map_err(Error::Invalid)?;
        let remote_id = remote_id.trim();
        if remote_id.is_empty() {
            return Err(Error::Invalid(format!("give the id of the {name} post")));
        }
        if !p.platform_posts().available {
            return Err(Error::Invalid(p.platform_posts().reason.unwrap_or_else(
                || format!("Posta can't list your posts on {name}"),
            )));
        }
        let remote = match self.cached_platform_post(&ch.id, remote_id) {
            Some(r) => r,
            None => {
                let (_, posts) = self
                    .read_platform_posts(&p, &ch.id, MAX_LIST_LIMIT, true)
                    .await?;
                posts.into_iter().find(|r| r.id == remote_id).ok_or_else(|| {
                    Error::Invalid(format!(
                        "Posta can't find that post among the latest {MAX_LIST_LIMIT} posts of {} on {name}",
                        ch.name
                    ))
                })?
            }
        };
        if let Some(other) = self.linked_ids(&ch.id)?.get(&remote.id)
            && other != &post.id
        {
            return Err(Error::Invalid(format!(
                "that {name} post is already connected to another post in Posta"
            )));
        }
        let now_t = self.now();
        let now = ts(now_t);
        let published_at = remote.created_at.map(ts).unwrap_or_else(|| now.clone());
        let release = remote.release();
        let changed = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            // Only a post nobody is sending, in the state it was checked
            // in: a send that started meanwhile keeps its claim.
            let n = tx.execute(
                "UPDATE posts SET status = 'published', published_at = ?2, release_id = ?3, \
                 release_url = ?4, release_meta = ?5, error = NULL, retry_at = NULL, \
                 pending_data = NULL, pending_next_at = NULL, handoff_at = NULL, \
                 claim_owner = NULL, claimed_at = NULL, resolve_next_at = NULL, \
                 resolve_state = NULL, resolve_tries = 0, updated_at = ?6 \
                 WHERE id = ?1 AND claim_owner IS NULL AND handed_off = 0 AND status = ?7 \
                 AND (status <> 'published' OR release_id IS ?8)",
                params![
                    post.id,
                    published_at,
                    release.id,
                    release.url,
                    release.meta.to_string(),
                    now,
                    post.status.as_str(),
                    old_release,
                ],
            )?;
            if n == 0 {
                return Ok(false);
            }
            // As after a publish: the next scheduled reply is due after
            // its delay from now.
            let next: Option<(String, i64)> = tx
                .query_row(
                    "SELECT id, delay_minutes FROM posts WHERE parent_id = ?1 AND status = 'scheduled'",
                    params![post.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((cid, delay)) = next {
                tx.execute(
                    "UPDATE posts SET publish_at = ?2, updated_at = ?3 WHERE id = ?1",
                    params![cid, ts(now_t + chrono::Duration::minutes(delay)), now],
                )?;
            }
            let shown = if release.url.is_empty() {
                format!("{name} post {}", release.id)
            } else {
                release.url.clone()
            };
            tx.execute(
                "INSERT INTO jobs (post_id, attempt, started_at, finished_at, outcome, message) \
                 SELECT id, attempts, ?2, ?2, ?3, ?4 FROM posts WHERE id = ?1",
                params![
                    post.id,
                    now,
                    OUTCOME_LINKED,
                    format!(
                        "Connected by hand to {shown} (was {}). Posta did not send anything",
                        post.status.as_str()
                    )
                ],
            )?;
            crate::series::detach(&tx, &post.id)?;
            tx.commit()?;
            Ok(true)
        })?;
        if !changed {
            return Err(Error::Invalid(
                "the post changed while connecting it (it may be being sent). Look at it again"
                    .into(),
            ));
        }
        self.changed();
        self.inner.notify.notify_one();
        self.post_event(&post.id, WebhookEvent::PostPublished);
        self.get_post(&post.id).await
    }

    /// "It did not go out": a `needs_review` post goes back to a draft, or
    /// is scheduled again for `publish_at` (`status` `scheduled`), with the
    /// rest of its thread; the job log says so. The caller applies the
    /// confirmation rules for scheduling again (`confirm::for_post_edit`).
    pub async fn mark_not_published(
        &self,
        post_id: &str,
        status: PostStatus,
        publish_at: Option<DateTime<Utc>>,
    ) -> Result<Post> {
        let post = self.get_post(post_id).await?;
        if post.status != PostStatus::NeedsReview {
            return Err(Error::Invalid(format!(
                "only a post waiting for review can be marked as not published (this one is {})",
                post.status.as_str()
            )));
        }
        if !matches!(status, PostStatus::Draft | PostStatus::Scheduled) {
            return Err(Error::Invalid(
                "a post that did not go out goes back to draft or scheduled".into(),
            ));
        }
        let out = self
            .update_post(
                post_id,
                PostPatch {
                    status: Some(status),
                    publish_at,
                    ..Default::default()
                },
            )
            .await?;
        self.log_job(
            post_id,
            OUTCOME_NOT_SENT,
            &format!(
                "Marked by hand as not published; now {}",
                out.status.as_str()
            ),
        )?;
        Ok(out)
    }

    /// Changes the text of a published post on the platform, where the
    /// platform's API allows it (`Provider::live_edit`), then in Posta.
    /// Sent once: an unclear answer is an error that says to check the
    /// post, and the job log records it. Never publishes anything new.
    pub async fn edit_live_post(&self, post_id: &str, content: &str) -> Result<Post> {
        let post = self.get_post(post_id).await?;
        let ch = self.get_channel(&post.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let name = p.info().name;
        let support = p.live_edit();
        if !support.available {
            return Err(Error::Invalid(support.reason.unwrap_or_else(|| {
                format!("{name} doesn't let apps change a post after it is published")
            })));
        }
        if post.status != PostStatus::Published {
            return Err(Error::Invalid(format!(
                "only a published post can be changed on {name} (this one is {})",
                post.status.as_str()
            )));
        }
        let (rid, meta, _) = self.release_row(&post.id)?;
        let Some(rid) = rid.filter(|r| !r.is_empty()) else {
            return Err(Error::Invalid(format!(
                "Posta has no {name} id for this post, so it can't change it there"
            )));
        };
        if is_provisional(&meta) {
            return Err(Error::Invalid(format!(
                "{name} hasn't given this post its final id yet, so Posta can't change it there"
            )));
        }
        if crate::text::to_preview_text(content).trim().is_empty() {
            return Err(Error::Invalid("the new text is empty".into()));
        }
        let reply = post.parent_id.is_some();
        if reply && !support.replies {
            return Err(Error::Invalid(format!(
                "on {name} Posta can change only the first post of a thread, not a reply"
            )));
        }
        let root_settings = if reply {
            self.root_settings_of(&post)?
        } else {
            post.settings.clone()
        };
        let base = self.validation_ctx(&post.channel_id, &root_settings)?;
        let ctx_v = providers::ValidationContext {
            is_reply: reply,
            ..base
        };
        let out = OutgoingPost {
            post_id: post.id.clone(),
            content: crate::text::for_provider(p.as_ref(), content, &post.settings, !reply),
            media: Vec::new(),
            settings: post.settings.clone(),
        };
        providers::check_length(p.as_ref(), &ctx_v, &out)
            .map_err(|m| Error::Invalid(format!("{name}: {m}")))?;
        let release = providers::Release {
            id: rid,
            url: post.release_url.clone().unwrap_or_default(),
            meta,
        };
        let r = self
            .with_sign_in(&p, &ch.id, |ctx, s| {
                let p = p.clone();
                let release = release.clone();
                let out = out.clone();
                async move { p.edit_live(&ctx, &s, &release, &out).await }
            })
            .await;
        match r {
            Ok(()) => {}
            Err(Error::Provider(ProviderError::Unknown(m))) => {
                self.log_job(
                    &post.id,
                    OUTCOME_EDIT_UNKNOWN,
                    &format!("Asked {name} to change the text; the answer was unclear: {m}"),
                )?;
                return Err(ProviderError::Unknown(format!(
                    "{name} did not answer clearly, so it is not known whether the text changed. Open the post to check; Posta did not send the change again ({m})"
                ))
                .into());
            }
            Err(e) => return Err(e),
        }
        let now = ts(self.now());
        self.db(|c| {
            c.execute(
                "UPDATE posts SET content = ?2, updated_at = ?3 WHERE id = ?1 AND status = 'published'",
                params![post.id, content, now],
            )?;
            Ok(())
        })?;
        self.log_job(
            &post.id,
            OUTCOME_EDITED,
            &format!("Changed the text of the live post on {name}"),
        )?;
        self.changed();
        self.get_post(&post.id).await
    }

    /// Where the lookup of `post_id`'s final platform id stands.
    pub async fn release_status(&self, post_id: &str) -> Result<ReleaseStatus> {
        let (_, meta, _) = self.release_row(post_id)?;
        let (state, tries, next): (Option<String>, i64, Option<String>) = self.db(|c| {
            Ok(c.query_row(
                "SELECT resolve_state, resolve_tries, resolve_next_at FROM posts WHERE id = ?1",
                params![post_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })?;
        Ok(ReleaseStatus {
            provisional: is_provisional(&meta),
            state,
            tries,
            next_check_at: next
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc)),
        })
    }

    // ------------------------------------------------- provisional ids

    /// Starts a lookup for every published post whose final id is due to
    /// be asked for (`resolve_next_at` passed). The scheduler calls this
    /// at every turn.
    pub async fn check_releases(&self) -> Result<Vec<JoinHandle<()>>> {
        let now = ts(self.now());
        let due: Vec<(String, String, String)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT p.id, ch.provider, p.resolve_next_at FROM posts p \
                 JOIN channels ch ON ch.id = p.channel_id \
                 WHERE p.status = 'published' AND p.resolve_state = 'pending' \
                 AND p.resolve_next_at IS NOT NULL AND p.resolve_next_at <= ?1",
            )?;
            let rows = st.query_map(params![now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut handles = Vec::new();
        for (id, provider, due_at) in due {
            let key = format!("release:{id}");
            if !self.inner.in_flight.lock().unwrap().insert(key.clone()) {
                continue;
            }
            let this = self.clone();
            handles.push(tokio::spawn(async move {
                if let Err(e) = this.check_release(&id, &provider, &due_at).await {
                    tracing::error!("release lookup of post {id}: {e}");
                }
                this.inner.in_flight.lock().unwrap().remove(&key);
            }));
        }
        Ok(handles)
    }

    /// One lookup of a post's final id.
    async fn check_release(&self, id: &str, provider_id: &str, due_at: &str) -> Result<()> {
        // Claim it: only one process asks (another sees `resolve_next_at`
        // moved).
        let claimed = self.db(|c| {
            Ok(c.execute(
                "UPDATE posts SET resolve_next_at = NULL WHERE id = ?1 \
                 AND resolve_state = 'pending' AND resolve_next_at = ?2",
                params![id, due_at],
            )?)
        })?;
        if claimed == 0 {
            return Ok(());
        }
        let post = self.get_post(id).await?;
        let (rid, meta, _) = self.release_row(id)?;
        let tries: i64 = self.db(|c| {
            Ok(c.query_row(
                "SELECT resolve_tries FROM posts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?)
        })?;
        let release = providers::Release {
            id: rid.clone().unwrap_or_default(),
            url: post.release_url.clone().unwrap_or_default(),
            meta,
        };
        let result = match self.inner.registry.get(provider_id) {
            None => Ok(ReleaseCheck::Never(
                "this channel's platform is not available in this build".into(),
            )),
            Some(p) => {
                let settings = post.settings.clone();
                self.with_sign_in(&p, &post.channel_id, |ctx, s| {
                    let p = p.clone();
                    let release = release.clone();
                    let settings = settings.clone();
                    async move { p.resolve_release(&ctx, &s, &release, &settings).await }
                })
                .await
            }
        };
        let now_t = self.now();
        let now = ts(now_t);
        let delays = &self.inner.config.release_checks;
        // `delays[k]` comes before lookup k + 1; after the last one, Posta
        // gives up.
        let retry = |tries: i64| -> (String, Option<String>) {
            match usize::try_from(tries + 1).ok().and_then(|k| delays.get(k)) {
                Some(d) => ("pending".into(), Some(ts(now_t + *d))),
                None => ("gave_up".into(), None),
            }
        };
        let (state, next, new_release): (String, Option<String>, Option<providers::Release>) =
            match result {
                Ok(ReleaseCheck::Resolved(r)) => ("resolved".into(), None, Some(r)),
                Ok(ReleaseCheck::Never(m)) => {
                    tracing::info!("post {id}: no final id: {m}");
                    ("unavailable".into(), None, None)
                }
                Ok(ReleaseCheck::NotYet) => {
                    let (s, n) = retry(tries);
                    (s, n, None)
                }
                Err(e) => {
                    tracing::warn!("post {id}: looking up its final id failed: {e}");
                    let (s, n) = retry(tries);
                    (s, n, None)
                }
            };
        let platform = self
            .inner
            .registry
            .get(provider_id)
            .map(|p| p.info().name)
            .unwrap_or_else(|| "The platform".into());
        self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            match &new_release {
                Some(r) => {
                    // Only over the provisional id it was asked for: a
                    // post connected by hand meanwhile keeps that.
                    let n = tx.execute(
                        "UPDATE posts SET release_id = ?2, release_url = ?3, release_meta = ?4, \
                         resolve_state = 'resolved', resolve_next_at = NULL, \
                         resolve_tries = resolve_tries + 1, updated_at = ?5 \
                         WHERE id = ?1 AND status = 'published' AND release_id IS ?6 \
                         AND resolve_state = 'pending'",
                        params![id, r.id, r.url, r.meta.to_string(), now, rid],
                    )?;
                    if n > 0 {
                        tx.execute(
                            "INSERT INTO jobs (post_id, attempt, started_at, finished_at, outcome, message) \
                             SELECT id, attempts, ?2, ?2, ?3, ?4 FROM posts WHERE id = ?1",
                            params![
                                id,
                                now,
                                OUTCOME_RESOLVED,
                                format!("{platform} gave the post its address: {}", r.url)
                            ],
                        )?;
                    }
                }
                None => {
                    tx.execute(
                        "UPDATE posts SET resolve_state = ?2, resolve_next_at = ?3, \
                         resolve_tries = resolve_tries + 1 \
                         WHERE id = ?1 AND resolve_state = 'pending'",
                        params![id, state, next],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        self.inner.notify.notify_one();
        Ok(())
    }
}

/// In `finish` for a published post: a provisional release starts the
/// lookups of its final id (the first after `delays[0]`).
pub(crate) fn start_release_checks(
    c: &rusqlite::Connection,
    id: &str,
    meta: &Value,
    now: DateTime<Utc>,
    delays: &[chrono::Duration],
) -> Result<()> {
    if !is_provisional(meta) {
        return Ok(());
    }
    match delays.first() {
        Some(d) => c.execute(
            "UPDATE posts SET resolve_state = 'pending', resolve_tries = 0, resolve_next_at = ?2 \
             WHERE id = ?1",
            params![id, ts(now + *d)],
        )?,
        None => c.execute(
            "UPDATE posts SET resolve_state = 'gave_up', resolve_tries = 0, resolve_next_at = NULL \
             WHERE id = ?1",
            params![id],
        )?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn remote(id: &str, text: &str, at: Option<DateTime<Utc>>) -> PlatformPost {
        PlatformPost {
            post: RemotePost {
                id: id.into(),
                url: format!("https://example.invalid/{id}"),
                text: text.into(),
                created_at: at,
                media_thumb: None,
                meta: Value::Null,
            },
            matches: false,
            linked_post_id: None,
        }
    }

    #[test]
    fn same_start_ignores_markup_case_links_and_spaces() {
        assert!(same_start(
            "<p>Hello <strong>world</strong>, this is   our launch https://x.co/a</p>",
            "hello world, this is our launch https://t.co/zz and more"
        ));
        assert!(!same_start("Hello world", "Goodbye world"));
        // Too little text to tell.
        assert!(!same_start("Hi", "Hi there"));
        assert!(!same_start("", "anything"));
    }

    #[test]
    fn matching_needs_the_time_and_skips_posts_connected_elsewhere() {
        let t = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
        let min = chrono::Duration::minutes;
        let mut linked = remote("c", "Launch day is here", Some(t + min(1)));
        linked.linked_post_id = Some("other".into());
        let list = vec![
            remote("a", "Launch day is here!", Some(t + min(1))),
            remote("b", "Launch day is here", Some(t - min(30))),
            linked,
            remote("d", "Something else", Some(t + min(1))),
        ];
        let got: Vec<&str> = matching("Launch day is here", Some(t), &list, "mine")
            .iter()
            .map(|p| p.post.id.as_str())
            .collect();
        assert_eq!(got, ["a"]);
        // Without an attempt time, any time counts.
        let got: Vec<&str> = matching("Launch day is here", None, &list, "mine")
            .iter()
            .map(|p| p.post.id.as_str())
            .collect();
        assert_eq!(got, ["a", "b"]);
        // A post made just before the attempt (clocks differ) still counts.
        let near = vec![remote("e", "Launch day is here", Some(t - min(1)))];
        assert_eq!(
            matching("Launch day is here", Some(t), &near, "mine").len(),
            1
        );
    }
}
