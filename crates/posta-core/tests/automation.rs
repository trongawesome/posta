//! Automation (Additions 0.11): feeds, webhooks, the local HTTP API and
//! media from a web address. Feeds and webhook receivers are wiremock
//! servers; time is a `MockClock` and webhook retries a `RecordingSleeper`.

mod common;

use std::sync::Arc;
use std::time::Duration;

use chrono::Duration as Dur;
use common::*;
use posta_core::automation::{self, fetch};
use posta_core::providers::mock::MockProvider;
use posta_core::*;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

// ------------------------------------------------------------------ feeds

fn rss(items: &[(&str, &str)]) -> String {
    let items: String = items
        .iter()
        .map(|(id, title)| {
            format!(
                "<item><title>{title}</title><link>https://blog.example/{id}</link>\
                 <guid>{id}</guid><description>&lt;p&gt;About {title}&lt;/p&gt;</description></item>"
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Blog</title>{items}</channel></rss>"#
    )
}

fn atom(items: &[(&str, &str)]) -> String {
    let entries: String = items
        .iter()
        .map(|(id, title)| {
            format!(
                "<entry><id>urn:{id}</id><title>{title}</title>\
                 <link rel=\"alternate\" href=\"https://atom.example/{id}\"/>\
                 <summary>Sum {title}</summary></entry>"
            )
        })
        .collect();
    format!(r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Atom</title>{entries}</feed>"#)
}

async fn serve(server: &MockServer, body: String) {
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/rss+xml"))
        .mount(server)
        .await;
}

async fn add_feed(e: &Env, server: &MockServer, ch: &Channel, mode: FeedMode) -> Feed {
    e.posta
        .save_feed(FeedInput {
            url: format!("{}/feed", server.uri()),
            channel_ids: vec![ch.id.clone()],
            template: Some("{title} {link}".into()),
            mode,
            ..Default::default()
        })
        .await
        .unwrap()
}

async fn all_posts(e: &Env) -> Vec<Post> {
    e.posta.list_posts(None, None, None).await.unwrap()
}

#[tokio::test]
async fn adding_a_feed_marks_what_is_there_as_seen() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    serve(&server, rss(&[("1", "One"), ("2", "Two")])).await;
    let feed = add_feed(&e, &server, &ch, FeedMode::Draft).await;
    assert_eq!(feed.title, "Blog");
    assert_eq!(e.posta.feed_item_count(&feed.id).await.unwrap(), 2);
    assert_eq!(feed.next_check_at, Some(t0() + Dur::minutes(60)));

    // Not due yet: nothing is fetched.
    assert!(e.posta.poll_feeds().await.unwrap().is_empty());
    // Due: the first check posts nothing.
    e.advance_min(61);
    let checks = e.posta.poll_feeds().await.unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].new_items, 0);
    assert!(all_posts(&e).await.is_empty());
}

