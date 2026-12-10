//! Posts from RSS and Atom feeds (Postiz's "autopost").
//!
//! Rules:
//!
//! - Adding a feed reads it once and marks every item in it as seen, so
//!   the first check posts nothing. Turning a feed back on, or changing its
//!   address, does the same.
//! - An item is posted once: its key (id, else link, else title and date)
//!   and its link are remembered per feed in `feed_items`, and that row is
//!   inserted in the transaction that creates the posts. A second process
//!   checking the same feed, a restart, or a feed that changes an item's
//!   id but not its link, never posts it again.
//! - At most [`MAX_FEED_POSTS_PER_RUN`] items are posted per check (the
//!   newest); other new items are marked as seen, and the feed's note says
//!   how many were skipped. A broken feed that suddenly lists 100 "new"
//!   items makes five drafts, not 100 posts.
//! - New items become drafts by default. With `nextSlot` they are
//!   scheduled at the channels' next free time slot, checked like any
//!   scheduled post; an item that does not pass the checks is saved as a
//!   draft with the reason.
//! - Fetches are conditional (`If-None-Match`, `If-Modified-Since`), at
//!   most [`FEED_BODY_LIMIT`] bytes, `http(s)` only. After a failure the
//!   wait doubles (the interval, twice that, ...), up to a day.
//!
//! Differences from Postiz: Postiz checks every hour and takes only the
//! newest item, comparing its link with the last one posted; here every
//! item not seen before counts (up to the limit) and the interval can be
//! set. Postiz can write the text and a picture with OpenAI; here the text
//! comes from a template with `{title}`, `{link}` and `{summary}`.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use reqwest::Method;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::feed_parse::{self, FeedItem, ParsedFeed};
use super::fetch::{self, Limits, Reach};
use super::{Feed, FeedCheck, FeedInput, FeedMode};
use crate::db::ts;
use crate::types::{NewPost, PostMode, PostStatus};
use crate::{Error, Posta, Result};

pub const DEFAULT_FEED_TEMPLATE: &str = "{title}\n\n{link}";
/// Minutes between checks of a feed, unless set.
pub const DEFAULT_FEED_INTERVAL: u32 = 60;
const MIN_FEED_INTERVAL: u32 = 15;
const MAX_FEED_INTERVAL: u32 = 24 * 60;
/// Items posted per check of one feed; more new items are skipped.
pub const MAX_FEED_POSTS_PER_RUN: usize = 5;
/// Largest feed document read.
pub const FEED_BODY_LIMIT: u64 = 5 * 1024 * 1024;
/// Longest a feed document may take to read.
const FEED_PARSE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);
/// Remembered items no longer in the feed are forgotten after this long.
const FORGET_AFTER_DAYS: i64 = 180;

const FEED_COLS: &str = "id, url, title, channel_ids, template, mode, enabled, interval_minutes, \
     checked_at, next_check_at, failures, last_error, note, posted_count, last_posted_at, \
     created_at, updated_at";

fn time(s: Option<String>) -> Option<DateTime<Utc>> {
    s.and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|d| d.with_timezone(&Utc))
}

fn feed_row(r: &Row) -> rusqlite::Result<Feed> {
    Ok(Feed {
        id: r.get(0)?,
        url: r.get(1)?,
        title: r.get(2)?,
        channel_ids: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
        template: r.get(4)?,
        mode: FeedMode::parse(&r.get::<_, String>(5)?),
        enabled: r.get(6)?,
        interval_minutes: r.get::<_, i64>(7)?.max(0) as u32,
        checked_at: time(r.get(8)?),
        next_check_at: time(r.get(9)?),
        failures: r.get::<_, i64>(10)?.max(0) as u32,
        last_error_coded: crate::messages::recognise_opt(
            r.get::<_, Option<String>>(11)?.as_deref(),
        ),
        last_error: r.get(11)?,
        note_coded: crate::messages::recognise_opt(r.get::<_, Option<String>>(12)?.as_deref()),
        note: r.get(12)?,
        posted_count: r.get::<_, i64>(13)?.max(0) as u32,
        last_posted_at: time(r.get(14)?),
        created_at: time(r.get(15)?).unwrap_or_default(),
        updated_at: time(r.get(16)?).unwrap_or_default(),
    })
}

