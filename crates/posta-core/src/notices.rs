//! Notifications (Additions 0.12, see `docs/CONTRACT.md`): what happened
//! that the person should hear about, for desktop notifications and email.
//!
//! The events come from what the scheduler already records:
//!
//! - the attempt log (`jobs`): a post published, failed, or needing a look
//!   because Posta can't tell whether it went out (`needs_review`);
//! - late posts (`late_posts`): due while Posta was not running, waiting
//!   for the person to send or skip them;
//! - channels marked `needsReconnect`.
//!
//! [`Posta::collect_notice_events`] returns each event once: it keeps a
//! cursor in the settings table (the attempt rows seen, the late posts and
//! channels already reported), so restarts and repeated calls never report
//! an event twice. The very first call only records where things stand.
//! [`group_notices`] then turns a batch of events into at most one
//! notification per kind, so a burst of posts going out at once is one
//! "5 posts published" rather than five.

use std::collections::{BTreeSet, HashSet};

use chrono::{DateTime, Duration, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::db;
use crate::messages::Msg;
use crate::types::{Channel, Post};
use crate::{Posta, Result};

/// Setting key of the notification cursor.
pub const NOTICES_STATE_KEY: &str = "notices_state";
/// Setting key of the notification choices.
pub const NOTIFICATION_SETTINGS_KEY: &str = "notification_settings";

/// Events older than this when first seen (Posta was closed for a long
/// time, or another program sent the post) are not reported.
pub const STALE_AFTER_HOURS: i64 = 24;

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// A post could not be sent.
    Failed,
    /// A post is late and waits for a decision, or Posta can't tell whether
    /// it went out.
    Attention,
    /// A channel's sign-in expired.
    Reconnect,
    /// A post went out.
    Published,
}

impl NoticeKind {
    pub const ALL: [NoticeKind; 4] = [
        NoticeKind::Failed,
        NoticeKind::Attention,
        NoticeKind::Reconnect,
        NoticeKind::Published,
    ];
}

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeEvent {
    pub kind: NoticeKind,
    /// The post (its first post for a thread), when it is about one.
    pub post_id: Option<String>,
    pub channel_id: Option<String>,
    /// The channel's name as shown in Posta.
    pub channel_name: String,
    /// The platform's name (X, LinkedIn ...).
    pub platform: String,
    /// The start of the post's text, plain.
    pub preview: String,
    /// Why, in a sentence (the platform's error, or what to do).
    pub detail: Option<String>,
    pub at: DateTime<Utc>,
}

/// Which kinds to tell the person about, for one way of telling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoticeKinds {
    pub published: bool,
    pub failed: bool,
    pub attention: bool,
    pub reconnect: bool,
}

impl NoticeKinds {
    pub fn wants(&self, kind: NoticeKind) -> bool {
        match kind {
            NoticeKind::Published => self.published,
            NoticeKind::Failed => self.failed,
            NoticeKind::Attention => self.attention,
            NoticeKind::Reconnect => self.reconnect,
        }
    }

    pub fn any(&self) -> bool {
        NoticeKind::ALL.iter().any(|k| self.wants(*k))
    }
}

/// The notification choices. Everything is off until the person turns it
/// on (the desktop asks for permission the first time).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationSettings {
    pub desktop: NoticeKinds,
    pub email: NoticeKinds,
}

/// A notification to show or send: one per kind per batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
    /// What a click opens: the post when the notice is about one post.
    pub post_id: Option<String>,
    /// The channel, for a single reconnect notice.
    pub channel_id: Option<String>,
    /// How many events it stands for.
    pub count: usize,
}

const MAX_NAMES: usize = 3;
const MAX_PREVIEW: usize = 60;
const MAX_DETAIL: usize = 160;

