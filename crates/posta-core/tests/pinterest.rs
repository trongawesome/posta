//! The `pinterest` and `pinterest-sandbox` providers against a fake
//! Pinterest on a local wiremock server (never Pinterest), driven through
//! `Posta` on simulated time.
//!
//! Expected requests come from Pinterest's API description 5.32.0 (read
//! 2026-12-22, see docs/superpowers/specs/2026-12-22-pinterest-design.md) and
//! from Postiz's `pinterest.provider.ts`.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Duration as D;
use common::platform::{query_of, redirect};
use common::t0;
use posta_core::providers::Provider;
use posta_core::providers::http::HttpClient;
use posta_core::providers::pinterest::Pinterest;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const LIVE: &str = "pinterest";
const TEST: &str = "pinterest-sandbox";
const SCOPES: &str = "boards:read,boards:write,pins:read,pins:write,user_accounts:read";

// -------------------------------------------------------- the fake Pinterest

#[derive(Default)]
struct St {
    access: String,
    refresh: String,
    generation: u32,
    /// How many boards the account has.
    boards: usize,
    /// The account's boards may not be read.
    denied: bool,
    /// Creating a pin is refused with this status, code and message.
    refuse_pin: Option<(u16, i64, &'static str)>,
    /// The pin is created, and then the connection drops.
    lose_answer: bool,
    /// What uploads are to carry besides the file, in order.
    parameters: Vec<(&'static str, &'static str)>,
    /// The file server refuses the upload.
    refuse_file: Option<(u16, &'static str)>,
    /// What an upload's state is, one answer a question; then "succeeded".
    states: Vec<&'static str>,
    /// Asking for the state is answered with this status.
    trouble: Option<u16>,
    /// Creating a pin takes this long (real time).
    slow_pin: Option<std::time::Duration>,
}

struct Fake {
    server: MockServer,
    st: Arc<Mutex<St>>,
}

fn header(r: &Request, k: &str) -> String {
    let v = r.headers.get(k).and_then(|v| v.to_str().ok());
    v.unwrap_or_default().to_string()
}

fn query(r: &Request, k: &str) -> String {
    let q = r.url.query_pairs().find(|(a, _)| a == k);
    q.map(|(_, v)| v.into_owned()).unwrap_or_default()
}

fn refusal(status: u16, code: i64, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"code": code, "message": message}))
}

/// `None` when the request carries the current access token.
fn refused(st: &St, r: &Request) -> Option<ResponseTemplate> {
    (header(r, "authorization") != format!("Bearer {}", st.access))
        .then(|| refusal(401, 2, "Authentication failed."))
}

