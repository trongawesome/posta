//! End to end: the core compiles a plan, the real relay Worker
//! (`relay/worker.js`, under Node with fake storage) holds it and sends it
//! to a fake platform on wiremock at its time, renewing the sign-in it was
//! lent, and the results and renewed tokens come home. Skipped, with a
//! note, when Node 18 or later is not installed.

mod common;

use base64::Engine;
use chrono::Duration;
use common::platform::OEnv;
use common::worker::{Worker, WorkerBucket, bucket_keys, control, node_ok, start};
use posta_core::*;
use serde_json::json;

/// Moves both clocks (Posta's and the Worker's).
async fn set_time(e: &OEnv, w: &Worker, t: chrono::DateTime<chrono::Utc>) {
    e.clock.set(t);
    control(w, "/__time", json!({ "ms": t.timestamp_millis() })).await;
}

#[tokio::test]
async fn a_thread_goes_out_from_the_real_worker_and_its_results_come_home() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[3u8; 32]), b64(&[4u8; 32]));
    let w = start(&auth, &data);
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    set_time(&e, &w, common::t0()).await;

    let at = common::t0() + Duration::hours(1);
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "first".into(),
            thread: vec![ThreadItem {
                content: "second".into(),
                delay_minutes: Some(2),
                ..Default::default()
            }],
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"visibility": "public"})),
                },
            )]
            .into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    assert_eq!(
        e.posta
            .get_post(&posts[0].id)
            .await
            .unwrap()
            .relay_state
            .as_deref(),
        Some("held")
    );

    // The computer is off. A cron run before its time sends nothing.
    set_time(&e, &w, at - Duration::minutes(5)).await;
    control(&w, "/__run", json!({})).await;
    assert!(e.platform.posts().is_empty());
    // At its time: the first post (after renewing the sign-in, which runs
    // out at this hour); the reply waits its two minutes.
    set_time(&e, &w, at + Duration::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    assert_eq!(e.platform.posts().len(), 1);
    // Two cron runs at once later: the reply goes out once.
    set_time(&e, &w, at + Duration::minutes(3)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    let sent = e.platform.posts();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].body["text"], "first");
    assert_eq!(sent[1].body["reply_to"], sent[0].id.as_str());
    assert_eq!(sent[1].body["idempotency_key"], posts[1].id.as_str());
    assert_eq!(sent[0].token, "access-2", "sent with the renewed token");

    // The computer is back: results and the renewed sign-in come home.
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.posts().len(), 2, "not sent again here");
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 2, "{r:?}");
    let first = e.posta.get_post(&posts[0].id).await.unwrap();
    assert_eq!(first.status, PostStatus::Published);
    assert_eq!(
        first.release_url.as_deref(),
        Some("https://mock.example/p1")
    );
    assert_eq!(first.send_from, SendFrom::Relay);
    assert_eq!(
        e.posta.get_post(&posts[1].id).await.unwrap().status,
        PostStatus::Published
    );
    let used: Vec<String> = e
        .platform
        .state
        .lock()
        .unwrap()
        .token_forms
        .iter()
        .filter_map(|f| f.get("refresh_token").cloned())
        .collect();
    assert_eq!(used, ["refresh-1"]);
    assert_eq!(e.secrets(&ch.id)["refreshToken"], "refresh-2");
    // The relay has nothing left: the next sync sends nothing again.
    e.posta.relay_sync().await.unwrap();
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.posts().len(), 2);
}

#[tokio::test]
async fn editing_takes_the_post_back_from_the_real_worker() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[5u8; 32]), b64(&[6u8; 32]));
    let w = start(&auth, &data);
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    set_time(&e, &w, common::t0()).await;
    let at = common::t0() + Duration::hours(2);
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "first".into(),
            thread: vec![ThreadItem {
                content: "second".into(),
                ..Default::default()
            }],
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"visibility": "public"})),
                },
            )]
            .into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    e.posta.relay_sync().await.unwrap();
    let edited = e
        .posta
        .update_post(
            &posts[0].id,
            PostPatch {
                content: Some("changed".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(edited.send_from, SendFrom::ThisComputer);
    // The old plan is gone from the relay: its time comes and nothing is
    // sent; the changed post is handed over again and goes out once.
    e.posta.relay_sync().await.unwrap();
    set_time(&e, &w, at + Duration::minutes(1)).await;
    control(&w, "/__run", json!({})).await;
    let sent = e.platform.posts();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0].body["text"], "changed");
    e.posta.relay_sync().await.unwrap();
    assert_eq!(
        e.posta.get_post(&posts[0].id).await.unwrap().status,
        PostStatus::Published
    );
}

