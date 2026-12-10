//! Additions 0.13: alt text and video covers, short links with click
//! counts, and LinkedIn link cards. Every platform and service is a local
//! wiremock server; nothing here reaches the internet.

mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::platform::FakeHost;
use common::t0;
use posta_core::automation::Reach;
use posta_core::providers::http::HttpClient;
use posta_core::providers::instagram::{GRAPH_VERSION, Instagram};
use posta_core::providers::linkedin::Linkedin;
use posta_core::providers::mock::MockProvider;
use posta_core::providers::tiktok::TikTok;
use posta_core::providers::{MediaFile, OutgoingPost, Secrets};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

// ------------------------------------------------------------------ helpers

fn png(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    image::RgbImage::from_pixel(4, 4, image::Rgb([20, 120, 200]))
        .save_with_format(&p, image::ImageFormat::Png)
        .unwrap();
    p
}

fn png_bytes() -> Vec<u8> {
    let mut c = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([1, 2, 3])))
        .write_to(&mut c, image::ImageFormat::Png)
        .unwrap();
    c.into_inner()
}

fn mp4(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    let mut b = vec![0u8, 0, 0, 0x18];
    b.extend_from_slice(b"ftypmp42");
    b.extend_from_slice(&[0, 0, 0, 0]);
    b.extend_from_slice(b"mp42isom");
    b.extend_from_slice(&[0u8; 64]);
    std::fs::write(&p, b).unwrap();
    p
}

fn http() -> HttpClient {
    HttpClient::new(Arc::new(RecordingSleeper::new()))
}

fn secrets(pairs: &[(&str, &str)]) -> Secrets {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect()
}

fn json_body(r: &Request) -> Value {
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

/// A provider that records what the scheduler hands it.
struct Recorder {
    seen: Mutex<Vec<OutgoingPost>>,
}

#[async_trait]
impl Provider for Recorder {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "rec".into(),
            name: "Recorder".into(),
            max_length: 500,
            supports_media: true,
            supports_threads: true,
            ..Default::default()
        }
    }
    async fn connect(
        &self,
        _fields: &Fields,
    ) -> std::result::Result<posta_core::providers::Connected, ProviderError> {
        Ok(posta_core::providers::Connected {
            account: posta_core::providers::AccountDetails {
                external_id: "r1".into(),
                name: "Rec".into(),
                username: None,
                avatar_url: None,
            },
            secrets: Secrets::new(),
        })
    }
    async fn publish_with(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        post: &OutgoingPost,
    ) -> std::result::Result<PublishResult, ProviderError> {
        self.seen.lock().unwrap().push(post.clone());
        Ok(PublishResult::Done(posta_core::providers::Release {
            id: format!("rel-{}", self.seen.lock().unwrap().len()),
            url: "https://rec.example/1".into(),
            meta: Value::Null,
        }))
    }
}

struct Env {
    posta: Posta,
    mock: Arc<MockProvider>,
    rec: Arc<Recorder>,
    clock: MockClock,
    dir: tempfile::TempDir,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(t0());
    let mock = Arc::new(MockProvider::new());
    let rec = Arc::new(Recorder {
        seen: Mutex::new(Vec::new()),
    });
    let mut registry = ProviderRegistry::new();
    registry.register(mock.clone());
    registry.register(rec.clone());
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    Env {
        posta,
        mock,
        rec,
        clock,
        dir,
    }
}

impl Env {
    async fn channel(&self, provider: &str) -> Channel {
        let mut f = Fields::new();
        f.insert("name".into(), json!("Ada"));
        self.posta.add_channel(provider, f).await.unwrap()
    }

    async fn schedule(&self, ch: &str, text: &str, media: Vec<String>, shorten: bool) -> Vec<Post> {
        let mut per = std::collections::HashMap::new();
        if shorten {
            per.insert(
                ch.to_string(),
                ChannelOverride {
                    settings: Some(json!({ "shortenLinks": true })),
                    ..Default::default()
                },
            );
        }
        self.posta
            .create_post(NewPost {
                channel_ids: vec![ch.into()],
                content: text.into(),
                media,
                per_channel: per,
                publish_at: Some(t0() + chrono::Duration::minutes(10)),
                mode: PostMode::Schedule,
                ..Default::default()
            })
            .await
            .unwrap()
    }
}