impl Fake {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let st = Arc::new(Mutex::new(St {
            boards: 2,
            parameters: vec![
                ("x-amz-date", "20261222T000000Z"),
                ("x-amz-signature", "sig"),
                ("key", "uploads/1"),
                ("policy", "cG9saWN5"),
                ("Content-Type", "multipart/form-data"),
            ],
            ..Default::default()
        }));

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v5/oauth/token"))
            .respond_with(move |r: &Request| {
                let basic = format!("Basic {}", STANDARD.encode("app-1:app-secret"));
                if header(r, "authorization") != basic {
                    return refusal(401, 2, "Authentication failed.");
                }
                let f: HashMap<String, String> =
                    form_urlencoded::parse(&r.body).into_owned().collect();
                let mut s = s.lock().unwrap();
                let good = match &*f["grant_type"] {
                    "authorization_code" => {
                        f["code"] == "good-code" && f["redirect_uri"].starts_with("https://")
                    }
                    "refresh_token" => f["refresh_token"] == s.refresh,
                    other => panic!("{other}"),
                };
                if !good {
                    return refusal(400, 283, "Invalid authorization code or refresh token.");
                }
                s.generation += 1;
                s.access = format!("access-{}", s.generation);
                s.refresh = format!("refresh-{}", s.generation);
                ResponseTemplate::new(200).set_body_json(json!({
                    "access_token": s.access, "refresh_token": s.refresh,
                    "response_type": f["grant_type"], "token_type": "bearer",
                    "expires_in": 2_592_000, "refresh_token_expires_in": 5_184_000,
                    "scope": SCOPES
                }))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v5/user_account"))
            .respond_with(move |r: &Request| {
                if let Some(no) = refused(&s.lock().unwrap(), r) {
                    return no;
                }
                ResponseTemplate::new(200).set_body_json(json!({
                    "id": "2783136121146311751", "account_type": "BUSINESS",
                    "username": "adabakes", "profile_image": "https://pin.example/ada.jpg"
                }))
            })
            .mount(&server)
            .await;

        // 250 boards a page; the bookmark is where the next page begins.
        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v5/boards"))
            .respond_with(move |r: &Request| {
                let s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if s.denied {
                    return refusal(403, 7, "PINNER_DATA_ACCESS_DENIED");
                }
                assert_eq!(query(r, "page_size"), "250");
                let from = query(r, "bookmark").parse().unwrap_or(0);
                let to = s.boards.min(from + 250);
                let items: Vec<_> = (from..to)
                    .map(|i| json!({"id": format!("{}", 9000 + i), "name": format!("Board {i}")}))
                    .collect();
                let next = (to < s.boards).then(|| to.to_string());
                ResponseTemplate::new(200).set_body_json(json!({"items": items, "bookmark": next}))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v5/pins"))
            .and(move |_: &Request| s.lock().unwrap().lose_answer)
            .respond_with_err(|_: &Request| std::io::Error::other("connection reset"))
            .with_priority(1)
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v5/pins"))
            .respond_with(move |r: &Request| {
                let s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if let Some((status, code, message)) = s.refuse_pin {
                    return refusal(status, code, message);
                }
                let mut b: Value = serde_json::from_slice(&r.body).unwrap();
                b["id"] = json!("813744226420795884");
                let answer = ResponseTemplate::new(201).set_body_json(b);
                answer.set_delay(s.slow_pin.unwrap_or_default())
            })
            .mount(&server)
            .await;

        let s = st.clone();
        let uri = server.uri();
        Mock::given(method("POST"))
            .and(path("/v5/media"))
            .respond_with(move |r: &Request| {
                let s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                let b: Value = serde_json::from_slice(&r.body).unwrap();
                assert_eq!(b, json!({"media_type": "video"}));
                let p: serde_json::Map<String, Value> = s
                    .parameters
                    .iter()
                    .map(|(k, v)| (k.to_string(), json!(v)))
                    .collect();
                ResponseTemplate::new(201).set_body_json(json!({
                    "media_id": "12345", "media_type": "video",
                    "upload_url": format!("{uri}/files"), "upload_parameters": p
                }))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/files"))
            .respond_with(move |_: &Request| match s.lock().unwrap().refuse_file {
                Some((status, code)) => ResponseTemplate::new(status).set_body_string(format!(
                    "<?xml version=\"1.0\"?><Error><Code>{code}</Code>\
                     <Message>The file was refused: {code}</Message></Error>"
                )),
                None => ResponseTemplate::new(204),
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v5/media/12345"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if let Some(status) = s.trouble {
                    return refusal(status, 0, "trouble");
                }
                let state = match s.states.is_empty() {
                    true => "succeeded",
                    false => s.states.remove(0),
                };
                ResponseTemplate::new(200).set_body_json(json!({
                    "media_id": "12345", "media_type": "video", "status": state
                }))
            })
            .mount(&server)
            .await;
        Self { server, st }
    }

    /// The pins that were asked for.
    async fn pins(&self) -> Vec<Value> {
        let all = self.requests("POST", "/v5/pins").await;
        all.iter()
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect()
    }

    fn s(&self) -> std::sync::MutexGuard<'_, St> {
        self.st.lock().unwrap()
    }

    fn api(&self) -> String {
        format!("{}/v5", self.server.uri())
    }

    async fn requests(&self, verb: &str, p: &str) -> Vec<Request> {
        let all = self.server.received_requests().await.unwrap();
        all.into_iter()
            .filter(|r| r.method.as_str() == verb && r.url.path() == p)
            .collect()
    }
}

// ------------------------------------------------------------------ the app

/// Posta with both ways to connect, each with its own fake server.
struct T {
    posta: Posta,
    live: Fake,
    test: Fake,
    clock: MockClock,
    dir: tempfile::TempDir,
}

fn open(dir: &Path, clock: &MockClock, live: &Fake, test: &Fake) -> Posta {
    let http = HttpClient::new(Arc::new(RecordingSleeper::new()));
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(Pinterest::new(http.clone()).api(&live.api())));
    registry.register(Arc::new(Pinterest::sandbox(http).api(&test.api())));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

fn settings() -> Value {
    json!({"board": "9001", "title": "Lemon cake", "link": "https://example.com/lemon-cake"})
}

fn with(changes: Value) -> Value {
    let mut s = settings();
    for (k, v) in changes.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

/// A picture of one colour; the kind is that of the name's ending.
fn picture(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let p = dir.join(name);
    image::RgbImage::from_pixel(w, h, image::Rgb([200, 160, 10]))
        .save(&p)
        .unwrap();
    p
}

/// A file that is recognised as an MP4, `size` bytes long.
fn mp4(dir: &Path, name: &str, size: usize) -> PathBuf {
    let mut b = vec![0, 0, 0, 24];
    b.extend(b"ftypisom\0\0\x02\0isomiso2");
    b.extend((b.len()..size).map(|i| (i % 251) as u8 ^ (i >> 16) as u8));
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

impl T {
    async fn new() -> Self {
        let (live, test) = (Fake::start().await, Fake::start().await);
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let posta = open(dir.path(), &clock, &live, &test);
        Self {
            posta,
            live,
            test,
            clock,
            dir,
        }
    }

    /// Signs in as a person would; Pinterest's page, and the result.
    async fn try_connect(&self, provider: &str) -> (String, Result<ConnectOutcome>) {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!("app-1"));
        f.insert("client_secret".into(), json!("app-secret"));
        let start = self.posta.begin_connect(provider, f).await.unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        let q = query_of(&start.auth_url);
        redirect(&q, &[("code", "good-code"), ("state", &q["state"])]).await;
        (start.auth_url, waiting.await.unwrap())
    }

    async fn connect(&self, provider: &str) -> Channel {
        match self.try_connect(provider).await.1.unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("{other:?}"),
        }
    }

    fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let b = std::fs::read(self.dir.path().join("secrets.json")).unwrap();
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&b).unwrap();
        all[channel].clone()
    }

    async fn media(&self, p: PathBuf) -> String {
        self.posta.import_media(p).await.unwrap().id
    }

    async fn pic(&self, name: &str, w: u32, h: u32) -> String {
        self.media(picture(self.dir.path(), name, w, h)).await
    }

    async fn video(&self) -> String {
        self.media(mp4(self.dir.path(), "cake.mp4", 100_000)).await
    }

    fn new_post(&self, ch: &str, media: Vec<String>, settings: Value) -> NewPost {
        NewPost {
            channel_ids: vec![ch.into()],
            content: "Sour, soft and quick.".into(),
            media,
            per_channel: [(
                ch.to_string(),
                ChannelOverride {
                    content: None,
                    settings: Some(settings),
                },
            )]
            .into(),
            mode: PostMode::Now,
            ..Default::default()
        }
    }

    /// Posts now, and waits up to 5 minutes for the result.
    async fn send(&self, ch: &str, media: Vec<String>, settings: Value) -> Post {
        let n = self.new_post(ch, media, settings);
        let p = self.posta.create_post(n).await.unwrap().remove(0);
        self.settle(&p.id).await
    }

    async fn settle(&self, id: &str) -> Post {
        for _ in 0..30 {
            self.posta.tick().await.unwrap();
            let p = self.posta.get_post(id).await.unwrap();
            if !matches!(p.status, PostStatus::Publishing | PostStatus::Scheduled) {
                return p;
            }
            self.clock.advance(D::seconds(10));
        }
        self.posta.get_post(id).await.unwrap()
    }

    async fn alt(&self, media: &str, alt: &str) {
        let d = MediaDetailsInput {
            alt: Some(alt.into()),
            ..Default::default()
        };
        self.posta.set_media_details(media, d).await.unwrap();
    }

    async fn boards(&self, ch: &str) -> Result<Value> {
        self.posta.run_provider_tool(ch, "boards", json!({})).await
    }
}

// --------------------------------------------------------------- the sign-in

#[tokio::test]
async fn sign_in_uses_basic_auth_and_comma_scopes() {
    let t = T::new().await;
    let (page, r) = t.try_connect(LIVE).await;
    let ConnectOutcome::Connected { channel, .. } = r.unwrap() else {
        panic!("one channel is connected at once");
    };
    assert!(
        page.starts_with("https://www.pinterest.com/oauth/?"),
        "{page}"
    );
    let q = query_of(&page);
    assert_eq!(q["scope"], SCOPES);
    assert_eq!(q["client_id"], "app-1");
    assert!(!q.contains_key("code_challenge"), "{q:?}");
    // The secret goes in the header only (the fake checks the header).
    let asked = &t.live.requests("POST", "/v5/oauth/token").await[0];
    let body = String::from_utf8_lossy(&asked.body);
    assert!(!body.contains("app-secret"), "{body}");
    assert_eq!(channel.name, "adabakes");
    assert_eq!(channel.username.as_deref(), Some("adabakes"));
}

#[tokio::test]
async fn each_side_uses_its_own_token_address() {
    let t = T::new().await;
    t.connect(TEST).await;
    assert_eq!(t.test.requests("POST", "/v5/oauth/token").await.len(), 1);
    assert!(t.live.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_addresses_are_pinterests_own() {
    let http = || HttpClient::new(Arc::new(RecordingSleeper::new()));
    let live = Pinterest::new(http()).oauth().unwrap();
    let test = Pinterest::sandbox(http()).oauth().unwrap();
    assert_eq!(live.token_url, "https://api.pinterest.com/v5/oauth/token");
    assert_eq!(
        test.token_url,
        "https://api-sandbox.pinterest.com/v5/oauth/token"
    );
    assert_eq!(live.auth_url, test.auth_url);
}

/// A pin scheduled for the test area must never become a public one, so
/// connecting the approved app doesn't take the test channel over.
#[tokio::test]
async fn the_test_channel_stays_its_own() {
    let t = T::new().await;
    let test = t.connect(TEST).await;
    let live = t.connect(LIVE).await;
    assert_ne!(test.id, live.id);
    let all = t.posta.channels().await.unwrap();
    let mut ids: Vec<_> = all.iter().map(|c| &*c.provider).collect();
    ids.sort();
    assert_eq!(ids, [LIVE, TEST]);
    // Signing in again renews the channel that is there.
    assert_eq!(t.connect(TEST).await.id, test.id);
}

#[tokio::test]
async fn both_ways_share_the_app_and_say_what_they_are() {
    let t = T::new().await;
    let all = t.posta.providers().await;
    let get = |id: &str| all.iter().find(|p| p.id == id).unwrap().clone();
    let (live, test) = (get(LIVE), get(TEST));
    assert_eq!(live.name, "Pinterest");
    assert_eq!(test.name, "Pinterest test area");
    assert_eq!(test.shares_app_with.as_deref(), Some(LIVE));
    let (a, b) = (
        live.connection_method.unwrap(),
        test.connection_method.unwrap(),
    );
    assert_eq!((&*a.group, a.rank), (LIVE, 1));
    assert_eq!((&*b.group, b.rank), (LIVE, 2));
    assert_eq!(a.label, "My app has Standard access");
    assert_eq!(b.label, "My app has Trial access");
    assert!(b.description.contains("no video"), "{}", b.description);
}

#[tokio::test]
async fn refresh_saves_the_new_refresh_token() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    assert_eq!(t.secrets(&ch.id)["refreshToken"], "refresh-1");
    t.clock.advance(D::days(31));
    t.boards(&ch.id).await.unwrap();
    let s = t.secrets(&ch.id);
    assert_eq!(s["accessToken"], "access-2");
    assert_eq!(s["refreshToken"], "refresh-2");
}

// --------------------------------------------------------------- the boards

#[tokio::test]
async fn boards_come_from_every_page() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    t.live.st.lock().unwrap().boards = 251;
    let v = t.boards(&ch.id).await.unwrap();
    let v = v.as_array().unwrap();
    assert_eq!(v.len(), 251);
    assert_eq!(v[250], json!({"value": "9250", "label": "Board 250"}));
}

#[tokio::test]
async fn denied_boards_ask_for_a_business_account() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    t.live.st.lock().unwrap().denied = true;
    let e = t.boards(&ch.id).await.unwrap_err().to_string();
    assert!(e.contains("business account"), "{e}");
}