// ------------------------------------------------- media: Instagram

/// A plain HTTP GET from a wiremock handler (which can't await): Instagram
/// fetching the picture from the link in the container request.
fn fetch(url: &str) -> (u16, Vec<u8>) {
    use std::io::{Read, Write};
    let rest = url.strip_prefix("http://").expect("a local link");
    let (host, path) = rest.split_once('/').unwrap();
    let mut s = std::net::TcpStream::connect(host).unwrap();
    write!(
        s,
        "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&out[..split]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, out[split + 4..].to_vec())
}

#[derive(Default)]
struct Ig {
    token: String,
    /// The bytes Instagram fetched for each container, by container id.
    fetched: Vec<(u16, Vec<u8>)>,
    checks: u32,
    publishes: u32,
    log: Vec<String>,
}

const IG_USER: &str = "17841400000000009";

fn instagram(s: &mut Ig, req: &wiremock::Request) -> wiremock::ResponseTemplate {
    use wiremock::ResponseTemplate as R;
    let p = req.url.path().to_string();
    s.log.push(format!("{} {p}", req.method));
    let ok = |v: serde_json::Value| R::new(200).set_body_json(v);
    match (req.method.as_str(), p.as_str()) {
        ("POST", "/oauth/access_token") => {
            return ok(json!({"access_token": "short", "user_id": 1,
                "permissions": "instagram_business_basic,instagram_business_content_publish"}));
        }
        ("GET", "/access_token") => {
            s.token = "long".into();
            return ok(
                json!({"access_token": "long", "token_type": "bearer", "expires_in": 5_184_000}),
            );
        }
        _ => {}
    }
    let auth = req
        .headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if auth != format!("Bearer {}", s.token) {
        return R::new(400).set_body_json(
            json!({"error": {"message": "Invalid OAuth access token", "code": 190}}),
        );
    }
    let parts: Vec<&str> = p.trim_start_matches('/').split('/').skip(1).collect();
    let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
    match (req.method.as_str(), parts.as_slice()) {
        ("GET", ["me"]) => ok(json!({"user_id": IG_USER, "username": "maya", "name": "Maya"})),
        ("POST", [u, "media"]) if *u == IG_USER => {
            let link = body["image_url"].as_str().unwrap_or_default().to_string();
            let got = fetch(&link);
            let status = got.0;
            s.fetched.push(got);
            if status != 200 {
                return R::new(400)
                    .set_body_json(json!({"error": {"message": "Media download has failed"}}));
            }
            ok(json!({"id": format!("c{}", s.fetched.len())}))
        }
        ("POST", [u, "media_publish"]) if *u == IG_USER => {
            s.publishes += 1;
            ok(json!({"id": "m1"}))
        }
        ("GET", ["m1"]) => ok(json!({"id": "m1", "permalink": "https://www.instagram.com/p/m1/"})),
        ("GET", [c]) if c.starts_with('c') => {
            s.checks += 1;
            // Still processing through the first run's checks.
            let code = if s.checks <= 2 {
                "IN_PROGRESS"
            } else {
                "FINISHED"
            };
            ok(json!({"status_code": code, "status": code}))
        }
        _ => R::new(404).set_body_json(json!({"error": {"message": "unknown path"}})),
    }
}

#[tokio::test]
async fn an_instagram_picture_goes_out_from_the_real_worker_through_its_own_link() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[7u8; 32]), b64(&[8u8; 32]));
    let w = start(&auth, &data);
    let server = wiremock::MockServer::start().await;
    let ig = std::sync::Arc::new(std::sync::Mutex::new(Ig::default()));
    let st = ig.clone();
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(move |req: &wiremock::Request| instagram(&mut st.lock().unwrap(), req))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(common::t0());
    let mut registry = ProviderRegistry::new();
    registry.register(std::sync::Arc::new(
        providers::instagram::Instagram::new(
            providers::http::HttpClient::default(),
            "https://bounce.example/instagram",
        )
        .with_base(&server.uri()),
    ));
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: std::sync::Arc::new(clock.clone()),
            secrets: Box::new(MemorySecretStore::default()),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    // The media bucket is the R2 bucket bound to the Worker.
    posta
        .set_media_bucket(BucketConfig {
            endpoint: "https://acc.r2.cloudflarestorage.com".into(),
            region: "auto".into(),
            bucket: "posta-media".into(),
            access_key_id: "key".into(),
            secret_access_key: "secret".into(),
            public_base_url: None,
            ..Default::default()
        })
        .await
        .unwrap();
    posta.set_media_host(Some(std::sync::Arc::new(WorkerBucket {
        url: w.url.clone(),
    })));

    // Sign in (Instagram's browser step played here).
    let mut app = Fields::new();
    app.insert("client_id".into(), json!("ig-app"));
    app.insert("client_secret".into(), json!("ig-secret"));
    let begin = posta.begin_connect("instagram", app).await.unwrap();
    let q = common::platform::query_of(&begin.auth_url);
    let p2 = posta.clone();
    let sid = begin.session_id.clone();
    let waiting = tokio::spawn(async move { p2.finish_connect(&sid).await });
    common::platform::redirect(&q, &[("code", "code-1"), ("state", &q["state"])]).await;
    let ch = match waiting.await.unwrap().unwrap() {
        ConnectOutcome::Connected { channel, .. } => channel,
        other => panic!("expected a channel, got {other:?}"),
    };

    posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    let set_time = |t: chrono::DateTime<chrono::Utc>| {
        clock.set(t);
        control(&w, "/__time", json!({ "ms": t.timestamp_millis() }))
    };
    set_time(common::t0()).await;

    let png = common::platform::png(dir.path());
    let media = posta.import_media(png).await.unwrap().id;
    let at = common::t0() + Duration::hours(1);
    let posts = posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "from the relay".into(),
            media: vec![media],
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"post_type": "post"})),
                },
            )]
            .into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    // A relay without the media bucket bound can't serve the picture.
    let (from, why) = posta.relay_route(&posts[0].id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert!(why.unwrap().contains("R2"));
    // Deployed with the bucket bound.
    posta
        .relay_record_deploy_for_tests(Some("posta-media"))
        .unwrap();
    let (_, why) = posta.relay_route(&posts[0].id).await.unwrap();
    assert_eq!(why, None, "nothing keeps it from the relay now");
    let r = posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    let keys = bucket_keys(&w).await;
    assert_eq!(keys.len(), 1);
    assert!(keys[0].starts_with("posta/relay/"), "{keys:?}");
    assert!(keys[0].ends_with(".jpg"), "converted to JPEG: {keys:?}");
    // The free-plan estimate counts the platform fetching the file.
    let status = posta.relay_status().await.unwrap();
    assert_eq!(status.daily_requests_estimate, 24 * 60 * 3 + 5);

    // The computer is off. At its time: the container is made from the
    // relay's link, which Instagram fetches; it is still processing.
    set_time(at + Duration::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    {
        let s = ig.lock().unwrap();
        assert_eq!(s.fetched.len(), 1);
        assert_eq!(s.fetched[0].0, 200);
        assert_eq!(&s.fetched[0].1[..2], &[0xFF, 0xD8], "a JPEG");
        assert_eq!(s.publishes, 0);
    }
    // A minute later (two cron runs at once): finished, published once.
    set_time(at + Duration::minutes(2)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    assert_eq!(ig.lock().unwrap().publishes, 1);
    assert!(
        bucket_keys(&w).await.is_empty(),
        "the relay deleted the file"
    );

    // The computer is back: the result comes home.
    let r = posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    let got = posta.get_post(&posts[0].id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    posta.tick().await.unwrap();
    assert_eq!(ig.lock().unwrap().publishes, 1, "not published again here");
}

// ----------------------------------- Instagram: story sets, chosen covers

/// What one link of a container gave: the field, the status, the bytes.
type Fetched = (String, u16, Vec<u8>);

/// A fake Instagram for story sets and covers: each container fetches every
/// link it names (`image_url`, `video_url`, `cover_url`) from the relay, as
/// Instagram does; statuses are FINISHED; `media_publish` answers 500 for
/// the publishes listed in `fail`.
#[derive(Default)]
struct Ig2 {
    token: String,
    /// Per container: its body and what each of its links gave.
    containers: Vec<(serde_json::Value, Vec<Fetched>)>,
    /// The `creation_id` of each `media_publish`, in order.
    publishes: Vec<String>,
    fail: Vec<usize>,
}

fn instagram2(s: &mut Ig2, req: &wiremock::Request) -> wiremock::ResponseTemplate {
    use wiremock::ResponseTemplate as R;
    let p = req.url.path().to_string();
    let ok = |v: serde_json::Value| R::new(200).set_body_json(v);
    match (req.method.as_str(), p.as_str()) {
        ("POST", "/oauth/access_token") => {
            return ok(json!({"access_token": "short", "user_id": 1,
                "permissions": "instagram_business_basic,instagram_business_content_publish"}));
        }
        ("GET", "/access_token") => {
            s.token = "long".into();
            return ok(
                json!({"access_token": "long", "token_type": "bearer", "expires_in": 5_184_000}),
            );
        }
        _ => {}
    }
    let auth = req
        .headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if auth != format!("Bearer {}", s.token) {
        return R::new(400).set_body_json(
            json!({"error": {"message": "Invalid OAuth access token", "code": 190}}),
        );
    }
    let parts: Vec<&str> = p.trim_start_matches('/').split('/').skip(1).collect();
    let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
    match (req.method.as_str(), parts.as_slice()) {
        ("GET", ["me"]) => ok(json!({"user_id": IG_USER, "username": "maya", "name": "Maya"})),
        ("POST", [u, "media"]) if *u == IG_USER => {
            let mut got = Vec::new();
            for field in ["image_url", "video_url", "cover_url"] {
                if let Some(link) = body[field].as_str() {
                    let (status, bytes) = fetch(link);
                    got.push((field.to_string(), status, bytes));
                }
            }
            let failed = got.iter().any(|g| g.1 != 200);
            s.containers.push((body, got));
            if failed {
                return R::new(400)
                    .set_body_json(json!({"error": {"message": "Media download has failed"}}));
            }
            ok(json!({"id": format!("c{}", s.containers.len())}))
        }
        ("POST", [u, "media_publish"]) if *u == IG_USER => {
            let c = body["creation_id"].as_str().unwrap_or_default().to_string();
            s.publishes.push(c.clone());
            if s.fail.contains(&s.publishes.len()) {
                return R::new(500).set_body_json(
                    json!({"error": {"message": "An unknown error occurred", "code": 1}}),
                );
            }
            ok(json!({"id": format!("m-{c}")}))
        }
        ("GET", [m]) if m.starts_with("m-") => {
            ok(json!({"id": m, "permalink": format!("https://www.instagram.com/p/{m}/")}))
        }
        ("GET", [c]) if c.starts_with('c') => {
            ok(json!({"status_code": "FINISHED", "status": "FINISHED"}))
        }
        _ => R::new(404).set_body_json(json!({"error": {"message": "unknown path"}})),
    }
}

/// A short MP4 header (what `import_media` takes as a video).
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

/// The real Worker, a fake Instagram, and a `Posta` signed in to it with
/// the Worker's bucket as its media bucket and the relay attached.
struct IgRelay {
    w: Worker,
    ig: std::sync::Arc<std::sync::Mutex<Ig2>>,
    posta: Posta,
    ch: Channel,
    clock: MockClock,
    dir: tempfile::TempDir,
    _server: wiremock::MockServer,
}

impl IgRelay {
    async fn new(seed: u8) -> Self {
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let (auth, data) = (b64(&[seed; 32]), b64(&[seed + 1; 32]));
        let w = start(&auth, &data);
        let server = wiremock::MockServer::start().await;
        let ig = std::sync::Arc::new(std::sync::Mutex::new(Ig2::default()));
        let st = ig.clone();
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(move |req: &wiremock::Request| instagram2(&mut st.lock().unwrap(), req))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(common::t0());
        let mut registry = ProviderRegistry::new();
        registry.register(std::sync::Arc::new(
            providers::instagram::Instagram::new(
                providers::http::HttpClient::default(),
                "https://bounce.example/instagram",
            )
            .with_base(&server.uri()),
        ));
        let posta = Posta::open_with(
            dir.path(),
            PostaOptions {
                clock: std::sync::Arc::new(clock.clone()),
                secrets: Box::new(MemorySecretStore::default()),
                registry,
                config: SchedulerConfig::default(),
            },
        )
        .unwrap();
        posta
            .set_media_bucket(common::worker::r2_bucket())
            .await
            .unwrap();
        posta.set_media_host(Some(std::sync::Arc::new(WorkerBucket {
            url: w.url.clone(),
        })));
        let mut app = Fields::new();
        app.insert("client_id".into(), json!("ig-app"));
        app.insert("client_secret".into(), json!("ig-secret"));
        let begin = posta.begin_connect("instagram", app).await.unwrap();
        let q = common::platform::query_of(&begin.auth_url);
        let p2 = posta.clone();
        let sid = begin.session_id.clone();
        let waiting = tokio::spawn(async move { p2.finish_connect(&sid).await });
        common::platform::redirect(&q, &[("code", "code-1"), ("state", &q["state"])]).await;
        let ch = match waiting.await.unwrap().unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("expected a channel, got {other:?}"),
        };
        posta.relay_attach(&w.url, &auth, &data).await.unwrap();
        posta
            .relay_record_deploy_for_tests(Some(&common::worker::r2_bucket().bucket))
            .unwrap();
        let e = Self {
            w,
            ig,
            posta,
            ch,
            clock,
            dir,
            _server: server,
        };
        e.set_time(common::t0()).await;
        e
    }

    async fn set_time(&self, t: chrono::DateTime<chrono::Utc>) {
        self.clock.set(t);
        control(&self.w, "/__time", json!({ "ms": t.timestamp_millis() })).await;
    }

    /// Two cron runs at once.
    async fn double_cron(&self) {
        tokio::join!(
            control(&self.w, "/__run", json!({})),
            control(&self.w, "/__run", json!({}))
        );
    }

    async fn schedule(
        &self,
        media: Vec<String>,
        settings: serde_json::Value,
        at: chrono::DateTime<chrono::Utc>,
    ) -> String {
        self.posta
            .create_post(NewPost {
                channel_ids: vec![self.ch.id.clone()],
                content: "from the relay".into(),
                media,
                per_channel: [(
                    self.ch.id.clone(),
                    ChannelOverride {
                        content: None,
                        settings: Some(settings),
                    },
                )]
                .into(),
                publish_at: Some(at),
                mode: PostMode::Schedule,
                ..Default::default()
            })
            .await
            .unwrap()[0]
            .id
            .clone()
    }
}

#[tokio::test]
async fn an_instagram_story_set_goes_out_from_the_real_worker_one_story_at_a_time() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let e = IgRelay::new(21).await;
    let png = common::platform::png(e.dir.path());
    let a = e.posta.import_media(png.clone()).await.unwrap().id;
    let v = e
        .posta
        .import_media(mp4(e.dir.path(), "v.mp4"))
        .await
        .unwrap()
        .id;
    let b = e.posta.import_media(png).await.unwrap().id;
    let at = common::t0() + Duration::hours(1);
    let id = e
        .schedule(vec![a, v, b], json!({"post_type": "story"}), at)
        .await;
    // No new plan language: a relay of version 2 (media) takes it.
    e.posta
        .relay_record_old_deploy_for_tests(Some(&common::worker::r2_bucket().bucket), 2)
        .unwrap();
    let (_, why) = e.posta.relay_route(&id).await.unwrap();
    assert_eq!(why, None, "nothing keeps it from the relay");
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    let mut keys = bucket_keys(&e.w).await;
    keys.sort();
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert!(
        keys.iter().filter(|k| k.ends_with(".jpg")).count() == 2
            && keys.iter().any(|k| k.ends_with(".mp4"))
    );

    // The computer is off. At its time, two cron runs at once: every
    // container from the relay's links, then each story published once, in
    // order.
    e.set_time(at + Duration::seconds(30)).await;
    e.double_cron().await;
    {
        let s = e.ig.lock().unwrap();
        assert_eq!(s.containers.len(), 3, "one container per story");
        for (k, (body, got)) in s.containers.iter().enumerate() {
            assert_eq!(body["media_type"], "STORIES");
            assert!(body.get("caption").is_none(), "no caption on a set");
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].1, 200);
            if k == 1 {
                assert_eq!(got[0].0, "video_url");
                assert_eq!(&got[0].2[4..8], b"ftyp", "the video as it is");
            } else {
                assert_eq!(&got[0].2[..2], &[0xFF, 0xD8], "a JPEG");
            }
        }
        assert_eq!(s.publishes, ["c1", "c2", "c3"]);
    }
    assert!(
        bucket_keys(&e.w).await.is_empty(),
        "the relay deleted the files"
    );
    // Later runs send nothing more.
    e.set_time(at + Duration::minutes(3)).await;
    e.double_cron().await;
    assert_eq!(e.ig.lock().unwrap().publishes.len(), 3);

    // The computer is back: the last story is the release, as here.
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    let got = e.posta.get_post(&id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m-c3/")
    );

    // A second set whose second story gets no clear answer: the first is
    // live, the second never sent again, the third never sent; the post
    // needs review and says how many went out.
    e.ig.lock().unwrap().fail = vec![5];
    let png = common::platform::png(e.dir.path());
    let mut media = Vec::new();
    for _ in 0..3 {
        media.push(e.posta.import_media(png.clone()).await.unwrap().id);
    }
    let at2 = at + Duration::hours(1);
    let id2 = e.schedule(media, json!({"post_type": "story"}), at2).await;
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    e.set_time(at2 + Duration::seconds(30)).await;
    e.double_cron().await;
    e.set_time(at2 + Duration::minutes(5)).await;
    e.double_cron().await;
    assert_eq!(
        e.ig.lock().unwrap().publishes,
        ["c1", "c2", "c3", "c4", "c5"]
    );
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    let got = e.posta.get_post(&id2).await.unwrap();
    assert_eq!(got.status, PostStatus::NeedsReview);
    let err = got.error.unwrap_or_default();
    assert!(err.contains("published 1 of the 3 stories"), "{err}");
    // Never sent again, here either.
    e.posta.tick().await.unwrap();
    assert_eq!(e.ig.lock().unwrap().publishes.len(), 5);
}

