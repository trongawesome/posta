//! The calendar commands (list view query, moving posts, media search) and
//! `list_posts` with `search`, against a real `Posta` on a temp data dir,
//! with the frontend's JSON shapes.

use posta_core::{NewPost, PostMode, PostStatus};
use posta_desktop_lib::calendar_commands::{ops, MovePostArgs, QueryPostsArgs, SearchMediaArgs};
use posta_desktop_lib::commands::{
    ops as core_ops, AddChannelArgs, ImportMediaArgs, ListPostsArgs,
};
use serde_json::json;

/// A 1x1 PNG that decodes.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[tokio::test]
async fn calendar_commands() {
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();
    let fields = json!({ "name": "Studio" }).as_object().unwrap().clone();
    let ch = core_ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    // Stored times keep milliseconds.
    let at = chrono::SubsecRound::trunc_subsecs(chrono::Utc::now() + chrono::Duration::days(30), 0);
    let mk = |text: &str, mode: PostMode, at: chrono::DateTime<chrono::Utc>| NewPost {
        channel_ids: vec![ch.id.clone()],
        content: text.into(),
        publish_at: Some(at),
        mode,
        ..Default::default()
    };
    let sched = posta
        .create_post(mk(
            "<p>Winter MARKET on Thursday</p>",
            PostMode::Schedule,
            at,
        ))
        .await
        .unwrap()
        .remove(0);
    posta
        .create_post(mk(
            "Draft about kilns",
            PostMode::Draft,
            at + chrono::Duration::hours(1),
        ))
        .await
        .unwrap();

    // list_posts with a search, as the calendar sends it.
    let a: ListPostsArgs = serde_json::from_value(
        json!({ "from": null, "to": null, "status": null, "tag": null, "search": "market" }),
    )
    .unwrap();
    let found = core_ops::list_posts(&posta, a).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, sched.id);
    let a: ListPostsArgs = serde_json::from_value(json!({ "search": "studio" })).unwrap();
    assert_eq!(core_ops::list_posts(&posta, a).await.unwrap().len(), 2);

    // The list view: a tab, newest first, paged.
    let a: QueryPostsArgs = serde_json::from_value(json!({
        "query": { "status": "draft", "rootsOnly": true, "newestFirst": true, "limit": 10, "offset": 0, "search": "KILN" }
    }))
    .unwrap();
    let page = ops::query_posts(&posta, a).await.unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].status, PostStatus::Draft);
    let a: QueryPostsArgs =
        serde_json::from_value(json!({ "query": { "needsAttention": true } })).unwrap();
    assert_eq!(ops::query_posts(&posta, a).await.unwrap().total, 0);
    let a: QueryPostsArgs = serde_json::from_value(json!({})).unwrap();
    assert_eq!(ops::query_posts(&posta, a).await.unwrap().total, 2);

    // Moving: a new time, then undo; the past is refused with a sentence.
    let later = at + chrono::Duration::days(2);
    let a: MovePostArgs = serde_json::from_value(json!({ "id": sched.id, "at": later })).unwrap();
    assert_eq!(
        ops::move_post(&posta, a).await.unwrap().publish_at,
        Some(later)
    );
    let a: MovePostArgs = serde_json::from_value(json!({ "id": sched.id, "at": at })).unwrap();
    assert_eq!(
        ops::move_post(&posta, a).await.unwrap().publish_at,
        Some(at)
    );
    let a: MovePostArgs =
        serde_json::from_value(json!({ "id": sched.id, "at": "2001-01-01T00:00:00Z" })).unwrap();
    let err = ops::move_post(&posta, a).await.unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.starts_with("That time has passed"), "{err}");
    let a: MovePostArgs = serde_json::from_value(json!({ "id": "missing", "at": null })).unwrap();
    assert_eq!(
        ops::move_post(&posta, a).await.unwrap_err().code,
        "not_found"
    );

    // Media search by file name.
    for name in ["Team Photo.png", "logo.png"] {
        let p = dir.path().join(name);
        std::fs::write(&p, PNG).unwrap();
        core_ops::import_media(
            &posta,
            ImportMediaArgs {
                path: p.to_string_lossy().into(),
            },
        )
        .await
        .unwrap();
    }
    let a: SearchMediaArgs =
        serde_json::from_value(json!({ "search": "team", "limit": 20, "offset": 0 })).unwrap();
    let page = ops::search_media(&posta, a).await.unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].name.as_deref(), Some("Team Photo.png"));
    let v = serde_json::to_value(&page.items[0]).unwrap();
    assert_eq!(v["name"], "Team Photo.png");
    let a: SearchMediaArgs = serde_json::from_value(json!({})).unwrap();
    assert_eq!(ops::search_media(&posta, a).await.unwrap().total, 2);
}
