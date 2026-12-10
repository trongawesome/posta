//! The `Posta` facade: channels, posts, media, JSON shape.

mod common;

use std::collections::HashMap;

use common::*;
use posta_core::*;
use serde_json::json;

fn png(dir: &std::path::Path, w: u32, h: u32) -> std::path::PathBuf {
    let p = dir.join("pic.bin");
    image::RgbImage::new(w, h)
        .save_with_format(&p, image::ImageFormat::Png)
        .unwrap();
    p
}

#[tokio::test]
async fn providers_and_channels() {
    let e = env();
    let ps = e.posta.providers().await;
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].id, "mock");
    let a = e.channel("A").await;
    let b = e.channel("B").await;
    assert_ne!(a.id, b.id);
    assert_eq!(e.posta.channels().await.unwrap().len(), 2);
    assert!(matches!(
        e.posta.add_channel("nope", Fields::new()).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        e.posta.add_channel("mock", Fields::new()).await,
        Err(Error::Provider(ProviderError::BadBody(_)))
    ));
}

#[tokio::test]
async fn create_post_for_several_channels_shares_group() {
    let e = env();
    let a = e.channel("A").await;
    let b = e.channel("B").await;
    let mut per = HashMap::new();
    per.insert(
        b.id.clone(),
        ChannelOverride {
            content: Some("for B".into()),
            settings: Some(json!({"k": 1})),
        },
    );
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id.clone(), b.id.clone()],
            content: "shared".into(),
            per_channel: per,
            publish_at: Some(t0() + chrono::Duration::hours(1)),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[0].group_id, posts[1].group_id);
    assert_eq!(posts[0].content, "shared");
    assert_eq!(posts[1].content, "for B");
    assert_eq!(posts[1].settings, json!({"k": 1}));
    assert_eq!(posts[0].send_from, SendFrom::ThisComputer);
}

#[tokio::test]
async fn create_post_validation() {
    let e = env();
    let a = e.channel("A").await;
    let base = NewPost {
        channel_ids: vec![a.id.clone()],
        content: "x".into(),
        mode: PostMode::Schedule,
        ..Default::default()
    };
    // no time
    assert!(matches!(
        e.posta.create_post(base.clone()).await,
        Err(Error::Invalid(_))
    ));
    // in the past
    let past = NewPost {
        publish_at: Some(t0() - chrono::Duration::hours(1)),
        ..base.clone()
    };
    assert!(matches!(
        e.posta.create_post(past).await,
        Err(Error::Invalid(_))
    ));
    // too long for the provider
    let long = NewPost {
        content: "a".repeat(501),
        publish_at: Some(t0()),
        ..base.clone()
    };
    let err = e.posta.create_post(long).await.unwrap_err().to_string();
    assert!(err.contains("500"), "{err}");
    // drafts are not validated against provider limits
    let draft = NewPost {
        content: "a".repeat(501),
        mode: PostMode::Draft,
        ..base.clone()
    };
    let d = e.posta.create_post(draft).await.unwrap();
    assert_eq!(d[0].status, PostStatus::Draft);
    // unknown channel
    let bad = NewPost {
        channel_ids: vec!["zzz".into()],
        publish_at: Some(t0()),
        ..base
    };
    assert!(matches!(
        e.posta.create_post(bad).await,
        Err(Error::NotFound(_))
    ));
}

