//! Additions 0.3: editing saved threads, a post's family, paged lists,
//! character counts, every problem of a post, disconnecting.

mod common;

use chrono::Duration as D;
use common::*;
use posta_core::*;
use serde_json::json;

fn reply(content: &str, delay: u32) -> ThreadItem {
    ThreadItem {
        content: content.into(),
        media: vec![],
        delay_minutes: Some(delay),
    }
}

fn edit(id: Option<&str>, content: &str, delay: u32) -> ThreadEdit {
    ThreadEdit {
        id: id.map(String::from),
        content: content.into(),
        media: vec![],
        delay_minutes: Some(delay),
    }
}

async fn thread(e: &Env, ch: &str, mode: PostMode) -> Vec<Post> {
    e.posta
        .create_post(NewPost {
            channel_ids: vec![ch.into()],
            content: "first".into(),
            publish_at: Some(t0() + D::hours(1)),
            mode,
            thread: vec![reply("two", 5), reply("three", 10)],
            ..Default::default()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn replies_carry_their_delay_when_read() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, PostMode::Schedule).await;
    let fam = e.posta.post_family(&posts[2].id).await.unwrap();
    let got: Vec<(String, u32)> = fam
        .thread
        .iter()
        .map(|p| (p.content.clone(), p.delay_minutes))
        .collect();
    assert_eq!(
        got,
        vec![("first".into(), 0), ("two".into(), 5), ("three".into(), 10)]
    );
    let v = serde_json::to_value(&fam.thread[1]).unwrap();
    assert_eq!(v["delayMinutes"], 5);
}

#[tokio::test]
async fn save_thread_edits_reorders_adds_and_removes_in_one_go() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, PostMode::Schedule).await;
    let (root, two, three) = (&posts[0], &posts[1], &posts[2]);

    // "three" moves first and changes, "two" goes, a new reply is added.
    let saved = e
        .posta
        .save_thread(
            &root.id,
            vec![
                edit(Some(&three.id), "three, edited", 2),
                edit(None, "new", 30),
            ],
        )
        .await
        .unwrap();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[0].id, root.id);
    assert_eq!(saved[1].id, three.id, "kept its id");
    assert_eq!(saved[1].content, "three, edited");
    assert_eq!(saved[1].parent_id.as_deref(), Some(root.id.as_str()));
    assert_eq!(saved[1].delay_minutes, 2);
    assert_eq!(saved[1].publish_at, Some(t0() + D::minutes(62)));
    assert_eq!(saved[2].content, "new");
    assert_eq!(saved[2].parent_id.as_deref(), Some(three.id.as_str()));
    assert_eq!(saved[2].status, PostStatus::Scheduled);
    assert_eq!(saved[2].group_id, root.group_id);
    assert_eq!(saved[2].publish_at, Some(t0() + D::minutes(92)));
    assert!(matches!(
        e.posta.get_post(&two.id).await,
        Err(Error::NotFound(_))
    ));

    // An empty list removes every reply.
    let saved = e.posta.save_thread(&root.id, vec![]).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert!(e.posta.get_post(&three.id).await.is_err());
}

#[tokio::test]
async fn save_thread_works_on_drafts_without_checks() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, PostMode::Draft).await;
    let long = "x".repeat(600);
    let saved = e
        .posta
        .save_thread(&posts[0].id, vec![edit(None, &long, 0)])
        .await
        .unwrap();
    assert_eq!(saved[1].status, PostStatus::Draft);
    assert_eq!(saved[1].content, long);
}

#[tokio::test]
async fn save_thread_checks_scheduled_replies_like_create() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, PostMode::Schedule).await;
    let err = e
        .posta
        .save_thread(
            &posts[0].id,
            vec![edit(Some(&posts[1].id), &"x".repeat(501), 0)],
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(err.to_string().contains("at most 500"), "{err}");
    // Nothing changed.
    let fam = e.posta.post_family(&posts[0].id).await.unwrap();
    assert_eq!(fam.thread.len(), 3);
    assert_eq!(fam.thread[1].content, "two");
}

#[tokio::test]
async fn save_thread_refuses_bad_ids_and_replies() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, PostMode::Schedule).await;
    let other = thread(&e, &ch.id, PostMode::Schedule).await;
    let err = e
        .posta
        .save_thread(&posts[0].id, vec![edit(Some(&other[1].id), "x", 0)])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not part of this thread"), "{err}");
    let err = e
        .posta
        .save_thread(
            &posts[0].id,
            vec![
                edit(Some(&posts[1].id), "x", 0),
                edit(Some(&posts[1].id), "y", 0),
            ],
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("twice"), "{err}");
    let err = e.posta.save_thread(&posts[1].id, vec![]).await.unwrap_err();
    assert!(err.to_string().contains("first post"), "{err}");
}

#[tokio::test]
async fn save_thread_refuses_once_the_thread_started_sending() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, PostMode::Schedule).await;
    e.advance_min(60);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&posts[0].id).await.status, PostStatus::Published);
    let err = e
        .posta
        .save_thread(&posts[0].id, vec![edit(None, "late", 0)])
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(err.to_string().contains("already published"), "{err}");
}

#[tokio::test]
async fn family_lists_the_same_post_on_other_channels() {
    let e = env();
    let a = e.channel("A").await;
    let b = e.channel("B").await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id.clone(), b.id.clone()],
            content: "hi".into(),
            publish_at: Some(t0() + D::hours(1)),
            mode: PostMode::Schedule,
            thread: vec![reply("more", 0)],
            ..Default::default()
        })
        .await
        .unwrap();
    let on_a: Vec<_> = posts.iter().filter(|p| p.channel_id == a.id).collect();
    let fam = e.posta.post_family(&on_a[1].id).await.unwrap();
    assert_eq!(fam.thread.len(), 2);
    assert!(fam.thread.iter().all(|p| p.channel_id == a.id));
    assert_eq!(fam.siblings.len(), 1);
    assert_eq!(fam.siblings[0].channel_id, b.id);
    assert!(fam.siblings[0].parent_id.is_none());
}