#[tokio::test]
async fn new_items_become_drafts_once_even_after_a_restart() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    serve(&server, rss(&[("1", "One")])).await;
    let feed = add_feed(&e, &server, &ch, FeedMode::Draft).await;

    serve(&server, rss(&[("2", "Two"), ("1", "One")])).await;
    let check = e.posta.check_feed(&feed.id).await.unwrap();
    assert_eq!(check.new_items, 1);
    assert_eq!(check.posts.len(), 1);
    let p = &check.posts[0];
    assert_eq!(p.status, PostStatus::Draft);
    assert_eq!(p.content, "Two https://blog.example/2");
    assert_eq!(p.publish_at, None);
    assert_eq!(check.feed.posted_count, 1);

    // Same answer again: nothing new.
    assert!(e.posta.check_feed(&feed.id).await.unwrap().posts.is_empty());

    // A restart (a new Posta on the same data) remembers.
    let dir = e.dir.path().to_path_buf();
    let again = open_at(
        &dir,
        e.clock.clone(),
        Arc::new(MockProvider::new()),
        SchedulerConfig::default(),
    );
    let check = again.check_feed(&feed.id).await.unwrap();
    assert_eq!(check.new_items, 0);
    // A new id for an item already posted (same link) is not posted again.
    let moved = rss(&[("2", "Two")]).replace("<guid>2</guid>", "<guid>two-renamed</guid>");
    serve(&server, moved).await;
    assert!(again.check_feed(&feed.id).await.unwrap().posts.is_empty());
    assert_eq!(again.list_posts(None, None, None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn atom_feeds_work_too() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    serve(&server, atom(&[("a", "Alpha")])).await;
    let feed = e
        .posta
        .save_feed(FeedInput {
            url: format!("{}/feed", server.uri()),
            channel_ids: vec![ch.id.clone()],
            template: Some("{summary} ({link})".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    serve(&server, atom(&[("b", "Beta"), ("a", "Alpha")])).await;
    let check = e.posta.check_feed(&feed.id).await.unwrap();
    assert_eq!(check.posts.len(), 1);
    assert_eq!(check.posts[0].content, "Sum Beta (https://atom.example/b)");
}

#[tokio::test]
async fn conditional_requests_use_the_etag() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .and(header("If-None-Match", "\"v1\""))
        .respond_with(ResponseTemplate::new(304))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", "\"v1\"")
                .insert_header("Last-Modified", "Tue, 08 Dec 2026 10:00:00 GMT")
                .set_body_raw(rss(&[("1", "One")]), "application/rss+xml"),
        )
        .with_priority(2)
        .mount(&server)
        .await;
    let feed = add_feed(&e, &server, &ch, FeedMode::Draft).await;
    let check = e.posta.check_feed(&feed.id).await.unwrap();
    assert!(check.not_modified);
    let reqs = server.received_requests().await.unwrap();
    let last = reqs.last().unwrap();
    assert_eq!(last.headers.get("if-none-match").unwrap(), "\"v1\"");
    assert_eq!(
        last.headers.get("if-modified-since").unwrap(),
        "Tue, 08 Dec 2026 10:00:00 GMT"
    );
}

#[tokio::test]
async fn a_flood_of_items_makes_five_posts_at_most() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    serve(&server, rss(&[("0", "Zero")])).await;
    let feed = add_feed(&e, &server, &ch, FeedMode::Draft).await;
    let ids: Vec<String> = (1..=30).map(|i| i.to_string()).collect();
    let items: Vec<(&str, &str)> = ids.iter().map(|i| (i.as_str(), "Item")).collect();
    serve(&server, rss(&items)).await;
    let check = e.posta.check_feed(&feed.id).await.unwrap();
    assert_eq!(check.new_items, 30);
    assert_eq!(check.posts.len(), automation::MAX_FEED_POSTS_PER_RUN);
    assert_eq!(check.skipped, 25);
    assert!(
        check
            .feed
            .note
            .unwrap()
            .contains("25 more new items were skipped")
    );
    // The newest (first listed) are the ones posted.
    let contents: Vec<String> = check.posts.iter().map(|p| p.content.clone()).collect();
    assert!(contents.contains(&"Item https://blog.example/1".to_string()));
    assert!(!contents.contains(&"Item https://blog.example/30".to_string()));
    // Nothing is left for later.
    assert_eq!(e.posta.check_feed(&feed.id).await.unwrap().new_items, 0);
    assert_eq!(all_posts(&e).await.len(), 5);
}

#[tokio::test]
async fn next_slot_mode_schedules_at_free_slots() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    serve(&server, rss(&[])).await;
    let feed = add_feed(&e, &server, &ch, FeedMode::NextSlot).await;
    serve(&server, rss(&[("2", "Two"), ("1", "One")])).await;
    let check = e.posta.check_feed(&feed.id).await.unwrap();
    assert_eq!(check.posts.len(), 2);
    let mut times: Vec<_> = check.posts.iter().map(|p| p.publish_at.unwrap()).collect();
    assert!(
        check
            .posts
            .iter()
            .all(|p| p.status == PostStatus::Scheduled)
    );
    assert!(times.iter().all(|t| *t > t0()));
    times.dedup();
    assert_eq!(times.len(), 2, "each item takes its own slot");
}

#[tokio::test]
async fn failures_are_recorded_and_wait_longer() {
    let e = env();
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    serve(&server, rss(&[("1", "One")])).await;
    let feed = add_feed(&e, &server, &ch, FeedMode::Draft).await;
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    assert!(e.posta.check_feed(&feed.id).await.is_err());
    let f = e.posta.get_feed(&feed.id).await.unwrap();
    assert_eq!(f.failures, 1);
    assert!(f.last_error.unwrap().contains("500"));
    assert_eq!(f.next_check_at, Some(t0() + Dur::minutes(120)));
}

#[tokio::test]
async fn feeds_refuse_what_is_not_a_web_feed() {
    let e = env();
    let ch = e.channel("A").await;
    let input = |url: &str| FeedInput {
        url: url.into(),
        channel_ids: vec![ch.id.clone()],
        ..Default::default()
    };
    for bad in ["file:///etc/passwd", "ftp://example.com/feed", "not a url"] {
        assert!(e.posta.save_feed(input(bad)).await.is_err(), "{bad}");
    }
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html><body>Hi</body></html>"))
        .mount(&server)
        .await;
    let err = e
        .posta
        .save_feed(input(&format!("{}/page", server.uri())))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not an RSS or Atom feed"), "{err}");
    assert!(e.posta.feeds().await.unwrap().is_empty());

    // Too big a document is not read.
    server.reset().await;
    let huge = "x".repeat((automation::FEED_BODY_LIMIT + 10) as usize);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(huge))
        .mount(&server)
        .await;
    let err = e
        .posta
        .save_feed(input(&format!("{}/big", server.uri())))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("larger than"), "{err}");
}