#[tokio::test]
async fn now_mode_publishes_on_next_tick() {
    let e = env();
    let a = e.channel("A").await;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id],
            content: "now".into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    assert_eq!(p.publish_at, Some(t0()));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn update_list_delete() {
    let e = env();
    let a = e.channel("A").await;
    let p = e
        .schedule(&a.id, "one", t0() + chrono::Duration::hours(2))
        .await;
    let d = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id.clone()],
            content: "draft".into(),
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);

    let up = e
        .posta
        .update_post(
            &p.id,
            PostPatch {
                content: Some("edited".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(up.content, "edited");

    let all = e.posta.list_posts(None, None, None).await.unwrap();
    assert_eq!(all.len(), 2);
    let sched = e
        .posta
        .list_posts(None, None, Some(PostStatus::Scheduled))
        .await
        .unwrap();
    assert_eq!(sched.len(), 1);
    let window = e
        .posta
        .list_posts(
            Some(t0() + chrono::Duration::hours(1)),
            Some(t0() + chrono::Duration::hours(3)),
            None,
        )
        .await
        .unwrap();
    assert_eq!(window.len(), 1);
    assert_eq!(window[0].id, p.id);

    // draft -> scheduled needs a time
    assert!(
        e.posta
            .update_post(
                &d.id,
                PostPatch {
                    status: Some(PostStatus::Scheduled),
                    ..Default::default()
                }
            )
            .await
            .is_err()
    );
    assert!(
        e.posta
            .update_post(
                &d.id,
                PostPatch {
                    status: Some(PostStatus::Published),
                    ..Default::default()
                }
            )
            .await
            .is_err()
    );

    e.posta.delete_post(&p.id).await.unwrap();
    assert!(matches!(
        e.posta.get_post(&p.id).await,
        Err(Error::NotFound(_))
    ));
}

#[tokio::test]
async fn failed_post_can_be_requeued_by_the_user() {
    let e = env();
    let a = e.channel("A").await;
    let p = e.schedule(&a.id, "x", t0()).await;
    e.mock.fail_next(ProviderError::BadBody("nope".into()));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Failed);
    let p2 = e
        .posta
        .update_post(
            &p.id,
            PostPatch {
                status: Some(PostStatus::Scheduled),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(p2.status, PostStatus::Scheduled);
    assert_eq!(p2.error, None);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    // published posts can't be edited
    assert!(
        e.posta
            .update_post(&p.id, PostPatch::default())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn deleting_a_thread_root_deletes_replies() {
    let e = env();
    let a = e.channel("A").await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id],
            content: "root".into(),
            thread: vec![ThreadItem {
                content: "r".into(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    e.posta.delete_post(&posts[0].id).await.unwrap();
    assert!(e.posta.get_post(&posts[1].id).await.is_err());
}

#[tokio::test]
async fn remove_channel_removes_posts_and_secrets() {
    let e = env();
    let a = e.channel("A").await;
    let p = e
        .schedule(&a.id, "x", t0() + chrono::Duration::hours(1))
        .await;
    let secrets = std::fs::read_to_string(e.dir.path().join("secrets.json")).unwrap();
    assert!(secrets.contains(&a.id));
    e.posta.remove_channel(&a.id).await.unwrap();
    assert!(e.posta.get_post(&p.id).await.is_err());
    let secrets = std::fs::read_to_string(e.dir.path().join("secrets.json")).unwrap();
    assert!(!secrets.contains(&a.id));
    assert!(e.posta.remove_channel(&a.id).await.is_err());
}

#[tokio::test]
async fn media_import_sniffs_and_measures() {
    let e = env();
    let src = tempfile::tempdir().unwrap();
    let m = e.posta.import_media(png(src.path(), 30, 20)).await.unwrap();
    assert_eq!(m.mime, "image/png");
    assert_eq!((m.width, m.height), (Some(30), Some(20)));
    assert!(m.path.ends_with(".png"));
    assert!(
        m.path
            .starts_with(e.dir.path().join("media").to_str().unwrap())
    );
    assert!(std::path::Path::new(&m.path).exists());
    assert_eq!(e.posta.list_media().await.unwrap().len(), 1);

    let txt = src.path().join("a.png");
    std::fs::write(&txt, "not an image").unwrap();
    let err = e.posta.import_media(&txt).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");

    // An attached image reaches the provider.
    let a = e.channel("A").await;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id],
            content: "pic".into(),
            media: vec![m.id.clone()],
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    assert_eq!(p.media[0].id, m.id);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published()[0].media, 1);

    e.posta.delete_media(&m.id).await.unwrap();
    assert!(!std::path::Path::new(&m.path).exists());
    assert!(e.posta.list_media().await.unwrap().is_empty());
}

#[tokio::test]
async fn media_allow_list_accepts_mp4_and_rejects_others() {
    let mp4 = [
        0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'm', b'p', b'4', b'2', 0, 0, 0, 0, b'i',
        b's', b'o', b'm', b'm', b'p', b'4', b'2',
    ];
    assert_eq!(posta_core::media::sniff(&mp4).unwrap().0, "video/mp4");
    let pdf = b"%PDF-1.4\n";
    assert!(posta_core::media::sniff(pdf).is_err());
}

#[tokio::test]
async fn missing_media_file_fails_post() {
    let e = env();
    let src = tempfile::tempdir().unwrap();
    let m = e.posta.import_media(png(src.path(), 4, 4)).await.unwrap();
    let a = e.channel("A").await;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id],
            content: "pic".into(),
            media: vec![m.id.clone()],
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    std::fs::remove_file(&m.path).unwrap();
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("missing"));
    assert_eq!(e.mock.attempts(), 0);
}

#[tokio::test]
async fn json_shape_is_camel_case() {
    let e = env();
    let a = e.channel("A").await;
    let v = serde_json::to_value(&a).unwrap();
    for k in [
        "id",
        "provider",
        "name",
        "username",
        "avatarUrl",
        "disabled",
        "needsReconnect",
        "createdAt",
    ] {
        assert!(v.get(k).is_some(), "channel.{k}");
    }
    let p = e.schedule(&a.id, "x", t0()).await;
    let v = serde_json::to_value(&p).unwrap();
    for k in [
        "id",
        "groupId",
        "channelId",
        "parentId",
        "content",
        "media",
        "settings",
        "status",
        "publishAt",
        "publishedAt",
        "releaseUrl",
        "error",
        "sendFrom",
        "createdAt",
        "updatedAt",
    ] {
        assert!(v.get(k).is_some(), "post.{k}");
    }
    assert_eq!(v["status"], "scheduled");
    assert_eq!(v["sendFrom"], "this_computer");
    assert_eq!(v["publishAt"], "2026-06-01T12:00:00Z");
    let info = serde_json::to_value(&e.posta.providers().await[0]).unwrap();
    assert_eq!(info["authKind"], "fields");
    assert_eq!(info["fields"][0]["kind"], "text");
    let s = serde_json::to_value(e.posta.scheduler_status().await.unwrap()).unwrap();
    assert!(s.get("nextPostAt").is_some() && s.get("lateCount").is_some());
    let np: NewPost = serde_json::from_value(json!({
        "channelIds": [a.id], "content": "c", "mode": "now",
        "thread": [{"content": "t", "media": [], "delayMinutes": 3}]
    }))
    .unwrap();
    assert_eq!(np.thread[0].delay_minutes, Some(3));
    assert_eq!(serde_json::to_value(LateAction::Send).unwrap(), "send");
}