#[tokio::test]
async fn query_posts_pages_and_filters() {
    let e = env();
    let a = e.channel("A").await;
    let b = e.channel("B").await;
    for i in 0..5 {
        e.schedule(&a.id, &format!("a{i}"), t0() + D::hours(i + 1))
            .await;
    }
    thread(&e, &b.id, PostMode::Schedule).await;
    let all = e.posta.query_posts(&PostQuery::default()).await.unwrap();
    assert_eq!(all.total, 8);
    assert_eq!(all.items.len(), 8);

    let page = e
        .posta
        .query_posts(&PostQuery {
            channel_id: Some(a.id.clone()),
            limit: Some(2),
            offset: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 5);
    let names: Vec<_> = page.items.iter().map(|p| p.content.as_str()).collect();
    assert_eq!(names, ["a2", "a3"]);

    let roots = e
        .posta
        .query_posts(&PostQuery {
            channel_id: Some(b.id.clone()),
            roots_only: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(roots.total, 1);
    assert_eq!(roots.items[0].content, "first");
}

#[tokio::test]
async fn media_pages_newest_first() {
    let e = env();
    let mut ids = Vec::new();
    for i in 0..3 {
        let p = e.dir.path().join(format!("f{i}.png"));
        image::RgbImage::new(4, 4).save(&p).unwrap();
        ids.push(e.posta.import_media(&p).await.unwrap().id);
        e.advance_min(1);
    }
    let page = e.posta.list_media_page(Some(2), 1).await.unwrap();
    assert_eq!(page.total, 3);
    let got: Vec<_> = page.items.iter().map(|m| m.id.clone()).collect();
    assert_eq!(got, vec![ids[1].clone(), ids[0].clone()]);
    let rest = e.posta.list_media_page(None, 0).await.unwrap();
    assert_eq!(rest.items.len(), 3);
}

#[tokio::test]
async fn character_count_matches_the_platform_rule() {
    let e = env();
    let ch = e.channel("A").await;
    let c = e
        .posta
        .character_count(&ch.id, "hi 😀", &json!({}), false)
        .await
        .unwrap();
    assert_eq!(c.count, 4, "the mock counts code points");
    assert_eq!(c.max, 500);
    assert!(c.counted_as.contains("code points"), "{}", c.counted_as);
}

#[tokio::test]
async fn validate_post_all_reports_every_problem() {
    let e = env();
    let ch = e.channel("A").await;
    let checks = e
        .posta
        .validate_post_all(&NewPost {
            channel_ids: vec![ch.id.clone(), "nope".into()],
            content: "x".repeat(501),
            media: vec!["missing-media".into()],
            thread: vec![reply(&"y".repeat(502), 0), reply("fine", 0)],
            mode: PostMode::Draft,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(checks.len(), 2);
    let a = &checks[0];
    assert_eq!(a.channel_id, ch.id);
    let got: Vec<_> = a
        .problems
        .iter()
        .map(|p| (p.code.as_str(), p.post_index))
        .collect();
    assert_eq!(
        got,
        vec![
            ("not_found", Some(0)),
            ("invalid", Some(0)),
            ("invalid", Some(1))
        ],
        "{:?}",
        a.problems
    );
    assert!(a.problems[2].message.contains("502"));
    assert!(checks[1].problems.iter().any(|p| p.code == "not_found"));

    // A clean post has no problems, and whole-request problems are errors.
    let ok = e
        .posta
        .validate_post_all(&NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "fine".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(ok[0].problems.is_empty());
    assert!(
        e.posta
            .validate_post_all(&NewPost::default())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn disconnecting_without_a_revoke_endpoint_says_so() {
    let e = env();
    let ch = e.channel("A").await;
    let info = e.posta.providers().await;
    assert!(!info[0].revokes_access);
    let r = e.posta.disconnect_channel(&ch.id).await.unwrap();
    assert!(!r.revoke_supported && !r.revoked && r.revoke_error.is_none());
    assert!(e.posta.get_channel(&ch.id).await.is_err());
    assert!(matches!(
        e.posta.disconnect_channel(&ch.id).await,
        Err(Error::NotFound(_))
    ));
}

/// What `posta-mcp` used to keep in its own table: each built-in provider
/// counts like its platform, and says how.
#[test]
fn built_in_providers_count_like_their_platform() {
    use posta_core::providers::http::HttpClient;
    use std::sync::Arc;
    let reg = ProviderRegistry::with_defaults(HttpClient::new(Arc::new(RecordingSleeper::new())));
    let n = |id: &str, s: &str| reg.get(id).unwrap().text_length(s);
    // An emoji is one code point, two UTF-16 units, two X-weighted.
    assert_eq!(n("mastodon", "hi 😀"), 4);
    assert_eq!(n("facebook", "hi 😀"), 4);
    assert_eq!(n("linkedin", "hi 😀"), 5);
    assert_eq!(n("x", "hi 😀"), 5);
    // A family emoji is one grapheme.
    assert_eq!(n("bluesky", "👨‍👩‍👧"), 1);
    // X counts any link as 23.
    assert_eq!(n("x", "see https://example.com/a/very/long/path"), 4 + 23);
    let rule = |id: &str| reg.get(id).unwrap().length_rule();
    assert!(rule("x").contains("23"));
    assert!(rule("bluesky").contains("graphemes"));
    assert!(rule("mastodon").contains("code points"));
    assert!(rule("linkedin").contains("UTF-16"));
}