// -------------------------------------------------------------- the settings

#[tokio::test]
async fn settings_are_checked() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let square = t.pic("a.png", 100, 100).await;
    let tall = t.pic("b.png", 100, 200).await;
    let gif = t.pic("c.gif", 100, 100).await;
    let video = t.video().await;
    let one = || vec![square.clone()];
    let six = vec![square.clone(); 6];
    let two_videos = vec![video.clone(); 2];
    let long = "t".repeat(101);
    let far = format!("https://example.com/{}", "a".repeat(2048));
    let cases: Vec<(&str, Vec<String>, Value, &str)> = vec![
        ("no board", one(), with(json!({"board": null})), "Board"),
        (
            "a board's name",
            one(),
            with(json!({"board": "Recipes"})),
            "number",
        ),
        ("long title", one(), with(json!({"title": long})), "100"),
        (
            "ftp link",
            one(),
            with(json!({"link": "ftp://x"})),
            "https://",
        ),
        (
            "half a link",
            one(),
            with(json!({"link": "example.com/x"})),
            "https://",
        ),
        ("long link", one(), with(json!({"link": far})), "2048"),
        ("nothing", vec![], settings(), "picture or a video"),
        ("six pictures", six, settings(), "at most 5"),
        (
            "both kinds",
            vec![square.clone(), video],
            settings(),
            "not both",
        ),
        ("two videos", two_videos, settings(), "one video"),
        ("a GIF", vec![gif], settings(), "GIF"),
        (
            "two shapes",
            vec![square.clone(), tall],
            settings(),
            "100x100",
        ),
    ];
    for (what, media, settings, says) in cases {
        let e = t.posta.create_post(t.new_post(&ch.id, media, settings));
        let e = e.await.expect_err(what).to_string();
        assert!(e.contains(says), "{what}: {e}");
        if what == "two shapes" {
            assert!(e.contains("100x200"), "{e}");
        }
    }
    let mut n = t.new_post(&ch.id, one(), settings());
    n.content = "d".repeat(801);
    let e = t.posta.create_post(n).await.unwrap_err().to_string();
    assert!(e.contains("800"), "{e}");
}