// ------------------------------------------------------- alt text and covers

#[tokio::test]
async fn media_details_are_checked_and_saved() {
    let e = env();
    let video = e
        .posta
        .import_media(mp4(e.dir.path(), "v.mp4"))
        .await
        .unwrap();
    let pic = e
        .posta
        .import_media(png(e.dir.path(), "p.png"))
        .await
        .unwrap();

    let m = e
        .posta
        .set_media_details(
            &pic.id,
            MediaDetailsInput {
                alt: Some("  A blue square  ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(m.alt.as_deref(), Some("A blue square"));

    // A picture has no cover; a video's cover must be a picture.
    let err = e
        .posta
        .set_media_details(
            &pic.id,
            MediaDetailsInput {
                thumbnail_ms: Some(Some(1000)),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Only a video"), "{err}");
    let err = e
        .posta
        .set_media_details(
            &video.id,
            MediaDetailsInput {
                thumbnail_id: Some(Some(video.id.clone())),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("its own cover"), "{err}");

    let v = e
        .posta
        .set_media_details(
            &video.id,
            MediaDetailsInput {
                alt: Some("Clip".into()),
                thumbnail_id: Some(Some(pic.id.clone())),
                thumbnail_ms: Some(Some(2500)),
            },
        )
        .await
        .unwrap();
    assert_eq!(v.thumbnail_id.as_deref(), Some(pic.id.as_str()));
    assert_eq!(v.thumbnail_ms, Some(2500));

    // `null` removes, an absent field keeps.
    let input: MediaDetailsInput = serde_json::from_value(json!({ "thumbnailId": null })).unwrap();
    let v = e.posta.set_media_details(&video.id, input).await.unwrap();
    assert_eq!(v.thumbnail_id, None);
    assert_eq!(v.thumbnail_ms, Some(2500));
    assert_eq!(v.alt.as_deref(), Some("Clip"));
    let v = e
        .posta
        .set_media_details(
            &video.id,
            MediaDetailsInput {
                alt: Some("   ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(v.alt, None);

    let support = e.posta.media_support();
    let ig = support.iter().find(|s| s.provider == "instagram").unwrap();
    assert_eq!(ig.alt_max, Some(1000));
    assert!(ig.cover_image && ig.cover_frame);
    let x = support.iter().find(|s| s.provider == "x").unwrap();
    assert!(!x.alt_text);
}

#[tokio::test]
async fn the_scheduler_hands_alt_text_and_cover_to_the_platform() {
    let e = env();
    let ch = e.channel("rec").await;
    let video = e
        .posta
        .import_media(mp4(e.dir.path(), "v.mp4"))
        .await
        .unwrap();
    let pic = e
        .posta
        .import_media(png(e.dir.path(), "p.png"))
        .await
        .unwrap();
    e.posta
        .set_media_details(
            &video.id,
            MediaDetailsInput {
                alt: Some("A short clip".into()),
                thumbnail_id: Some(Some(pic.id.clone())),
                thumbnail_ms: Some(Some(1500)),
            },
        )
        .await
        .unwrap();
    let posts = e
        .schedule(&ch.id, "Watch", vec![video.id.clone()], false)
        .await;
    assert_eq!(posts[0].media[0].thumbnail_ms, Some(1500));
    assert_eq!(
        posts[0].media[0].thumbnail_id.as_deref(),
        Some(pic.id.as_str())
    );
    e.clock.advance(chrono::Duration::minutes(11));
    e.posta.tick().await.unwrap();
    let seen = e.rec.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let m: &MediaFile = &seen[0].media[0];
    assert_eq!(m.alt.as_deref(), Some("A short clip"));
    assert_eq!(m.thumbnail_ms, Some(1500));
    let cover = m.thumbnail.as_ref().expect("cover picture");
    assert_eq!(cover.mime, "image/png");
    assert_eq!(cover.path, std::path::PathBuf::from(&pic.path));
}

/// Instagram (instagram.provider.ts:831-846): a single Reel takes the
/// picture as `cover_url`, else `thumb_offset`; carousel videos take
/// `thumb_offset`; stories neither. Pictures carry `alt_text`.
#[tokio::test]
async fn instagram_gets_the_cover_and_alt_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "c1" })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let ig = Instagram::new(http(), "https://bounce.example/ig").with_base(&server.uri());
    let host = Arc::new(FakeHost::default());
    let ctx = ProviderContext::new(http())
        .with_media_host(Some(host.clone()))
        .with_post_id("p1");
    let s = secrets(&[("accessToken", "tok"), ("userId", "u1")]);
    let video = MediaFile {
        path: mp4(dir.path(), "v.mp4"),
        mime: "video/mp4".into(),
        thumbnail: Some(Box::new(MediaFile {
            path: png(dir.path(), "cover.png"),
            mime: "image/png".into(),
            ..Default::default()
        })),
        thumbnail_ms: Some(3000),
        ..Default::default()
    };
    let pic = MediaFile {
        path: png(dir.path(), "p.png"),
        mime: "image/png".into(),
        alt: Some("Blue square".into()),
        ..Default::default()
    };
    let post = |media: Vec<MediaFile>, kind: &str| OutgoingPost {
        post_id: "p1".into(),
        content: "Hello".into(),
        media,
        settings: json!({ "post_type": kind }),
    };
    let containers = || async {
        server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.url.path() == format!("/{GRAPH_VERSION}/u1/media"))
            .map(|r| json_body(&r))
            .collect::<Vec<_>>()
    };

    // A single Reel with a cover picture.
    ig.publish_with(&ctx, &s, &post(vec![video.clone()], "post"))
        .await
        .unwrap();
    let b = containers().await.pop().unwrap();
    assert_eq!(b["media_type"], "REELS");
    let cover_url = b["cover_url"].as_str().unwrap();
    assert!(
        cover_url.starts_with("https://fake.host/posta/p1/"),
        "{cover_url}"
    );
    assert!(
        cover_url.ends_with(".jpg"),
        "converted to JPEG: {cover_url}"
    );
    assert!(b.get("thumb_offset").is_none());

    // A frame only.
    let frame = MediaFile {
        thumbnail: None,
        ..video.clone()
    };
    ig.publish_with(&ctx, &s, &post(vec![frame.clone()], "post"))
        .await
        .unwrap();
    let b = containers().await.pop().unwrap();
    assert_eq!(b["thumb_offset"], 3000);
    assert!(b.get("cover_url").is_none());

    // Carousel: the video takes the frame, the picture its alt text.
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "c2" })))
        .mount(&server)
        .await;
    ig.publish_with(&ctx, &s, &post(vec![video.clone(), pic.clone()], "post"))
        .await
        .unwrap();
    let all = containers().await;
    assert_eq!(all[0]["media_type"], "VIDEO");
    assert_eq!(all[0]["thumb_offset"], 3000);
    assert!(all[0].get("cover_url").is_none());
    assert_eq!(all[1]["alt_text"], "Blue square");

    // A story takes no cover.
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "c3" })))
        .mount(&server)
        .await;
    ig.publish_with(&ctx, &s, &post(vec![video.clone()], "story"))
        .await
        .unwrap();
    let b = containers().await.pop().unwrap();
    assert_eq!(b["media_type"], "STORIES");
    assert!(b.get("cover_url").is_none() && b.get("thumb_offset").is_none());
}

