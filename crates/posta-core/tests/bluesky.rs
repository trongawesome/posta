//! Bluesky provider against a local mock XRPC server.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use posta_core::providers::bluesky::Bluesky;
use posta_core::providers::http::HttpClient;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

struct Records(AtomicUsize);
impl Respond for Records {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        ResponseTemplate::new(200).set_body_json(json!({
            "uri": format!("at://did:plc:abc/app.bsky.feed.post/rkey{n}"),
            "cid": format!("cid{n}"),
        }))
    }
}

async fn server() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.server.createSession"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "accessJwt": "jwt", "refreshJwt": "r", "handle": "me.bsky.social", "did": "did:plc:abc"
        })))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/xrpc/app.bsky.actor.getProfile"))
        .and(header("authorization", "Bearer jwt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "displayName": "Me", "avatar": "https://cdn/a.jpg", "handle": "me.bsky.social"
        })))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.repo.uploadBlob"))
        .and(header("content-type", "image/png"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "blob": { "$type": "blob", "ref": { "$link": "bafy" }, "mimeType": "image/png", "size": 10 }
        })))
        .mount(&s)
        .await;
    s
}

fn posta(dir: &std::path::Path, sleeper: RecordingSleeper) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(Bluesky::new(HttpClient::new(Arc::new(sleeper)))));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(MockClock::new(common::t0())),
            secrets: Box::new(MemorySecretStore::default()),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

fn fields(service: &str) -> Fields {
    let mut f = Fields::new();
    f.insert("service".into(), json!(service));
    f.insert("identifier".into(), json!("@me.bsky.social"));
    f.insert("password".into(), json!("app-pass"));
    f
}

async fn bodies(s: &MockServer, p: &str) -> Vec<Value> {
    s.received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == p)
        .map(|r| serde_json::from_slice(&r.body).unwrap_or(Value::Null))
        .collect()
}

#[tokio::test]
async fn connect_reads_profile() {
    let s = server().await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    assert_eq!(ch.name, "Me");
    assert_eq!(ch.username.as_deref(), Some("me.bsky.social"));
    assert_eq!(ch.avatar_url.as_deref(), Some("https://cdn/a.jpg"));
    let login = bodies(&s, "/xrpc/com.atproto.server.createSession").await;
    assert_eq!(
        login[0],
        json!({"identifier": "me.bsky.social", "password": "app-pass"})
    );
}

#[tokio::test]
async fn wrong_password_on_connect_is_an_error() {
    let s = MockServer::start().await;
    Mock::given(path("/xrpc/com.atproto.server.createSession"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "AuthenticationRequired", "message": "Invalid identifier or password"
        })))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let err = p
        .add_channel("bluesky", fields(&s.uri()))
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::Provider(ProviderError::Disconnected(_))),
        "{err}"
    );
    assert!(p.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn publishes_thread_with_image_and_facets() {
    let s = server().await;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.repo.createRecord"))
        .and(header("authorization", "Bearer jwt"))
        .respond_with(Records(AtomicUsize::new(0)))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();

    let img = dir.path().join("in.png");
    image::RgbImage::new(40, 30)
        .save_with_format(&img, image::ImageFormat::Png)
        .unwrap();
    let m = p.import_media(&img).await.unwrap();

    let posts = p
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Read https://example.com/x #rust".into(),
            media: vec![m.id],
            thread: vec![ThreadItem {
                content: "reply".into(),
                ..Default::default()
            }],
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap();
    p.tick().await.unwrap();
    p.tick().await.unwrap();

    let root = p.get_post(&posts[0].id).await.unwrap();
    assert_eq!(root.status, PostStatus::Published, "{:?}", root.error);
    assert_eq!(
        root.release_url.as_deref(),
        Some("https://bsky.app/profile/me.bsky.social/post/rkey1")
    );
    let reply = p.get_post(&posts[1].id).await.unwrap();
    assert_eq!(reply.status, PostStatus::Published, "{:?}", reply.error);

    let recs = bodies(&s, "/xrpc/com.atproto.repo.createRecord").await;
    assert_eq!(recs.len(), 2);
    let r0 = &recs[0];
    assert_eq!(r0["repo"], "did:plc:abc");
    assert_eq!(r0["collection"], "app.bsky.feed.post");
    assert_eq!(r0["record"]["text"], "Read https://example.com/x #rust");
    assert_eq!(
        r0["record"]["facets"][0]["features"][0]["uri"],
        "https://example.com/x"
    );
    assert_eq!(
        r0["record"]["facets"][0]["index"],
        json!({"byteStart": 5, "byteEnd": 26})
    );
    assert_eq!(r0["record"]["facets"][1]["features"][0]["tag"], "rust");
    assert_eq!(r0["record"]["embed"]["$type"], "app.bsky.embed.images");
    assert_eq!(
        r0["record"]["embed"]["images"][0]["image"]["ref"]["$link"],
        "bafy"
    );
    assert_eq!(
        r0["record"]["embed"]["images"][0]["aspectRatio"],
        json!({"width": 40, "height": 30})
    );
    assert!(r0["record"].get("reply").is_none());

    let r1 = &recs[1];
    assert_eq!(r1["record"]["text"], "reply");
    let parent = json!({"uri": "at://did:plc:abc/app.bsky.feed.post/rkey1", "cid": "cid1"});
    assert_eq!(r1["record"]["reply"]["root"], parent);
    assert_eq!(r1["record"]["reply"]["parent"], parent);
    assert_eq!(
        bodies(&s, "/xrpc/com.atproto.repo.uploadBlob").await.len(),
        1
    );
}

#[tokio::test]
async fn expired_token_refreshes_then_publishes() {
    let s = server().await;
    Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "ExpiredToken"})))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(Records(AtomicUsize::new(0)))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    let post = p
        .create_post(NewPost {
            channel_ids: vec![ch.id],
            content: "hi".into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    p.tick().await.unwrap();
    assert_eq!(
        p.get_post(&post.id).await.unwrap().status,
        PostStatus::Published
    );
}

#[tokio::test]
async fn rate_limited_publish_waits_and_retries() {
    let s = server().await;
    Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(2)
        .mount(&s)
        .await;
    Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(Records(AtomicUsize::new(0)))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let sleeper = RecordingSleeper::new();
    let p = posta(dir.path(), sleeper.clone());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    let post = p
        .create_post(NewPost {
            channel_ids: vec![ch.id],
            content: "hi".into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    p.tick().await.unwrap();
    assert_eq!(
        p.get_post(&post.id).await.unwrap().status,
        PostStatus::Published
    );
    assert_eq!(sleeper.waits().len(), 2);
}

#[tokio::test]
async fn rejected_post_fails_with_message() {
    let s = server().await;
    Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "InvalidRequest", "message": "Record/text must not be longer than 300 graphemes"
        })))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    let post = p
        .create_post(NewPost {
            channel_ids: vec![ch.id],
            content: "hi".into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    p.tick().await.unwrap();
    let got = p.get_post(&post.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("300 graphemes"));
}

#[tokio::test]
async fn validation_counts_graphemes() {
    let s = server().await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    // 300 family emoji are 300 graphemes but far more chars/bytes.
    let ok = "👨‍👩‍👧".repeat(300);
    let mk = |c: String| NewPost {
        channel_ids: vec![ch.id.clone()],
        content: c,
        mode: PostMode::Now,
        ..Default::default()
    };
    assert!(p.create_post(mk(ok)).await.is_ok());
    let err = p.create_post(mk("a".repeat(301))).await.unwrap_err();
    assert!(err.to_string().contains("300"), "{err}");
}
