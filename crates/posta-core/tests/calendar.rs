//! Additions 0.9: post search, the list view's filters, moving posts
//! (drag to reschedule) and media search, on the mock clock and provider.

mod common;

use std::time::Duration;

use chrono::Duration as D;
use common::*;
use posta_core::providers::mock::MockBehavior;
use posta_core::*;

fn q(search: &str) -> PostQuery {
    PostQuery {
        search: Some(search.into()),
        roots_only: true,
        ..Default::default()
    }
}

async fn found(e: &Env, query: PostQuery) -> Vec<String> {
    let page = e.posta.query_posts(&query).await.unwrap();
    assert_eq!(page.total, page.items.len());
    page.items.into_iter().map(|p| p.content).collect()
}

async fn draft(e: &Env, ch: &str, text: &str, at: Option<chrono::DateTime<chrono::Utc>>) -> Post {
    e.posta
        .create_post(NewPost {
            channel_ids: vec![ch.into()],
            content: text.into(),
            publish_at: at,
            mode: PostMode::Draft,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0)
}

// ------------------------------------------------------------------ search

#[tokio::test]
async fn search_finds_text_any_case_and_ignores_markup() {
    let e = env();
    let ch = e.channel("A").await;
    e.schedule(
        &ch.id,
        "<p>Our <strong>Café</strong> opens Monday</p>",
        t0() + D::hours(1),
    )
    .await;
    e.schedule(
        &ch.id,
        "<p>Tea &amp; cake on Friday</p>",
        t0() + D::hours(2),
    )
    .await;
    e.schedule(&ch.id, "<p>Nothing here</p>", t0() + D::hours(3))
        .await;

    let cafe = ["<p>Our <strong>Café</strong> opens Monday</p>"];
    assert_eq!(found(&e, q("café")).await, cafe);
    // Case is ignored beyond ASCII too.
    assert_eq!(found(&e, q("CAFÉ")).await, cafe);
    assert_eq!(found(&e, q("monDAY")).await, cafe);
    // Tag names and attributes in the stored HTML are not text.
    assert!(found(&e, q("strong")).await.is_empty());
    assert!(found(&e, q("amp")).await.is_empty());
    // Entities are matched as the characters they stand for.
    assert_eq!(
        found(&e, q("tea & cake")).await,
        ["<p>Tea &amp; cake on Friday</p>"]
    );
    // Every word must match, in any order.
    assert_eq!(found(&e, q("monday our")).await, cafe);
    assert!(found(&e, q("monday friday")).await.is_empty());
    assert!(found(&e, q("zebra")).await.is_empty());
}

#[tokio::test]
async fn blank_search_is_no_filter() {
    let e = env();
    let ch = e.channel("A").await;
    for i in 0..3 {
        e.schedule(&ch.id, &format!("post {i}"), t0() + D::hours(i + 1))
            .await;
    }
    assert_eq!(found(&e, q("")).await.len(), 3);
    assert_eq!(found(&e, q("   ")).await.len(), 3);
    assert_eq!(
        found(&e, PostQuery::default()).await,
        ["post 0", "post 1", "post 2"]
    );
}

#[tokio::test]
async fn search_matches_channel_names_and_tags() {
    let e = env();
    let studio = e.channel("Lindqvist Studio").await;
    let other = e.channel("Personal").await;
    let a = e.schedule(&studio.id, "alpha", t0() + D::hours(1)).await;
    let b = e.schedule(&other.id, "beta", t0() + D::hours(2)).await;
    e.posta
        .set_post_tags(&b.id, vec!["Holiday Sale".into()])
        .await
        .unwrap();

    assert_eq!(found(&e, q("lindqvist")).await, ["alpha"]);
    assert_eq!(found(&e, q("holiday")).await, ["beta"]);
    assert_eq!(found(&e, q("SALE beta")).await, ["beta"]);
    // A local name is searched, not the one it replaced.
    e.posta
        .set_channel_name(&other.id, Some("Maya's diary"))
        .await
        .unwrap();
    assert_eq!(found(&e, q("diary")).await, ["beta"]);
    assert!(found(&e, q("personal")).await.is_empty());
    // With the other filters: the status and channel narrow the result.
    let page = e
        .posta
        .query_posts(&PostQuery {
            search: Some("a".into()),
            channel_id: Some(studio.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, a.id);
}

#[tokio::test]
async fn a_thread_is_found_by_its_replies() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "How we price commissions".into(),
            publish_at: Some(t0() + D::hours(1)),
            mode: PostMode::Schedule,
            thread: vec![ThreadItem {
                content: "Materials at cost, kiln time included".into(),
                media: vec![],
                delay_minutes: Some(5),
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(found(&e, q("kiln")).await, ["How we price commissions"]);
    let all = e
        .posta
        .query_posts(&PostQuery {
            search: Some("kiln".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    // Without roots_only both posts of the thread are listed.
    assert_eq!(all.total, 2);
    assert_eq!(all.items[0].id, posts[0].id);
}

#[tokio::test]
async fn list_filters_page_newest_first_and_find_posts_needing_attention() {
    let e = env();
    let ch = e.channel("A").await;
    let failed = e.schedule(&ch.id, "will fail", t0()).await;
    e.mock.fail_next(ProviderError::BadBody("rejected".into()));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&failed.id).await.status, PostStatus::Failed);
    let review = e.schedule(&ch.id, "unsure", t0()).await;
    e.mock
        .fail_next(ProviderError::Unknown("connection reset".into()));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&review.id).await.status, PostStatus::NeedsReview);

    // Due while Posta was not running: late once past the window.
    let late = e.schedule(&ch.id, "late", t0() + D::minutes(1)).await;
    e.schedule(&ch.id, "upcoming", t0() + D::days(1)).await;
    draft(&e, &ch.id, "a draft", Some(t0() + D::hours(5))).await;
    e.advance_min(30);
    let late_ids: Vec<String> = e
        .posta
        .late_posts()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(late_ids, std::slice::from_ref(&late.id));

    let attention = |offset| PostQuery {
        needs_attention: true,
        newest_first: true,
        roots_only: true,
        limit: Some(2),
        offset,
        ..Default::default()
    };
    let first = e.posta.query_posts(&attention(0)).await.unwrap();
    assert_eq!(first.total, 3);
    let second = e.posta.query_posts(&attention(2)).await.unwrap();
    let names: Vec<_> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|p| p.content.as_str())
        .collect();
    // Same time for "will fail" and "unsure": both are at t0.
    assert_eq!(names[0], "late");
    assert_eq!(names.len(), 3);

    // Newest first over everything; earliest first by default.
    let newest = found(
        &e,
        PostQuery {
            newest_first: true,
            ..Default::default()
        },
    )
    .await;
    assert_eq!(newest[0], "upcoming");
    assert_eq!(newest[1], "a draft");
    let oldest = found(&e, PostQuery::default()).await;
    assert_eq!(oldest.last().unwrap(), "upcoming");

    // Status and attention combine.
    let page = e
        .posta
        .query_posts(&PostQuery {
            needs_attention: true,
            status: Some(PostStatus::Scheduled),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, late.id);
}

// ------------------------------------------------------------------ media

#[tokio::test]
async fn media_search_by_file_name_any_case() {
    let e = env();
    for name in ["Team Photo.png", "launch-teaser.png", "café.png"] {
        let p = e.dir.path().join(name);
        image::RgbImage::new(4, 4).save(&p).unwrap();
        let m = e.posta.import_media(&p).await.unwrap();
        assert_eq!(m.name.as_deref(), Some(name));
        e.advance_min(1);
    }
    let names = |page: Page<Media>| -> Vec<String> {
        page.items.into_iter().map(|m| m.name.unwrap()).collect()
    };
    let all = e.posta.search_media(None, None, 0).await.unwrap();
    assert_eq!(all.total, 3);
    assert_eq!(
        names(all),
        ["café.png", "launch-teaser.png", "Team Photo.png"]
    );
    assert_eq!(
        names(e.posta.search_media(Some("TEAM"), None, 0).await.unwrap()),
        ["Team Photo.png"]
    );
    assert_eq!(
        names(e.posta.search_media(Some("CAFÉ"), None, 0).await.unwrap()),
        ["café.png"]
    );
    assert_eq!(
        names(
            e.posta
                .search_media(Some("photo team"), None, 0)
                .await
                .unwrap()
        ),
        ["Team Photo.png"]
    );
    let png = e
        .posta
        .search_media(Some(".png"), Some(2), 1)
        .await
        .unwrap();
    assert_eq!(png.total, 3);
    assert_eq!(names(png), ["launch-teaser.png", "Team Photo.png"]);
    assert_eq!(
        e.posta
            .search_media(Some("  "), None, 0)
            .await
            .unwrap()
            .total,
        3
    );
    assert_eq!(
        e.posta
            .search_media(Some("zebra"), None, 0)
            .await
            .unwrap()
            .total,
        0
    );
    // list_media_page is the same list without a search.
    assert_eq!(e.posta.list_media_page(None, 0).await.unwrap().total, 3);
}

// ------------------------------------------------------------------ moving

#[tokio::test]
async fn a_scheduled_post_moves_with_its_replies() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "root".into(),
            publish_at: Some(t0() + D::hours(1)),
            mode: PostMode::Schedule,
            thread: vec![ThreadItem {
                content: "reply".into(),
                media: vec![],
                delay_minutes: Some(15),
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    let reply_at = e.post(&posts[1].id).await.publish_at.unwrap();
    let to = t0() + D::days(2);
    let moved = e.posta.move_post(&posts[0].id, Some(to)).await.unwrap();
    assert_eq!(moved.publish_at, Some(to));
    assert_eq!(moved.status, PostStatus::Scheduled);
    let reply = e.post(&posts[1].id).await;
    assert_eq!(reply.publish_at, Some(reply_at + D::days(2) - D::hours(1)));

    // Nothing goes out at the old time; it does at the new one.
    e.clock.set(t0() + D::hours(1));
    e.posta.tick().await.unwrap();
    assert!(e.mock.published().is_empty());
    e.clock.set(to);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
}

#[tokio::test]
async fn moving_refuses_the_past_replies_and_sent_posts() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0() + D::hours(1)).await;
    let err = e
        .posta
        .move_post(&p.id, Some(t0() - D::minutes(1)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(err.to_string().contains("passed"), "{err}");
    assert!(e.posta.move_post(&p.id, None).await.is_err());
    assert_eq!(e.post(&p.id).await.publish_at, Some(t0() + D::hours(1)));

    // Published: never moves.
    e.clock.set(t0() + D::hours(1));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    let err = e
        .posta
        .move_post(&p.id, Some(t0() + D::days(1)))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("published"), "{err}");

    // Failed: open it and queue it again instead.
    let f = e.schedule(&ch.id, "fails", t0() + D::hours(2)).await;
    e.clock.set(t0() + D::hours(2));
    e.mock.fail_next(ProviderError::BadBody("no".into()));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&f.id).await.status, PostStatus::Failed);
    assert!(
        e.posta
            .move_post(&f.id, Some(t0() + D::days(1)))
            .await
            .is_err()
    );

    // A reply moves with its thread, not on its own.
    let thread = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "root".into(),
            publish_at: Some(t0() + D::days(3)),
            mode: PostMode::Schedule,
            thread: vec![ThreadItem {
                content: "reply".into(),
                media: vec![],
                delay_minutes: Some(5),
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    let err = e
        .posta
        .move_post(&thread[1].id, Some(t0() + D::days(4)))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("first post"), "{err}");
    assert!(e.posta.move_post("nope", Some(t0())).await.is_err());
}

#[tokio::test]
async fn a_post_being_sent_does_not_move() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "slow", t0()).await;
    e.mock.push(MockBehavior::Delay(Duration::from_millis(800)));
    let posta = e.posta.clone();
    let sending = tokio::spawn(async move { posta.tick().await });
    for _ in 0..50 {
        if e.post(&p.id).await.status == PostStatus::Publishing {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let err = e
        .posta
        .move_post(&p.id, Some(t0() + D::days(1)))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("being sent"), "{err}");
    sending.await.unwrap().unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn drafts_move_anywhere_and_can_lose_their_time() {
    let e = env();
    let ch = e.channel("A").await;
    let d = draft(&e, &ch.id, "idea", Some(t0() + D::hours(3))).await;
    // A draft may sit in the past: it is never sent from there.
    let moved = e
        .posta
        .move_post(&d.id, Some(t0() - D::days(1)))
        .await
        .unwrap();
    assert_eq!(moved.publish_at, Some(t0() - D::days(1)));
    assert_eq!(moved.status, PostStatus::Draft);
    let undated = e.posta.move_post(&d.id, None).await.unwrap();
    assert_eq!(undated.publish_at, None);
    // Undo: back to where it was.
    let back = e
        .posta
        .move_post(&d.id, Some(t0() + D::hours(3)))
        .await
        .unwrap();
    assert_eq!(back.publish_at, Some(t0() + D::hours(3)));
    e.clock.set(t0() + D::hours(4));
    e.posta.tick().await.unwrap();
    assert!(e.mock.published().is_empty());
}

#[tokio::test]
async fn moving_an_occurrence_detaches_it_like_an_edit() {
    let e = env();
    let ch = e.channel("A").await;
    let first = t0() + D::hours(1);
    let made = e
        .posta
        .create_series(
            NewPost {
                channel_ids: vec![ch.id.clone()],
                content: "tip".into(),
                publish_at: Some(first),
                mode: PostMode::Schedule,
                ..Default::default()
            },
            Repeat::Days { every: 1 },
            vec![],
        )
        .await
        .unwrap();
    let occ = &made.posts[0];
    let to = first + D::hours(2);
    e.posta.move_post(&occ.id, Some(to)).await.unwrap();
    let mut post = NewPost {
        channel_ids: vec![ch.id.clone()],
        content: "new tip".into(),
        mode: PostMode::Schedule,
        ..Default::default()
    };
    post.publish_at = None;
    let change = e
        .posta
        .update_series(
            &made.series.id,
            SeriesPatch {
                post: Some(post),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(change.replaced, 0);
    assert_eq!(change.kept_edited.len(), 1);
    let kept = e.post(&occ.id).await;
    assert_eq!(kept.content, "tip");
    assert_eq!(kept.publish_at, Some(to));
}
