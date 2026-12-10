//! Posts on the platform (addition 0.18): finding a post that went out,
//! connecting it, "it did not go out", live edits, and provisional ids,
//! through the facade with the mock provider (no network, mock clock).

mod common;

use common::*;
use posta_core::providers::mock::MockProvider;
use posta_core::providers::{Release, ReleaseCheck, RemotePost};
use posta_core::*;
use serde_json::{Value, json};

fn remote(id: &str, text: &str, at: chrono::DateTime<chrono::Utc>) -> RemotePost {
    RemotePost {
        id: id.into(),
        url: format!("https://mock.invalid/post/{id}"),
        text: text.into(),
        created_at: Some(at),
        media_thumb: Some(format!("https://mock.invalid/thumb/{id}.jpg")),
        meta: json!({ "uri": format!("at://{id}") }),
    }
}

/// A post sent once whose answer was unclear: `needs_review`.
async fn needs_review(e: &Env, text: &str) -> Post {
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, text, t0()).await;
    e.mock
        .fail_next(ProviderError::Unknown("HTTP 502 from the platform".into()));
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview);
    got
}

fn outcomes(log: &[(i64, String, Option<String>)]) -> Vec<&str> {
    log.iter().map(|(_, o, _)| o.as_str()).collect()
}

#[tokio::test]
async fn a_post_that_went_out_is_suggested_and_connected_without_sending() {
    let e = env();
    let p = needs_review(&e, "<p>Our launch is <strong>today</strong>!</p>").await;
    let sent = e.mock.attempts();
    let min = chrono::Duration::minutes;
    e.mock.set_platform_posts(vec![
        remote("r3", "Unrelated note", t0() + min(2)),
        remote("r2", "Our launch is today! https://t.co/abc", t0() + min(1)),
        // The same words, from before the attempt began: not this one.
        remote("r1", "Our launch is today!", t0() - min(60)),
    ]);

    let list = e
        .posta
        .platform_posts(&p.id, FindOptions::default())
        .await
        .unwrap();
    assert_eq!(list.status, PlatformPostsStatus::Ok);
    assert_eq!(list.posts.len(), 3);
    assert!(list.can_link);
    assert_eq!(list.suggestion.as_deref(), Some("r2"));
    let flags: Vec<(&str, bool)> = list
        .posts
        .iter()
        .map(|x| (x.post.id.as_str(), x.matches))
        .collect();
    assert_eq!(flags, [("r3", false), ("r2", true), ("r1", false)]);
    // Finding is not connecting: the post still waits for the person.
    assert_eq!(e.post(&p.id).await.status, PostStatus::NeedsReview);

    let linked = e.posta.link_platform_post(&p.id, "r2").await.unwrap();
    assert_eq!(linked.status, PostStatus::Published);
    assert_eq!(
        linked.release_url.as_deref(),
        Some("https://mock.invalid/post/r2")
    );
    assert!(linked.error.is_none());
    let log = e.posta.attempts(&p.id).await.unwrap();
    assert_eq!(outcomes(&log), ["needs_review", "linked"]);
    assert!(log[1].2.as_deref().unwrap().contains("Connected by hand"));
    // The listing was kept: connecting read nothing again, and sent nothing.
    assert_eq!(e.mock.listings(), 1);
    assert_eq!(e.mock.attempts(), sent);

    // Now connected, it is marked as such in a new listing, and not offered
    // as a match for another post.
    let again = e
        .posta
        .platform_posts(
            &p.id,
            FindOptions {
                refresh: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!again.can_link);
    assert_eq!(
        again.posts[1].linked_post_id.as_deref(),
        Some(p.id.as_str())
    );
}

#[tokio::test]
async fn two_lookalikes_give_no_suggestion_and_a_post_connected_elsewhere_is_refused() {
    let e = env();
    let p = needs_review(&e, "Same words twice").await;
    let min = chrono::Duration::minutes;
    e.mock.set_platform_posts(vec![
        remote("a", "Same words twice", t0() + min(1)),
        remote("b", "Same words twice", t0() + min(3)),
    ]);
    let list = e
        .posta
        .platform_posts(&p.id, FindOptions::default())
        .await
        .unwrap();
    assert!(list.suggestion.is_none());
    assert!(list.posts.iter().all(|x| x.matches));

    // Connect `a` to this post; another post can't take it too.
    e.posta.link_platform_post(&p.id, "a").await.unwrap();
    let ch = e.posta.channels().await.unwrap().remove(0);
    let draft = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Same words twice".into(),
            mode: PostMode::Draft,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    let err = e
        .posta
        .link_platform_post(&draft.id, "a")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("already connected"), "{err}");
    // A post that is not among the latest is refused.
    let err = e
        .posta
        .link_platform_post(&draft.id, "nope")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("can't find that post"), "{err}");
    // A draft published by hand can be connected.
    let d = e.posta.link_platform_post(&draft.id, "b").await.unwrap();
    assert_eq!(d.status, PostStatus::Published);
    // A published post with a final id can't be connected again.
    let err = e
        .posta
        .link_platform_post(&draft.id, "a")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("already published"), "{err}");
}