#[tokio::test]
async fn an_instagram_reel_with_a_chosen_cover_goes_out_from_the_real_worker() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let e = IgRelay::new(31).await;
    let video = e
        .posta
        .import_media(mp4(e.dir.path(), "reel.mp4"))
        .await
        .unwrap()
        .id;
    let cover = e
        .posta
        .import_media(common::platform::png(e.dir.path()))
        .await
        .unwrap()
        .id;
    e.posta
        .set_media_details(
            &video,
            MediaDetailsInput {
                thumbnail_id: Some(Some(cover)),
                thumbnail_ms: Some(Some(1500)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let at = common::t0() + Duration::hours(1);
    let id = e
        .schedule(vec![video], json!({"post_type": "post"}), at)
        .await;
    let (_, why) = e.posta.relay_route(&id).await.unwrap();
    assert_eq!(why, None, "nothing keeps it from the relay");
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    let keys = bucket_keys(&e.w).await;
    assert_eq!(keys.len(), 2, "the video and its cover: {keys:?}");
    // The free-plan estimate counts Instagram fetching both files.
    let status = e.posta.relay_status().await.unwrap();
    assert_eq!(status.daily_requests_estimate, 24 * 60 * 3 + 2 * 5);

    e.set_time(at + Duration::seconds(30)).await;
    e.double_cron().await;
    {
        let s = e.ig.lock().unwrap();
        assert_eq!(s.containers.len(), 1);
        let (body, got) = &s.containers[0];
        assert_eq!(body["media_type"], "REELS");
        // The picture wins over the frame, as in a local send.
        assert!(body.get("thumb_offset").is_none(), "{body}");
        let cover = got
            .iter()
            .find(|g| g.0 == "cover_url")
            .expect("a cover link");
        assert_eq!(cover.1, 200);
        assert_eq!(
            &cover.2[..2],
            &[0xFF, 0xD8],
            "the cover as JPEG (Meta: JPEG, 8 MB at most)"
        );
        let video = got.iter().find(|g| g.0 == "video_url").unwrap();
        assert_eq!(&video.2[4..8], b"ftyp");
        assert_eq!(s.publishes, ["c1"]);
    }
    assert!(
        bucket_keys(&e.w).await.is_empty(),
        "the relay deleted both files"
    );
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    let got = e.posta.get_post(&id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published);
    e.posta.tick().await.unwrap();
    assert_eq!(
        e.ig.lock().unwrap().publishes.len(),
        1,
        "not published again here"
    );
}

// ------------------------------------------------------------- Pinterest

/// The real Worker and a `Posta` signed in to a fake Pinterest.
struct PinRelay {
    w: Worker,
    pinterest: common::pinterest::Fake,
    posta: Posta,
    ch: Channel,
    clock: MockClock,
    dir: tempfile::TempDir,
}

impl PinRelay {
    /// `None` without Node.
    async fn new(seed: u8) -> Option<Self> {
        if !node_ok() {
            eprintln!(
                "note: Node 18 or later is not installed; the relay end-to-end test is skipped"
            );
            return None;
        }
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let (auth, data) = (b64(&[seed; 32]), b64(&[seed + 1; 32]));
        let w = start(&auth, &data);
        let pinterest = common::pinterest::Fake::start().await;
        pinterest.s().fetch = Some(fetch);
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(common::t0());
        let mut registry = ProviderRegistry::new();
        registry.register(std::sync::Arc::new(
            providers::pinterest::Pinterest::new(providers::http::HttpClient::default())
                .api(&pinterest.api()),
        ));
        let posta = Posta::open_with(
            dir.path(),
            PostaOptions {
                clock: std::sync::Arc::new(clock.clone()),
                secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
                registry,
                config: SchedulerConfig::default(),
            },
        )
        .unwrap();
        let bucket = common::worker::r2_bucket();
        posta.set_media_bucket(bucket.clone()).await.unwrap();
        posta.set_media_host(Some(std::sync::Arc::new(WorkerBucket {
            url: w.url.clone(),
        })));
        let mut app = Fields::new();
        app.insert("client_id".into(), json!("app-1"));
        app.insert("client_secret".into(), json!("app-secret"));
        let begin = posta.begin_connect("pinterest", app).await.unwrap();
        let q = common::platform::query_of(&begin.auth_url);
        let p2 = posta.clone();
        let sid = begin.session_id.clone();
        let waiting = tokio::spawn(async move { p2.finish_connect(&sid).await });
        common::platform::redirect(&q, &[("code", "good-code"), ("state", &q["state"])]).await;
        let ch = match waiting.await.unwrap().unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("expected a channel, got {other:?}"),
        };
        posta.relay_attach(&w.url, &auth, &data).await.unwrap();
        // Version 3 is enough: no relay has to be updated for Pinterest.
        posta
            .relay_record_old_deploy_for_tests(Some(&bucket.bucket), 3)
            .unwrap();
        let e = Self {
            w,
            pinterest,
            posta,
            ch,
            clock,
            dir,
        };
        e.set_time(common::t0()).await;
        Some(e)
    }

    async fn set_time(&self, t: chrono::DateTime<chrono::Utc>) {
        self.clock.set(t);
        control(&self.w, "/__time", json!({ "ms": t.timestamp_millis() })).await;
    }

    /// The computer is off: only the relay runs, two runs at once each time.
    async fn relay_runs(&self, from: chrono::DateTime<chrono::Utc>, minutes: i64) {
        for m in 0..minutes {
            self.set_time(from + Duration::seconds(30 + 65 * m)).await;
            tokio::join!(
                control(&self.w, "/__run", json!({})),
                control(&self.w, "/__run", json!({}))
            );
        }
    }

    async fn picture(&self) -> String {
        let p = common::platform::png(self.dir.path());
        self.posta.import_media(p).await.unwrap().id
    }

    async fn video(&self) -> String {
        let p = common::pinterest::mp4(self.dir.path(), "cake.mp4", 100_000);
        self.posta.import_media(p).await.unwrap().id
    }

    /// A pin in an hour, handed to the relay.
    async fn hand_over(&self, media: Vec<String>) -> String {
        let post = NewPost {
            channel_ids: vec![self.ch.id.clone()],
            content: "from the relay".into(),
            media,
            per_channel: [(
                self.ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"board": "9001", "title": "Lemon cake"})),
                },
            )]
            .into(),
            publish_at: Some(self.at()),
            mode: PostMode::Schedule,
            ..Default::default()
        };
        let id = self.posta.create_post(post).await.unwrap()[0].id.clone();
        let (_, why) = self.posta.relay_route(&id).await.unwrap();
        assert_eq!(why, None, "nothing keeps it from the relay");
        let r = self.posta.relay_sync().await.unwrap();
        assert_eq!(r.handed, 1, "{r:?}");
        id
    }

    fn at(&self) -> chrono::DateTime<chrono::Utc> {
        common::t0() + Duration::hours(1)
    }

    /// The computer is back; it must not send the post either.
    async fn back(&self, id: &str) -> Post {
        self.posta.relay_sync().await.unwrap();
        self.posta.tick().await.unwrap();
        self.posta.get_post(id).await.unwrap()
    }
}