#[tokio::test]
async fn only_the_board_and_media_are_needed() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let v = t.video().await;
    let mut n = t.new_post(&ch.id, vec![v], json!({"board": "9001"}));
    n.content = String::new();
    t.posta.create_post(n).await.unwrap();
}

#[tokio::test]
async fn video_is_refused_in_the_test_area() {
    let t = T::new().await;
    let ch = t.connect(TEST).await;
    let v = t.video().await;
    let e = t.posta.create_post(t.new_post(&ch.id, vec![v], settings()));
    let e = e.await.unwrap_err().to_string();
    assert!(e.contains("test area"), "{e}");
}

// ----------------------------------------------------------------- pictures

fn base64_of(p: &Path) -> String {
    STANDARD.encode(std::fs::read(p).unwrap())
}

#[tokio::test]
async fn one_picture_pin() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let a = t.pic("a.png", 100, 100).await;
    t.alt(&a, "A yellow cake").await;
    let p = t.send(&ch.id, vec![a], settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(
        p.release_url.as_deref(),
        Some("https://www.pinterest.com/pin/813744226420795884/")
    );
    assert_eq!(
        t.live.pins().await,
        [json!({
            "board_id": "9001", "title": "Lemon cake",
            "description": "Sour, soft and quick.",
            "link": "https://example.com/lemon-cake", "alt_text": "A yellow cake",
            "media_source": {
                "source_type": "image_base64", "content_type": "image/png",
                "data": base64_of(&t.dir.path().join("a.png"))
            }
        })]
    );
}