fn shorten(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// "X, Bluesky and 2 more": distinct names in order.
fn name_list(names: &[&str]) -> String {
    let mut seen = HashSet::new();
    let names: Vec<&str> = names.iter().copied().filter(|n| seen.insert(*n)).collect();
    match names.len() {
        0 => String::new(),
        1 => names[0].to_string(),
        n if n <= MAX_NAMES => Msg::NamesAnd {
            first: names[..n - 1].join(", "),
            last: names[n - 1].to_string(),
        }
        .to_string(),
        n => Msg::NamesMore {
            names: names[..MAX_NAMES].join(", "),
            count: n - MAX_NAMES,
        }
        .to_string(),
    }
}

/// Turns events into notifications for the kinds turned on: one per kind,
/// failures first. Repeated events (same kind and post or channel) count
/// once. A kind with one event names the post and opens it; several are
/// grouped ("3 posts published") and open the calendar.
pub fn group_notices(events: &[NoticeEvent], kinds: &NoticeKinds) -> Vec<Notice> {
    let mut out = Vec::new();
    for kind in NoticeKind::ALL {
        if !kinds.wants(kind) {
            continue;
        }
        let mut seen = HashSet::new();
        let list: Vec<&NoticeEvent> = events
            .iter()
            .filter(|e| e.kind == kind)
            .filter(|e| seen.insert((e.post_id.clone(), e.channel_id.clone())))
            .collect();
        if list.is_empty() {
            continue;
        }
        let n = list.len();
        let names: Vec<&str> = list.iter().map(|e| e.channel_name.as_str()).collect();
        let one = list[0];
        let quoted = |e: &NoticeEvent| {
            if e.preview.is_empty() {
                String::new()
            } else {
                shorten(&e.preview, MAX_PREVIEW)
            }
        };
        let (title, body) = match (kind, n) {
            (NoticeKind::Published, 1) => (
                Msg::NoticePublished {
                    channel: one.channel_name.clone(),
                }
                .to_string(),
                match quoted(one) {
                    q if q.is_empty() => Msg::NoticeLive {
                        platform: one.platform.clone(),
                    },
                    preview => Msg::NoticeLiveQuote {
                        platform: one.platform.clone(),
                        preview,
                    },
                }
                .to_string(),
            ),
            (NoticeKind::Published, _) => (
                Msg::NoticePublishedMany { count: n }.to_string(),
                Msg::NoticePublishedManyBody {
                    names: name_list(&names).into(),
                }
                .to_string(),
            ),
            (NoticeKind::Failed, 1) => (
                Msg::NoticeFailed {
                    channel: one.channel_name.clone(),
                }
                .to_string(),
                one.detail
                    .as_deref()
                    .map(|d| shorten(d, MAX_DETAIL))
                    .unwrap_or_else(|| Msg::NoticeFailedOpen.to_string()),
            ),
            (NoticeKind::Failed, _) => (
                Msg::NoticeFailedMany { count: n }.to_string(),
                Msg::NoticeFailedManyBody {
                    names: name_list(&names).into(),
                }
                .to_string(),
            ),
            (NoticeKind::Attention, 1) => (
                Msg::NoticeAttention {
                    channel: one.channel_name.clone(),
                }
                .to_string(),
                one.detail
                    .as_deref()
                    .map(|d| shorten(d, MAX_DETAIL))
                    .unwrap_or_else(|| Msg::NoticeAttentionOpen.to_string()),
            ),
            (NoticeKind::Attention, _) => (
                Msg::NoticeAttentionMany { count: n }.to_string(),
                Msg::NoticeAttentionManyBody {
                    names: name_list(&names).into(),
                }
                .to_string(),
            ),
            (NoticeKind::Reconnect, 1) => (
                Msg::NoticeReconnect {
                    channel: one.channel_name.clone(),
                }
                .to_string(),
                Msg::NoticeReconnectBody {
                    platform: one.platform.clone(),
                }
                .to_string(),
            ),
            (NoticeKind::Reconnect, _) => (
                Msg::NoticeReconnectMany { count: n }.to_string(),
                Msg::NoticeReconnectManyBody {
                    names: name_list(&names).into(),
                }
                .to_string(),
            ),
        };
        out.push(Notice {
            kind,
            title,
            body,
            post_id: if n == 1 { one.post_id.clone() } else { None },
            channel_id: if n == 1 { one.channel_id.clone() } else { None },
            count: n,
        });
    }
    out
}

/// Where the reporting stands, kept in the settings table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    /// Every attempt row up to this id has been looked at.
    cursor: i64,
    /// Finished attempt rows above `cursor` already reported.
    #[serde(default)]
    done: BTreeSet<i64>,
    /// Late posts already reported (still late).
    #[serde(default)]
    late: BTreeSet<String>,
    /// Channels already reported as needing a reconnect (still so).
    #[serde(default)]
    reconnect: BTreeSet<String>,
}