// --------------------------------------------------------------- webhooks

async fn hook(
    e: &Env,
    server: &MockServer,
    events: &[WebhookEvent],
    secret: Option<&str>,
) -> Webhook {
    e.posta
        .save_webhook(WebhookInput {
            name: "Receiver".into(),
            url: format!("{}/hook", server.uri()),
            events: events.to_vec(),
            secret: secret.map(String::from),
            ..Default::default()
        })
        .await
        .unwrap()
}

fn quick(e: &Env) -> RecordingSleeper {
    let s = RecordingSleeper::new();
    e.posta.set_automation_sleeper(Arc::new(s.clone()));
    s
}

async fn publish_one(e: &Env, ch: &Channel) -> Post {
    let p = e
        .schedule(&ch.id, "Hello", e.clock.now() + Dur::minutes(5))
        .await;
    e.advance_min(5);
    e.posta.tick().await.unwrap();
    e.posta.flush_webhooks().await;
    e.post(&p.id).await
}

#[tokio::test]
async fn published_posts_are_sent_signed() {
    let e = env();
    quick(&e);
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let secret = "a-long-signing-secret";
    let h = hook(&e, &server, &[WebhookEvent::PostPublished], Some(secret)).await;
    assert!(h.has_secret);
    // The secret is never part of what is returned.
    assert!(!serde_json::to_string(&h).unwrap().contains(secret));

    let p = publish_one(&e, &ch).await;
    assert_eq!(p.status, PostStatus::Published);
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    let body: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["event"], "post.published");
    assert_eq!(body["post"]["id"], json!(p.id));
    assert_eq!(body["post"]["channel"]["name"], "A");
    assert_eq!(body["post"]["status"], "published");
    let hv = |k: &str| r.headers.get(k).unwrap().to_str().unwrap().to_string();
    assert_eq!(hv("x-posta-event"), "post.published");
    assert_eq!(hv("x-posta-delivery"), body["deliveryId"].as_str().unwrap());
    let ts: i64 = hv("x-posta-timestamp").parse().unwrap();
    assert_eq!(
        hv("x-posta-signature"),
        automation::sign(secret, ts, &r.body)
    );
    assert_ne!(
        hv("x-posta-signature"),
        automation::sign("wrong-secret-xxxxx", ts, &r.body)
    );

    let log = e.posta.webhook_deliveries(&h.id).await.unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].outcome, "delivered");
    assert_eq!(log[0].status_code, Some(200));
    assert_eq!(log[0].post_id.as_deref(), Some(p.id.as_str()));
}

/// 500, 500, then 200.
struct FlakyThenOk(std::sync::atomic::AtomicUsize);
impl Respond for FlakyThenOk {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ResponseTemplate::new(if n < 2 { 500 } else { 204 })
    }
}

#[tokio::test]
async fn deliveries_are_retried_with_waits() {
    let e = env();
    let sleeper = quick(&e);
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(FlakyThenOk(Default::default()))
        .mount(&server)
        .await;
    let h = hook(&e, &server, &[WebhookEvent::PostPublished], None).await;
    publish_one(&e, &ch).await;
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 3);
    // The same delivery id on every attempt.
    let id = |r: &Request| r.headers.get("x-posta-delivery").unwrap().clone();
    assert!(reqs.iter().all(|r| id(r) == id(&reqs[0])));
    assert!(
        reqs.iter()
            .all(|r| !r.headers.contains_key("x-posta-signature"))
    );
    assert_eq!(
        sleeper.waits(),
        vec![Duration::from_secs(5), Duration::from_secs(30)]
    );
    let log = e.posta.webhook_deliveries(&h.id).await.unwrap();
    assert_eq!(log[0].outcome, "delivered");
    assert_eq!(log[0].attempts, 3);
}

#[tokio::test]
async fn a_failing_receiver_never_affects_publishing() {
    let e = env();
    let sleeper = quick(&e);
    let ch = e.channel("A").await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let down = hook(&e, &server, &[WebhookEvent::PostPublished], None).await;
    // And one nobody answers at all.
    let gone = e
        .posta
        .save_webhook(WebhookInput {
            url: "http://127.0.0.1:9/hook".into(),
            events: vec![WebhookEvent::PostPublished],
            ..Default::default()
        })
        .await
        .unwrap();
    let p = publish_one(&e, &ch).await;
    assert_eq!(p.status, PostStatus::Published);
    assert_eq!(e.mock.published().len(), 1);
    for h in [&down, &gone] {
        let log = e.posta.webhook_deliveries(&h.id).await.unwrap();
        assert_eq!(log[0].outcome, "failed", "{log:?}");
        assert_eq!(log[0].attempts, 4);
    }
    assert_eq!(sleeper.waits().len(), 6);
    // A 4xx answer is final: no retry.
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let d = e.posta.test_webhook(&down.id).await.unwrap();
    assert_eq!(
        (d.outcome.as_str(), d.attempts, d.status_code),
        ("failed", 1, Some(404))
    );
}