/// Pins of the test area go there, and only there.
#[tokio::test]
async fn test_area_pin_stays_there() {
    let t = T::new().await;
    let ch = t.connect(TEST).await;
    let a = t.pic("a.png", 100, 100).await;
    let p = t.send(&ch.id, vec![a], settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(t.test.pins().await.len(), 1);
    assert!(t.live.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn carousel_pin() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let mut media = vec![];
    for (name, alt) in [("a.png", "first"), ("b.jpg", "second"), ("c.png", "third")] {
        let m = t.pic(name, 100, 100).await;
        t.alt(&m, alt).await;
        media.push(m);
    }
    let p = t.send(&ch.id, media, settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let pin = &t.live.pins().await[0];
    let item = |name: &str, mime: &str| json!({"content_type": mime, "data": base64_of(&t.dir.path().join(name))});
    assert_eq!(
        pin["media_source"],
        json!({
            "source_type": "multiple_image_base64",
            "items": [
                item("a.png", "image/png"), item("b.jpg", "image/jpeg"),
                item("c.png", "image/png")
            ]
        })
    );
    assert_eq!(pin["alt_text"], "first");
}

#[tokio::test]
async fn webp_goes_as_jpeg() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let a = t.pic("a.webp", 100, 100).await;
    let p = t.send(&ch.id, vec![a], settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let source = t.live.pins().await[0]["media_source"].clone();
    assert_eq!(source["content_type"], "image/jpeg");
    let data = STANDARD.decode(source["data"].as_str().unwrap()).unwrap();
    assert_eq!(
        image::guess_format(&data).unwrap(),
        image::ImageFormat::Jpeg
    );
}

#[tokio::test]
async fn empty_fields_are_left_out() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let a = t.pic("a.png", 100, 100).await;
    let mut n = t.new_post(
        &ch.id,
        vec![a],
        json!({"board": "9001", "title": " ", "link": ""}),
    );
    n.content = String::new();
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    t.settle(&p.id).await;
    let pin = t.live.pins().await[0].clone();
    let keys: Vec<_> = pin.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["board_id", "media_source"]);
}

/// Pinterest can't recognise a repeat, so an unclear create is never sent
/// again.
#[tokio::test]
async fn unclear_create_needs_review() {
    const OWN: &str = "Something went wrong on our end. Sorry about that.";
    for refuse in [
        None,
        Some((500, 0, "x")),
        Some((503, 0, "")),
        Some((400, 0, OWN)),
    ] {
        let t = T::new().await;
        let ch = t.connect(LIVE).await;
        t.live.s().lose_answer = refuse.is_none();
        t.live.s().refuse_pin = refuse;
        let a = t.pic("a.png", 100, 100).await;
        let p = t.send(&ch.id, vec![a], settings()).await;
        assert_eq!(
            p.status,
            PostStatus::NeedsReview,
            "{refuse:?} {:?}",
            p.error
        );
        t.clock.advance(D::hours(1));
        t.posta.tick().await.unwrap();
        assert_eq!(t.live.pins().await.len(), 1);
    }
}

#[tokio::test]
async fn refusals_are_explained() {
    for (status, code, message, says) in [
        (
            403,
            29,
            "Apps with Trial access may not create Pins in production. Use the API Sandbox.",
            "Trial access",
        ),
        // Code 29 also has other reasons: Pinterest's own words then.
        (
            403,
            29,
            "Your app does not have access to create Pins in this format",
            "in this format",
        ),
        (404, 40, "Board not found.", "no longer there"),
        (
            403,
            29,
            "You are not permitted to access that resource.",
            "may not add pins to this board",
        ),
        (
            400,
            1,
            "Sorry! We blocked this link because it may lead to spam.",
            "blocked the link",
        ),
        (
            429,
            8,
            "You have exceeded your rate limit.",
            "Nothing was published",
        ),
    ] {
        let t = T::new().await;
        let ch = t.connect(LIVE).await;
        t.live.s().refuse_pin = Some((status, code, message));
        let a = t.pic("a.png", 100, 100).await;
        let p = t.send(&ch.id, vec![a], settings()).await;
        assert_eq!(p.status, PostStatus::Failed, "{message}: {:?}", p.error);
        let e = p.error.unwrap();
        assert!(e.contains(says), "{message}: {e}");
        assert_eq!(t.live.pins().await.len(), 1, "{message}");
    }
}

// ------------------------------------------------------------------- video

/// The parts of a form upload: name, and the bytes.
fn parts(r: &Request) -> Vec<(String, Vec<u8>)> {
    let kind = header(r, "content-type");
    let edge = format!("--{}", kind.split_once("boundary=").unwrap().1);
    let find = |from: usize, what: &[u8]| {
        let at = r.body[from..].windows(what.len()).position(|w| w == what);
        at.map(|i| from + i)
    };
    let mut out = vec![];
    let mut at = find(0, edge.as_bytes()).unwrap() + edge.len();
    while let Some(end) = find(at, format!("\r\n{edge}").as_bytes()) {
        let body = find(at, b"\r\n\r\n").unwrap() + 4;
        let head = String::from_utf8_lossy(&r.body[at..body]).into_owned();
        let name = head.split("name=\"").nth(1).unwrap();
        let name = name.split('"').next().unwrap().to_string();
        out.push((name, r.body[body..end].to_vec()));
        at = end + 2 + edge.len();
    }
    out
}

#[tokio::test]
async fn video_is_uploaded_then_pinned() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    // One that this version has never seen is passed on as well.
    t.live.s().parameters.push(("x-amz-new", "new"));
    t.live.s().states = vec!["registered", "processing"];
    let v = t.video().await;
    t.alt(&v, "Making a cake").await;
    let p = t.send(&ch.id, vec![v], settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);

    let sent = &t.live.requests("POST", "/files").await[0];
    assert_eq!(header(sent, "authorization"), "");
    // The file server takes no upload of unknown length.
    assert_eq!(header(sent, "content-length"), sent.body.len().to_string());
    let mut parts = parts(sent);
    let (name, bytes) = parts.pop().unwrap();
    assert_eq!(name, "file", "the file comes last");
    assert!(bytes == std::fs::read(t.dir.path().join("cake.mp4")).unwrap());
    let mut parts: Vec<_> = parts
        .into_iter()
        .map(|(k, v)| (k, String::from_utf8(v).unwrap()))
        .collect();
    let mut wanted: Vec<_> = t.live.s().parameters.clone();
    parts.sort();
    wanted.sort();
    let parts: Vec<_> = parts.iter().map(|(k, v)| (&**k, &**v)).collect();
    assert_eq!(parts, wanted);

    assert_eq!(t.live.requests("GET", "/v5/media/12345").await.len(), 3);
    assert_eq!(
        t.live.pins().await,
        [json!({
            "board_id": "9001", "title": "Lemon cake",
            "description": "Sour, soft and quick.",
            "link": "https://example.com/lemon-cake", "alt_text": "Making a cake",
            "media_source": {
                "source_type": "video_id", "media_id": "12345",
                "cover_image_key_frame_time": 0
            }
        })]
    );
}

