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
        Self { server, st }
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