#[tokio::test]
async fn it_did_not_go_out_goes_back_to_draft_or_scheduled() {
    let e = env();
    let p = needs_review(&e, "Did it go?").await;
    let sent = e.mock.attempts();
    let d = e
        .posta
        .mark_not_published(&p.id, PostStatus::Draft, None)
        .await
        .unwrap();
    assert_eq!(d.status, PostStatus::Draft);
    assert!(d.error.is_none());
    let log = e.posta.attempts(&p.id).await.unwrap();
    assert_eq!(outcomes(&log), ["needs_review", "not_sent"]);
    // Only a post waiting for review.
    let err = e
        .posta
        .mark_not_published(&p.id, PostStatus::Draft, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("waiting for review"), "{err}");

    let q = needs_review(&e, "Try again later").await;
    let at = t0() + chrono::Duration::hours(2);
    let s = e
        .posta
        .mark_not_published(&q.id, PostStatus::Scheduled, Some(at))
        .await
        .unwrap();
    assert_eq!(s.status, PostStatus::Scheduled);
    assert_eq!(s.publish_at, Some(at));
    // Marking sends nothing; the scheduler sends it at its new time.
    assert_eq!(e.mock.attempts(), sent + 1);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), sent + 1);
}

#[tokio::test]
async fn a_live_post_is_changed_once_and_refused_where_the_platform_cannot() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "First words", t0()).await;
    e.posta.tick().await.unwrap();
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    let sent = e.mock.attempts();

    let changed = e
        .posta
        .edit_live_post(&p.id, "<p>Better words</p>")
        .await
        .unwrap();
    assert_eq!(changed.content, "<p>Better words</p>");
    assert_eq!(
        e.mock.edits(),
        [("mock-1".to_string(), "Better words".to_string())]
    );
    let log = e.posta.attempts(&p.id).await.unwrap();
    assert_eq!(outcomes(&log), ["published", "edited"]);

    // An unclear answer: not sent again, said so, text in Posta unchanged.
    e.mock
        .push_edit_answer(Err(ProviderError::Unknown("HTTP 504".into())));
    let err = e
        .posta
        .edit_live_post(&p.id, "Third words")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "provider_unknown");
    assert!(
        err.to_string().contains("did not send the change again"),
        "{err}"
    );
    assert_eq!(e.mock.edits().len(), 2);
    assert_eq!(e.post(&p.id).await.content, "<p>Better words</p>");
    let log = e.posta.attempts(&p.id).await.unwrap();
    assert_eq!(outcomes(&log), ["published", "edited", "edit_unknown"]);

    // Too long for the platform: refused before anything is sent.
    let err = e
        .posta
        .edit_live_post(&p.id, &"x".repeat(501))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("at most 500"), "{err}");
    assert_eq!(e.mock.edits().len(), 2);

    // A platform that can't: refused with its reason.
    e.mock.set_live_edit(false);
    let err = e.posta.edit_live_post(&p.id, "Nope").await.unwrap_err();
    assert!(err.to_string().contains("doesn't let apps change"), "{err}");
    e.mock.set_live_edit(true);

    // Only published posts.
    let draft = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "draft".into(),
            mode: PostMode::Draft,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    let err = e.posta.edit_live_post(&draft.id, "x").await.unwrap_err();
    assert!(err.to_string().contains("nly a published post"), "{err}");
    // None of this published anything.
    assert_eq!(e.mock.attempts(), sent);
}