#[tokio::test]
async fn cover_picture_is_sent() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let v = t.video().await;
    let d = MediaDetailsInput {
        thumbnail_id: Some(Some(t.pic("cover.png", 100, 100).await)),
        ..Default::default()
    };
    t.posta.set_media_details(&v, d).await.unwrap();
    let p = t.send(&ch.id, vec![v], settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(
        t.live.pins().await[0]["media_source"],
        json!({
            "source_type": "video_id", "media_id": "12345",
            "cover_image_content_type": "image/png",
            "cover_image_data": base64_of(&t.dir.path().join("cover.png"))
        })
    );
}

#[tokio::test]
async fn chosen_frame_is_sent_in_seconds() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let v = t.video().await;
    let d = MediaDetailsInput {
        thumbnail_ms: Some(Some(4200)),
        ..Default::default()
    };
    t.posta.set_media_details(&v, d).await.unwrap();
    let p = t.send(&ch.id, vec![v], settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let source = t.live.pins().await[0]["media_source"].clone();
    assert_eq!(source["cover_image_key_frame_time"], 4);
}

#[tokio::test]
async fn failed_processing_fails_the_post() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    t.live.s().states = vec!["processing", "failed"];
    let v = t.video().await;
    let p = t.send(&ch.id, vec![v], settings()).await;
    assert_eq!(p.status, PostStatus::Failed);
    let e = p.error.unwrap();
    assert!(e.contains("could not process"), "{e}");
    assert!(t.live.pins().await.is_empty());
}