/// The item's link when it is an `http(s)` address, else empty.
fn web_link(item: &FeedItem) -> &str {
    let link = item.link.trim();
    match fetch::check_url(link) {
        Ok(_) => link,
        Err(_) => "",
    }
}

/// Fills `{title}`, `{link}` and `{summary}` in `template`, in one pass:
/// text put in is never read again for placeholders. Feed fields are plain
/// text; `{link}` is filled only with an `http(s)` address.
///
/// The result is the post's stored content. When it reads as plain text
/// (no tag), it is stored as is, as a typed post would be; otherwise (a
/// title such as `<img src=x>`, or a template with tags) every line is
/// HTML-escaped into a paragraph, so the feed's text is shown and sent as
/// text and never taken for markup.
pub fn render_template(template: &str, item: &FeedItem) -> String {
    let fields = [
        ("{title}", item.title.as_str()),
        ("{link}", web_link(item)),
        ("{summary}", item.summary.as_str()),
    ];
    let mut out = String::with_capacity(template.len() + item.title.len() + item.summary.len());
    let mut rest = template;
    'scan: while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        for (name, value) in fields {
            if let Some(after) = rest.strip_prefix(name) {
                out.push_str(value);
                rest = after;
                continue 'scan;
            }
        }
        out.push('{');
        rest = &rest[1..];
    }
    out.push_str(rest);
    let out = out.trim();
    let out = if out.is_empty() { web_link(item) } else { out };
    if posta_text::is_plain_text(out) {
        out.to_string()
    } else {
        plain_to_html(out)
    }
}

/// Plain text as editor HTML: one escaped paragraph per line (the app's
/// `plainToHtml`).
pub(crate) fn plain_to_html(s: &str) -> String {
    let mut html = String::with_capacity(s.len() + 16);
    for line in s.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        html.push_str("<p>");
        for c in line.chars() {
            match c {
                '&' => html.push_str("&amp;"),
                '<' => html.push_str("&lt;"),
                '>' => html.push_str("&gt;"),
                '"' => html.push_str("&quot;"),
                c => html.push(c),
            }
        }
        html.push_str("</p>");
    }
    html
}

/// The wait before the next check after `failures` failures in a row.
fn backoff(interval: u32, failures: u32) -> Duration {
    let mins = (interval as i64).saturating_mul(1i64 << failures.min(10));
    Duration::minutes(mins.min(MAX_FEED_INTERVAL as i64))
}

