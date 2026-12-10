//! Bluesky provider against a local mock XRPC server.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use posta_core::providers::bluesky::{self, Bluesky};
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

// ------------------------------------------------------------ mentions

fn actor(i: usize) -> Value {
    if i.is_multiple_of(3) {
        // No display name: the handle stands in.
        json!({ "did": format!("did:plc:a{i}"), "handle": format!("alice{i}.bsky.social") })
    } else {
        json!({
            "did": format!("did:plc:a{i}"), "handle": format!("alice{i}.bsky.social"),
            "displayName": format!("Alice {i}"), "avatar": format!("https://cdn/a{i}.jpg")
        })
    }
}

async fn requests(s: &MockServer, p: &str) -> Vec<Request> {
    s.received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == p)
        .collect()
}

#[tokio::test]
async fn mention_search_uses_search_actors_and_one_session() {
    let s = server().await;
    Mock::given(method("GET"))
        .and(path("/xrpc/app.bsky.actor.searchActors"))
        .and(header("authorization", "Bearer jwt"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            // Bluesky may send more than asked; Posta keeps ten.
            "actors": (0..15).map(actor).collect::<Vec<_>>()
        })))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    let logins = || async {
        requests(&s, "/xrpc/com.atproto.server.createSession")
            .await
            .len()
    };
    assert_eq!(logins().await, 1);

    let r = p.search_mentions(&ch.id, "@ali").await.unwrap();
    assert_eq!(r.message, None);
    assert_eq!(r.items.len(), MAX_MENTION_RESULTS);
    assert_eq!(
        r.items[0],
        MentionCandidate {
            id: "alice0.bsky.social".into(),
            label: "alice0.bsky.social".into(),
            handle: Some("@alice0.bsky.social".into()),
            avatar_url: None,
        }
    );
    assert_eq!(r.items[1].label, "Alice 1");
    assert_eq!(r.items[1].avatar_url.as_deref(), Some("https://cdn/a1.jpg"));
    let q = requests(&s, "/xrpc/app.bsky.actor.searchActors").await;
    let pairs: Vec<(String, String)> = q[0].url.query_pairs().into_owned().collect();
    assert_eq!(
        pairs,
        vec![("q".into(), "ali".into()), ("limit".into(), "10".into())]
    );

    p.search_mentions(&ch.id, "alic").await.unwrap();
    assert_eq!(logins().await, 2, "searches share one sign-in");
    assert_eq!(
        requests(&s, "/xrpc/app.bsky.actor.searchActors")
            .await
            .len(),
        2
    );
}

#[tokio::test]
async fn mention_search_empty_expired_and_rate_limited() {
    let s = server().await;
    // First answer: the kept session expired. Then nothing found. Then a rate limit.
    Mock::given(path("/xrpc/app.bsky.actor.searchActors"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": "ExpiredToken", "message": "Token has expired"})),
        )
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(path("/xrpc/app.bsky.actor.searchActors"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"actors": []})))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(path("/xrpc/app.bsky.actor.searchActors"))
        .respond_with(
            ResponseTemplate::new(429).set_body_json(
                json!({"error": "RateLimitExceeded", "message": "Rate Limit Exceeded"}),
            ),
        )
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();

    let r = p.search_mentions(&ch.id, "nobody").await.unwrap();
    assert_eq!(r, MentionSearch::default());
    // connect + first search + the new sign-in after ExpiredToken.
    assert_eq!(
        requests(&s, "/xrpc/com.atproto.server.createSession")
            .await
            .len(),
        3
    );

    let r = p.search_mentions(&ch.id, "nobody").await.unwrap();
    assert!(r.items.is_empty());
    assert_eq!(
        r.message.as_deref(),
        Some("Bluesky is limiting searches right now. Wait a minute, then type again.")
    );
    assert_eq!(
        requests(&s, "/xrpc/app.bsky.actor.searchActors")
            .await
            .len(),
        3,
        "no retry"
    );
}