#[tokio::test]
async fn refused_file_says_why() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    t.live.s().refuse_file = Some((400, "EntityTooLarge"));
    let v = t.video().await;
    let p = t.send(&ch.id, vec![v], settings()).await;
    assert_eq!(p.status, PostStatus::Failed);
    let e = p.error.unwrap();
    assert!(e.contains("The file was refused: EntityTooLarge"), "{e}");
    assert!(!e.contains('<'), "{e}");
    assert!(t.live.pins().await.is_empty());
}

/// Trouble at Pinterest's end while it processes the video passes.
#[tokio::test]
async fn trouble_while_processing_is_waited_out() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let v = t.video().await;
    let n = t.new_post(&ch.id, vec![v], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    for status in [503, 429] {
        t.live.s().trouble = Some(status);
        t.posta.tick().await.unwrap();
        t.clock.advance(D::seconds(30));
        t.posta.tick().await.unwrap();
        let now = t.posta.get_post(&p.id).await.unwrap();
        assert_eq!(
            now.status,
            PostStatus::Publishing,
            "{status} {:?}",
            now.error
        );
        t.clock.advance(D::seconds(30));
    }
    t.live.s().trouble = None;
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(t.live.pins().await.len(), 1);
}

/// Posta stops while the pin is being created. It can't know whether the pin
/// is there, and Pinterest can't recognise a repeat.
#[tokio::test(flavor = "multi_thread")]
async fn interrupted_create_needs_review() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    let v = t.video().await;
    let n = t.new_post(&ch.id, vec![v], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    t.posta.tick().await.unwrap();
    t.clock.advance(D::minutes(1));
    t.live.s().slow_pin = Some(std::time::Duration::from_secs(20));
    // Another program sends it, and is killed meanwhile.
    let dies = open(t.dir.path(), &t.clock, &t.live, &t.test);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _ = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(1), dies.tick()).await
        });
        rt.shutdown_background();
    })
    .join()
    .unwrap();
    assert_eq!(t.live.pins().await.len(), 1);
    t.live.s().slow_pin = None;
    t.clock.advance(D::hours(1));
    t.posta.recover_interrupted().await.unwrap();
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::NeedsReview, "{:?}", p.error);
    assert_eq!(t.live.pins().await.len(), 1);
}

/// Nothing of an upload can be seen, so it simply starts again.
#[tokio::test]
async fn upload_the_file_server_dropped_starts_again() {
    let t = T::new().await;
    let ch = t.connect(LIVE).await;
    t.live.s().refuse_file = Some((503, "SlowDown"));
    let v = t.video().await;
    let n = t.new_post(&ch.id, vec![v], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    t.posta.tick().await.unwrap();
    assert_eq!(t.live.requests("POST", "/files").await.len(), 1);
    t.live.s().refuse_file = None;
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(t.live.pins().await.len(), 1);
}