#[tokio::test]
async fn webhooks_get_only_their_events_and_channels() {
    let e = env_with(MockProvider::new(), SchedulerConfig::default());
    quick(&e);
    let a = e.channel("A").await;
    let b = e.channel("B").await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    e.posta
        .save_webhook(WebhookInput {
            url: format!("{}/hook", server.uri()),
            events: vec![WebhookEvent::PostFailed, WebhookEvent::PostNeedsAttention],
            channel_ids: vec![b.id.clone()],
            ..Default::default()
        })
        .await
        .unwrap();
    // Published on B, failed on A: neither is for this webhook.
    publish_one(&e, &b).await;
    e.mock
        .fail_next(ProviderError::BadBody("Text too long".into()));
    publish_one(&e, &a).await;
    assert!(server.received_requests().await.unwrap().is_empty());
    // Failed on B is.
    e.mock
        .fail_next(ProviderError::BadBody("Text too long".into()));
    let p = publish_one(&e, &b).await;
    assert_eq!(p.status, PostStatus::Failed);
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 1);
    let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(body["event"], "post.failed");
    assert_eq!(body["post"]["error"], "Text too long");
    // Unknown outcome: needs attention.
    e.mock
        .fail_next(ProviderError::Unknown("connection reset".into()));
    publish_one(&e, &b).await;
    let reqs = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&reqs[1].body).unwrap();
    assert_eq!(body["event"], "post.needs_attention");
}

#[tokio::test]
async fn test_deliveries_and_the_short_log() {
    let e = env();
    quick(&e);
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let h = hook(&e, &server, &[WebhookEvent::PostPublished], None).await;
    for _ in 0..25 {
        let d = e.posta.test_webhook(&h.id).await.unwrap();
        assert_eq!(d.outcome, "delivered");
    }
    let body: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    assert_eq!(body["event"], "test");
    assert_eq!(body["post"], Value::Null);
    assert_eq!(
        e.posta.webhook_deliveries(&h.id).await.unwrap().len(),
        automation::MAX_DELIVERY_LOG
    );
    // Short secrets and non-web addresses are refused.
    let bad = |url: &str, secret: Option<&str>| WebhookInput {
        url: url.into(),
        events: vec![WebhookEvent::PostPublished],
        secret: secret.map(String::from),
        ..Default::default()
    };
    assert!(
        e.posta
            .save_webhook(bad("https://x.example", Some("short")))
            .await
            .is_err()
    );
    assert!(
        e.posta
            .save_webhook(bad("file:///tmp/x", None))
            .await
            .is_err()
    );
    // Removing the secret.
    let with = e
        .posta
        .save_webhook(WebhookInput {
            id: Some(h.id.clone()),
            secret: Some("0123456789abcdef".into()),
            ..bad(&format!("{}/hook", server.uri()), None)
        })
        .await
        .unwrap();
    assert!(with.has_secret);
    let without = e
        .posta
        .save_webhook(WebhookInput {
            id: Some(h.id.clone()),
            secret: Some(String::new()),
            ..bad(&format!("{}/hook", server.uri()), None)
        })
        .await
        .unwrap();
    assert!(!without.has_secret);
    e.posta.remove_webhook(&h.id).await.unwrap();
    assert!(e.posta.webhooks().await.unwrap().is_empty());
}

// ------------------------------------------------------- media from a URL

fn png_bytes() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("p.png");
    image::RgbImage::new(3, 2)
        .save_with_format(&p, image::ImageFormat::Png)
        .unwrap();
    std::fs::read(p).unwrap()
}

