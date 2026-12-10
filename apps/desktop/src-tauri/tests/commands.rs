//! The command layer against a real `Posta` on a temp data dir, with the mock
//! provider and file secrets. No window is needed: the Tauri commands are thin
//! wrappers over these `ops` functions.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use posta_core::{NewPost, PostMode, PostPatch, PostStatus, Posta, ThreadItem};
use posta_desktop_lib::changes;
use posta_desktop_lib::commands::{
    ops, AddChannelArgs, IdArgs, ImportMediaArgs, ListPostsArgs, SetChannelDisabledArgs,
    SetLateWindowArgs, UpdatePostArgs,
};
use serde_json::json;

/// A 1x1 transparent PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn open(dir: &std::path::Path) -> Posta {
    // Same values in every test, so parallel tests do not disagree.
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    Posta::open(dir).expect("open posta")
}

#[tokio::test(flavor = "multi_thread")]
async fn mock_channel_post_now_publishes_after_a_tick() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());

    let providers = ops::providers(&posta).await.unwrap();
    assert!(
        providers.iter().any(|p| p.id == "mock"),
        "mock provider listed"
    );

    let fields = json!({ "name": "Tester" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    assert_eq!(ch.provider, "mock");
    assert_eq!(ops::channels(&posta).await.unwrap().len(), 1);

    let png = dir.path().join("pic.png");
    std::fs::write(&png, PNG).unwrap();
    let media = ops::import_media(
        &posta,
        ImportMediaArgs {
            path: png.to_string_lossy().into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(media.mime, "image/png");
    assert!(std::path::Path::new(&media.path).exists());
    assert!(media
        .path
        .starts_with(&*dir.path().join("media").to_string_lossy()));
    assert_eq!(ops::list_media(&posta).await.unwrap().len(), 1);

    let created = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hello from the command layer".into(),
            media: vec![media.id.clone()],
            thread: vec![ThreadItem {
                content: "and a reply".into(),
                media: vec![],
                delay_minutes: Some(0),
            }],
            mode: PostMode::Now,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(created.len(), 2);
    assert_eq!(created[0].media[0].id, media.id);
    assert_eq!(created[0].media[0].mime, "image/png");

    // Root first, then the reply once its parent is published.
    posta.tick().await.unwrap();
    posta.tick().await.unwrap();

    let all = ops::list_posts(&posta, ListPostsArgs::default())
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    for p in &all {
        assert_eq!(p.status, PostStatus::Published, "{p:?}");
        assert!(p.published_at.is_some());
    }
    let published = ops::list_posts(
        &posta,
        ListPostsArgs {
            status: Some(PostStatus::Published),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(published.len(), 2);

    // Published posts can't be edited; the message is readable.
    let err = ops::update_post(
        &posta,
        UpdatePostArgs {
            id: created[0].id.clone(),
            patch: PostPatch {
                content: Some("changed".into()),
                ..Default::default()
            },
        },
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("A published post"), "{err}");

    let status = ops::scheduler_status(&posta).await.unwrap();
    assert_eq!(status.late_count, 0);
    assert!(ops::late_posts(&posta).await.unwrap().is_empty());

    ops::delete_media(&posta, IdArgs { id: media.id })
        .await
        .unwrap();
    assert!(ops::list_media(&posta).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn drafts_patch_and_late_window() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Drafter" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();

    let draft = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "draft".into(),
            mode: PostMode::Draft,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .remove(0);
    assert_eq!(draft.status, PostStatus::Draft);

    // The patch shape the frontend sends deserializes into PostPatch.
    let patch: PostPatch = serde_json::from_value(json!({
        "content": "edited",
        "media": [],
        "publishAt": "2099-01-01T10:00:00.000Z",
        "status": "scheduled"
    }))
    .unwrap();
    let p = ops::update_post(
        &posta,
        UpdatePostArgs {
            id: draft.id.clone(),
            patch,
        },
    )
    .await
    .unwrap();
    assert_eq!(p.content, "edited");
    assert_eq!(p.status, PostStatus::Scheduled);

    // list_posts args from the frontend: bounds optional, null allowed.
    let args: ListPostsArgs = serde_json::from_value(
        json!({ "from": "2098-12-31T00:00:00.000Z", "to": null, "status": null }),
    )
    .unwrap();
    assert_eq!(ops::list_posts(&posta, args).await.unwrap().len(), 1);

    assert_eq!(ops::late_window_minutes(&posta).await.unwrap(), 10);
    ops::set_late_window_minutes(&posta, SetLateWindowArgs { minutes: 30 })
        .await
        .unwrap();
    assert_eq!(ops::late_window_minutes(&posta).await.unwrap(), 30);
    let err = ops::set_late_window_minutes(&posta, SetLateWindowArgs { minutes: -1 })
        .await
        .unwrap_err();
    assert_eq!(err, "The window can't be negative");

    ops::remove_channel(&posta, IdArgs { id: ch.id })
        .await
        .unwrap();
    assert!(ops::list_posts(&posta, ListPostsArgs::default())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn watcher_reports_status_changes() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Watcher" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();

    let hits = Arc::new(AtomicUsize::new(0));
    let (stop, rx) = tokio::sync::watch::channel(false);
    let h = hits.clone();
    let task = tokio::spawn(changes::watch_changes(
        posta.clone(),
        rx,
        Duration::from_millis(50),
        move || {
            h.fetch_add(1, Ordering::SeqCst);
        },
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no change, no event");

    ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id],
            content: "now".into(),
            mode: PostMode::Now,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    posta.tick().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(hits.load(Ordering::SeqCst) >= 1, "event after publish");

    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_can_be_turned_off_and_on() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Switch" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    assert!(!ch.disabled);

    // The args shape the frontend sends.
    let args: SetChannelDisabledArgs =
        serde_json::from_value(json!({ "id": ch.id, "disabled": true })).unwrap();
    let off = ops::set_channel_disabled(&posta, args).await.unwrap();
    assert!(off.disabled);
    assert!(ops::channels(&posta).await.unwrap()[0].disabled);

    let on = ops::set_channel_disabled(
        &posta,
        SetChannelDisabledArgs {
            id: ch.id.clone(),
            disabled: false,
        },
    )
    .await
    .unwrap();
    assert!(!on.disabled);

    let missing = ops::set_channel_disabled(
        &posta,
        SetChannelDisabledArgs {
            id: "nope".into(),
            disabled: true,
        },
    )
    .await
    .unwrap_err();
    assert!(missing.starts_with("Could not find"), "{missing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn attempts_lists_the_send_log() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Logger" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    let post = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "log me".into(),
            mode: PostMode::Now,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .remove(0);

    // Nothing tried yet.
    let none = ops::attempts(
        &posta,
        IdArgs {
            id: post.id.clone(),
        },
    )
    .await
    .unwrap();
    assert!(none.is_empty(), "{none:?}");

    posta.tick().await.unwrap();
    let log = ops::attempts(
        &posta,
        IdArgs {
            id: post.id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].attempt, 1);
    // camelCase JSON for the UI.
    let v = serde_json::to_value(&log[0]).unwrap();
    assert!(v.get("attempt").is_some() && v.get("outcome").is_some() && v.get("message").is_some());

    let err = ops::attempts(&posta, IdArgs { id: "nope".into() })
        .await
        .unwrap_err();
    assert!(err.starts_with("Could not find"), "{err}");
}