#[tokio::test]
async fn a_platform_that_bills_reads_is_listed_only_when_asked() {
    let e = env();
    let p = needs_review(&e, "Paid platform").await;
    e.mock
        .set_listing_cost(Some("Each listing is one billed read"));
    e.mock
        .set_platform_posts(vec![remote("x1", "Paid platform", t0())]);
    let list = e
        .posta
        .platform_posts(&p.id, FindOptions::default())
        .await
        .unwrap();
    assert_eq!(list.status, PlatformPostsStatus::NeedsGoAhead);
    assert_eq!(
        list.cost_note.as_deref(),
        Some("Each listing is one billed read")
    );
    assert!(list.posts.is_empty());
    assert_eq!(e.mock.listings(), 0);

    let list = e
        .posta
        .platform_posts(
            &p.id,
            FindOptions {
                go_ahead: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(list.status, PlatformPostsStatus::Ok);
    assert_eq!(list.suggestion.as_deref(), Some("x1"));
    assert_eq!(e.mock.listings(), 1);
    // The kept listing is shown again without another read.
    let list = e
        .posta
        .platform_posts(&p.id, FindOptions::default())
        .await
        .unwrap();
    assert_eq!(list.status, PlatformPostsStatus::Ok);
    assert_eq!(e.mock.listings(), 1);
}

#[tokio::test]
async fn a_provisional_id_is_looked_up_later_and_replaced() {
    let e = env_with(
        MockProvider::new(),
        SchedulerConfig {
            release_checks: vec![chrono::Duration::minutes(1); 3],
            ..Default::default()
        },
    );
    e.mock.set_provisional(true);
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "Video", t0()).await;
    e.posta.tick().await.unwrap();
    let st = e.posta.release_status(&p.id).await.unwrap();
    assert!(st.provisional);
    assert_eq!(st.state.as_deref(), Some("pending"));
    assert_eq!(st.next_check_at, Some(t0() + chrono::Duration::minutes(1)));
    let sent = e.mock.attempts();

    // Not due yet: nothing asked.
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.release_checks(), 0);
    // First lookup: not yet.
    e.advance_min(1);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.release_checks(), 1);
    assert_eq!(e.posta.release_status(&p.id).await.unwrap().tries, 1);
    // Second: the final id.
    e.mock
        .push_release_answer(Ok(ReleaseCheck::Resolved(Release {
            id: "7300000000000000001".into(),
            url: "https://www.tiktok.com/@a/video/7300000000000000001".into(),
            meta: Value::Null,
        })));
    e.advance_min(1);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.tiktok.com/@a/video/7300000000000000001")
    );
    let st = e.posta.release_status(&p.id).await.unwrap();
    assert!(!st.provisional);
    assert_eq!(st.state.as_deref(), Some("resolved"));
    assert_eq!(
        outcomes(&e.posta.attempts(&p.id).await.unwrap()),
        ["published", "resolved"]
    );
    // Done: no more lookups, and nothing was published again.
    e.advance_min(10);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.release_checks(), 2);
    assert_eq!(e.mock.attempts(), sent);
}

#[tokio::test]
async fn release_lookups_give_up_after_the_limit_and_stop_for_never() {
    let e = env_with(
        MockProvider::new(),
        SchedulerConfig {
            release_checks: vec![chrono::Duration::minutes(1); 3],
            ..Default::default()
        },
    );
    e.mock.set_provisional(true);
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "Video", t0()).await;
    e.posta.tick().await.unwrap();
    // Errors count as tries too.
    e.mock
        .push_release_answer(Err(ProviderError::Retryable("timeout".into())));
    for _ in 0..6 {
        e.advance_min(1);
        e.posta.tick().await.unwrap();
    }
    assert_eq!(e.mock.release_checks(), 3);
    let st = e.posta.release_status(&p.id).await.unwrap();
    assert_eq!(st.state.as_deref(), Some("gave_up"));
    assert_eq!(st.tries, 3);
    assert!(st.next_check_at.is_none());
    // Still published with its provisional address; it can be connected by
    // hand.
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published);
    e.mock.set_platform_posts(vec![remote("v9", "Video", t0())]);
    let list = e
        .posta
        .platform_posts(&p.id, FindOptions::default())
        .await
        .unwrap();
    assert!(list.can_link);
    let linked = e.posta.link_platform_post(&p.id, "v9").await.unwrap();
    assert_eq!(
        linked.release_url.as_deref(),
        Some("https://mock.invalid/post/v9")
    );
    assert!(!e.posta.release_status(&p.id).await.unwrap().provisional);

    // A post that will never get an id: one lookup, then nothing.
    let q = e
        .schedule(
            &ch.id,
            "Private video",
            t0() + chrono::Duration::minutes(10),
        )
        .await;
    e.advance_min(10);
    e.posta.tick().await.unwrap();
    let before = e.mock.release_checks();
    e.mock
        .push_release_answer(Ok(ReleaseCheck::Never("private".into())));
    for _ in 0..4 {
        e.advance_min(1);
        e.posta.tick().await.unwrap();
    }
    assert_eq!(e.mock.release_checks(), before + 1);
    assert_eq!(
        e.posta
            .release_status(&q.id)
            .await
            .unwrap()
            .state
            .as_deref(),
        Some("unavailable")
    );
}

#[tokio::test]
async fn a_post_being_sent_or_held_by_the_platform_is_not_connected() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "Slow one", t0()).await;
    e.mock
        .set_default_delay(Some(std::time::Duration::from_millis(300)));
    e.mock
        .set_platform_posts(vec![remote("s1", "Slow one", t0())]);
    let handles = e.posta.dispatch_due().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let err = e.posta.link_platform_post(&p.id, "s1").await.unwrap_err();
    assert!(
        err.to_string().contains("sending this post right now"),
        "{err}"
    );
    for h in handles {
        h.await.unwrap();
    }
    // The send's own result stands.
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://mock.invalid/post/1")
    );
}