#[tokio::test]
async fn mention_search_wrong_password_is_a_sentence() {
    let s = server().await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    s.reset().await;
    Mock::given(path("/xrpc/com.atproto.server.createSession"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "AuthenticationRequired", "message": "Invalid identifier or password"
        })))
        .mount(&s)
        .await;
    let r = p.search_mentions(&ch.id, "alice").await.unwrap();
    assert_eq!(
        r.message.as_deref(),
        Some("Bluesky rejected the identifier or app password; reconnect the channel.")
    );
    assert!(p.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn handles_in_posts_become_mention_facets() {
    let s = server().await;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(Records(AtomicUsize::new(0)))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/xrpc/com.atproto.identity.resolveHandle"))
        .and(wiremock::matchers::query_param(
            "handle",
            "alice.bsky.social",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"did": "did:plc:alice"})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/xrpc/com.atproto.identity.resolveHandle"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "InvalidRequest", "message": "Unable to resolve handle"
        })))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    // As the composer stores a picked mention.
    let html = r#"<p>Hé <span data-mention-id="alice.bsky.social" data-mention-label="Alice" data-mention-platform="bluesky">@Alice</span> and @ghost.bsky.social</p>"#;
    let post = p
        .create_post(NewPost {
            channel_ids: vec![ch.id],
            content: html.into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    p.tick().await.unwrap();
    let got = p.get_post(&post.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let recs = bodies(&s, "/xrpc/com.atproto.repo.createRecord").await;
    let text = "Hé @alice.bsky.social and @ghost.bsky.social";
    assert_eq!(recs[0]["record"]["text"], text);
    assert_eq!(
        recs[0]["record"]["facets"],
        json!([{
            "index": { "byteStart": 4, "byteEnd": 22 },
            "features": [{ "$type": "app.bsky.richtext.facet#mention", "did": "did:plc:alice" }],
        }])
    );
    assert_eq!(&text[4..22], "@alice.bsky.social");
}

// ------------------------------------------------- publish at most once

/// The first createRecord creates the record and answers `status`.
struct Flaky {
    created: Arc<AtomicUsize>,
    status: u16,
}
impl Respond for Flaky {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.created.fetch_add(1, Ordering::SeqCst) + 1;
        if n == 1 {
            return ResponseTemplate::new(self.status).set_body_string("upstream timed out");
        }
        ResponseTemplate::new(200).set_body_json(json!({
            "uri": format!("at://did:plc:abc/app.bsky.feed.post/rkey{n}"), "cid": format!("cid{n}"),
        }))
    }
}

/// Publishes once through a createRecord that fails with `status` after
/// creating the record; getRecord finds it afterwards when `readable`.
async fn publish_with_flaky_create(status: u16, readable: bool) -> (MockServer, usize, Post) {
    let s = server().await;
    let created = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(Flaky {
            created: created.clone(),
            status,
        })
        .mount(&s)
        .await;
    let seen = created.clone();
    Mock::given(method("GET"))
        .and(path("/xrpc/com.atproto.repo.getRecord"))
        .respond_with(move |req: &Request| {
            let rkey = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "rkey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            if readable && seen.load(Ordering::SeqCst) > 0 {
                ResponseTemplate::new(200).set_body_json(json!({
                    "uri": format!("at://did:plc:abc/app.bsky.feed.post/{rkey}"),
                    "cid": "cid-first", "value": {},
                }))
            } else {
                ResponseTemplate::new(400).set_body_json(json!({
                    "error": "RecordNotFound", "message": "Could not locate record"
                }))
            }
        })
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(dir.path(), RecordingSleeper::new());
    let ch = p.add_channel("bluesky", fields(&s.uri())).await.unwrap();
    let post = p
        .create_post(NewPost {
            channel_ids: vec![ch.id],
            content: "hello once".into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    p.tick().await.unwrap();
    p.tick().await.unwrap();
    let post = p.get_post(&post.id).await.unwrap();
    (s, created.load(Ordering::SeqCst), post)
}

#[tokio::test]
async fn publish_answered_with_a_5xx_is_never_sent_again() {
    // The review's probe: createRecord created the post, then answered 500
    // (sent again before the fix) or 504 (a plain failure before the fix,
    // which could be scheduled again by hand).
    for status in [500, 502, 503, 504] {
        let (_s, requests, post) = publish_with_flaky_create(status, false).await;
        assert_eq!(requests, 1, "HTTP {status}: createRecord sent once");
        assert_eq!(post.status, PostStatus::NeedsReview, "HTTP {status}");
        let err = post.error.unwrap();
        assert!(err.contains("Check the account"), "{err}");
        assert!(err.contains(&format!("HTTP {status}")), "{err}");
    }
}

#[tokio::test]
async fn publish_answered_with_a_5xx_but_created_is_published() {
    let (s, requests, post) = publish_with_flaky_create(500, true).await;
    assert_eq!(requests, 1);
    assert_eq!(post.status, PostStatus::Published, "{:?}", post.error);
    let rkey = bluesky::record_key("app.bsky.feed.post", &post.id);
    assert_eq!(
        post.release_url.as_deref(),
        Some(format!("https://bsky.app/profile/me.bsky.social/post/{rkey}").as_str())
    );
    let sent = bodies(&s, "/xrpc/com.atproto.repo.createRecord").await;
    assert_eq!(sent[0]["rkey"], json!(rkey), "Posta fixes the record key");
}

#[tokio::test]
async fn record_already_there_is_not_created_again() {
    // A repeat (a crash before the answer was saved, a post sent again by
    // hand): the record under the post's key is the earlier attempt.
    let s = server().await;
    Mock::given(method("GET"))
        .and(path("/xrpc/com.atproto.repo.getRecord"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "uri": "at://did:plc:abc/app.bsky.feed.post/3kexisting22", "cid": "cid-old", "value": {},
        })))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(Records(AtomicUsize::new(0)))
        .expect(0)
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
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://bsky.app/profile/me.bsky.social/post/3kexisting22")
    );
}

#[test]
fn record_keys_are_fixed_tids() {
    const CHARS: &str = "234567abcdefghijklmnopqrstuvwxyz";
    let a = bluesky::record_key("app.bsky.feed.post", "post-1");
    assert_eq!(a, bluesky::record_key("app.bsky.feed.post", "post-1"));
    assert_ne!(a, bluesky::record_key("app.bsky.feed.post", "post-2"));
    assert_ne!(a, bluesky::record_key("app.bsky.feed.repost", "post-1"));
    for k in ["a", "b", "c", "a-much-longer-id-1234567890"] {
        let t = bluesky::record_key("app.bsky.feed.post", k);
        // TID syntax: 13 characters of the sortable base-32 alphabet, the
        // top bit 0.
        assert_eq!(t.len(), 13, "{t}");
        let v = t.chars().fold(0u64, |acc, c| {
            (acc << 5) | CHARS.find(c).expect("TID character") as u64
        });
        assert!(
            "234567abcdefghij".contains(t.chars().next().unwrap()),
            "{t}"
        );
        // A microsecond time from 2023 on, before mid-2024.
        let micros = v >> 10;
        assert!(micros >= 1_672_531_200_000_000, "{t}");
        assert!(micros < 1_672_531_200_000_000 + (1u64 << 45), "{t}");
    }
}