/// TikTok (tiktok.provider.ts:607-612): a direct-posted video takes
/// `video_cover_timestamp_ms`.
#[tokio::test]
async fn tiktok_gets_the_cover_frame() {
    let server = MockServer::start().await;
    let upload = format!("{}/upload", server.uri());
    Mock::given(method("POST"))
        .and(path("/v2/post/publish/video/init/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": { "publish_id": "v_1", "upload_url": upload }, "error": { "code": "ok" } }),
        ))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload"))
        .respond_with(ResponseTemplate::new(201))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let tt = TikTok::with_base(http(), &server.uri(), &server.uri());
    let ctx = ProviderContext::new(http());
    let s = secrets(&[("accessToken", "tok")]);
    let post = OutgoingPost {
        post_id: "p1".into(),
        content: "Clip".into(),
        media: vec![MediaFile {
            path: mp4(dir.path(), "v.mp4"),
            mime: "video/mp4".into(),
            thumbnail_ms: Some(4200),
            ..Default::default()
        }],
        settings: json!({ "privacy_level": "SELF_ONLY", "duet": true, "comment": true, "stitch": true }),
    };
    tt.publish_with(&ctx, &s, &post).await.unwrap();
    let init = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/v2/post/publish/video/init/")
        .unwrap();
    assert_eq!(
        json_body(&init)["post_info"]["video_cover_timestamp_ms"],
        4200
    );
}