/// What a fetch of a feed gave.
enum Fetched {
    NotModified,
    Feed {
        parsed: ParsedFeed,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

/// Reads a feed document on a blocking thread, giving up after `limit`, so
/// a slow document never holds up the async runtime or, for long, the feed
/// lock. A feed that takes too long fails like a failed fetch (and waits
/// longer before the next check).
async fn parse_with_limit(body: Vec<u8>, limit: std::time::Duration) -> Result<ParsedFeed> {
    let job = tokio::task::spawn_blocking(move || feed_parse::parse(&body));
    match tokio::time::timeout(limit, job).await {
        Ok(Ok(parsed)) => parsed.map_err(Error::Invalid),
        Ok(Err(_)) => Err(Error::Invalid("the feed could not be read".into())),
        Err(_) => Err(Error::Invalid(format!(
            "the feed took longer than {} seconds to read",
            limit.as_secs()
        ))),
    }
}

async fn fetch_feed(url: &str, etag: Option<&str>, last_modified: Option<&str>) -> Result<Fetched> {
    let mut headers = vec![(
        "Accept",
        "application/rss+xml, application/atom+xml, application/xml;q=0.9, text/xml;q=0.8, */*;q=0.5"
            .to_string(),
    )];
    if let Some(e) = etag {
        headers.push(("If-None-Match", e.to_string()));
    }
    if let Some(l) = last_modified {
        headers.push(("If-Modified-Since", l.to_string()));
    }
    let resp = fetch::request(
        Method::GET,
        url,
        &headers,
        None,
        &Limits {
            max_bytes: FEED_BODY_LIMIT,
            timeout: std::time::Duration::from_secs(60),
            reach: Reach::Any,
            follow_redirects: true,
        },
    )
    .await?;
    if resp.status == 304 {
        return Ok(Fetched::NotModified);
    }
    if !(200..300).contains(&resp.status) {
        return Err(Error::Invalid(format!(
            "the feed answered with status {}",
            resp.status
        )));
    }
    let header = |name: &str| {
        resp.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let parsed = parse_with_limit(resp.body, FEED_PARSE_LIMIT).await?;
    Ok(Fetched::Feed {
        etag: header("etag"),
        last_modified: header("last-modified"),
        parsed,
    })
}

/// Whether `item` was seen on feed `id` (by key or by link).
fn seen(c: &Connection, id: &str, item: &FeedItem) -> Result<bool> {
    let link = item.link.trim();
    Ok(c.query_row(
        "SELECT 1 FROM feed_items WHERE feed_id = ?1 AND (item_key = ?2 OR (?3 <> '' AND link = ?3))",
        params![id, item.key(), link],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

fn mark_seen(
    c: &Connection,
    id: &str,
    item: &FeedItem,
    group: Option<&str>,
    now: &str,
) -> Result<bool> {
    Ok(c.execute(
        "INSERT OR IGNORE INTO feed_items (feed_id, item_key, link, group_id, seen_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, item.key(), item.link.trim(), group, now],
    )? == 1)
}

impl Posta {
    pub async fn feeds(&self) -> Result<Vec<Feed>> {
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {FEED_COLS} FROM feeds ORDER BY created_at"
            ))?;
            let rows = st.query_map([], feed_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub async fn get_feed(&self, id: &str) -> Result<Feed> {
        self.db(|c| {
            c.query_row(
                &format!("SELECT {FEED_COLS} FROM feeds WHERE id = ?1"),
                params![id],
                feed_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("feed {id}")))
        })
    }

    /// Adds a feed (no `id`) or changes one. A new feed, a new address or
    /// a feed turned back on is read at once and every item in it marked
    /// as seen: only items that appear later are posted. Fails, saving
    /// nothing, when the address is not a feed Posta can read.
    pub async fn save_feed(&self, input: FeedInput) -> Result<Feed> {
        let url = fetch::check_url(&input.url)?.to_string();
        if input.channel_ids.is_empty() {
            return Err(Error::Invalid(
                "pick at least one channel to post to".into(),
            ));
        }
        for cid in &input.channel_ids {
            self.get_channel(cid).await?;
        }
        let template = input
            .template
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(DEFAULT_FEED_TEMPLATE)
            .to_string();
        let interval = input.interval_minutes.unwrap_or(DEFAULT_FEED_INTERVAL);
        if !(MIN_FEED_INTERVAL..=MAX_FEED_INTERVAL).contains(&interval) {
            return Err(Error::Invalid(format!(
                "check a feed every {MIN_FEED_INTERVAL} minutes to 24 hours"
            )));
        }
        let old = match &input.id {
            Some(id) => Some(self.get_feed(id).await?),
            None => None,
        };
        let enabled = input
            .enabled
            .unwrap_or_else(|| old.as_ref().is_none_or(|o| o.enabled));
        let restart = match &old {
            None => true,
            Some(o) => o.url != url || (enabled && !o.enabled),
        };
        let _guard = self.inner.automation.feed_lock.lock().await;
        let fetched = if restart {
            Some(fetch_feed(&url, None, None).await.map_err(|e| -> Error {
                crate::messages::Msg::FeedUnreadable {
                    detail: e.to_string().into(),
                }
                .into()
            })?)
        } else {
            None
        };
        let now = self.now();
        let id = old
            .as_ref()
            .map(|o| o.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let channels = serde_json::to_string(&input.channel_ids)?;
        self.db(|c| {
            let tx = c.unchecked_transaction()?;
            if old.is_none() {
                tx.execute(
                    "INSERT INTO feeds (id, url, template, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?4)",
                    params![id, url, template, ts(now)],
                )?;
            }
            tx.execute(
                "UPDATE feeds SET url = ?2, channel_ids = ?3, template = ?4, mode = ?5, \
                 enabled = ?6, interval_minutes = ?7, updated_at = ?8 WHERE id = ?1",
                params![
                    id,
                    url,
                    channels,
                    template,
                    input.mode.as_str(),
                    enabled,
                    interval,
                    ts(now)
                ],
            )?;
            if let Some(Fetched::Feed {
                parsed,
                etag,
                last_modified,
            }) = &fetched
            {
                for item in &parsed.items {
                    mark_seen(&tx, &id, item, None, &ts(now))?;
                }
                tx.execute(
                    "UPDATE feeds SET title = ?2, etag = ?3, last_modified = ?4, checked_at = ?5, \
                     next_check_at = ?6, failures = 0, last_error = NULL, note = NULL WHERE id = ?1",
                    params![
                        id,
                        parsed.title,
                        etag,
                        last_modified,
                        ts(now),
                        ts(now + Duration::minutes(interval as i64))
                    ],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        self.get_feed(&id).await
    }

    /// Removes a feed and what it remembers. Posts made from it stay.
    pub async fn remove_feed(&self, id: &str) -> Result<()> {
        self.get_feed(id).await?;
        self.db(|c| {
            c.execute("DELETE FROM feed_items WHERE feed_id = ?1", params![id])?;
            c.execute("DELETE FROM feeds WHERE id = ?1", params![id])?;
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    /// Checks one feed now, whatever its next time ("Check now").
    pub async fn check_feed(&self, id: &str) -> Result<FeedCheck> {
        let feed = self.get_feed(id).await?;
        if !feed.enabled {
            return Err(Error::Invalid(
                "this feed is turned off. Turn it on first".into(),
            ));
        }
        let _guard = self.inner.automation.feed_lock.lock().await;
        self.run_feed(feed).await
    }

    /// Checks every feed that is on and due. Failures are recorded on the
    /// feed (`lastError`, a longer wait) and do not stop the others.
    pub async fn poll_feeds(&self) -> Result<Vec<FeedCheck>> {
        let _guard = self.inner.automation.feed_lock.lock().await;
        let now = ts(self.now());
        let due: Vec<Feed> = self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {FEED_COLS} FROM feeds WHERE enabled = 1 \
                 AND (next_check_at IS NULL OR next_check_at <= ?1) ORDER BY next_check_at"
            ))?;
            let rows = st.query_map(params![now], feed_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        let mut out = Vec::new();
        for feed in due {
            let id = feed.id.clone();
            match self.run_feed(feed).await {
                Ok(c) => out.push(c),
                Err(e) => tracing::warn!("feed {id}: {e}"),
            }
        }
        Ok(out)
    }

    /// Checks feeds every minute until `shutdown` resolves (started by the
    /// scheduler, so feeds are read while Posta runs).
    pub async fn run_feeds<F>(&self, shutdown: F)
    where
        F: std::future::Future<Output = ()> + Send,
    {
        tokio::pin!(shutdown);
        loop {
            if let Err(e) = self.poll_feeds().await {
                tracing::error!("feeds: {e}");
            }
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
            }
        }
    }

    async fn run_feed(&self, feed: Feed) -> Result<FeedCheck> {
        let (etag, last_modified): (Option<String>, Option<String>) = self.db(|c| {
            Ok(c.query_row(
                "SELECT etag, last_modified FROM feeds WHERE id = ?1",
                params![feed.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })?;
        let fetched = fetch_feed(&feed.url, etag.as_deref(), last_modified.as_deref()).await;
        let now = self.now();
        let next_ok = ts(now + Duration::minutes(feed.interval_minutes as i64));
        let fetched = match fetched {
            Ok(f) => f,
            Err(e) => {
                let failures = feed.failures + 1;
                let next = ts(now + backoff(feed.interval_minutes, failures));
                let msg = e.to_string();
                self.db(|c| {
                    c.execute(
                        "UPDATE feeds SET checked_at = ?2, next_check_at = ?3, failures = ?4, \
                         last_error = ?5 WHERE id = ?1",
                        params![feed.id, ts(now), next, failures, msg],
                    )?;
                    Ok(())
                })?;
                self.changed();
                return Err(e);
            }
        };
        let (parsed, etag, last_modified) = match fetched {
            Fetched::NotModified => {
                self.db(|c| {
                    c.execute(
                        "UPDATE feeds SET checked_at = ?2, next_check_at = ?3, failures = 0, \
                         last_error = NULL WHERE id = ?1",
                        params![feed.id, ts(now), next_ok],
                    )?;
                    Ok(())
                })?;
                self.changed();
                return Ok(FeedCheck {
                    feed: self.get_feed(&feed.id).await?,
                    not_modified: true,
                    new_items: 0,
                    posts: vec![],
                    skipped: 0,
                });
            }
            Fetched::Feed {
                parsed,
                etag,
                last_modified,
            } => (parsed, etag, last_modified),
        };

        // Items never seen, once each, newest first.
        let mut keys = HashSet::new();
        let mut fresh: Vec<FeedItem> = Vec::new();
        for item in &parsed.items {
            if !keys.insert(item.key()) {
                continue;
            }
            if !self.db(|c| seen(c, &feed.id, item))? {
                fresh.push(item.clone());
            }
        }
        // Stable: items without a date keep the feed's order (newest first).
        fresh.sort_by(|a, b| match (a.published, b.published) {
            (Some(x), Some(y)) => y.cmp(&x),
            _ => std::cmp::Ordering::Equal,
        });
        let new_items = fresh.len();
        let to_post: Vec<FeedItem> = fresh.iter().take(MAX_FEED_POSTS_PER_RUN).cloned().collect();
        let skipped: Vec<FeedItem> = fresh.iter().skip(MAX_FEED_POSTS_PER_RUN).cloned().collect();

        let channels = self.channels().await?;
        let channel_ids: Vec<String> = feed
            .channel_ids
            .iter()
            .filter(|id| channels.iter().any(|c| &c.id == *id))
            .cloned()
            .collect();
        let mut notes = Vec::new();
        let mut posts = Vec::new();
        let mut last_error = None;
        let now_s = ts(now);
        if channel_ids.is_empty() && !to_post.is_empty() {
            last_error = Some(crate::messages::Msg::FeedNoChannels.to_string());
            self.db(|c| {
                for item in &to_post {
                    mark_seen(c, &feed.id, item, None, &now_s)?;
                }
                Ok(())
            })?;
        } else {
            // Oldest first, so time slots follow the feed's order.
            for item in to_post.iter().rev() {
                match self.post_item(&feed, &channel_ids, item).await {
                    Ok((made, note)) => {
                        posts.extend(made);
                        notes.extend(note);
                    }
                    Err(e) => {
                        tracing::warn!("feed {}: item {}: {e}", feed.id, item.key());
                        notes.push(format!("“{}” could not be saved: {e}", item.title));
                    }
                }
            }
        }
        self.db(|c| {
            for item in &skipped {
                mark_seen(c, &feed.id, item, None, &now_s)?;
            }
            Ok(())
        })?;
        if !skipped.is_empty() {
            notes.push(format!(
                "{} more new item{} skipped: Posta makes at most {MAX_FEED_POSTS_PER_RUN} posts from a feed at a time.",
                skipped.len(),
                if skipped.len() == 1 { " was" } else { "s were" }
            ));
        }
        let posted = posts.len();
        let note = (!notes.is_empty()).then(|| notes.join(" "));
        let current: HashSet<String> = keys;
        let forget_before = ts(now - Duration::days(FORGET_AFTER_DAYS));
        self.db(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "UPDATE feeds SET title = CASE WHEN ?2 <> '' THEN ?2 ELSE title END, etag = ?3, \
                 last_modified = ?4, checked_at = ?5, next_check_at = ?6, failures = 0, \
                 last_error = ?7, note = CASE WHEN ?9 > 0 THEN ?8 ELSE note END, \
                 posted_count = posted_count + ?10, \
                 last_posted_at = CASE WHEN ?10 > 0 THEN ?5 ELSE last_posted_at END \
                 WHERE id = ?1",
                params![
                    feed.id,
                    parsed.title,
                    etag,
                    last_modified,
                    now_s,
                    next_ok,
                    last_error,
                    note,
                    new_items as i64,
                    posted as i64
                ],
            )?;
            // Forget old items the feed no longer lists.
            let old: Vec<String> = {
                let mut st = tx.prepare(
                    "SELECT item_key FROM feed_items WHERE feed_id = ?1 AND seen_at < ?2",
                )?;
                let rows = st.query_map(params![feed.id, forget_before], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for k in old.iter().filter(|k| !current.contains(*k)) {
                tx.execute(
                    "DELETE FROM feed_items WHERE feed_id = ?1 AND item_key = ?2",
                    params![feed.id, k],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        Ok(FeedCheck {
            feed: self.get_feed(&feed.id).await?,
            not_modified: false,
            new_items,
            posts,
            skipped: skipped.len(),
        })
    }

    /// Makes the posts of one item and remembers the item, in one
    /// transaction. Nothing is made when the item was taken meanwhile (by
    /// another process). Returns the root posts and a note.
    async fn post_item(
        &self,
        feed: &Feed,
        channel_ids: &[String],
        item: &FeedItem,
    ) -> Result<(Vec<crate::Post>, Option<String>)> {
        let mut new = NewPost {
            channel_ids: channel_ids.to_vec(),
            content: render_template(&feed.template, item),
            mode: PostMode::Draft,
            ..Default::default()
        };
        let (status, at, plans, error) = match feed.mode {
            FeedMode::Draft => {
                let plans = self.plan_posts(&new, PostStatus::Draft, None).await?;
                (PostStatus::Draft, None, plans, None)
            }
            FeedMode::NextSlot => {
                let at = self.next_free_slot(channel_ids).await?;
                new.mode = PostMode::Schedule;
                new.publish_at = Some(at);
                match self.plan_posts(&new, PostStatus::Scheduled, Some(at)).await {
                    Ok(p) => (PostStatus::Scheduled, Some(at), p, None),
                    Err(e) => {
                        new.mode = PostMode::Draft;
                        let plans = self.plan_posts(&new, PostStatus::Draft, Some(at)).await?;
                        (PostStatus::Draft, Some(at), plans, Some(e.to_string()))
                    }
                }
            }
        };
        let fid = feed.id.clone();
        let now = ts(self.now());
        let error_msg = error
            .as_ref()
            .map(|e| crate::messages::Msg::FeedSavedAsDraft { detail: e.into() }.to_string());
        let done = self.insert_planned(&new, status, at, &plans, |tx, group| {
            if !mark_seen(tx, &fid, item, Some(group), &now)? {
                return Ok(false);
            }
            if let Some(m) = &error_msg {
                tx.execute(
                    "UPDATE posts SET error = ?2 WHERE group_id = ?1",
                    params![group, m],
                )?;
            }
            Ok(true)
        })?;
        let Some((_, ids)) = done else {
            return Ok((vec![], None));
        };
        self.changed();
        self.inner.notify.notify_one();
        let mut posts = Vec::new();
        for id in ids {
            let p = self.get_post(&id).await?;
            if p.parent_id.is_none() {
                posts.push(p);
            }
        }
        let note = error.map(|e| {
            crate::messages::Msg::FeedItemSavedAsDraft {
                title: item.title.clone(),
                detail: e.into(),
            }
            .to_string()
        });
        Ok((posts, note))
    }

    /// Items remembered for a feed (tests and diagnostics).
    pub async fn feed_item_count(&self, id: &str) -> Result<usize> {
        self.db(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM feed_items WHERE feed_id = ?1",
                params![id],
                |r| r.get::<_, i64>(0),
            )? as usize)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_fill_placeholders() {
        let item = FeedItem {
            title: "Hello".into(),
            link: "https://x.example/1".into(),
            summary: "Short".into(),
            ..Default::default()
        };
        assert_eq!(
            render_template(DEFAULT_FEED_TEMPLATE, &item),
            "Hello\n\nhttps://x.example/1"
        );
        assert_eq!(
            render_template("{summary} {link}", &item),
            "Short https://x.example/1"
        );
        assert_eq!(render_template("   ", &item), "https://x.example/1");
    }

    /// Review finding: feed text with tags became markup in the stored
    /// post, and text put in for one placeholder was scanned again for the
    /// next (a title holding `{summary}` pulled the summary in).
    #[test]
    fn feed_text_is_never_markup_and_filled_once() {
        let item = FeedItem {
            title: r#"<img src=x onerror=alert(1)> <span data-mention-id="42" data-mention-platform="x">@victim</span> {link} {summary}"#.into(),
            link: "javascript:alert(3)".into(),
            summary: "Short & sweet".into(),
            ..Default::default()
        };
        let out = render_template("{title}\n\n{link}", &item);
        assert_eq!(
            out,
            "<p>&lt;img src=x onerror=alert(1)&gt; &lt;span data-mention-id=&quot;42&quot; \
             data-mention-platform=&quot;x&quot;&gt;@victim&lt;/span&gt; {link} {summary}</p>"
        );
        // Shown and sent as the text it is.
        assert!(posta_text::to_plain(&out, None).contains("<img src=x onerror=alert(1)>"));
        // A link that is not a web address is left out.
        assert_eq!(render_template("{link}", &item), "");
        let item = FeedItem {
            title: "{summary}".into(),
            summary: "S".into(),
            link: "https://x.example/1".into(),
            ..Default::default()
        };
        assert_eq!(
            render_template("{title} {link}", &item),
            "{summary} https://x.example/1"
        );
    }

    /// Honest use: an ordinary item renders exactly as before.
    #[test]
    fn ordinary_items_render_as_plain_text() {
        let item = FeedItem {
            title: "Rust & you: 5 > 4".into(),
            link: "https://x.example/1".into(),
            summary: "A short note".into(),
            ..Default::default()
        };
        assert_eq!(
            render_template("{title}\n\n{link}\n{summary}", &item),
            "Rust & you: 5 > 4\n\nhttps://x.example/1\nA short note"
        );
        assert_eq!(
            render_template("{nope} {title}", &item),
            "{nope} Rust & you: 5 > 4"
        );
    }

    #[tokio::test]
    async fn a_slow_feed_document_is_given_up() {
        let doc = format!(
            "<rss><channel><title>t</title>{}</channel></rss>",
            "<item><title>x</title></item>".repeat(50_000)
        );
        let err = parse_with_limit(doc.clone().into_bytes(), std::time::Duration::ZERO)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("took longer"), "{err}");
        let ok = parse_with_limit(doc.into_bytes(), FEED_PARSE_LIMIT)
            .await
            .unwrap();
        assert_eq!(ok.items.len(), feed_parse::MAX_ITEMS);
    }

    #[test]
    fn failures_wait_longer_up_to_a_day() {
        assert_eq!(backoff(60, 1), Duration::minutes(120));
        assert_eq!(backoff(60, 2), Duration::minutes(240));
        assert_eq!(backoff(60, 30), Duration::minutes(24 * 60));
    }
}
