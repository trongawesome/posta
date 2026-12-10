//! The automation commands (feeds, webhooks, local API, media from a URL)
//! against a real `Posta` on a temp data dir, with the frontend's JSON
//! shapes. Feeds and webhook receivers are local wiremock servers.

use posta_desktop_lib::automation_commands::{
    ops, SaveFeedArgs, SaveWebhookArgs, SetLocalApiArgs, UrlArgs,
};
use posta_desktop_lib::commands::{ops as core_ops, AddChannelArgs, IdArgs};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn id(id: &str) -> IdArgs {
    IdArgs { id: id.into() }
}

#[tokio::test]
async fn automation_commands() {
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();
    let fields = json!({ "name": "Alice" }).as_object().unwrap().clone();
    let ch = core_ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();

    // ---- feeds
    let server = MockServer::start().await;
    let rss = |ids: &[&str]| {
        let items: String = ids
            .iter()
            .map(|i| format!("<item><title>T{i}</title><link>https://b.example/{i}</link></item>"))
            .collect();
        format!("<rss><channel><title>Blog</title>{items}</channel></rss>")
    };
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(rss(&["1"]), "application/rss+xml"))
        .mount(&server)
        .await;
    let a: SaveFeedArgs = serde_json::from_value(json!({ "feed": {
        "url": format!("{}/feed", server.uri()),
        "channelIds": [ch.id],
        "template": "{title} {link}",
        "mode": "draft",
        "intervalMinutes": 30,
    }}))
    .unwrap();
    let feed = ops::save_feed(&posta, a).await.unwrap();
    assert_eq!((feed.title.as_str(), feed.interval_minutes), ("Blog", 30));
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(rss(&["2", "1"]), "application/rss+xml"),
        )
        .mount(&server)
        .await;
    let check = ops::check_feed(&posta, id(&feed.id)).await.unwrap();
    assert_eq!(check.posts.len(), 1);
    assert_eq!(check.posts[0].content, "T2 https://b.example/2");
    let v = serde_json::to_value(&check).unwrap();
    assert_eq!(v["feed"]["postedCount"], 1);
    assert_eq!(ops::feeds(&posta).await.unwrap().len(), 1);
    // Too-frequent checks are refused, with a sentence for the person.
    let bad: SaveFeedArgs = serde_json::from_value(json!({ "feed": {
        "id": feed.id, "url": feed.url, "channelIds": [ch.id], "intervalMinutes": 1,
    }}))
    .unwrap();
    let err = ops::save_feed(&posta, bad).await.unwrap_err();
    assert!(err.message.contains("15"), "{}", err.message);
    ops::remove_feed(&posta, id(&feed.id)).await.unwrap();
    assert!(ops::feeds(&posta).await.unwrap().is_empty());

    // ---- webhooks
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let a: SaveWebhookArgs = serde_json::from_value(json!({ "webhook": {
        "name": "Zap",
        "url": format!("{}/hook", server.uri()),
        "events": ["post.published", "post.failed"],
        "secret": "a-secret-of-sixteen+",
    }}))
    .unwrap();
    let h = ops::save_webhook(&posta, a).await.unwrap();
    let v = serde_json::to_value(&h).unwrap();
    assert_eq!(v["hasSecret"], true);
    assert!(!v.to_string().contains("a-secret-of-sixteen"));
    let d = ops::test_webhook(&posta, id(&h.id)).await.unwrap();
    assert_eq!(d.outcome, "delivered");
    let log = ops::webhook_deliveries(&posta, id(&h.id)).await.unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        ops::webhooks(&posta).await.unwrap()[0]
            .last_delivery
            .as_ref()
            .unwrap()
            .outcome,
        "delivered"
    );
    ops::remove_webhook(&posta, id(&h.id)).await.unwrap();

    // ---- local API: off by default; on makes a key, shown once.
    let s = ops::local_api_status(&posta).await.unwrap();
    assert!(!s.enabled && !s.running);
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let a: SetLocalApiArgs =
        serde_json::from_value(json!({ "enabled": true, "port": port })).unwrap();
    let change = ops::set_local_api(&posta, a).await.unwrap();
    assert!(change.status.running, "{:?}", change.status);
    assert!(change.token.unwrap().starts_with("posta_"));
    let again = ops::regenerate_local_api_token(&posta).await.unwrap();
    assert!(again.starts_with("posta_"));
    let a: SetLocalApiArgs = serde_json::from_value(json!({ "enabled": false })).unwrap();
    let off = ops::set_local_api(&posta, a).await.unwrap();
    assert!(!off.status.running && off.token.is_none());
    let a: SetLocalApiArgs =
        serde_json::from_value(json!({ "enabled": true, "port": 80 })).unwrap();
    assert!(ops::set_local_api(&posta, a).await.is_err());

    // ---- media from a URL: the person typed it, so this computer is fine.
    Mock::given(path("/p.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(PNG.to_vec(), "image/png"))
        .mount(&server)
        .await;
    let m = ops::upload_media_from_url(
        &posta,
        UrlArgs {
            url: format!(" {}/p.png ", server.uri()),
        },
    )
    .await
    .unwrap();
    assert_eq!(m.mime, "image/png");
    let err = ops::upload_media_from_url(
        &posta,
        UrlArgs {
            url: "ftp://example.com/a.png".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(err.message.contains("http"), "{}", err.message);
}