/// One `collect_notice_events` at a time (it reads and moves the cursor).
static COLLECT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct JobRow {
    id: i64,
    post_id: String,
    outcome: Option<String>,
    message: Option<String>,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

impl Posta {
    /// The notification choices.
    pub fn notification_settings(&self) -> Result<NotificationSettings> {
        Ok(self
            .db(|c| db::get_setting(c, NOTIFICATION_SETTINGS_KEY))?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub fn set_notification_settings(
        &self,
        s: NotificationSettings,
    ) -> Result<NotificationSettings> {
        let json = serde_json::to_string(&s)?;
        self.db(|c| db::set_setting(c, NOTIFICATION_SETTINGS_KEY, &json))?;
        self.changed();
        Ok(s)
    }

    /// The events since the last call, each reported once (see the module
    /// documentation). The first call ever records the current state and
    /// returns nothing.
    pub async fn collect_notice_events(&self) -> Result<Vec<NoticeEvent>> {
        let _one = COLLECT.lock().await;
        let now = self.now();
        let stale = now - Duration::hours(STALE_AFTER_HOURS);
        let saved: Option<State> = self
            .db(|c| db::get_setting(c, NOTICES_STATE_KEY))?
            .and_then(|s| serde_json::from_str(&s).ok());

        let late_posts = self.late_posts().await?;
        let late_now: BTreeSet<String> = late_posts.iter().map(|p| p.id.clone()).collect();
        let reconnect_now: Vec<Channel> = self
            .channels()
            .await?
            .into_iter()
            .filter(|c| c.needs_reconnect)
            .collect();
        let reconnect_ids: BTreeSet<String> = reconnect_now.iter().map(|c| c.id.clone()).collect();

        let Some(mut state) = saved else {
            let cursor: i64 = self.db(|c| {
                Ok(c.query_row("SELECT COALESCE(MAX(id), 0) FROM jobs", [], |r| r.get(0))?)
            })?;
            self.save_notice_state(&State {
                cursor,
                done: BTreeSet::new(),
                late: late_now,
                reconnect: reconnect_ids,
            })?;
            return Ok(Vec::new());
        };
        let before = state.clone();
        let mut events = Vec::new();

        // The attempt log.
        let rows: Vec<JobRow> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id, post_id, outcome, message, started_at, finished_at FROM jobs \
                 WHERE id > ?1 ORDER BY id",
            )?;
            let rows = st.query_map(params![state.cursor], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (id, post_id, outcome, message, started, finished) = row?;
                out.push(JobRow {
                    id,
                    post_id,
                    outcome,
                    message,
                    started_at: parse_time(&started).unwrap_or(now),
                    finished_at: finished.as_deref().and_then(parse_time),
                });
            }
            Ok(out)
        })?;
        for j in &rows {
            let Some(finished) = j.finished_at else {
                continue;
            };
            if !state.done.insert(j.id) || finished < stale {
                continue;
            }
            let kind = match j.outcome.as_deref() {
                Some("published") => NoticeKind::Published,
                Some("failed") | Some("disconnected") => NoticeKind::Failed,
                Some("needs_review") => NoticeKind::Attention,
                _ => continue,
            };
            let Ok(post) = self.get_post(&j.post_id).await else {
                continue; // deleted since
            };
            // A thread is one post: its replies going out are not news.
            if kind == NoticeKind::Published && post.parent_id.is_some() {
                continue;
            }
            let detail = match kind {
                NoticeKind::Attention => Some(
                    "Posta can’t tell whether it went out. Check the platform, then mark it as sent or try again."
                        .to_string(),
                ),
                _ => j.message.clone(),
            };
            events.push(self.event_for(kind, &post, detail, finished).await);
        }
        // Move the cursor over the rows that are done (or stuck for a day).
        for j in &rows {
            if state.done.contains(&j.id) || (j.finished_at.is_none() && j.started_at < stale) {
                state.cursor = j.id;
            } else {
                break;
            }
        }
        let cursor = state.cursor;
        state.done.retain(|id| *id > cursor);

        // Late posts not reported yet.
        for p in &late_posts {
            if state.late.contains(&p.id) {
                continue;
            }
            let detail = Some(
                "It was due while Posta wasn’t running. Open it to send it now or keep it as a draft."
                    .to_string(),
            );
            let at = p.publish_at.unwrap_or(now);
            events.push(self.event_for(NoticeKind::Attention, p, detail, at).await);
        }
        state.late = late_now;

        // Channels that need reconnecting, newly.
        for c in &reconnect_now {
            if state.reconnect.contains(&c.id) {
                continue;
            }
            events.push(NoticeEvent {
                kind: NoticeKind::Reconnect,
                post_id: None,
                channel_id: Some(c.id.clone()),
                channel_name: c.name.clone(),
                platform: self.platform_name(&c.provider),
                preview: String::new(),
                detail: None,
                at: now,
            });
        }
        state.reconnect = reconnect_ids;

        if state != before {
            self.save_notice_state(&state)?;
        }
        Ok(events)
    }

    fn save_notice_state(&self, s: &State) -> Result<()> {
        let json = serde_json::to_string(s)?;
        self.db(|c| db::set_setting(c, NOTICES_STATE_KEY, &json))
    }

    fn platform_name(&self, provider: &str) -> String {
        self.inner
            .registry
            .get(provider)
            .map(|p| crate::providers::describe(p.as_ref()).name)
            .unwrap_or_else(|| provider.to_string())
    }

    async fn event_for(
        &self,
        kind: NoticeKind,
        post: &Post,
        detail: Option<String>,
        at: DateTime<Utc>,
    ) -> NoticeEvent {
        // A reply that failed: open its thread's first post.
        let root = match &post.parent_id {
            Some(_) => self
                .post_family(&post.id)
                .await
                .ok()
                .and_then(|f| f.thread.first().map(|p| p.id.clone())),
            None => None,
        };
        let (channel_name, platform) = match self.get_channel(&post.channel_id).await {
            Ok(c) => (c.name, self.platform_name(&c.provider)),
            Err(_) => ("a channel".into(), "the platform".into()),
        };
        NoticeEvent {
            kind,
            post_id: Some(root.unwrap_or_else(|| post.id.clone())),
            channel_id: Some(post.channel_id.clone()),
            channel_name,
            platform,
            preview: shorten(&posta_text::to_preview_text(&post.content), MAX_PREVIEW),
            detail,
            at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: NoticeKind, post: &str, channel: &str) -> NoticeEvent {
        NoticeEvent {
            kind,
            post_id: Some(post.into()),
            channel_id: Some(format!("c-{channel}")),
            channel_name: channel.into(),
            platform: "X".into(),
            preview: "Hello there".into(),
            detail: Some("The platform said no".into()),
            at: Utc::now(),
        }
    }

    const ALL: NoticeKinds = NoticeKinds {
        published: true,
        failed: true,
        attention: true,
        reconnect: true,
    };

    #[test]
    fn one_event_names_the_post() {
        let n = group_notices(&[ev(NoticeKind::Published, "p1", "Shop")], &ALL);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].title, "Posted to Shop");
        assert_eq!(n[0].body, "Your post is live on X: “Hello there”");
        assert_eq!(n[0].post_id.as_deref(), Some("p1"));
        assert_eq!(n[0].count, 1);
    }

    #[test]
    fn many_at_once_are_one_notice() {
        let evs: Vec<_> = (0..5)
            .map(|i| ev(NoticeKind::Published, &format!("p{i}"), &format!("Ch{i}")))
            .collect();
        let n = group_notices(&evs, &ALL);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].title, "5 posts published");
        assert_eq!(n[0].body, "Posted to Ch0, Ch1, Ch2 and 2 more.");
        assert_eq!(n[0].post_id, None, "a group opens the calendar");
        assert_eq!(n[0].count, 5);
    }

    #[test]
    fn the_same_event_twice_counts_once() {
        let e = ev(NoticeKind::Failed, "p1", "Shop");
        let n = group_notices(&[e.clone(), e], &ALL);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].count, 1);
        assert_eq!(n[0].body, "The platform said no");
    }

    #[test]
    fn kinds_turned_off_are_left_out_and_failures_come_first() {
        let evs = vec![
            ev(NoticeKind::Published, "p1", "A"),
            ev(NoticeKind::Attention, "p2", "B"),
            ev(NoticeKind::Failed, "p3", "C"),
            NoticeEvent {
                kind: NoticeKind::Reconnect,
                post_id: None,
                ..ev(NoticeKind::Reconnect, "", "D")
            },
        ];
        let n = group_notices(&evs, &ALL);
        let kinds: Vec<_> = n.iter().map(|x| x.kind).collect();
        assert_eq!(
            kinds,
            vec![
                NoticeKind::Failed,
                NoticeKind::Attention,
                NoticeKind::Reconnect,
                NoticeKind::Published
            ]
        );
        let only_failed = NoticeKinds {
            failed: true,
            ..Default::default()
        };
        let n = group_notices(&evs, &only_failed);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].kind, NoticeKind::Failed);
        assert!(group_notices(&evs, &NoticeKinds::default()).is_empty());
    }

    #[test]
    fn grouped_texts_read_plainly() {
        let n = group_notices(
            &[
                ev(NoticeKind::Reconnect, "", "Shop"),
                ev(NoticeKind::Reconnect, "", "Blog"),
            ]
            .map(|mut e| {
                e.post_id = None;
                e
            }),
            &ALL,
        );
        assert_eq!(n[0].title, "2 channels need reconnecting");
        let n = group_notices(
            &[
                ev(NoticeKind::Attention, "p1", "Shop"),
                ev(NoticeKind::Attention, "p2", "Shop"),
            ],
            &ALL,
        );
        assert_eq!(n[0].title, "2 posts need you");
        assert_eq!(
            n[0].body,
            "To Shop. Open Posta to send them or keep them as drafts."
        );
    }

    #[test]
    fn long_text_is_shortened() {
        assert_eq!(shorten("a  b\n c", 10), "a b c");
        assert_eq!(shorten(&"x".repeat(100), 10), format!("{}…", "x".repeat(9)));
    }

    #[test]
    fn settings_default_to_off_and_read_old_json() {
        let s: NotificationSettings =
            serde_json::from_str(r#"{"desktop":{"failed":true}}"#).unwrap();
        assert!(s.desktop.failed && !s.desktop.published && !s.email.any());
        assert!(!NotificationSettings::default().desktop.any());
    }
}
