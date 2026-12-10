//! Mastodon provider against a local mock server.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use posta_core::providers::http::HttpClient;
use posta_core::providers::mastodon::Mastodon;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

struct Statuses(AtomicUsize);
impl Respond for Statuses {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        ResponseTemplate::new(200).set_body_json(json!({
            "id": format!("{n}00"), "url": format!("https://m.example/@me/{n}00")
        }))
    }
}

async fn server() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/accounts/verify_credentials"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "42", "username": "me", "acct": "me", "display_name": "Me Myself",
            "avatar": "https://m.example/a.png"
        })))
        .mount(&s)
        .await;
    s
}

fn posta(dir: &std::path::Path, http: HttpClient) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(
        Mastodon::new(http).allow_local_servers_for_tests(),
    ));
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

fn fields(url: &str, token: &str) -> Fields {
    let mut f = Fields::new();
    f.insert("instanceUrl".into(), json!(format!("{url}/")));
    f.insert("accessToken".into(), json!(token));
    f
}

async fn post_now(
    p: &Posta,
    ch: &str,
    text: &str,
    media: Vec<String>,
    thread: Vec<ThreadItem>,
) -> Vec<Post> {
    p.create_post(NewPost {
        channel_ids: vec![ch.into()],
        content: text.into(),
        media,
        thread,
        mode: PostMode::Now,
        ..Default::default()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn connect_verifies_token() {
    let s = server().await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(
        dir.path(),
        HttpClient::new(Arc::new(RecordingSleeper::new())),
    );
    let ch = p
        .add_channel("mastodon", fields(&s.uri(), "tok"))
        .await
        .unwrap();
    assert_eq!(ch.name, "Me Myself");
    assert_eq!(ch.username.as_deref(), Some("me"));

    // A bad token is refused at connect time.
    let err = p.add_channel("mastodon", fields(&s.uri(), "bad")).await;
    assert!(err.is_err());
}

#[tokio::test]
async fn publishes_thread_with_media_and_idempotency_key() {
    let s = server().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/media"))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({"id": "m1", "url": null})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/media/m1"))
        .respond_with(ResponseTemplate::new(206).set_body_json(json!({"id": "m1", "url": null})))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/media/m1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m1", "url": "u"})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/statuses"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(Statuses(AtomicUsize::new(0)))
        .mount(&s)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let sleeper = RecordingSleeper::new();
    let p = posta(dir.path(), HttpClient::new(Arc::new(sleeper.clone())));
    let ch = p
        .add_channel("mastodon", fields(&s.uri(), "tok"))
        .await
        .unwrap();
    let img = dir.path().join("in.png");
    image::RgbImage::new(8, 8)
        .save_with_format(&img, image::ImageFormat::Png)
        .unwrap();
    let m = p.import_media(&img).await.unwrap();

    let posts = post_now(
        &p,
        &ch.id,
        "toot",
        vec![m.id],
        vec![ThreadItem {
            content: "second".into(),
            ..Default::default()
        }],
    )
    .await;
    p.tick().await.unwrap();
    p.tick().await.unwrap();

    let root = p.get_post(&posts[0].id).await.unwrap();
    assert_eq!(root.status, PostStatus::Published, "{:?}", root.error);
    assert_eq!(
        root.release_url.as_deref(),
        Some("https://m.example/@me/100")
    );
    assert_eq!(
        p.get_post(&posts[1].id).await.unwrap().status,
        PostStatus::Published
    );

    let reqs = s.received_requests().await.unwrap();
    let statuses: Vec<_> = reqs
        .iter()
        .filter(|r| r.url.path() == "/api/v1/statuses")
        .collect();
    assert_eq!(statuses.len(), 2);
    let b0: Value = serde_json::from_slice(&statuses[0].body).unwrap();
    assert_eq!(
        b0,
        json!({"status": "toot", "visibility": "public", "media_ids": ["m1"]})
    );
    assert_eq!(
        statuses[0].headers.get("idempotency-key").unwrap(),
        posts[0].id.as_str()
    );
    let b1: Value = serde_json::from_slice(&statuses[1].body).unwrap();
    assert_eq!(
        b1,
        json!({"status": "second", "visibility": "public", "in_reply_to_id": "100"})
    );
    assert_eq!(
        statuses[1].headers.get("idempotency-key").unwrap(),
        posts[1].id.as_str()
    );

    let upload = reqs
        .iter()
        .find(|r| r.url.path() == "/api/v2/media")
        .unwrap();
    let ct = upload
        .headers
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(ct.starts_with("multipart/form-data"), "{ct}");
    // One media-processing poll wait.
    assert_eq!(
        sleeper.waits(),
        vec![Duration::from_secs(2), Duration::from_secs(2)]
    );
}

#[tokio::test]
async fn revoked_token_disconnects_channel() {
    let s = server().await;
    Mock::given(path("/api/v1/statuses"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"error": "The access token was revoked"})),
        )
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(
        dir.path(),
        HttpClient::new(Arc::new(RecordingSleeper::new())),
    );
    let ch = p
        .add_channel("mastodon", fields(&s.uri(), "tok"))
        .await
        .unwrap();
    let post = post_now(&p, &ch.id, "x", vec![], vec![]).await.remove(0);
    p.tick().await.unwrap();
    let got = p.get_post(&post.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Failed);
    assert!(p.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn validation_error_fails_with_platform_message() {
    let s = server().await;
    Mock::given(path("/api/v1/statuses"))
        .respond_with(ResponseTemplate::new(422).set_body_json(
            json!({"error": "Validation failed: Text character limit of 500 exceeded"}),
        ))
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = posta(
        dir.path(),
        HttpClient::new(Arc::new(RecordingSleeper::new())),
    );
    let ch = p
        .add_channel("mastodon", fields(&s.uri(), "tok"))
        .await
        .unwrap();
    let post = post_now(&p, &ch.id, "x", vec![], vec![]).await.remove(0);
    p.tick().await.unwrap();
    let got = p.get_post(&post.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("character limit"));
}

#[tokio::test]
async fn slow_publish_is_needs_review_not_retried() {
    let s = server().await;
    Mock::given(path("/api/v1/statuses"))
        .respond_with(Statuses(AtomicUsize::new(0)).delay())
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let http =
        HttpClient::new(Arc::new(RecordingSleeper::new())).with_timeout(Duration::from_millis(300));
    let p = posta(dir.path(), http);
    let ch = p
        .add_channel("mastodon", fields(&s.uri(), "tok"))
        .await
        .unwrap();
    let post = post_now(&p, &ch.id, "x", vec![], vec![]).await.remove(0);
    p.tick().await.unwrap();
    let got = p.get_post(&post.id).await.unwrap();
    assert_eq!(got.status, PostStatus::NeedsReview);
    p.tick().await.unwrap();
    let n = s
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/v1/statuses")
        .count();
    assert_eq!(n, 1, "never re-sent");
}

struct Delayed(Statuses);
impl Statuses {
    fn delay(self) -> Delayed {
        Delayed(self)
    }
}
impl Respond for Delayed {
    fn respond(&self, r: &Request) -> ResponseTemplate {
        self.0.respond(r).set_delay(Duration::from_secs(3))
    }
}