// ------------------------------------------------------------ LinkedIn cards

struct Li {
    server: MockServer,
}

impl Li {
    async fn start(page: Option<&str>) -> Self {
        let server = MockServer::start().await;
        if let Some(html) = page {
            Mock::given(method("GET"))
                .and(path("/article"))
                .respond_with(ResponseTemplate::new(200).set_body_raw(
                    html.replace("{base}", &server.uri()).into_bytes(),
                    "text/html; charset=utf-8",
                ))
                .mount(&server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/card.png"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(png_bytes(), "image/png"))
            .mount(&server)
            .await;
        let upload = format!("{}/upload-image", server.uri());
        Mock::given(method("POST"))
            .and(path("/rest/images"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({ "value": { "uploadUrl": upload, "image": "urn:li:image:C1" } }),
            ))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/upload-image"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/rest/posts"))
            .respond_with(ResponseTemplate::new(201).insert_header("x-restli-id", "urn:li:share:9"))
            .mount(&server)
            .await;
        Self { server }
    }

    fn provider(&self, reach: Reach) -> Linkedin {
        Linkedin::new(http())
            .with_urls(&self.server.uri(), &self.server.uri())
            .with_card_reach(reach)
    }

    async fn requests(&self, p: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.url.path() == p)
            .collect()
    }

    fn post(&self, text: &str) -> OutgoingPost {
        OutgoingPost {
            post_id: "p1".into(),
            content: text.replace("{base}", &self.server.uri()),
            media: vec![],
            settings: Value::Null,
        }
    }
}

const PAGE: &str = r#"<html><head><title>Ignored</title>
<meta property="og:title" content="Launch notes &amp; more">
<meta property="og:description" content="What changed this week">
<meta property="og:image" content="{base}/card.png">
</head><body>hi</body></html>"#;

fn li_secrets() -> Secrets {
    secrets(&[("accessToken", "tok"), ("personId", "abc")])
}

#[tokio::test]
async fn linkedin_posts_a_link_as_an_article_card_with_its_picture() {
    let li = Li::start(Some(PAGE)).await;
    let p = li.provider(Reach::Any);
    let ctx = ProviderContext::new(http());
    let s = li_secrets();
    let post = li.post("New post: {base}/article read it");
    let source = format!("{}/article", li.server.uri());

    // The picture is uploaded first; the post waits one check, like images.
    let pending = match p.publish_with(&ctx, &s, &post).await.unwrap() {
        PublishResult::Pending(v) => v,
        other => panic!("expected pending, got {other:?}"),
    };
    assert_eq!(li.requests("/rest/images").await.len(), 1);
    let put = li.requests("/upload-image").await;
    assert_eq!(put.len(), 1);
    assert_eq!(&put[0].body[..8], b"\x89PNG\r\n\x1a\n");
    assert!(li.requests("/rest/posts").await.is_empty());
    assert_eq!(pending["article"]["thumbnail"], "urn:li:image:C1");

    let ready = match p.check_status(&ctx, &s, &pending).await.unwrap() {
        PendingCheck::Pending(v) => v,
        other => panic!("one grace check first, got {other:?}"),
    };
    let ready = match p.check_status(&ctx, &s, &ready).await.unwrap() {
        PendingCheck::Ready(v) => v,
        other => panic!("expected ready, got {other:?}"),
    };
    let done = p.finalize(&ctx, &s, &ready).await.unwrap();
    assert!(matches!(done, PendingCheck::Completed(_)));
    let posts = li.requests("/rest/posts").await;
    assert_eq!(posts.len(), 1);
    let b = json_body(&posts[0]);
    assert_eq!(
        b["content"],
        json!({ "article": {
            "source": source,
            "title": "Launch notes & more",
            "description": "What changed this week",
            "thumbnail": "urn:li:image:C1",
        }})
    );
    assert_eq!(b["author"], "urn:li:person:abc");
}

