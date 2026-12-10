//! Templates, signatures, sets, tags and copying posts (additions 0.5).

mod common;

use chrono::Duration as D;
use common::*;
use posta_core::*;
use serde_json::json;

#[tokio::test]
async fn templates_are_saved_listed_changed_and_deleted() {
    let e = env();
    assert!(
        e.posta
            .save_template(TemplateInput {
                name: " ".into(),
                content: "x".into(),
                ..Default::default()
            })
            .await
            .is_err()
    );
    let t = e
        .posta
        .save_template(TemplateInput {
            name: "Weekly recap".into(),
            content: "This week: ".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let t2 = e
        .posta
        .save_template(TemplateInput {
            id: Some(t.id.clone()),
            name: "Recap".into(),
            content: "This week we shipped ".into(),
        })
        .await
        .unwrap();
    assert_eq!(t2.id, t.id);
    assert_eq!(e.posta.list_templates().await.unwrap(), vec![t2.clone()]);
    e.posta.delete_template(&t.id).await.unwrap();
    assert!(e.posta.list_templates().await.unwrap().is_empty());
    assert!(e.posta.delete_template(&t.id).await.is_err());
}

#[tokio::test]
async fn one_auto_added_signature_per_scope() {
    let e = env();
    let ch = e.channel("alice").await;
    let save = |name: &str, channel: Option<&str>, auto: bool| SignatureInput {
        name: name.into(),
        content: format!("-- {name}"),
        channel_id: channel.map(String::from),
        auto_add: auto,
        ..Default::default()
    };
    let a = e.posta.save_signature(save("a", None, true)).await.unwrap();
    let b = e.posta.save_signature(save("b", None, true)).await.unwrap();
    let c = e
        .posta
        .save_signature(save("c", Some(&ch.id), true))
        .await
        .unwrap();
    let all = e.posta.list_signatures().await.unwrap();
    let auto = |id: &str| all.iter().find(|s| s.id == id).unwrap().auto_add;
    assert!(!auto(&a.id), "b took over for every channel");
    assert!(auto(&b.id));
    assert!(auto(&c.id), "a channel's own signature is a separate scope");
    assert!(
        e.posta
            .save_signature(save("d", Some("nope"), false))
            .await
            .is_err()
    );
    // A channel's signatures go with it.
    e.posta.remove_channel(&ch.id).await.unwrap();
    assert_eq!(e.posta.list_signatures().await.unwrap().len(), 2);
}

#[tokio::test]
async fn sets_keep_channels_content_and_settings() {
    let e = env();
    let a = e.channel("alice").await;
    let b = e.channel("bob").await;
    let set = e
        .posta
        .save_set(PostSetInput {
            name: "Launch".into(),
            post: SetPost {
                channel_ids: vec![a.id.clone(), b.id.clone()],
                content: "We launched".into(),
                per_channel: [(
                    b.id.clone(),
                    ChannelOverride {
                        content: Some("Bob version".into()),
                        settings: Some(json!({"k": 1})),
                    },
                )]
                .into(),
                tags: vec!["launch".into()],
                ..Default::default()
            },
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(set.post.channel_ids.len(), 2);
    e.posta.remove_channel(&b.id).await.unwrap();
    let sets = e.posta.list_sets().await.unwrap();
    assert_eq!(sets[0].post.channel_ids, vec![a.id.clone()]);
    assert!(sets[0].post.per_channel.is_empty());
    assert!(
        e.posta
            .save_set(PostSetInput {
                name: "Empty".into(),
                ..Default::default()
            })
            .await
            .is_err()
    );
    e.posta.delete_set(&set.id).await.unwrap();
    assert!(e.posta.list_sets().await.unwrap().is_empty());
}

#[tokio::test]
async fn tags_follow_the_post_group_and_filter_lists() {
    let e = env();
    let a = e.channel("alice").await;
    let b = e.channel("bob").await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id.clone(), b.id.clone()],
            content: "hello".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let other = e.schedule(&a.id, "other", t0() + D::hours(1)).await;
    let p = e
        .posta
        .set_post_tags(&posts[0].id, vec!["Launch".into(), "blog".into()])
        .await
        .unwrap();
    assert_eq!(p.tags, vec!["blog", "Launch"]);
    // The same post on the other channel has them too.
    assert_eq!(e.post(&posts[1].id).await.tags, vec!["blog", "Launch"]);
    assert!(e.post(&other.id).await.tags.is_empty());

    let tags = e.posta.list_tags().await.unwrap();
    assert_eq!(tags.len(), 2);
    assert!(
        tags.iter()
            .all(|t| t.posts == 1 && t.color.starts_with('#'))
    );

    let page = e
        .posta
        .query_posts(&PostQuery {
            tag: Some("launch".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 2);
    assert!(page.items.iter().all(|p| p.group_id == posts[0].group_id));

    // Renaming keeps posts tagged; a clash is refused.
    let launch = tags.iter().find(|t| t.name == "Launch").unwrap();
    assert!(
        e.posta
            .save_tag(TagInput {
                id: Some(launch.id.clone()),
                name: "BLOG".into(),
                color: None,
            })
            .await
            .is_err()
    );
    e.posta
        .save_tag(TagInput {
            id: Some(launch.id.clone()),
            name: "Release".into(),
            color: Some("#123456".into()),
        })
        .await
        .unwrap();
    assert_eq!(e.post(&posts[0].id).await.tags, vec!["blog", "Release"]);
    assert!(
        e.posta
            .save_tag(TagInput {
                name: "x".into(),
                color: Some("red".into()),
                ..Default::default()
            })
            .await
            .is_err()
    );
    e.posta.delete_tag(&launch.id).await.unwrap();
    assert_eq!(e.post(&posts[0].id).await.tags, vec!["blog"]);
    e.posta.set_post_tags(&posts[0].id, vec![]).await.unwrap();
    assert!(e.post(&posts[1].id).await.tags.is_empty());
}

#[tokio::test]
async fn republish_copies_text_media_settings_thread_and_tags() {
    let e = env();
    let ch = e.channel("alice").await;
    let png = e.dir.path().join("a.png");
    image::RgbaImage::new(4, 4).save(&png).unwrap();
    let m = e.posta.import_media(&png).await.unwrap();
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "first".into(),
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"k": "v"})),
                },
            )]
            .into(),
            thread: vec![ThreadItem {
                content: "reply".into(),
                delay_minutes: Some(5),
                ..Default::default()
            }],
            media: vec![m.id.clone()],
            publish_at: Some(t0()),
            mode: PostMode::Now,
        })
        .await
        .unwrap();
    let root = &posts[0];
    e.posta
        .set_post_tags(&root.id, vec!["evergreen".into()])
        .await
        .unwrap();

    // Not sent yet: only a duplicate.
    let err = e
        .posta
        .copy_post(
            &root.id,
            CopyPost {
                kind: CopyKind::Republish,
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("duplicate"), "{err}");

    e.posta.tick().await.unwrap();
    e.advance_min(5);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&root.id).await.status, PostStatus::Published);

    // From a reply, the whole thread is copied, as a draft by default.
    let copy = e
        .posta
        .copy_post(
            &posts[1].id,
            CopyPost {
                kind: CopyKind::Republish,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(copy.len(), 2);
    let (c0, c1) = (&copy[0], &copy[1]);
    assert_eq!(c0.status, PostStatus::Draft);
    assert_eq!(c0.content, "first");
    assert_eq!(c0.settings, json!({"k": "v"}));
    assert_eq!(c0.media.len(), 1);
    assert_eq!(c0.source_post_id.as_deref(), Some(root.id.as_str()));
    assert_eq!(c0.source_kind.as_deref(), Some("republish"));
    assert_eq!(c0.tags, vec!["evergreen"]);
    assert_ne!(c0.group_id, root.group_id);
    assert_eq!(c1.content, "reply");
    assert_eq!(c1.delay_minutes, 5);
    assert_eq!(c1.parent_id.as_deref(), Some(c0.id.as_str()));

    // Scheduled again; publishing it sends a second, separate post.
    let again = e
        .posta
        .copy_post(
            &root.id,
            CopyPost {
                kind: CopyKind::Republish,
                mode: PostMode::Schedule,
                publish_at: Some(e.clock.now() + D::hours(1)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(again[0].status, PostStatus::Scheduled);
    e.advance_min(60);
    e.posta.tick().await.unwrap();
    e.advance_min(5);
    e.posta.tick().await.unwrap();
    let sent: Vec<String> = e.mock.published().into_iter().map(|c| c.content).collect();
    assert_eq!(sent, vec!["first", "reply", "first", "reply"]);
}

#[tokio::test]
async fn duplicate_takes_any_post_and_optionally_every_channel() {
    let e = env();
    let a = e.channel("alice").await;
    let b = e.channel("bob").await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id.clone(), b.id.clone()],
            content: "draft".into(),
            per_channel: [(
                b.id.clone(),
                ChannelOverride {
                    content: Some("for bob".into()),
                    settings: None,
                },
            )]
            .into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let bob = posts.iter().find(|p| p.channel_id == b.id).unwrap();
    let one = e
        .posta
        .copy_post(&bob.id, CopyPost::default())
        .await
        .unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].content, "for bob");
    assert_eq!(one[0].source_kind.as_deref(), Some("duplicate"));
    let all = e
        .posta
        .copy_post(
            &bob.id,
            CopyPost {
                all_channels: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    let mut texts: Vec<&str> = all.iter().map(|p| p.content.as_str()).collect();
    texts.sort();
    assert_eq!(texts, vec!["draft", "for bob"]);
}