#[tokio::test]
async fn relay_sends_a_pinterest_picture() {
    let Some(e) = PinRelay::new(41).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    e.relay_runs(e.at(), 2).await;
    let pins = e.pinterest.pins().await;
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0]["media_source"]["source_type"], "image_url");
    {
        let s = e.pinterest.s();
        assert_eq!(s.fetched.len(), 1);
        assert_eq!(s.fetched[0].0, 200, "the link answers");
        assert_eq!(&s.fetched[0].1[1..4], b"PNG", "with the picture");
    }
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(
        p.release_url.as_deref(),
        Some("https://www.pinterest.com/pin/813744226420795884/")
    );
    assert_eq!(e.pinterest.pins().await.len(), 1);
}

#[tokio::test]
async fn relay_sends_a_pinterest_video() {
    let Some(e) = PinRelay::new(43).await else {
        return;
    };
    let all = [
        "Content-Type",
        "key",
        "policy",
        "x-amz-algorithm",
        "x-amz-credential",
        "x-amz-date",
        "x-amz-security-token",
        "x-amz-signature",
    ];
    {
        let mut s = e.pinterest.s();
        s.parameters = all.map(|k| (k, "a value")).to_vec();
        s.states = vec!["registered", "processing", "processing"];
    }
    let id = e.hand_over(vec![e.video().await]).await;
    e.relay_runs(e.at(), 6).await;
    let sent = e.pinterest.requests("POST", "/files").await;
    assert_eq!(sent.len(), 1);
    assert_eq!(common::pinterest::header(&sent[0], "authorization"), "");
    let mut parts = common::pinterest::parts(&sent[0]);
    let (name, bytes) = parts.pop().unwrap();
    assert_eq!(name, "file");
    assert!(bytes == std::fs::read(e.dir.path().join("cake.mp4")).unwrap());
    let names: Vec<_> = parts.iter().map(|p| &*p.0).collect();
    assert_eq!(names, all);
    assert!(parts.iter().all(|p| p.1 == b"a value"));
    assert_eq!(e.pinterest.pins().await.len(), 1);
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(e.pinterest.pins().await.len(), 1);
}