#[tokio::test]
async fn linkedin_card_without_a_picture_posts_at_once() {
    let li = Li::start(Some("<title>Just a title</title>")).await;
    let p = li.provider(Reach::Any);
    let r = p
        .publish_with(
            &ProviderContext::new(http()),
            &li_secrets(),
            &li.post("See {base}/article"),
        )
        .await
        .unwrap();
    assert!(matches!(r, PublishResult::Done(_)));
    assert!(li.requests("/rest/images").await.is_empty());
    let b = json_body(&li.requests("/rest/posts").await[0]);
    assert_eq!(b["content"]["article"]["title"], "Just a title");
    assert!(b["content"]["article"].get("thumbnail").is_none());
}

#[tokio::test]
async fn linkedin_posts_plain_text_when_the_page_cant_be_read() {
    // No page at /article (404), and a link on this computer with the
    // default public-only reach: both post as before, without a card.
    let li = Li::start(None).await;
    for (reach, text) in [
        (Reach::Any, "See {base}/article"),
        (Reach::PublicOnly, "See {base}/card.png"),
    ] {
        let p = li.provider(reach);
        let r = p
            .publish_with(&ProviderContext::new(http()), &li_secrets(), &li.post(text))
            .await
            .unwrap();
        assert!(matches!(r, PublishResult::Done(_)));
    }
    let posts = li.requests("/rest/posts").await;
    assert_eq!(posts.len(), 2);
    for r in posts {
        assert!(json_body(&r).get("content").is_none());
    }
    // The public-only reach never fetched the local picture.
    assert!(li.requests("/card.png").await.is_empty());
}

#[tokio::test]
async fn link_preview_reads_the_card() {
    let li = Li::start(Some(PAGE)).await;
    let e = env();
    let url = format!("{}/article", li.server.uri());
    let card = e.posta.link_preview(&url, Reach::Any).await.unwrap();
    assert_eq!(card.title, "Launch notes & more");
    assert_eq!(
        card.image_url.unwrap(),
        format!("{}/card.png", li.server.uri())
    );
    let err = e
        .posta
        .link_preview(&url, Reach::PublicOnly)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private network"), "{err}");
    assert!(
        e.posta
            .link_preview("file:///etc/hosts", Reach::Any)
            .await
            .is_err()
    );
}

// --------------------------------------------------------------- shortening

fn shortener(
    service: ShortenerService,
    server: &MockServer,
    domain: Option<&str>,
) -> ShortenerInput {
    ShortenerInput {
        service,
        domain: domain.map(String::from),
        api_url: Some(server.uri()),
        stats_url: Some(server.uri()),
        api_key: Some("sk_test_123456".into()),
    }
}

/// Counts link creations and answers with numbered short links.
fn creator(field: &'static str, prefix: &'static str) -> impl Fn(&Request) -> ResponseTemplate {
    let n = Arc::new(Mutex::new(0));
    move |_r: &Request| {
        let mut n = n.lock().unwrap();
        *n += 1;
        ResponseTemplate::new(200)
            .set_body_json(json!({ field: format!("{prefix}{}", *n), "id": format!("id{}", *n) }))
    }
}

async fn creations(server: &MockServer, p: &str) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "POST" && r.url.path() == p)
        .map(|r| json_body(&r))
        .collect()
}