#[tokio::test]
async fn media_from_a_url() {
    let e = env();
    let server = MockServer::start().await;
    Mock::given(path("/pic.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(png_bytes(), "image/png"))
        .mount(&server)
        .await;
    Mock::given(path("/page"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<html></html>", "text/html"))
        .mount(&server)
        .await;
    Mock::given(path("/moved"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "/pic.png"))
        .mount(&server)
        .await;
    let url = format!("{}/pic.png", server.uri());
    let m = e
        .posta
        .upload_media_from_url(&url, Reach::Any)
        .await
        .unwrap();
    assert_eq!(
        (m.mime.as_str(), m.width, m.height),
        ("image/png", Some(3), Some(2))
    );
    // The last part of the address is kept as the name, for search.
    assert_eq!(m.name.as_deref(), Some("pic.png"));
    let m = e
        .posta
        .upload_media_from_url(&format!("{}/moved", server.uri()), Reach::Any)
        .await
        .unwrap();
    assert_eq!(m.mime, "image/png");

    // Wrong type.
    let err = e
        .posta
        .upload_media_from_url(&format!("{}/page", server.uri()), Reach::Any)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not an image or a video"), "{err}");
    // This computer and private networks are refused for outside callers,
    // after resolving the name (localhost) and on redirects.
    for u in [
        url.clone(),
        url.replace("127.0.0.1", "localhost"),
        "http://10.0.0.1/x.png".to_string(),
        "http://169.254.169.254/latest".to_string(),
        "http://[::1]/x.png".to_string(),
    ] {
        let err = e
            .posta
            .upload_media_from_url(&u, Reach::PublicOnly)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("private network"), "{u}: {err}");
    }
    assert!(
        e.posta
            .upload_media_from_url("file:///etc/hosts", Reach::Any)
            .await
            .is_err()
    );
    assert_eq!(e.posta.list_media().await.unwrap().len(), 2);
}

#[tokio::test]
async fn bodies_over_the_cap_are_refused() {
    let server = MockServer::start().await;
    Mock::given(path("/big"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![0u8; 4096], "image/png"))
        .mount(&server)
        .await;
    let limits = fetch::Limits {
        max_bytes: 1024,
        timeout: Duration::from_secs(5),
        reach: Reach::Any,
        follow_redirects: true,
    };
    let err = fetch::request(
        reqwest::Method::GET,
        &format!("{}/big", server.uri()),
        &[],
        None,
        &limits,
    )
    .await
    .err()
    .unwrap();
    assert!(err.to_string().contains("larger than"), "{err}");
}

/// Review finding: a feed (or a file) the person added could redirect Posta
/// to another service on this computer or the local network, and the
/// answer was read and posted. `Reach::Any` now covers the address given
/// only.
#[tokio::test]
async fn redirects_do_not_lead_into_this_computer() {
    let e = env();
    let ch = e.channel("A").await;
    let inner = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(rss(&[("1", "Q3 plan")]), "application/rss+xml"),
        )
        .mount(&inner)
        .await;
    let outer = MockServer::start().await;
    Mock::given(path("/feed"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/internal.xml", inner.uri()).as_str()),
        )
        .mount(&outer)
        .await;
    let err = e
        .posta
        .save_feed(FeedInput {
            url: format!("{}/feed", outer.uri()),
            channel_ids: vec![ch.id.clone()],
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private network"), "{err}");
    let err = e
        .posta
        .upload_media_from_url(&format!("{}/feed", outer.uri()), Reach::Any)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private network"), "{err}");
    assert!(inner.received_requests().await.unwrap().is_empty());

    // Honest use: a feed on this computer that redirects on the same
    // server (`/feed` -> `/feed.xml`) still works.
    Mock::given(path("/old"))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", "/feed.xml"))
        .with_priority(1)
        .mount(&inner)
        .await;
    let feed = e
        .posta
        .save_feed(FeedInput {
            url: format!("{}/old", inner.uri()),
            channel_ids: vec![ch.id.clone()],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(feed.title, "Blog");
}

// ---------------------------------------------------------- local HTTP API

/// One raw HTTP/1.1 request; returns the status and the JSON body.
async fn raw(addr: std::net::SocketAddr, head: &str, body: &[u8]) -> (u16, Value) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut req = head.replace('\n', "\r\n");
    req.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    s.write_all(req.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out);
    let status: u16 = text[9..12].parse().unwrap();
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

struct Api {
    e: Env,
    addr: std::net::SocketAddr,
    token: String,
}

impl Api {
    async fn new() -> Self {
        let e = env();
        let change = e.posta.set_local_api(false, None).await.unwrap();
        assert!(!change.status.running);
        let token = e.posta.regenerate_local_api_token().await.unwrap();
        let addr = e.posta.start_local_api_at("127.0.0.1:0").await.unwrap();
        Api { e, addr, token }
    }
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        raw(
            self.addr,
            &format!(
                "{method} {path} HTTP/1.1\nHost: 127.0.0.1:{}\nAuthorization: Bearer {}\nContent-Type: application/json\n",
                self.addr.port(),
                self.token
            ),
            body.as_bytes(),
        )
        .await
    }
}

#[tokio::test]
async fn the_api_listens_on_loopback_only() {
    let e = env();
    for bad in ["0.0.0.0:0", "192.168.1.20:0", "[::1]:0", "[::]:0"] {
        let err = e.posta.start_local_api_at(bad).await.unwrap_err();
        assert!(err.to_string().contains("127.0.0.1"), "{bad}: {err}");
    }
    // Off by default, and settings refuse low ports.
    let s = e.posta.local_api_status().await.unwrap();
    assert!(!s.enabled && !s.running && !s.has_token);
    assert_eq!(s.port, automation::DEFAULT_LOCAL_API_PORT);
    assert!(e.posta.set_local_api(true, Some(80)).await.is_err());
}

#[tokio::test]
async fn the_api_needs_the_key_and_refuses_pages_and_other_hosts() {
    let api = Api::new().await;
    let port = api.addr.port();
    let (s, _) = raw(
        api.addr,
        &format!("GET /v1/channels HTTP/1.1\nHost: 127.0.0.1:{port}\n"),
        b"",
    )
    .await;
    assert_eq!(s, 401);
    let (s, body) = raw(
        api.addr,
        &format!(
            "GET /v1/channels HTTP/1.1\nHost: 127.0.0.1:{port}\nAuthorization: Bearer posta_wrong\n"
        ),
        b"",
    )
    .await;
    assert_eq!(
        (s, body["error"]["code"].as_str()),
        (401, Some("unauthorized"))
    );
    let ok = |host: &str, extra: &str| {
        format!(
            "GET /v1/channels HTTP/1.1\nHost: {host}\nAuthorization: Bearer {}\n{extra}",
            api.token
        )
    };
    assert_eq!(
        raw(api.addr, &ok(&format!("127.0.0.1:{port}"), ""), b"")
            .await
            .0,
        200
    );
    assert_eq!(
        raw(api.addr, &ok(&format!("localhost:{port}"), ""), b"")
            .await
            .0,
        200
    );
    // DNS rebinding: a page's own name pointed at 127.0.0.1.
    for host in [
        "evil.example",
        &format!("evil.example:{port}"),
        "127.0.0.1:1",
    ] {
        let (s, body) = raw(api.addr, &ok(host, ""), b"").await;
        assert_eq!(
            (s, body["error"]["code"].as_str()),
            (403, Some("bad_host")),
            "{host}"
        );
    }
    // A web page's request (and its CORS preflight) carries Origin.
    let (s, body) = raw(
        api.addr,
        &ok(
            &format!("127.0.0.1:{port}"),
            "Origin: https://evil.example\n",
        ),
        b"",
    )
    .await;
    assert_eq!(
        (s, body["error"]["code"].as_str()),
        (403, Some("origin_not_allowed"))
    );
    let (s, _) = raw(
        api.addr,
        &format!("OPTIONS /v1/posts HTTP/1.1\nHost: 127.0.0.1:{port}\nOrigin: http://localhost:3000\nAccess-Control-Request-Method: POST\n"),
        b"",
    )
    .await;
    assert_eq!(s, 403);

    // A new key replaces the old one at once.
    let old = api.token.clone();
    let new = api.e.posta.regenerate_local_api_token().await.unwrap();
    assert_ne!(old, new);
    assert_eq!(
        raw(api.addr, &ok(&format!("127.0.0.1:{port}"), ""), b"")
            .await
            .0,
        401
    );
    api.e.posta.stop_local_api().await;
    assert!(tokio::net::TcpStream::connect(api.addr).await.is_err());
}

#[tokio::test]
async fn the_api_follows_the_confirm_rules() {
    let api = Api::new().await;
    let ch = api.e.channel("A").await;
    let (s, list) = api.call("GET", "/v1/channels", None).await;
    assert_eq!(s, 200);
    assert_eq!(list[0]["id"], json!(ch.id));

    // Publishing now needs a confirmation token; "confirm": true alone is
    // not enough, and nothing is saved by the refusal.
    let refused = |s: u16, b: &Value| -> String {
        assert_eq!(
            (s, b["error"]["code"].as_str()),
            (409, Some("confirm_required")),
            "{b}"
        );
        assert!(
            b["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Nothing was done"),
            "{b}"
        );
        b["error"]["confirmationToken"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let now_post =
        json!({"channelIds": [ch.id], "content": "Now!", "mode": "now", "confirm": true});
    let (s, b) = api.call("POST", "/v1/posts", Some(now_post.clone())).await;
    let token = refused(s, &b);
    assert_eq!(api.call("GET", "/v1/posts", None).await.1["total"], 0);
    // Bound to the body: another body is refused with a new token.
    let mut other = now_post.clone();
    other["content"] = json!("Something else");
    other["confirmationToken"] = json!(token);
    let (s, b) = api.call("POST", "/v1/posts", Some(other)).await;
    assert_ne!(refused(s, &b), token);
    let mut confirmed = now_post.clone();
    confirmed["confirmationToken"] = json!(token);
    let (s, b) = api.call("POST", "/v1/posts", Some(confirmed.clone())).await;
    assert_eq!(s, 201, "{b}");
    // Once only.
    let (s, b) = api.call("POST", "/v1/posts", Some(confirmed)).await;
    refused(s, &b);
    // A time within 15 minutes too.
    let soon = (t0() + Dur::minutes(14)).to_rfc3339();
    let (s, b) = api
        .call(
            "POST",
            "/v1/posts",
            Some(json!({"channelIds": [ch.id], "content": "Soon", "mode": "schedule", "publishAt": soon})),
        )
        .await;
    refused(s, &b);
    let later = (t0() + Dur::hours(2)).to_rfc3339();
    let (s, b) = api
        .call(
            "POST",
            "/v1/posts",
            Some(json!({"channelIds": [ch.id], "content": "Later", "mode": "schedule", "publishAt": later, "tags": ["api"]})),
        )
        .await;
    assert_eq!(s, 201, "{b}");
    let id = b["posts"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(b["posts"][0]["tags"], json!(["api"]));
    // Checked like any scheduled post: every problem returned.
    let (s, b) = api
        .call(
            "POST",
            "/v1/posts",
            Some(json!({"channelIds": [ch.id], "content": "x".repeat(501), "mode": "schedule", "publishAt": later})),
        )
        .await;
    assert_eq!(
        (s, b["error"]["code"].as_str()),
        (400, Some("invalid")),
        "{b}"
    );
    // Unknown fields are refused rather than ignored.
    let (s, _) = api
        .call(
            "POST",
            "/v1/posts",
            Some(json!({"channelIds": [ch.id], "content": "x", "mode": "draft", "when": "now"})),
        )
        .await;
    assert_eq!(s, 400);

    // Moving it to 10 minutes from now needs confirming.
    let (s, b) = api
        .call(
            "PATCH",
            &format!("/v1/posts/{id}"),
            Some(json!({"publishAt": (t0() + Dur::minutes(10)).to_rfc3339()})),
        )
        .await;
    refused(s, &b);
    let (s, b) = api
        .call(
            "PATCH",
            &format!("/v1/posts/{id}"),
            Some(json!({"content": "Later, edited"})),
        )
        .await;
    assert_eq!(
        (s, b["post"]["content"].as_str()),
        (200, Some("Later, edited"))
    );
    // Deleting needs confirming; ?confirm=true is not enough.
    let (s, b) = api
        .call("DELETE", &format!("/v1/posts/{id}?confirm=true"), None)
        .await;
    let token = refused(s, &b);
    let (s, _) = api
        .call(
            "DELETE",
            &format!("/v1/posts/{id}?confirmationToken={token}"),
            None,
        )
        .await;
    assert_eq!(s, 200);
    let (s, b) = api.call("GET", &format!("/v1/posts/{id}"), None).await;
    assert_eq!((s, b["error"]["code"].as_str()), (404, Some("not_found")));
    // A draft too; the token may also come in the body, and works for its
    // post only.
    let (_, b) = api
        .call(
            "POST",
            "/v1/posts",
            Some(json!({"channelIds": [ch.id], "content": "d", "mode": "draft"})),
        )
        .await;
    let d = b["posts"][0]["id"].as_str().unwrap().to_string();
    let (s, b) = api.call("DELETE", &format!("/v1/posts/{d}"), None).await;
    let token = refused(s, &b);
    let (s, b) = api
        .call(
            "DELETE",
            &format!("/v1/posts/{d}"),
            Some(json!({ "confirmationToken": token })),
        )
        .await;
    assert_eq!(s, 200, "{b}");

    let (s, b) = api.call("GET", "/v1/posts?limit=10", None).await;
    assert_eq!(s, 200);
    assert_eq!(b["total"], 1);
    let (s, b) = api.call("GET", "/v1/scheduler", None).await;
    assert_eq!((s, b["running"].as_bool()), (200, Some(false)));
    let (s, b) = api
        .call("GET", &format!("/v1/free-slot?channelId={}", ch.id), None)
        .await;
    assert_eq!(s, 200);
    assert!(b["publishAt"].is_string());
    assert_eq!(api.call("GET", "/v1/nope", None).await.0, 404);
}

#[tokio::test]
async fn the_api_takes_media() {
    let api = Api::new().await;
    let png = png_bytes();
    let (s, b) = raw(
        api.addr,
        &format!(
            "POST /v1/media HTTP/1.1\nHost: 127.0.0.1:{}\nAuthorization: Bearer {}\nContent-Type: image/png\n",
            api.addr.port(),
            api.token
        ),
        &png,
    )
    .await;
    assert_eq!((s, b["mime"].as_str()), (200, Some("image/png")), "{b}");
    // From a URL: never this computer or a private network.
    let server = MockServer::start().await;
    Mock::given(path("/pic.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(png.clone(), "image/png"))
        .mount(&server)
        .await;
    let (s, b) = api
        .call(
            "POST",
            "/v1/media/from-url",
            Some(json!({"url": format!("{}/pic.png", server.uri())})),
        )
        .await;
    assert_eq!(s, 400);
    assert!(
        b["error"]["message"]
            .as_str()
            .unwrap()
            .contains("private network")
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Review finding: 32 connections that send nothing, or that stay open
/// after one request (keep-alive), took every slot; more connections were
/// dropped without an answer, and kept-alive ones were never closed.
#[tokio::test]
async fn the_api_answers_busy_and_frees_idle_connections() {
    let api = Api::new().await;
    let port = api.addr.port();
    let good = format!(
        "GET /v1 HTTP/1.1\nHost: 127.0.0.1:{port}\nAuthorization: Bearer {}\n",
        api.token
    );
    let wait = automation::local_api::HEADER_TIMEOUT.max(automation::local_api::IDLE_TIMEOUT)
        + Duration::from_secs(2);

    // Silent connections.
    let mut held = Vec::new();
    for _ in 0..32 {
        held.push(tokio::net::TcpStream::connect(api.addr).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (s, b) = raw(api.addr, &good, b"").await;
    assert_eq!(s, 503, "an answer, not a dropped connection");
    assert_eq!(b["error"]["code"], "busy");
    tokio::time::sleep(wait).await;
    assert_eq!(
        raw(api.addr, &good, b"").await.0,
        200,
        "silent ones were closed"
    );
    drop(held);

    // Connections kept alive after a request.
    let mut held = Vec::new();
    for _ in 0..32 {
        let mut s = tokio::net::TcpStream::connect(api.addr).await.unwrap();
        s.write_all(format!("GET /v1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut b = vec![0u8; 512];
        let _ = s.read(&mut b).await.unwrap();
        held.push(s);
    }
    assert_eq!(raw(api.addr, &good, b"").await.0, 503);
    tokio::time::sleep(wait).await;
    assert_eq!(
        raw(api.addr, &good, b"").await.0,
        200,
        "idle ones were closed"
    );
    drop(held);
    api.e.posta.stop_local_api().await;
}

#[tokio::test]
async fn turning_the_api_on_makes_a_key_once() {
    let e = env();
    // A free port, so the test does not depend on 8765 being free.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let change = e.posta.set_local_api(true, Some(port)).await.unwrap();
    let token = change.token.expect("a new key");
    assert!(change.status.running, "{:?}", change.status);
    assert_eq!(
        change.status.address,
        Some(format!("http://127.0.0.1:{port}"))
    );
    // Turning it off and on again keeps the key and shows it no more.
    assert!(
        e.posta
            .set_local_api(false, None)
            .await
            .unwrap()
            .token
            .is_none()
    );
    let again = e.posta.set_local_api(true, None).await.unwrap();
    assert!(again.token.is_none());
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let (s, _) = raw(
        addr,
        &format!("GET /v1 HTTP/1.1\nHost: localhost:{port}\nAuthorization: Bearer {token}\n"),
        b"",
    )
    .await;
    assert_eq!(s, 200);
    e.posta.stop_local_api().await;
}

#[tokio::test]
async fn the_api_finds_links_and_edits_posts_on_the_platform_behind_confirmation() {
    let api = Api::new().await;
    let e = &api.e;
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "Did it go out?", t0()).await;
    e.mock.fail_next(ProviderError::Unknown("HTTP 502".into()));
    e.posta.tick().await.unwrap();
    let sent = e.mock.attempts();
    e.mock
        .set_platform_posts(vec![posta_core::providers::RemotePost {
            id: "r1".into(),
            url: "https://mock.invalid/post/r1".into(),
            text: "Did it go out?".into(),
            created_at: Some(t0() + Dur::minutes(1)),
            media_thumb: None,
            meta: Value::Null,
        }]);
    let (s, list) = api
        .call("GET", &format!("/v1/posts/{}/platform-posts", p.id), None)
        .await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list["suggestion"], "r1");

    // Linking: refused with a token first, then done.
    let link = format!("/v1/posts/{}/link", p.id);
    let (s, r) = api
        .call("POST", &link, Some(json!({ "remoteId": "r1" })))
        .await;
    assert_eq!(
        (s, r["error"]["code"].as_str()),
        (409, Some("confirm_required"))
    );
    let token = r["error"]["confirmationToken"].as_str().unwrap();
    let (s, r) = api
        .call(
            "POST",
            &link,
            Some(json!({ "remoteId": "r1", "confirmationToken": token })),
        )
        .await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(r["post"]["status"], "published");
    assert_eq!(r["post"]["releaseUrl"], "https://mock.invalid/post/r1");

    // Live edit: refused with a token first, then sent once.
    let edit = format!("/v1/posts/{}/edit-live", p.id);
    let (s, r) = api
        .call("POST", &edit, Some(json!({ "content": "Yes it did" })))
        .await;
    assert_eq!(s, 409, "{r}");
    let token = r["error"]["confirmationToken"].as_str().unwrap();
    let (s, r) = api
        .call(
            "POST",
            &edit,
            Some(json!({ "content": "Yes it did", "confirmationToken": token })),
        )
        .await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(
        e.mock.edits(),
        [("r1".to_string(), "Yes it did".to_string())]
    );

    // "Not sent" only for a post waiting for review.
    let (s, r) = api
        .call(
            "POST",
            &format!("/v1/posts/{}/not-sent", p.id),
            Some(json!({ "status": "draft" })),
        )
        .await;
    assert_eq!((s, r["error"]["code"].as_str()), (400, Some("invalid")));
    // Nothing here published anything.
    assert_eq!(e.mock.attempts(), sent);
    e.posta.stop_local_api().await;
}