/// The relay can only pass on the fields it knows. If Pinterest changes
/// them, the post fails and nothing is pinned.
#[tokio::test]
async fn relay_upload_without_a_documented_field_fails_before_the_pin() {
    let Some(e) = PinRelay::new(45).await else {
        return;
    };
    let id = e.hand_over(vec![e.video().await]).await;
    e.relay_runs(e.at(), 2).await;
    assert!(e.pinterest.pins().await.is_empty());
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::Failed, "{:?}", p.error);
}

#[tokio::test]
async fn relay_unclear_pinterest_create_needs_review() {
    let Some(e) = PinRelay::new(47).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    e.pinterest.s().refuse_pin = Some((500, 0, "x"));
    e.relay_runs(e.at(), 4).await;
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::NeedsReview, "{:?}", p.error);
    assert_eq!(e.pinterest.pins().await.len(), 1);
}

/// Pinterest couldn't fetch the picture this minute: no pin was made, so the
/// relay asks again.
#[tokio::test]
async fn relay_asks_again_when_pinterest_cannot_fetch_the_picture() {
    let Some(e) = PinRelay::new(57).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    e.pinterest.s().refuse_pin = Some((400, 1, "Unable to reach the URL. Please try again."));
    e.relay_runs(e.at(), 1).await;
    e.pinterest.s().refuse_pin = None;
    e.relay_runs(e.at() + Duration::minutes(2), 6).await;
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(e.pinterest.pins().await.len(), 2, "refused once, made once");
}