/// Dub (dub.ts): made when scheduled, reused by the retry, clicks from
/// `/links/info`.
#[tokio::test]
async fn dub_short_links_are_made_once_and_counted() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/links"))
        .and(wiremock::matchers::header(
            "authorization",
            "Bearer sk_test_123456",
        ))
        .respond_with(creator("shortLink", "https://dub.sh/k"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/links/info"))
        .respond_with(|r: &Request| {
            let q: std::collections::HashMap<String, String> =
                r.url.query_pairs().into_owned().collect();
            assert_eq!(q["domain"], "dub.sh");
            ResponseTemplate::new(200).set_body_json(
                json!({ "url": "x", "clicks": if q["key"] == "k1" { 42 } else { 7 } }),
            )
        })
        .mount(&server)
        .await;

    let e = env();
    let saved = e
        .posta
        .set_link_shortener(shortener(ShortenerService::Dub, &server, None))
        .unwrap();
    assert_eq!(saved.domain, "dub.sh");
    assert!(saved.has_key);
    // The key is in the secret store, not in the settings.
    let settings_json = serde_json::to_string(&e.posta.link_shortener().unwrap()).unwrap();
    assert!(!settings_json.contains("sk_test"));

    let ch = e.channel("mock").await;
    let text = "<p>Read https://example.com/a?x=1&amp;y=2 and https://example.org/b</p><p>Again https://example.com/a?x=1&amp;y=2, and https://dub.sh/already</p>";
    let posts = e.schedule(&ch.id, text, vec![], true).await;
    // Made when scheduled: one per distinct link, none for the dub.sh one.
    let made = creations(&server, "/links").await;
    assert_eq!(made.len(), 2);
    assert_eq!(
        made[0],
        json!({ "url": "https://example.com/a?x=1&y=2", "domain": "dub.sh" })
    );
    // The stored text is unchanged.
    assert_eq!(e.posta.get_post(&posts[0].id).await.unwrap().content, text);

    // The first send fails; the retry reuses the same short links.
    e.mock.fail_next(ProviderError::Retryable("busy".into()));
    e.clock.advance(chrono::Duration::minutes(11));
    e.posta.tick().await.unwrap();
    e.clock.advance(chrono::Duration::minutes(5));
    e.posta.tick().await.unwrap();
    let sent = e.mock.published();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].content,
        "Read https://dub.sh/k1 and https://dub.sh/k2\nAgain https://dub.sh/k1, and https://dub.sh/already"
    );
    assert_eq!(creations(&server, "/links").await.len(), 2);

    let clicks = e.posta.link_clicks(&posts[0].id).await.unwrap();
    assert_eq!(clicks.service.as_deref(), Some("Dub"));
    assert_eq!(clicks.links.len(), 2);
    let by_short = |s: &str| clicks.links.iter().find(|l| l.short == s).unwrap().clicks;
    assert_eq!(by_short("https://dub.sh/k1"), Some(42));
    assert_eq!(by_short("https://dub.sh/k2"), Some(7));
}

#[tokio::test]
async fn posts_without_the_option_keep_their_links() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(creator("shortLink", "https://dub.sh/k"))
        .mount(&server)
        .await;
    let e = env();
    e.posta
        .set_link_shortener(shortener(ShortenerService::Dub, &server, None))
        .unwrap();
    let ch = e.channel("mock").await;
    e.schedule(&ch.id, "See https://example.com", vec![], false)
        .await;
    e.clock.advance(chrono::Duration::minutes(11));
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published()[0].content, "See https://example.com");
    assert!(creations(&server, "/links").await.is_empty());
}

/// A service that is down at schedule time and at send time: the post
/// goes out with the links as written (as Postiz does).
#[tokio::test]
async fn a_failing_service_leaves_the_links_as_written() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(500).set_body_json(json!({ "error": { "message": "down" } })),
        )
        .mount(&server)
        .await;
    let e = env();
    e.posta
        .set_link_shortener(shortener(ShortenerService::Dub, &server, None))
        .unwrap();
    let ch = e.channel("mock").await;
    e.schedule(&ch.id, "See https://example.com", vec![], true)
        .await;
    e.clock.advance(chrono::Duration::minutes(11));
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published()[0].content, "See https://example.com");
    // Tried when scheduled and again when sent.
    assert_eq!(creations(&server, "/links").await.len(), 2);
}

