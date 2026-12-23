//! What an assistant (the MCP server) or a script (the local HTTP API) must
//! confirm, and the one-time tokens that carry the confirmation.
//!
//! **The rule**, applied in one place ([`for_new_post`], [`for_post_edit`],
//! [`for_delete`], [`for_rule`]): a call needs confirming when it
//!
//! - causes or changes something that will be sent within the next
//!   [`SOON_MINUTES`] minutes (publishing now, a time that is close or past,
//!   editing or cancelling a post that is about to go out),
//! - schedules again a post that is `failed`, `needs_review` or late,
//! - deletes something (a post, replies of a thread, a recurring post), or
//! - creates or changes a rule that sends by itself (a recurring post, a
//!   plug),
//! - marks a post as published by connecting it to a post already on the
//!   platform ([`for_link`]), or changes the text of a live post
//!   ([`for_live_edit`]), or
//! - reads from a platform that bills every read ([`for_paid_read`]).
//!
//! **The token.** Such a call is refused with a `confirmationToken`: random,
//! bound to the exact action and arguments, valid [`TOKEN_TTL`] and once.
//! The same call made again with the token goes through. This cannot prove
//! that a person agreed: whoever holds the token can send it. It forces a
//! second, deliberate call after the effect was spelled out, so the
//! assistant has to show it to the user, and it makes the action visible.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::types::{Post, PostMode, PostStatus};

/// A post going out within this many minutes counts as "soon".
pub const SOON_MINUTES: i64 = 15;
/// How long a confirmation token works.
pub const TOKEN_TTL: Duration = Duration::from_secs(5 * 60);
/// Argument names left out when binding a token to a call.
pub const TOKEN_FIELDS: &[&str] = &["confirm", "confirmationToken"];

/// Tokens handed out and not used yet.
pub struct Confirmations {
    pending: Mutex<HashMap<String, Pending>>,
    ttl: Duration,
}

struct Pending {
    digest: [u8; 32],
    expires: Instant,
}

impl Default for Confirmations {
    fn default() -> Self {
        Self::with_ttl(TOKEN_TTL)
    }
}

impl Confirmations {
    /// Tokens that work for `ttl` (tests use a short one).
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            ttl,
        }
    }

    /// A new token for `action` with exactly these arguments.
    pub fn issue(&self, action: &str, args: &Value) -> String {
        let token = format!(
            "ct_{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let now = Instant::now();
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, p| p.expires > now);
        map.insert(
            token.clone(),
            Pending {
                digest: digest(action, args),
                expires: now + self.ttl,
            },
        );
        token
    }

    /// Uses `token` for `action` with these arguments: true once, if it was
    /// issued for exactly them and has not expired. A token given for other
    /// arguments stays usable for its own.
    pub fn redeem(&self, token: &str, action: &str, args: &Value) -> bool {
        let now = Instant::now();
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, p| p.expires > now);
        match map.get(token) {
            Some(p) if p.digest == digest(action, args) => {
                map.remove(token);
                true
            }
            _ => false,
        }
    }
}

/// SHA-256 of the action and the arguments as canonical JSON (keys sorted,
/// the token fields left out at the top level).
pub fn digest(action: &str, args: &Value) -> [u8; 32] {
    let mut args = args.clone();
    if let Value::Object(m) = &mut args {
        for f in TOKEN_FIELDS {
            m.remove(*f);
        }
    }
    let mut text = String::new();
    canonical(&args, &mut text);
    let mut h = Sha256::new();
    h.update(action.as_bytes());
    h.update([0u8]);
    h.update(text.as_bytes());
    h.finalize().into()
}

fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push(':');
                canonical(&m[*k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn soon(now: DateTime<Utc>, at: DateTime<Utc>) -> bool {
    at <= now + chrono::Duration::minutes(SOON_MINUTES)
}

fn when(now: DateTime<Utc>, at: DateTime<Utc>) -> String {
    if at <= now {
        format!(
            "its time ({}) has passed, so it goes out right away",
            at.format("%Y-%m-%d %H:%M UTC")
        )
    } else {
        format!(
            "it goes out at {}, within {SOON_MINUTES} minutes",
            at.format("%Y-%m-%d %H:%M UTC")
        )
    }
}

/// A new post: publishing now, a time within [`SOON_MINUTES`] or past, or
/// a repeat (`repeats`: the rule in words).
pub fn for_new_post(
    now: DateTime<Utc>,
    mode: PostMode,
    publish_at: Option<DateTime<Utc>>,
    repeats: Option<&str>,
) -> Option<String> {
    let mut why = Vec::new();
    match mode {
        PostMode::Now => why.push("it publishes to the real account right away".to_string()),
        PostMode::Schedule => {
            if let Some(at) = publish_at.filter(|at| soon(now, *at)) {
                why.push(when(now, at));
            }
        }
        PostMode::Draft => {}
    }
    if let Some(rule) = repeats {
        why.push(format!(
            "it makes a recurring post that Posta sends by itself ({rule})"
        ));
    }
    (!why.is_empty()).then(|| why.join("; "))
}

/// What a change to a post does, as far as the rule is concerned.
#[derive(Debug, Clone, Default)]
pub struct PostEdit {
    /// The status after the change.
    pub status_after: Option<PostStatus>,
    /// The publish time after the change.
    pub publish_at_after: Option<DateTime<Utc>>,
    /// Whether the call changes anything at all.
    pub changes_anything: bool,
    /// Replies of the thread the change deletes.
    pub deletes_replies: usize,
}

/// A change to an existing post. `late`: the post is waiting for the user
/// because its time passed while no scheduler ran.
pub fn for_post_edit(
    now: DateTime<Utc>,
    before: &Post,
    late: bool,
    edit: &PostEdit,
) -> Option<String> {
    if !edit.changes_anything {
        return None;
    }
    let after = edit.status_after.unwrap_or(before.status);
    let mut why = Vec::new();
    if late {
        why.push(
            "this post is late (its time passed while Posta was not running): changing it decides whether and when it goes out"
                .to_string(),
        );
    } else if matches!(before.status, PostStatus::Failed | PostStatus::NeedsReview)
        && after == PostStatus::Scheduled
    {
        why.push(format!(
            "this post is {}; scheduling it sends it again",
            before.status.as_str()
        ));
    }
    if !late
        && before.status == PostStatus::Scheduled
        && let Some(at) = before.publish_at.filter(|at| soon(now, *at))
    {
        why.push(format!(
            "this post is about to go out ({}), and this changes it",
            at.format("%Y-%m-%d %H:%M UTC")
        ));
    } else if after == PostStatus::Scheduled
        && let Some(at) = edit.publish_at_after.filter(|at| soon(now, *at))
    {
        why.push(format!("after this change {}", when(now, at)));
    }
    if edit.deletes_replies > 0 {
        why.push(format!(
            "it deletes {} of the thread",
            if edit.deletes_replies == 1 {
                "a reply".to_string()
            } else {
                format!("{} replies", edit.deletes_replies)
            }
        ));
    }
    (!why.is_empty()).then(|| why.join("; "))
}

/// Which platform, if any, already holds a scheduled post until its time
/// (`Posta::held_by`), with its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldBy {
    Nobody,
    /// Deleting the post deletes it on the platform too.
    PlatformCancels(String),
    /// The platform publishes it whatever happens here.
    PlatformKeeps(String),
}

/// Deleting a post: always confirmed. Says what deleting it does.
pub fn for_delete(post: &Post, held: &HeldBy) -> String {
    match held {
        HeldBy::Nobody => {}
        HeldBy::PlatformCancels(platform) => {
            return format!(
                "it deletes a scheduled post here and on {platform}, which is then not sent"
            );
        }
        HeldBy::PlatformKeeps(platform) => {
            return format!(
                "it deletes Posta's record of a post {platform} already holds; {platform} still \
                 publishes it at its time, unless you delete it there"
            );
        }
    }
    match post.status {
        PostStatus::Published => {
            "it deletes Posta's record of a published post (the post stays live on the platform)"
                .into()
        }
        PostStatus::Scheduled => "it deletes a scheduled post, which is then not sent".into(),
        PostStatus::Publishing if post.upload.is_some() => {
            "it stops the upload of a post and deletes it, so it is not sent".into()
        }
        PostStatus::Publishing => "it deletes a post that is being sent".into(),
        s => format!("it deletes this {} post for good", s.as_str()),
    }
}

/// Creating or changing a rule that sends by itself (`what`: the rule in
/// words), or stopping one (which deletes its unsent posts).
pub fn for_rule(what: &str) -> String {
    what.to_string()
}

/// Connecting a post to one already on the platform (`Posta::link_platform_post`):
/// always confirmed. Posta then counts the post as published and never
/// sends it; `url` is the platform post's address, `replies_follow` how
/// many scheduled replies of its thread then go out after their delays.
/// Addition (0.18).
pub fn for_link(post: &Post, platform: &str, url: &str, replies_follow: usize) -> String {
    let what = if url.is_empty() {
        format!("the {platform} post chosen")
    } else {
        format!("the {platform} post at {url}")
    };
    let mut why = format!(
        "it marks this {} post as published, as {what}, so Posta will not send it",
        post.status.as_str()
    );
    if replies_follow > 0 {
        why.push_str(&format!(
            "; the {} of its thread then go{} out after {} delay",
            if replies_follow == 1 {
                "scheduled reply".to_string()
            } else {
                format!("{replies_follow} scheduled replies")
            },
            if replies_follow == 1 { "es" } else { "" },
            if replies_follow == 1 { "its" } else { "their" },
        ));
    }
    why
}

/// Changing the text of a post that is already live (`Posta::edit_live_post`):
/// always confirmed, since everyone who can see the post sees the change.
/// Addition (0.18).
pub fn for_live_edit(platform: &str, url: &str) -> String {
    if url.is_empty() {
        format!(
            "it changes the text of a post that is live on {platform}, where everyone who can see it sees the change"
        )
    } else {
        format!(
            "it changes the text of the post live on {platform} at {url}, where everyone who can see it sees the change"
        )
    }
}

/// A read the person pays for (listing posts on X, which bills every read):
/// confirmed so it happens only when asked for. `note` is the platform's
/// cost note. Addition (0.18).
pub fn for_paid_read(note: &str) -> String {
    format!("it reads from a platform that charges for reads ({note})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tokens_are_bound_single_use_and_expire() {
        let c = Confirmations::default();
        let args = json!({ "id": "p1", "content": "hi", "settings": { "b": 1, "a": 2 } });
        let t = c.issue("update_post", &args);
        // Other arguments or another tool: refused, and the token stays.
        assert!(!c.redeem(&t, "update_post", &json!({ "id": "p2", "content": "hi" })));
        assert!(!c.redeem(&t, "delete_post", &args));
        // The same arguments in another order, with the token fields: once.
        let same = json!({ "settings": { "a": 2, "b": 1 }, "content": "hi", "id": "p1",
                           "confirm": true, "confirmationToken": t });
        assert!(c.redeem(&t, "update_post", &same));
        assert!(!c.redeem(&t, "update_post", &same));
        assert!(!c.redeem("ct_made_up", "update_post", &args));

        let short = Confirmations::with_ttl(Duration::from_millis(1));
        let t = short.issue("delete_post", &args);
        std::thread::sleep(Duration::from_millis(5));
        assert!(!short.redeem(&t, "delete_post", &args));
        assert_ne!(c.issue("x", &args), c.issue("x", &args));
    }

    fn post(status: PostStatus, at: Option<DateTime<Utc>>) -> Post {
        Post {
            id: "p".into(),
            group_id: "g".into(),
            channel_id: "c".into(),
            parent_id: None,
            content: "hi".into(),
            media: vec![],
            settings: json!({}),
            status,
            publish_at: at,
            published_at: None,
            release_url: None,
            error: None,
            error_coded: None,
            send_from: crate::types::SendFrom::ThisComputer,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            delay_minutes: 0,
            series_id: None,
            source_post_id: None,
            source_kind: None,
            tags: vec![],
            relay_state: None,
            relay_note: None,
            upload: None,
            note: None,
            note_coded: None,
        }
    }

    #[test]
    fn delete_wording_per_holder() {
        let youtube = || "YouTube".to_string();
        let p = post(PostStatus::Scheduled, Some(Utc::now()));
        assert_eq!(
            for_delete(&p, &HeldBy::Nobody),
            "it deletes a scheduled post, which is then not sent"
        );
        assert_eq!(
            for_delete(&p, &HeldBy::PlatformCancels(youtube())),
            "it deletes a scheduled post here and on YouTube, which is then not sent"
        );
        assert_eq!(
            for_delete(&p, &HeldBy::PlatformKeeps("Facebook".into())),
            "it deletes Posta's record of a post Facebook already holds; Facebook still \
             publishes it at its time, unless you delete it there"
        );
        let mut p = post(PostStatus::Publishing, None);
        assert_eq!(
            for_delete(&p, &HeldBy::Nobody),
            "it deletes a post that is being sent"
        );
        p.upload = Some(crate::types::UploadView { sent: 1, total: 2 });
        assert_eq!(
            for_delete(&p, &HeldBy::Nobody),
            "it stops the upload of a post and deletes it, so it is not sent"
        );
    }

    #[test]
    fn the_rule() {
        let now = Utc::now();
        let min = chrono::Duration::minutes;
        // New posts.
        assert!(for_new_post(now, PostMode::Now, None, None).is_some());
        assert!(for_new_post(now, PostMode::Schedule, Some(now + min(14)), None).is_some());
        assert!(for_new_post(now, PostMode::Schedule, Some(now - min(1)), None).is_some());
        assert!(for_new_post(now, PostMode::Schedule, Some(now + min(16)), None).is_none());
        assert!(for_new_post(now, PostMode::Draft, None, None).is_none());
        assert!(
            for_new_post(now, PostMode::Schedule, Some(now + min(60)), Some("daily")).is_some()
        );

        let change = |status_after, at| PostEdit {
            status_after,
            publish_at_after: at,
            changes_anything: true,
            deletes_replies: 0,
        };
        // A post 61 seconds out: any change, drafting included.
        let soon = post(
            PostStatus::Scheduled,
            Some(now + chrono::Duration::seconds(61)),
        );
        assert!(for_post_edit(now, &soon, false, &change(None, soon.publish_at)).is_some());
        assert!(
            for_post_edit(
                now,
                &soon,
                false,
                &change(Some(PostStatus::Draft), soon.publish_at)
            )
            .is_some()
        );
        // A post far out: a text change is free, moving it close is not.
        let later = post(PostStatus::Scheduled, Some(now + min(120)));
        assert!(for_post_edit(now, &later, false, &change(None, later.publish_at)).is_none());
        assert!(for_post_edit(now, &later, false, &change(None, Some(now + min(5)))).is_some());
        // Failed and needs_review back to scheduled, even far out.
        for s in [PostStatus::Failed, PostStatus::NeedsReview] {
            let p = post(s, Some(now + min(120)));
            assert!(
                for_post_edit(
                    now,
                    &p,
                    false,
                    &change(Some(PostStatus::Scheduled), p.publish_at)
                )
                .is_some()
            );
            assert!(for_post_edit(now, &p, false, &change(None, p.publish_at)).is_none());
        }
        // Late posts: any change.
        let late = post(PostStatus::Scheduled, Some(now - min(60)));
        assert!(for_post_edit(now, &late, true, &change(None, Some(now + min(120)))).is_some());
        // Deleting replies.
        let draft = post(PostStatus::Draft, None);
        let mut e = change(None, None);
        assert!(for_post_edit(now, &draft, false, &e).is_none());
        e.deletes_replies = 2;
        assert!(
            for_post_edit(now, &draft, false, &e)
                .unwrap()
                .contains("2 replies")
        );
        // No change, no question.
        assert!(for_post_edit(now, &soon, false, &PostEdit::default()).is_none());
    }

    #[test]
    fn linking_live_edits_and_paid_reads_always_ask() {
        let p = post(PostStatus::NeedsReview, None);
        let why = for_link(&p, "Mastodon", "https://m.example/@me/1", 0);
        assert!(why.contains("needs_review"));
        assert!(why.contains("https://m.example/@me/1"));
        assert!(why.contains("will not send it"));
        assert!(
            for_link(&p, "Mastodon", "", 1)
                .contains("the scheduled reply of its thread then goes out")
        );
        assert!(for_link(&p, "Mastodon", "", 3).contains("3 scheduled replies"));
        assert!(
            for_live_edit("LinkedIn", "https://l.example/1").contains("everyone who can see it")
        );
        assert!(for_paid_read("one read").contains("one read"));
        // Bound to the action and the arguments like every other question.
        let c = Confirmations::default();
        let args = serde_json::json!({ "id": "p1", "remoteId": "r1" });
        let t = c.issue("link_platform_post", &args);
        assert!(!c.redeem(&t, "edit_live_post", &args));
        let t = c.issue("link_platform_post", &args);
        assert!(!c.redeem(
            &t,
            "link_platform_post",
            &serde_json::json!({ "id": "p1", "remoteId": "r2" })
        ));
        let t = c.issue("link_platform_post", &args);
        assert!(c.redeem(&t, "link_platform_post", &args));
    }
}