/// What Pinterest refuses is explained as when this computer sends it.
#[tokio::test]
async fn relay_explains_a_pinterest_refusal() {
    let Some(e) = PinRelay::new(49).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    e.pinterest.s().refuse_pin = Some((404, 40, "Board not found."));
    e.relay_runs(e.at(), 2).await;
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::Failed);
    let why = p.error.unwrap();
    assert!(why.contains("no longer there"), "{why}");
}

#[tokio::test]
async fn relay_renewed_pinterest_sign_in_comes_back() {
    let Some(e) = PinRelay::new(51).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    // Pinterest no longer takes the access token; the renewal gives a new
    // refresh token, and the old one is worth nothing.
    e.pinterest.s().access = "withdrawn".into();
    e.relay_runs(e.at(), 2).await;
    let p = e.back(&id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let all: serde_json::Value =
        serde_json::from_slice(&std::fs::read(e.dir.path().join("secrets.json")).unwrap()).unwrap();
    let kept = all[&e.ch.id]["refreshToken"].as_str().unwrap().to_string();
    assert_eq!(kept, e.pinterest.s().refresh);
    assert_ne!(kept, "refresh-1");
}

#[tokio::test]
async fn edited_pin_goes_out_edited() {
    let Some(e) = PinRelay::new(53).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    let patch = PostPatch {
        content: Some("changed".into()),
        ..Default::default()
    };
    e.posta.update_post(&id, patch).await.unwrap();
    e.posta.relay_sync().await.unwrap();
    e.relay_runs(e.at(), 2).await;
    let pins = e.pinterest.pins().await;
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0]["description"], "changed");
}

#[tokio::test]
async fn deleted_pin_does_not_go_out() {
    let Some(e) = PinRelay::new(55).await else {
        return;
    };
    let id = e.hand_over(vec![e.picture().await]).await;
    e.posta.delete_post(&id).await.unwrap();
    e.relay_runs(e.at(), 2).await;
    assert!(e.pinterest.pins().await.is_empty());
}