/// Short.io (short.io.ts): `originalURL` and the person's domain; clicks
/// from `links/expand` then `statistics/link/{id}`.
#[tokio::test]
async fn short_io_links_and_clicks() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/links"))
        .respond_with(creator("shortURL", "https://go.example.com/s"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/links/expand"))
        .respond_with(|r: &Request| {
            let q: std::collections::HashMap<String, String> =
                r.url.query_pairs().into_owned().collect();
            assert_eq!(q["domain"], "go.example.com");
            assert_eq!(q["path"], "s1");
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": 9876, "shortURL": "x", "originalURL": "y" }))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/statistics/link/9876"))
        .and(wiremock::matchers::query_param("period", "last30"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "totalClicks": 13 })))
        .mount(&server)
        .await;

    let e = env();
    // Short.io needs the person's own domain.
    let mut input = shortener(ShortenerService::Shortio, &server, None);
    assert!(e.posta.set_link_shortener(input.clone()).is_err());
    input.domain = Some("Go.Example.com".into());
    e.posta.set_link_shortener(input).unwrap();
    let ch = e.channel("mock").await;
    let posts = e
        .schedule(&ch.id, "Hi https://example.com/x", vec![], true)
        .await;
    let made = creations(&server, "/links").await;
    assert_eq!(
        made,
        vec![json!({ "originalURL": "https://example.com/x", "domain": "go.example.com" })]
    );
    let auth = server.received_requests().await.unwrap()[0]
        .headers
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(auth, "Bearer sk_test_123456");
    let clicks = e.posta.link_clicks(&posts[0].id).await.unwrap();
    assert_eq!(clicks.period.as_deref(), Some("last 30 days"));
    assert_eq!(clicks.links[0].clicks, Some(13));
    assert_eq!(clicks.links[0].short, "https://go.example.com/s1");
}

/// Kutt (kutt.ts): `X-API-Key`, `{target, domain, reuse: false}`; clicks
/// from the link list's `visit_count`.
#[tokio::test]
async fn kutt_links_and_clicks() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/links"))
        .and(wiremock::matchers::header("x-api-key", "sk_test_123456"))
        .respond_with(creator("link", "https://kutt.it/q"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/links"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
            { "link": "https://kutt.it/zz", "address": "a", "visit_count": 1 },
            { "link": "https://kutt.it/q1", "address": "b", "visit_count": 5 },
        ]})))
        .mount(&server)
        .await;
    let e = env();
    e.posta
        .set_link_shortener(shortener(ShortenerService::Kutt, &server, None))
        .unwrap();
    let ch = e.channel("mock").await;
    let posts = e
        .schedule(&ch.id, "Go https://example.com/k", vec![], true)
        .await;
    assert_eq!(
        creations(&server, "/links").await,
        vec![json!({ "target": "https://example.com/k", "domain": "kutt.it", "reuse": false })]
    );
    let clicks = e.posta.link_clicks(&posts[0].id).await.unwrap();
    assert_eq!(clicks.links[0].clicks, Some(5));
    assert_eq!(
        e.posta.test_link_shortener(None).await.unwrap(),
        "Kutt accepted the key"
    );
}

#[tokio::test]
async fn a_refused_key_says_so_and_is_never_shown() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({ "error": "bad key sk_test_123456" })),
        )
        .mount(&server)
        .await;
    let e = env();
    let err = e
        .posta
        .test_link_shortener(Some(shortener(ShortenerService::Dub, &server, None)))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Dub refused the key"), "{err}");
    assert!(!err.contains("sk_test"));
    // Testing does not save.
    assert!(e.posta.link_shortener().unwrap().is_none());
    e.posta
        .set_link_shortener(shortener(ShortenerService::Dub, &server, None))
        .unwrap();
    // An empty key keeps the saved one.
    let mut again = shortener(ShortenerService::Dub, &server, Some("links.example.com"));
    again.api_key = Some(String::new());
    let s = e.posta.set_link_shortener(again).unwrap();
    assert!(s.has_key);
    assert_eq!(s.domain, "links.example.com");
    e.posta.clear_link_shortener().unwrap();
    assert!(e.posta.link_shortener().unwrap().is_none());
}
