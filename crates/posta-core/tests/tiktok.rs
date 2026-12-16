//! The `tiktok` provider against a fake TikTok API on a local wiremock
//! server (never the real platform), driven through `Posta` on simulated
//! time: desktop sign-in (client_key, hex PKCE, comma scopes), video by
//! FILE_UPLOAD in chunks, inbox drafts, photo posts by PULL_FROM_URL through
//! a fake media host (PNG converted to JPEG), creator-info tools, settings
//! validation, error classification, refresh with rotation, and a restart in
//! the middle of status polling.
//!
//! Expected requests come from TikTok's documentation (checked 2026-12-10)
//! and from Postiz's `tiktok.provider.ts` (path below abbreviated to
//! `tiktok.provider.ts`; full path
//! `reference/postiz-app/libraries/nestjs-libraries/src/integrations/social/tiktok.provider.ts`).

mod common;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Duration as D;
use common::platform::{FakeHost, query_of, redirect};
use common::t0;
use posta_core::providers::http::HttpClient;
use posta_core::providers::tiktok::TikTok;
use posta_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

// ------------------------------------------------------------ the fake API

const CK: &str = "ck-123";
const CS: &str = "cs-456";
const USERNAME: &str = "ursula.tt";
const POST_ID: u64 = 7_234_567_890_123_456_789;

struct St {
    /// code -> PKCE challenge it was issued for.
    codes: HashMap<String, String>,
    access: String,
    refresh: String,
    generation: u32,
    scope: String,
    expires_in: i64,
    refreshes: u32,
    /// Answers for the next init calls, before the normal one.
    init_queue: VecDeque<(u16, Value)>,
    /// `data` of the next status answers; when empty: published.
    status_queue: VecDeque<(u16, Value)>,
    /// Status answers for the next chunk PUTs, before the normal one.
    upload_queue: VecDeque<u16>,
    /// Bytes taken per upload address, in order.
    received: HashMap<String, Vec<u8>>,
    creator: Value,
    /// creator_info answers HTTP 200 with this error code.
    creator_error: Option<String>,
    publishes: u32,
}

#[derive(Clone)]
struct Fake {
    server: Arc<MockServer>,
    st: Arc<Mutex<St>>,
}

fn ok(data: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(
        json!({"data": data, "error": {"code": "ok", "message": "", "log_id": "L1"}}),
    )
}

fn api_error(status: u16, code: &str) -> (u16, Value) {
    (
        status,
        json!({"data": {}, "error": {"code": code, "message": format!("{code} message"), "log_id": "L2"}}),
    )
}

fn bearer(req: &Request) -> String {
    header(req, "authorization")
        .strip_prefix("Bearer ")
        .unwrap_or_default()
        .to_string()
}

fn header(req: &Request, name: &str) -> String {
    req.headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn form(req: &Request) -> HashMap<String, String> {
    form_urlencoded::parse(&req.body).into_owned().collect()
}

fn unauthorized() -> ResponseTemplate {
    let (s, b) = api_error(401, "access_token_invalid");
    ResponseTemplate::new(s).set_body_json(b)
}

impl Fake {
    async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let st = Arc::new(Mutex::new(St {
            codes: HashMap::new(),
            access: String::new(),
            refresh: String::new(),
            generation: 0,
            scope: "user.info.basic,video.publish,video.upload".into(),
            // TikTok's docs say 2 hours; a longer answer is capped.
            expires_in: 86_400,
            refreshes: 0,
            init_queue: VecDeque::new(),
            status_queue: VecDeque::new(),
            upload_queue: VecDeque::new(),
            received: HashMap::new(),
            creator: json!({
                "creator_avatar_url": "https://p16.example/avatar.jpg",
                "creator_username": USERNAME,
                "creator_nickname": "Ursula",
                "privacy_level_options": ["FOLLOWER_OF_CREATOR", "MUTUAL_FOLLOW_FRIENDS", "SELF_ONLY"],
                "comment_disabled": false,
                "duet_disabled": true,
                "stitch_disabled": true,
                "max_video_post_duration_sec": 600,
            }),
            creator_error: None,
            publishes: 0,
        }));

        // POST /v2/oauth/token/ (oauth-get-a-user-access-token; refresh per
        // oauth-user-access-token-management: the refresh token rotates).
        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v2/oauth/token/"))
            .respond_with(move |req: &Request| {
                let f = form(req);
                let mut s = s.lock().unwrap();
                if f.get("client_key").map(String::as_str) != Some(CK)
                    || f.get("client_secret").map(String::as_str) != Some(CS)
                {
                    return ResponseTemplate::new(200).set_body_json(
                        json!({"error": "invalid_client", "error_description": "bad client"}),
                    );
                }
                match f.get("grant_type").map(String::as_str) {
                    Some("authorization_code") => {
                        let code = f.get("code").cloned().unwrap_or_default();
                        let Some(challenge) = s.codes.remove(&code) else {
                            return ResponseTemplate::new(200)
                                .set_body_json(json!({"error": "invalid_grant"}));
                        };
                        let v = f.get("code_verifier").cloned().unwrap_or_default();
                        if hex::encode(Sha256::digest(v.as_bytes())) != challenge {
                            return ResponseTemplate::new(200).set_body_json(
                                json!({"error": "invalid_grant", "error_description": "PKCE"}),
                            );
                        }
                    }
                    Some("refresh_token") => {
                        if f.get("refresh_token") != Some(&s.refresh) {
                            // TikTok documents error bodies without a status.
                            return ResponseTemplate::new(200).set_body_json(json!({
                                "error": "invalid_grant",
                                "error_description": "Refresh token is invalid or expired.",
                                "log_id": "L3"
                            }));
                        }
                        s.refreshes += 1;
                    }
                    _ => {
                        return ResponseTemplate::new(200)
                            .set_body_json(json!({"error": "unsupported_grant_type"}));
                    }
                }
                s.generation += 1;
                s.access = format!("access-{}", s.generation);
                s.refresh = format!("refresh-{}", s.generation);
                ResponseTemplate::new(200).set_body_json(json!({
                    "access_token": s.access,
                    "expires_in": s.expires_in,
                    "open_id": "-000abc-def",
                    "refresh_expires_in": 15_552_000,
                    "refresh_token": s.refresh,
                    "scope": s.scope,
                    "token_type": "Bearer",
                }))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v2/user/info/"))
            .respond_with(move |req: &Request| {
                if bearer(req) != s.lock().unwrap().access {
                    return unauthorized();
                }
                ok(json!({"user": {
                    "open_id": "-000abc-def",
                    "union_id": "u-1",
                    "avatar_url": "https://p16.example/a.jpg",
                    "display_name": "Ursula"
                }}))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v2/post/publish/creator_info/query/"))
            .respond_with(move |req: &Request| {
                let s = s.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                if let Some(code) = &s.creator_error {
                    // query-creator-info: these refusals come with HTTP 200.
                    let (_, b) = api_error(200, code);
                    return ResponseTemplate::new(200).set_body_json(b);
                }
                ok(s.creator.clone())
            })
            .mount(&server)
            .await;

        let s = st.clone();
        let uri = server.uri();
        Mock::given(method("POST"))
            .and(path_regex(
                r"^/v2/post/publish/(video|inbox/video|content)/init/$",
            ))
            .respond_with(move |req: &Request| {
                let mut s = s.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                if let Some((status, body)) = s.init_queue.pop_front() {
                    return ResponseTemplate::new(status).set_body_json(body);
                }
                s.publishes += 1;
                let n = s.publishes;
                let p = req.url.path();
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                let id = if p.contains("/content/") {
                    if body["post_mode"] == "DIRECT_POST" {
                        format!("p_pub_url~{n}")
                    } else {
                        format!("p_inbox_url~{n}")
                    }
                } else if p.contains("/inbox/") {
                    format!("v_inbox_file~{n}")
                } else {
                    format!("v_pub_file~{n}")
                };
                let mut data = json!({"publish_id": id});
                if !p.contains("/content/") {
                    data["upload_url"] = json!(format!("{uri}/upload/{n}?sig=abc"));
                }
                ok(data)
            })
            .mount(&server)
            .await;

        // The upload_url (media transfer guide: chunks in order, 206 until
        // the last chunk, then 201; 416 when Content-Range does not start
        // where the upload stands).
        let s = st.clone();
        Mock::given(method("PUT"))
            .and(path_regex(r"^/upload/\d+$"))
            .respond_with(move |req: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(code) = s.upload_queue.pop_front() {
                    return ResponseTemplate::new(code);
                }
                let range = header(req, "content-range");
                let (span, total) = range.trim_start_matches("bytes ").split_once('/').unwrap();
                let (first, end) = span.split_once('-').unwrap();
                let (first, end): (u64, u64) = (first.parse().unwrap(), end.parse().unwrap());
                let total: u64 = total.parse().unwrap();
                let got = s.received.entry(req.url.path().to_string()).or_default();
                if first != got.len() as u64
                    || got.len() as u64 == total
                    || req.body.len() as u64 != end - first + 1
                {
                    return ResponseTemplate::new(416);
                }
                got.extend_from_slice(&req.body);
                ResponseTemplate::new(if end + 1 == total { 201 } else { 206 })
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v2/post/publish/status/fetch/"))
            .respond_with(move |req: &Request| {
                let mut s = s.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                match s.status_queue.pop_front() {
                    Some((200, data)) => ok(data),
                    Some((status, body)) => ResponseTemplate::new(status).set_body_json(body),
                    None => ok(json!({
                        "status": "PUBLISH_COMPLETE",
                        "publicaly_available_post_id": [POST_ID],
                        "uploaded_bytes": 1
                    })),
                }
            })
            .mount(&server)
            .await;

        Self { server, st }
    }

    fn provider(&self) -> TikTok {
        TikTok::with_base(
            HttpClient::new(Arc::new(RecordingSleeper::new())),
            &self.server.uri(),
            &self.server.uri(),
        )
    }

    async fn requests(&self, p: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| {
                r.url.path() == p
                    || (p.ends_with('*') && r.url.path().starts_with(&p[..p.len() - 1]))
            })
            .collect()
    }

    fn statuses(&self, items: Vec<(u16, Value)>) {
        self.st.lock().unwrap().status_queue.extend(items);
    }

    /// Plays the browser: issues a code bound to the challenge and follows
    /// the redirect to the loopback listener.
    async fn browse(&self, auth_url: &str) -> HashMap<String, String> {
        let q = query_of(auth_url);
        let code = format!("code-{}", uuid::Uuid::new_v4().simple());
        self.st
            .lock()
            .unwrap()
            .codes
            .insert(code.clone(), q["code_challenge"].clone());
        assert_eq!(
            redirect(
                &q,
                &[
                    ("code", &code),
                    ("scopes", &q["scope"]),
                    ("state", &q["state"])
                ]
            )
            .await,
            200
        );
        q
    }
}

// ----------------------------------------------------------------- the app

struct T {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    host: Arc<FakeHost>,
    dir: tempfile::TempDir,
}

fn open(dir: &Path, clock: &MockClock, p: TikTok) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(p));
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

impl T {
    async fn new() -> Self {
        Self::with(|p| p).await
    }

    async fn with(tweak: impl FnOnce(TikTok) -> TikTok) -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let posta = open(dir.path(), &clock, tweak(fake.provider()));
        let host = Arc::new(FakeHost::default());
        posta.set_media_host(Some(host.clone()));
        Self {
            posta,
            fake,
            clock,
            host,
            dir,
        }
    }

    async fn try_connect(&self) -> Result<ConnectOutcome> {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!(CK));
        f.insert("client_secret".into(), json!(CS));
        let start = self.posta.begin_connect("tiktok", f).await.unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        self.fake.browse(&start.auth_url).await;
        waiting.await.unwrap()
    }

    async fn connect(&self) -> Channel {
        match self.try_connect().await.unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("{other:?}"),
        }
    }

    fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[channel].clone()
    }

    async fn media(&self, p: PathBuf) -> String {
        self.posta.import_media(p).await.unwrap().id
    }

    fn new_post(&self, ch: &str, text: &str, media: Vec<String>, settings: Value) -> NewPost {
        NewPost {
            channel_ids: vec![ch.into()],
            content: text.into(),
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

    async fn post_now(&self, ch: &str, text: &str, media: Vec<String>, settings: Value) -> Post {
        self.posta
            .create_post(self.new_post(ch, text, media, settings))
            .await
            .unwrap()
            .remove(0)
    }

    async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    async fn poll(&self) {
        self.clock.advance(D::seconds(20));
        self.posta.tick().await.unwrap();
    }
}

/// A minimal MP4 (an `ftyp` box, then padding) of `size` bytes, with a
/// recognisable byte pattern so chunk bodies can be checked.
fn mp4(dir: &Path, name: &str, size: usize) -> PathBuf {
    let mut b = vec![0, 0, 0, 0x18];
    b.extend_from_slice(b"ftypisom");
    b.extend_from_slice(&[0, 0, 2, 0]);
    b.extend_from_slice(b"isomiso2");
    while b.len() < size {
        b.push((b.len() % 251) as u8);
    }
    b.truncate(size);
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

fn image_file(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([10, 120, 200]));
    let p = dir.join(name);
    img.save(&p).unwrap();
    p
}

fn gif(dir: &Path) -> PathBuf {
    let p = dir.join("anim.gif");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
        .save(&p)
        .unwrap();
    p
}

fn body(r: &Request) -> Value {
    serde_json::from_slice(&r.body).unwrap()
}

/// Headers every Content Posting API call must carry (direct-post,
/// photo-post, creator-info, status references; tiktok.provider.ts
/// lines 429-433, 459-463, 932-936).
fn assert_api_headers(r: &Request, token: &str) {
    assert_eq!(r.method.as_str(), "POST");
    assert_eq!(header(r, "authorization"), format!("Bearer {token}"));
    assert_eq!(header(r, "content-type"), "application/json; charset=UTF-8");
}

fn private() -> Value {
    json!({"privacy_level": "SELF_ONLY"})
}

// ------------------------------------------------------------------ sign-in

#[tokio::test]
async fn sign_in_uses_client_key_hex_pkce_and_comma_scopes() {
    let t = T::new().await;
    let mut f = Fields::new();
    f.insert("client_id".into(), json!(CK));
    f.insert("client_secret".into(), json!(CS));
    let start = t.posta.begin_connect("tiktok", f).await.unwrap();
    // Authorize URL (login-kit-desktop; Postiz builds the same query in
    // tiktok.provider.ts lines 343-363, with a web redirect).
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/v2/auth/authorize/?", t.fake.server.uri()))
    );
    let q = query_of(&start.auth_url);
    assert_eq!(q["client_key"], CK);
    assert!(!q.contains_key("client_id"));
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["scope"], "user.info.basic,video.publish,video.upload");
    assert_eq!(q["code_challenge_method"], "S256");
    let ch = &q["code_challenge"];
    assert_eq!(ch.len(), 64);
    assert!(
        ch.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    let r = &q["redirect_uri"];
    assert!(
        r.starts_with("http://127.0.0.1:") && r.ends_with("/callback/"),
        "{r}"
    );
    assert_eq!(&start.redirect_uri, r);

    let p = t.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    t.fake.browse(&start.auth_url).await;
    let ch = match waiting.await.unwrap().unwrap() {
        ConnectOutcome::Connected { channel, .. } => channel,
        o => panic!("{o:?}"),
    };
    assert_eq!(ch.provider, "tiktok");
    assert_eq!(ch.name, "Ursula");
    assert_eq!(ch.username.as_deref(), Some(USERNAME));
    assert_eq!(ch.avatar_url.as_deref(), Some("https://p16.example/a.jpg"));

    // Token request (oauth-get-a-user-access-token; tiktok.provider.ts
    // lines 370-391): form-encoded, client_key + client_secret + verifier.
    let tok = t.fake.requests("/v2/oauth/token/").await;
    assert_eq!(tok.len(), 1);
    assert_eq!(tok[0].method.as_str(), "POST");
    assert_eq!(
        header(&tok[0], "content-type"),
        "application/x-www-form-urlencoded"
    );
    let f = form(&tok[0]);
    assert_eq!(f["grant_type"], "authorization_code");
    assert_eq!(f["client_key"], CK);
    assert_eq!(f["client_secret"], CS);
    assert_eq!(&f["redirect_uri"], r);
    assert!(f["code"].starts_with("code-"));
    assert_eq!(
        hex::encode(Sha256::digest(f["code_verifier"].as_bytes())),
        q["code_challenge"]
    );
    assert!(!f.contains_key("client_id"));

    // Profile (tiktok.provider.ts lines 395-409, without `username`, which
    // needs user.info.profile).
    let me = t.fake.requests("/v2/user/info/").await;
    assert_eq!(me.len(), 1);
    assert_eq!(me[0].method.as_str(), "GET");
    assert_eq!(
        me[0].url.query(),
        Some("fields=open_id,union_id,avatar_url,display_name")
    );
    assert_eq!(header(&me[0], "authorization"), "Bearer access-1");
    // creator_info for the username (query-creator-info: no body).
    let ci = t
        .fake
        .requests("/v2/post/publish/creator_info/query/")
        .await;
    assert_eq!(ci.len(), 1);
    assert_api_headers(&ci[0], "access-1");
    assert!(ci[0].body.is_empty());

    let s = t.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("access-1"));
    assert_eq!(s["refreshToken"], json!("refresh-1"));
    // 86400 from the fake, capped at 2 hours like Postiz (lines 414-416).
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + 7200));
    assert_eq!(s["openId"], json!("-000abc-def"));
    assert_eq!(s["username"], json!(USERNAME));
    assert_eq!(s["app"]["client_secret"], json!(CS));
}

#[tokio::test]
async fn missing_scope_refuses_the_connection() {
    let t = T::new().await;
    t.fake.st.lock().unwrap().scope = "user.info.basic,video.upload".into();
    let err = t.try_connect().await.unwrap_err().to_string();
    assert!(err.contains("TikTok did not grant video.publish"), "{err}");
    assert!(t.posta.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn description_declares_oauth_settings_and_tools() {
    let t = T::new().await;
    let info = t.posta.providers().await.remove(0);
    assert_eq!(info.id, "tiktok");
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert_eq!(info.editor, "normal");
    assert_eq!(info.max_length, 2000);
    assert!(!info.supports_threads);
    assert!(!info.needs_media_host, "videos need no bucket");
    let v = serde_json::to_value(&info).unwrap();
    assert_eq!(v["oauth"]["anyPort"], json!(true));
    assert_eq!(
        v["oauth"]["redirectUri"],
        json!("http://127.0.0.1:*/callback/"),
        "TikTok Login Kit for Desktop: register the wildcard port"
    );
    assert_eq!(v["oauth"]["usesSignInPage"], json!(false));
    assert!(v["oauth"].get("signInPageMissing").is_none());
    assert_eq!(
        v["oauth"]["scopes"],
        json!(["user.info.basic", "video.publish", "video.upload"])
    );
    assert_eq!(v["fields"][0]["label"], json!("Client ID"));
    assert_eq!(v["fields"][1]["label"], json!("Client secret"));
    let fields = &info.settings_fields;
    let get = |k: &str| fields.iter().find(|f| f.key == k).unwrap();
    // No default privacy (content-sharing-guidelines).
    assert_eq!(get("privacy_level").default_value, None);
    assert_eq!(
        get("privacy_level").options_tool.as_deref(),
        Some("privacy_levels")
    );
    for k in [
        "comment",
        "duet",
        "stitch",
        "disclose",
        "brand_organic_toggle",
        "brand_content_toggle",
    ] {
        assert_eq!(get(k).default_value, Some(json!(false)), "{k}");
    }
    assert_eq!(get("title").max_length, Some(90));
    let tools: Vec<&str> = info.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(tools, ["creator_info", "privacy_levels"]);
}

// -------------------------------------------------------------------- video

#[tokio::test]
async fn direct_video_is_initialised_uploaded_and_polled() {
    let t = T::new().await;
    // A video needs no bucket.
    t.posta.set_media_host(None);
    let ch = t.connect().await;
    let file = mp4(t.dir.path(), "clip.mp4", 3000);
    let bytes = std::fs::read(&file).unwrap();
    let m = t.media(file).await;
    let p = t
        .post_now(
            &ch.id,
            "<p>Hello <strong>bold</strong></p><p>second &amp; last</p>",
            vec![m],
            json!({"privacy_level": "SELF_ONLY", "comment": true, "content_posting_method": "DIRECT_POST"}),
        )
        .await;
    t.posta.tick().await.unwrap();
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);

    // Init (direct-post reference; body as tiktok.provider.ts lines
    // 564-615 + 894-903 build it: caption as title, toggles negated).
    let init = t.fake.requests("/v2/post/publish/video/init/").await;
    assert_eq!(init.len(), 1);
    assert_api_headers(&init[0], "access-1");
    assert_eq!(
        body(&init[0]),
        json!({
            "post_info": {
                "title": "Hello 𝗯𝗼𝗹𝗱\nsecond & last",
                "privacy_level": "SELF_ONLY",
                "disable_duet": true,
                "disable_comment": false,
                "disable_stitch": true,
                "is_aigc": false,
                "brand_content_toggle": false,
                "brand_organic_toggle": false
            },
            "source_info": {
                "source": "FILE_UPLOAD",
                "video_size": 3000,
                "chunk_size": 3000,
                "total_chunk_count": 1
            }
        })
    );
    // Upload (direct-post reference "Upload to TikTok"; headers as
    // tiktok.provider.ts lines 819-826).
    let up = t.fake.requests("/upload/*").await;
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].method.as_str(), "PUT");
    assert_eq!(up[0].url.query(), Some("sig=abc"));
    assert_eq!(header(&up[0], "content-type"), "video/mp4");
    assert_eq!(header(&up[0], "content-range"), "bytes 0-2999/3000");
    assert_eq!(header(&up[0], "content-length"), "3000");
    assert!(header(&up[0], "authorization").is_empty());
    assert_eq!(up[0].body, bytes);

    // Polling (get-video-status; tiktok.provider.ts lines 455-471).
    t.fake.statuses(vec![(
        200,
        json!({"status": "PROCESSING_UPLOAD", "uploaded_bytes": 3000}),
    )]);
    t.poll().await;
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);
    t.poll().await;
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some(format!("https://www.tiktok.com/@{USERNAME}/video/{POST_ID}").as_str())
    );
    let st = t.fake.requests("/v2/post/publish/status/fetch/").await;
    assert_eq!(st.len(), 2);
    for r in &st {
        assert_api_headers(r, "access-1");
        assert_eq!(body(r), json!({"publish_id": "v_pub_file~1"}));
    }
    assert_eq!(t.fake.st.lock().unwrap().publishes, 1);
}

#[tokio::test]
async fn large_video_is_sent_in_chunks_with_the_remainder_last() {
    // Postiz's plan (tiktok.provider.ts lines 721-734) with small limits:
    // above 1000 bytes, 400-byte chunks, floor(1100 / 400) = 2 chunks.
    let t = T::with(|p| p.with_chunk_limits(1000, 400)).await;
    let ch = t.connect().await;
    let file = mp4(t.dir.path(), "big.mp4", 1100);
    let bytes = std::fs::read(&file).unwrap();
    let m = t.media(file).await;
    t.post_now(&ch.id, "big", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    let init = t.fake.requests("/v2/post/publish/video/init/").await;
    assert_eq!(
        body(&init[0])["source_info"],
        json!({"source": "FILE_UPLOAD", "video_size": 1100, "chunk_size": 400, "total_chunk_count": 2})
    );
    let up = t.fake.requests("/upload/*").await;
    assert_eq!(up.len(), 2);
    assert_eq!(header(&up[0], "content-range"), "bytes 0-399/1100");
    assert_eq!(header(&up[0], "content-length"), "400");
    assert_eq!(up[0].body, bytes[..400]);
    assert_eq!(header(&up[1], "content-range"), "bytes 400-1099/1100");
    assert_eq!(header(&up[1], "content-length"), "700");
    assert_eq!(up[1].body, bytes[400..]);
}

#[tokio::test]
async fn failed_chunk_is_resent_and_a_refused_upload_fails_the_post() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "a.mp4", 500)).await;
    // A 503 is retried (media transfer guide; Postiz lines 846-860).
    t.fake.st.lock().unwrap().upload_queue.push_back(503);
    let p = t.post_now(&ch.id, "a", vec![m.clone()], private()).await;
    t.posta.tick().await.unwrap();
    assert_eq!(t.fake.requests("/upload/*").await.len(), 2);
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);

    // A 403 (upload_url expired) is final.
    t.fake.st.lock().unwrap().upload_queue.push_back(403);
    let p = t.post_now(&ch.id, "b", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("upload address expired"));
}

#[tokio::test]
async fn inbox_draft_skips_privacy_and_completes_in_the_inbox() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "d.mp4", 800)).await;
    // No privacy needed for a draft.
    let p = t
        .post_now(
            &ch.id,
            "draft caption",
            vec![m],
            json!({"content_posting_method": "UPLOAD"}),
        )
        .await;
    t.posta.tick().await.unwrap();
    // upload-video reference; Postiz also sends the caption as post_info.title
    // (tiktok.provider.ts lines 617-625, 555-557).
    let init = t.fake.requests("/v2/post/publish/inbox/video/init/").await;
    assert_eq!(init.len(), 1);
    assert_api_headers(&init[0], "access-1");
    assert_eq!(
        body(&init[0]),
        json!({
            "post_info": {"title": "draft caption"},
            "source_info": {"source": "FILE_UPLOAD", "video_size": 800, "chunk_size": 800, "total_chunk_count": 1}
        })
    );
    assert!(
        t.fake
            .requests("/v2/post/publish/video/init/")
            .await
            .is_empty()
    );
    assert_eq!(t.fake.requests("/upload/*").await.len(), 1);
    t.fake
        .statuses(vec![(200, json!({"status": "SEND_TO_USER_INBOX"}))]);
    t.poll().await;
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    // tiktok.provider.ts lines 487-495.
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.tiktok.com/messages?lang=en#v_inbox_file~1")
    );
}

// ------------------------------------------------------------------- photos

#[tokio::test]
async fn photos_are_pulled_from_the_bucket_and_png_becomes_jpeg() {
    let t = T::new().await;
    let ch = t.connect().await;
    let png = t.media(image_file(t.dir.path(), "a.png", 40, 30)).await;
    let jpg = t.media(image_file(t.dir.path(), "b.jpg", 30, 40)).await;
    let p = t
        .post_now(
            &ch.id,
            "my caption",
            vec![png, jpg],
            json!({"privacy_level": "SELF_ONLY", "title": "My title", "autoAddMusic": "yes",
                   "duet": true, "stitch": true}),
        )
        .await;
    t.posta.tick().await.unwrap();
    // Both reach the bucket as JPEG (Postiz convertToJPEG,
    // posts.service.ts updateMedia; TikTok takes JPEG and WebP).
    let uploads = t.host.uploads.lock().unwrap().clone();
    assert_eq!(uploads.len(), 2);
    for (key, ct, size) in &uploads {
        assert!(
            key.starts_with(&format!("posta/{}/", p.id)) && key.ends_with(".jpg"),
            "{key}"
        );
        assert_eq!(ct, "image/jpeg");
        assert!(*size > 0);
    }
    let urls: Vec<String> = uploads
        .iter()
        .map(|(k, _, _)| format!("https://fake.host/{k}"))
        .collect();
    // photo-post reference; body as tiktok.provider.ts lines 564-615 +
    // 879-891 build it (no duet/stitch/is_aigc for photos).
    let init = t.fake.requests("/v2/post/publish/content/init/").await;
    assert_eq!(init.len(), 1);
    assert_api_headers(&init[0], "access-1");
    assert_eq!(
        body(&init[0]),
        json!({
            "post_info": {
                "title": "My title",
                "description": "my caption",
                "privacy_level": "SELF_ONLY",
                "disable_comment": true,
                "brand_content_toggle": false,
                "brand_organic_toggle": false,
                "auto_add_music": true
            },
            "post_mode": "DIRECT_POST",
            "media_type": "PHOTO",
            "source_info": {"source": "PULL_FROM_URL", "photo_cover_index": 0, "photo_images": urls}
        })
    );
    assert!(t.fake.requests("/upload/*").await.is_empty());
    // Hosted files stay until TikTok is done.
    assert!(t.host.deletes.lock().unwrap().is_empty());
    t.poll().await;
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some(format!("https://www.tiktok.com/@{USERNAME}/photo/{POST_ID}").as_str())
    );
    assert_eq!(t.host.deletes.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn photos_over_1080_on_the_shorter_side_are_scaled_down() {
    let t = T::new().await;
    let ch = t.connect().await;
    let wide = t
        .media(image_file(t.dir.path(), "wide.jpg", 2980, 1858))
        .await;
    let tall = t
        .media(image_file(t.dir.path(), "tall.png", 1200, 2400))
        .await;
    let small = t.media(image_file(t.dir.path(), "small.jpg", 30, 40)).await;
    t.post_now(&ch.id, "x", vec![wide, tall, small], private())
        .await;
    t.posta.tick().await.unwrap();
    let uploads = t.host.uploads.lock().unwrap().clone();
    let bodies = t.host.bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 3);
    let dims: Vec<(u32, u32)> = bodies
        .iter()
        .map(|b| {
            let img = image::load_from_memory(b).unwrap();
            (img.width(), img.height())
        })
        .collect();
    // Shorter side 1080, aspect ratio kept; a small JPEG goes up untouched.
    assert_eq!(dims, vec![(1732, 1080), (1080, 2160), (30, 40)]);
    assert_eq!(uploads[0].1, "image/jpeg");
    assert_eq!(uploads[1].1, "image/jpeg");
}

#[tokio::test]
async fn photo_draft_uses_media_upload_with_title_and_description_only() {
    let t = T::new().await;
    let ch = t.connect().await;
    let jpg = t.media(image_file(t.dir.path(), "c.jpg", 20, 20)).await;
    t.post_now(
        &ch.id,
        "cap",
        vec![jpg],
        json!({"content_posting_method": "UPLOAD", "title": "T", "comment": true}),
    )
    .await;
    t.posta.tick().await.unwrap();
    let init = t.fake.requests("/v2/post/publish/content/init/").await;
    let b = body(&init[0]);
    assert_eq!(b["post_mode"], json!("MEDIA_UPLOAD"));
    assert_eq!(b["post_info"], json!({"title": "T", "description": "cap"}));
}

#[tokio::test]
async fn photos_without_a_bucket_fail_with_the_verified_domain_rule() {
    let t = T::new().await;
    let ch = t.connect().await;
    let jpg = t.media(image_file(t.dir.path(), "c.jpg", 20, 20)).await;
    let video = t.media(mp4(t.dir.path(), "v.mp4", 3000)).await;
    t.posta.set_media_host(None);
    // Decided per post at scheduling time: photos need a bucket, a video
    // does not.
    let err = t
        .posta
        .create_post(t.new_post(&ch.id, "x", vec![jpg.clone()], private()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::MediaHostRequired(_)), "{err:?}");
    assert!(
        t.posta
            .validate_post(&t.new_post(&ch.id, "x", vec![video], private()))
            .await
            .is_ok()
    );
    // The bucket goes away after scheduling: refused at send time with the
    // verified-domain rule, nothing sent.
    t.posta.set_media_host(Some(t.host.clone()));
    let p = t.post_now(&ch.id, "x", vec![jpg], private()).await;
    t.posta.set_media_host(None);
    t.posta.tick().await.unwrap();
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(err.contains("Connect a storage bucket"), "{err}");
    assert!(
        err.contains("domain (or URL prefix) you have verified"),
        "{err}"
    );
    assert!(
        t.fake
            .requests("/v2/post/publish/content/init/")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn unverified_photo_domain_is_explained() {
    let t = T::new().await;
    let ch = t.connect().await;
    let jpg = t.media(image_file(t.dir.path(), "c.jpg", 20, 20)).await;
    t.fake
        .st
        .lock()
        .unwrap()
        .init_queue
        .push_back(api_error(403, "url_ownership_unverified"));
    let p = t.post_now(&ch.id, "x", vec![jpg], private()).await;
    t.posta.tick().await.unwrap();
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(err.contains("domain is not verified"), "{err}");
    assert!(
        err.contains("verified in your TikTok developer app"),
        "{err}"
    );
    // The hosted photo is cleaned up once the post has failed.
    assert_eq!(t.host.deletes.lock().unwrap().len(), 1);
}

// ---------------------------------------------------------------- settings

#[tokio::test]
async fn settings_and_media_are_validated_before_scheduling() {
    let t = T::new().await;
    let ch = t.connect().await;
    let video = t.media(mp4(t.dir.path(), "v.mp4", 100)).await;
    let jpg = t.media(image_file(t.dir.path(), "s.jpg", 20, 20)).await;
    let big = t
        .media(image_file(t.dir.path(), "big.jpg", 1200, 1100))
        .await;
    let gif = t.media(gif(t.dir.path())).await;
    let err = |n: NewPost| {
        let posta = t.posta.clone();
        async move { posta.validate_post(&n).await.unwrap_err().to_string() }
    };
    let v = vec![video.clone()];

    // No default privacy: direct posts fail until one is chosen.
    let e = err(t.new_post(&ch.id, "x", v.clone(), json!({}))).await;
    assert!(e.starts_with("TikTok: choose who can see this post"), "{e}");
    let e = err(t.new_post(&ch.id, "x", v.clone(), json!({"privacy_level": "FRIENDS"}))).await;
    assert_eq!(
        e,
        "TikTok: Who can see this post has an unknown choice `FRIENDS`"
    );
    // Drafts don't need it.
    assert!(
        t.posta
            .validate_post(&t.new_post(
                &ch.id,
                "x",
                v.clone(),
                json!({"content_posting_method": "UPLOAD"})
            ))
            .await
            .is_ok()
    );
    // Commercial content disclosure.
    let e = err(t.new_post(
        &ch.id,
        "x",
        v.clone(),
        json!({"privacy_level": "SELF_ONLY", "disclose": true}),
    ))
    .await;
    assert!(
        e.contains("choose \"Your brand\", \"Branded content\", or both"),
        "{e}"
    );
    let e = err(t.new_post(
        &ch.id,
        "x",
        v.clone(),
        json!({"privacy_level": "SELF_ONLY", "disclose": true, "brand_content_toggle": true}),
    ))
    .await;
    assert!(e.contains("branded content can't be private"), "{e}");
    assert!(t
        .posta
        .validate_post(&t.new_post(
            &ch.id,
            "x",
            v.clone(),
            json!({"privacy_level": "SELF_ONLY", "disclose": true, "brand_organic_toggle": true})
        ))
        .await
        .is_ok());
    let e = err(t.new_post(
        &ch.id,
        "x",
        v.clone(),
        json!({"privacy_level": "SELF_ONLY", "comment": "yes"}),
    ))
    .await;
    assert_eq!(e, "TikTok: Allow comments must be on or off");

    // Media rules (tiktok.provider.ts checkValidity, lines 56-91).
    let e = err(t.new_post(&ch.id, "x", vec![], private())).await;
    assert!(e.contains("needs media"), "{e}");
    let e = err(t.new_post(&ch.id, "x", vec![video.clone(), jpg.clone()], private())).await;
    assert!(e.contains("one video, or one or more photos"), "{e}");
    // Over 1080 px on the shorter side is accepted: Posta scales it down.
    assert!(
        t.posta
            .validate_post(&t.new_post(&ch.id, "x", vec![jpg.clone(), big], private()))
            .await
            .is_ok()
    );
    let e = err(t.new_post(&ch.id, "x", vec![gif], private())).await;
    assert!(e.contains("photo 1 is image/gif"), "{e}");
    let e = err(t.new_post(&ch.id, "x", vec![jpg.clone(); 36], private())).await;
    assert!(e.contains("at most 35 photos"), "{e}");

    // Lengths: caption 2000 UTF-16 units (Postiz maxLength), title 90.
    let e = err(t.new_post(&ch.id, &"😀".repeat(1001), v.clone(), private())).await;
    assert!(e.contains("this one has 2002"), "{e}");
    assert!(
        t.posta
            .validate_post(&t.new_post(&ch.id, &"a".repeat(2000), v.clone(), private()))
            .await
            .is_ok()
    );
    let e = err(t.new_post(
        &ch.id,
        "x",
        vec![jpg],
        json!({"privacy_level": "SELF_ONLY", "title": "t".repeat(91)}),
    ))
    .await;
    assert_eq!(e, "TikTok: Title can be at most 90 characters");
}

// -------------------------------------------------------------------- tools

#[tokio::test]
async fn creator_info_tools_feed_the_posting_screen() {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t
        .posta
        .run_provider_tool(&ch.id, "creator_info", json!({}))
        .await
        .unwrap();
    assert_eq!(
        v,
        json!({
            "nickname": "Ursula",
            "username": USERNAME,
            "avatarUrl": "https://p16.example/avatar.jpg",
            "privacyLevelOptions": [
                {"value": "FOLLOWER_OF_CREATOR", "label": "Followers"},
                {"value": "MUTUAL_FOLLOW_FRIENDS", "label": "Friends (followers you follow back)"},
                {"value": "SELF_ONLY", "label": "Only me"}
            ],
            "commentDisabled": false,
            "duetDisabled": true,
            "stitchDisabled": true,
            "maxVideoPostDurationSec": 600
        })
    );
    let levels = t
        .posta
        .run_provider_tool(&ch.id, "privacy_levels", json!({}))
        .await
        .unwrap();
    assert_eq!(levels, v["privacyLevelOptions"]);
    let ci = t
        .fake
        .requests("/v2/post/publish/creator_info/query/")
        .await;
    // One at sign-in, one per tool call (tiktok.provider.ts lines 422-441).
    assert_eq!(ci.len(), 3);
    for r in &ci {
        assert_api_headers(r, "access-1");
        assert!(r.body.is_empty());
    }

    // query-creator-info reports a blocked creator with HTTP 200.
    t.fake.st.lock().unwrap().creator_error = Some("spam_risk_too_many_posts".into());
    let err = t
        .posta
        .run_provider_tool(&ch.id, "creator_info", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("daily post limit"), "{err}");
}

// ------------------------------------------------------------ error classes

#[tokio::test]
async fn platform_errors_map_to_posta_outcomes() {
    // (HTTP, code) from the direct-post and photo-post references; the
    // classification follows tiktok.provider.ts handleErrors, lines 93-296.
    let cases: &[(u16, &str, &str, bool)] = &[
        (
            403,
            "unaudited_client_can_only_post_to_private_accounts",
            "Set your TikTok account to private",
            false,
        ),
        (403, "spam_risk_too_many_posts", "daily post limit", false),
        (
            403,
            "spam_risk_too_many_pending_share",
            "at most 5 pending posts",
            false,
        ),
        (
            403,
            "spam_risk_user_banned_from_posting",
            "banned this account",
            false,
        ),
        (
            403,
            "reached_active_user_cap",
            "TikTok's daily user limit",
            false,
        ),
        (
            403,
            "privacy_level_option_mismatch",
            "Who can see this post",
            false,
        ),
        (400, "invalid_param", "request parameters", false),
        (401, "scope_not_authorized", "reconnect the channel", true),
    ];
    for (status, code, text, reconnect) in cases {
        let t = T::new().await;
        let ch = t.connect().await;
        let m = t.media(mp4(t.dir.path(), "e.mp4", 100)).await;
        t.fake
            .st
            .lock()
            .unwrap()
            .init_queue
            .push_back(api_error(*status, code));
        let p = t.post_now(&ch.id, "x", vec![m], private()).await;
        t.posta.tick().await.unwrap();
        let got = t.post(&p.id).await;
        assert_eq!(got.status, PostStatus::Failed, "{code}");
        let err = got.error.unwrap();
        assert!(err.contains(text), "{code}: {err}");
        assert_eq!(
            t.posta.get_channel(&ch.id).await.unwrap().needs_reconnect,
            *reconnect,
            "{code}"
        );
        assert!(t.fake.requests("/upload/*").await.is_empty(), "{code}");
    }
}

#[tokio::test]
async fn rate_limited_init_fails_without_sending_again() {
    // Postiz re-sends a rate-limited publish; Posta never re-sends a request
    // that publishes unless the platform recognises the repeat, which
    // TikTok's init does not. The refusal fails the post, to send later.
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "r.mp4", 100)).await;
    t.fake
        .st
        .lock()
        .unwrap()
        .init_queue
        .push_back(api_error(429, "rate_limit_exceeded"));
    let p = t.post_now(&ch.id, "x", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    assert_eq!(
        t.fake.requests("/v2/post/publish/video/init/").await.len(),
        1
    );
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(err.contains("rate limit"), "{err}");
    assert!(err.contains("Nothing was published"), "{err}");
}

#[tokio::test]
async fn failed_processing_explains_the_reason() {
    // get-video-status fail_reason values, mapped like tiktok.provider.ts
    // lines 509-517.
    for (reason, text) in [
        ("picture_size_check_failed", "at most 1080 px"),
        ("spam_risk_text", "possible spam"),
        ("duration_check_failed", "duration"),
        (
            "something_new",
            "TikTok could not publish the post (something_new)",
        ),
    ] {
        let t = T::new().await;
        let ch = t.connect().await;
        let m = t.media(mp4(t.dir.path(), "f.mp4", 100)).await;
        let p = t.post_now(&ch.id, "x", vec![m], private()).await;
        t.posta.tick().await.unwrap();
        t.fake.statuses(vec![(
            200,
            json!({"status": "FAILED", "fail_reason": reason}),
        )]);
        t.poll().await;
        let got = t.post(&p.id).await;
        assert_eq!(got.status, PostStatus::Failed, "{reason}");
        let err = got.error.unwrap();
        assert!(err.contains(text), "{reason}: {err}");
    }
}

#[tokio::test]
async fn status_check_errors_never_fail_a_post_that_may_be_live() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "g.mp4", 100)).await;
    let p = t.post_now(&ch.id, "x", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    t.fake.statuses(vec![api_error(400, "invalid_publish_id")]);
    t.poll().await;
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Publishing);
    t.poll().await;
    assert_eq!(t.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(t.fake.st.lock().unwrap().publishes, 1);
}

// ------------------------------------------------------------------ refresh

#[tokio::test]
async fn refused_token_is_refreshed_with_rotation_and_retried() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "h.mp4", 100)).await;
    // TikTok revoked the access token (access_token_invalid, 401).
    t.fake.st.lock().unwrap().access = "revoked".into();
    let p = t.post_now(&ch.id, "x", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);
    assert_eq!(t.fake.st.lock().unwrap().refreshes, 1);

    // Refresh request (tiktok.provider.ts lines 298-314).
    let tok = t.fake.requests("/v2/oauth/token/").await;
    assert_eq!(tok.len(), 2);
    let r = &tok[1];
    assert_eq!(r.method.as_str(), "POST");
    assert_eq!(
        header(r, "content-type"),
        "application/x-www-form-urlencoded"
    );
    assert_eq!(
        form(r),
        HashMap::from([
            ("client_key".to_string(), CK.to_string()),
            ("client_secret".to_string(), CS.to_string()),
            ("grant_type".to_string(), "refresh_token".to_string()),
            ("refresh_token".to_string(), "refresh-1".to_string()),
        ])
    );
    let s = t.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("access-2"));
    assert_eq!(s["refreshToken"], json!("refresh-2"), "rotated token saved");
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + 7200));
    // Refused once with the old token, then sent with the new one; one post.
    let init = t.fake.requests("/v2/post/publish/video/init/").await;
    assert_eq!(init.len(), 2);
    assert_eq!(header(&init[0], "authorization"), "Bearer access-1");
    assert_eq!(header(&init[1], "authorization"), "Bearer access-2");
    assert_eq!(t.fake.st.lock().unwrap().publishes, 1);
}

#[tokio::test]
async fn token_older_than_two_hours_is_refreshed_before_the_call() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "i.mp4", 100)).await;
    let mut n = t.new_post(&ch.id, "later", vec![m], private());
    n.mode = PostMode::Schedule;
    n.publish_at = Some(t0() + D::hours(3));
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    t.clock.advance(D::hours(3));
    t.posta.tick().await.unwrap();
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);
    assert_eq!(t.fake.st.lock().unwrap().refreshes, 1);
    let init = t.fake.requests("/v2/post/publish/video/init/").await;
    assert_eq!(init.len(), 1, "no 401 round trip");
    assert_eq!(header(&init[0], "authorization"), "Bearer access-2");
}

#[tokio::test]
async fn refused_refresh_disconnects_the_channel() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "j.mp4", 100)).await;
    {
        let mut s = t.fake.st.lock().unwrap();
        s.access = "revoked".into();
        s.refresh = "something-else".into();
    }
    let p = t.post_now(&ch.id, "x", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(err.contains("Refresh token is invalid or expired"), "{err}");
    assert!(t.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert_eq!(t.fake.st.lock().unwrap().publishes, 0);
}

// ------------------------------------------------------------------ restart

#[tokio::test]
async fn restart_in_the_middle_of_polling_resumes_without_resending() {
    let t = T::new().await;
    let ch = t.connect().await;
    let m = t.media(mp4(t.dir.path(), "k.mp4", 100)).await;
    let p = t.post_now(&ch.id, "x", vec![m], private()).await;
    t.posta.tick().await.unwrap();
    t.fake.statuses(vec![
        (200, json!({"status": "PROCESSING_UPLOAD"})),
        (200, json!({"status": "PROCESSING_DOWNLOAD"})),
    ]);
    t.poll().await;
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);

    // The app quits and starts again, with a new provider instance.
    let dir = t.dir.path().to_path_buf();
    drop(t.posta);
    let posta = open(&dir, &t.clock, t.fake.provider());
    assert_eq!(posta.recover_interrupted().await.unwrap(), 0);
    assert_eq!(
        posta.get_post(&p.id).await.unwrap().status,
        PostStatus::Publishing,
        "not needs_review"
    );
    for _ in 0..2 {
        t.clock.advance(D::seconds(20));
        posta.tick().await.unwrap();
    }
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(t.fake.st.lock().unwrap().publishes, 1, "never sent twice");
    assert_eq!(t.fake.requests("/upload/*").await.len(), 1);
    assert_eq!(
        t.fake
            .requests("/v2/post/publish/status/fetch/")
            .await
            .len(),
        3
    );
    for r in t.fake.requests("/v2/post/publish/status/fetch/").await {
        assert_eq!(body(&r), json!({"publish_id": "v_pub_file~1"}));
    }
}

// ------------------------------------------------------------ revoke

/// Removing a TikTok channel calls "Revoke a User Access Token"
/// (developers.tiktok.com/doc/oauth-revoke-a-user-access-token): a form
/// POST with client_key, client_secret and the access token; `{}` on success.
#[tokio::test]
async fn removing_the_channel_revokes_the_token_first() {
    let t = T::new().await;
    let ch = t.connect().await;
    let token = t.secrets(&ch.id)["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    Mock::given(method("POST"))
        .and(path("/v2/oauth/revoke/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&t.fake.server)
        .await;
    let info = t
        .posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == "tiktok")
        .unwrap();
    assert!(info.revokes_access);

    let r = t.posta.disconnect_channel(&ch.id).await.unwrap();
    assert!(r.revoke_supported && r.revoked, "{r:?}");
    let reqs = t.fake.requests("/v2/oauth/revoke/").await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        header(&reqs[0], "content-type"),
        "application/x-www-form-urlencoded"
    );
    let f = form(&reqs[0]);
    assert_eq!(f["client_key"], CK);
    assert_eq!(f["client_secret"], CS);
    assert_eq!(f["token"], token);
    assert!(t.posta.get_channel(&ch.id).await.is_err());
}

#[tokio::test]
async fn a_refused_revoke_still_removes_the_channel() {
    let t = T::new().await;
    let ch = t.connect().await;
    Mock::given(method("POST"))
        .and(path("/v2/oauth/revoke/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "error": "invalid_request",
            "error_description": "The request parameters are malformed.",
            "log_id": "202206221854370101130062072500FFA2"
        })))
        .mount(&t.fake.server)
        .await;
    let r = t.posta.disconnect_channel(&ch.id).await.unwrap();
    assert!(r.revoke_supported && !r.revoked);
    assert!(
        r.revoke_error.as_deref().unwrap().contains("malformed"),
        "{r:?}"
    );
    assert!(t.posta.get_channel(&ch.id).await.is_err());
    assert!(t.posta.channels().await.unwrap().is_empty());
}

// ------------------------------------------- the relay (computer off)

/// End to end with the real relay Worker (`relay/worker.js` under Node, fake
/// storage and bucket): the core hands a TikTok video over, the relay
/// pushes it from the bucket to this fake TikTok at its time while Posta is
/// not running (init once, one PUT, status polled), renewing the sign-in
/// it was lent, and the result and the rotated sign-in come home. Skipped,
/// with a note, without Node 18 or later.
#[tokio::test]
async fn a_video_goes_out_from_the_real_relay_while_the_computer_is_off() {
    use base64::Engine;
    use common::worker::{
        WorkerBucket, bucket_keys, control, node_ok, r2_bucket, start, worker_time,
    };
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[11u8; 32]), b64(&[12u8; 32]));
    let w = start(&auth, &data);
    let t = T::new().await;
    let ch = t.connect().await;
    t.posta.set_media_bucket(r2_bucket()).await.unwrap();
    t.posta
        .set_media_host(Some(Arc::new(WorkerBucket { url: w.url.clone() })));
    t.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    worker_time(&w, t0()).await;

    let file = mp4(t.dir.path(), "clip.mp4", 3000);
    let bytes = std::fs::read(&file).unwrap();
    let m = t.media(file).await;
    // Three hours on: the sign-in (2 hours) runs out before then, so the
    // relay renews it with the lease it holds.
    let at = t0() + D::hours(3);
    let mut np = t.new_post(
        &ch.id,
        "from the relay",
        vec![m],
        // Seen by followers: TikTok names a post others can see, so its
        // public address is looked up afterwards.
        json!({"privacy_level": "FOLLOWER_OF_CREATOR", "content_posting_method": "DIRECT_POST"}),
    );
    np.mode = PostMode::Schedule;
    np.publish_at = Some(at);
    let p = t.posta.create_post(np).await.unwrap().remove(0);

    // A relay of version 2 can't push uploads: the post stays here and
    // says the relay needs an update.
    t.posta
        .relay_record_old_deploy_for_tests(Some("posta-media"), 2)
        .unwrap();
    let (from, why) = t.posta.relay_route(&p.id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert_eq!(
        messages::recognise(&why.unwrap()).unwrap().code,
        "relay_media_needs_update"
    );
    t.posta
        .relay_record_deploy_for_tests(Some("posta-media"))
        .unwrap();
    assert_eq!(t.posta.relay_route(&p.id).await.unwrap().1, None);
    let r = t.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    let keys = bucket_keys(&w).await;
    assert_eq!(keys.len(), 1);
    assert!(
        keys[0].starts_with("posta/relay/") && keys[0].ends_with(".mp4"),
        "{keys:?}"
    );

    // The computer is off. At its time, two cron runs at once.
    t.clock.set(at + D::seconds(30));
    worker_time(&w, at + D::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    let init = t.fake.requests("/v2/post/publish/video/init/").await;
    assert_eq!(init.len(), 1, "one init");
    assert_eq!(
        header(&init[0], "authorization"),
        "Bearer access-2",
        "renewed at the relay"
    );
    let b = body(&init[0]);
    assert_eq!(
        b["source_info"],
        json!({"source": "FILE_UPLOAD", "video_size": 3000, "chunk_size": 3000, "total_chunk_count": 1})
    );
    assert_eq!(b["post_info"]["privacy_level"], "FOLLOWER_OF_CREATOR");
    assert_eq!(b["post_info"]["title"], "from the relay");
    let up = t.fake.requests("/upload/*").await;
    assert_eq!(up.len(), 1, "one PUT of the whole file");
    assert_eq!(up[0].method.as_str(), "PUT");
    assert_eq!(header(&up[0], "content-range"), "bytes 0-2999/3000");
    assert_eq!(header(&up[0], "content-type"), "video/mp4");
    assert_eq!(up[0].body, bytes);
    let st = t.fake.requests("/v2/post/publish/status/fetch/").await;
    assert_eq!(body(&st[0]), json!({"publish_id": "v_pub_file~1"}));
    assert!(
        bucket_keys(&w).await.is_empty(),
        "the relay deleted the video"
    );
    assert_eq!(t.fake.st.lock().unwrap().refreshes, 1);

    // The computer is back: the result and the rotated sign-in come home.
    let r = t.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    let got = t.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(
        got.release_url,
        Some(format!("https://www.tiktok.com/@{USERNAME}"))
    );
    assert_eq!(
        t.secrets(&ch.id)["refreshToken"],
        json!(t.fake.st.lock().unwrap().refresh.clone()),
        "the token the relay renewed with"
    );
    // Its public id is looked up later here, as after a local send.
    t.clock.advance(D::minutes(3));
    let lookups = t.posta.check_releases().await.unwrap();
    assert_eq!(
        lookups.len(),
        1,
        "the provisional id is due to be looked up"
    );
    for h in lookups {
        h.await.unwrap();
    }
    assert_eq!(
        t.post(&p.id).await.release_url.as_deref(),
        Some(format!("https://www.tiktok.com/@{USERNAME}/video/{POST_ID}").as_str())
    );
    assert_eq!(
        t.fake.requests("/v2/post/publish/video/init/").await.len(),
        1,
        "never sent again here"
    );
}

/// End to end with the real relay Worker: a photo post handed over while
/// the bucket has a public address on the person's own domain. The core
/// puts each photo in the bucket (upright JPEG, at most 1080 px on the
/// shorter side) and the relay asks TikTok to pull them from that domain.
/// Without such an address the post stays here and says why.
#[tokio::test]
async fn photos_go_out_from_the_real_relay_from_the_buckets_own_domain() {
    use base64::Engine;
    use common::worker::{
        WorkerBucket, bucket_keys, control, node_ok, r2_bucket, start, worker_time,
    };
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[13u8; 32]), b64(&[14u8; 32]));
    let w = start(&auth, &data);
    let t = T::new().await;
    let ch = t.connect().await;
    t.posta.set_media_bucket(r2_bucket()).await.unwrap();
    t.posta
        .set_media_host(Some(Arc::new(WorkerBucket { url: w.url.clone() })));
    t.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    t.posta
        .relay_record_deploy_for_tests(Some("posta-media"))
        .unwrap();
    worker_time(&w, t0()).await;

    let big = t
        .media(image_file(t.dir.path(), "big.png", 2980, 1858))
        .await;
    let small = t.media(image_file(t.dir.path(), "small.jpg", 30, 40)).await;
    let at = t0() + D::hours(3);
    let mut np = t.new_post(&ch.id, "photos from the relay", vec![big, small], private());
    np.mode = PostMode::Schedule;
    np.publish_at = Some(at);
    let p = t.posta.create_post(np).await.unwrap().remove(0);

    // The bucket's address is r2.dev (or none): TikTok can't verify it.
    let (from, why) = t.posta.relay_route(&p.id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert_eq!(
        messages::recognise(&why.unwrap()).unwrap().code,
        "relay_tiktok_photos"
    );
    let mut b = r2_bucket();
    b.public_base_url = Some("https://media.example.com/".into());
    t.posta.set_media_bucket(b).await.unwrap();
    assert_eq!(t.posta.relay_route(&p.id).await.unwrap().1, None);
    let r = t.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    let mut keys = bucket_keys(&w).await;
    keys.sort();
    assert_eq!(keys.len(), 2);
    assert!(
        keys.iter()
            .all(|k| k.starts_with("posta/relay/") && k.ends_with(".jpg")),
        "{keys:?}"
    );

    // The computer is off. At its time, TikTok is asked to pull the photos
    // from the bucket's own domain.
    t.clock.set(at + D::seconds(30));
    worker_time(&w, at + D::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    let init = t.fake.requests("/v2/post/publish/content/init/").await;
    assert_eq!(init.len(), 1, "one init");
    let b = body(&init[0]);
    assert_eq!(b["media_type"], "PHOTO");
    assert_eq!(b["post_info"]["privacy_level"], "SELF_ONLY");
    let urls: Vec<String> = keys
        .iter()
        .map(|k| format!("https://media.example.com/{k}"))
        .collect();
    let mut sent: Vec<String> = b["source_info"]["photo_images"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap().to_string())
        .collect();
    sent.sort();
    assert_eq!(sent, urls);
    assert_eq!(b["source_info"]["source"], "PULL_FROM_URL");
    assert!(t.fake.requests("/upload/*").await.is_empty());

    let r = t.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    assert_eq!(t.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(
        t.fake
            .requests("/v2/post/publish/content/init/")
            .await
            .len(),
        1,
        "never sent again here"
    );
}

/// End to end with the real relay Worker, a video in chunks (version 4):
/// chunk sizes made small for the test (`with_chunk_limits`; the relay
/// takes the numbers from the plan), so a 3,000-byte file goes as seven
/// chunks, the last carrying the remainder. A relay of version 3 keeps it
/// here; the current one inits once, sends each chunk once in order as a
/// range of the bucket object, and the result comes home. Skipped, with a
/// note, without Node 18 or later.
#[tokio::test]
async fn a_video_in_chunks_goes_out_from_the_real_relay_while_the_computer_is_off() {
    use base64::Engine;
    use common::worker::{
        WorkerBucket, bucket_keys, control, node_ok, r2_bucket, start, worker_time,
    };
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[21u8; 32]), b64(&[22u8; 32]));
    let w = start(&auth, &data);
    let t = T::with(|p| p.with_chunk_limits(1000, 400)).await;
    let ch = t.connect().await;
    t.posta.set_media_bucket(r2_bucket()).await.unwrap();
    t.posta
        .set_media_host(Some(Arc::new(WorkerBucket { url: w.url.clone() })));
    t.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    worker_time(&w, t0()).await;

    let file = mp4(t.dir.path(), "long.mp4", 3000);
    let bytes = std::fs::read(&file).unwrap();
    let m = t.media(file).await;
    let at = t0() + D::hours(1);
    let mut np = t.new_post(
        &ch.id,
        "in chunks",
        vec![m],
        json!({"privacy_level": "SELF_ONLY", "content_posting_method": "DIRECT_POST"}),
    );
    np.mode = PostMode::Schedule;
    np.publish_at = Some(at);
    let p = t.posta.create_post(np).await.unwrap().remove(0);

    // A relay of version 3 sends one PUT only: the post stays here and says
    // the relay needs an update.
    t.posta
        .relay_record_old_deploy_for_tests(Some("posta-media"), 3)
        .unwrap();
    let (from, why) = t.posta.relay_route(&p.id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert_eq!(
        messages::recognise(&why.unwrap()).unwrap().code,
        "relay_media_needs_update"
    );
    t.posta
        .relay_record_deploy_for_tests(Some("posta-media"))
        .unwrap();
    assert_eq!(t.posta.relay_route(&p.id).await.unwrap().1, None);
    let r = t.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    assert_eq!(bucket_keys(&w).await.len(), 1);

    // The computer is off. At its time, two cron runs at once.
    t.clock.set(at + D::seconds(30));
    worker_time(&w, at + D::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    let init = t.fake.requests("/v2/post/publish/video/init/").await;
    assert_eq!(init.len(), 1, "one init");
    assert_eq!(
        body(&init[0])["source_info"],
        json!({"source": "FILE_UPLOAD", "video_size": 3000, "chunk_size": 400, "total_chunk_count": 7})
    );
    let up = t.fake.requests("/upload/*").await;
    let ranges: Vec<String> = up.iter().map(|r| header(r, "content-range")).collect();
    assert_eq!(
        ranges,
        [
            "bytes 0-399/3000",
            "bytes 400-799/3000",
            "bytes 800-1199/3000",
            "bytes 1200-1599/3000",
            "bytes 1600-1999/3000",
            "bytes 2000-2399/3000",
            "bytes 2400-2999/3000",
        ],
        "each chunk once, in order; the last carries the remainder"
    );
    assert!(up.iter().all(|r| r.method.as_str() == "PUT"));
    assert!(up.iter().all(|r| header(r, "content-type") == "video/mp4"));
    let sent: Vec<u8> = up.iter().flat_map(|r| r.body.clone()).collect();
    assert_eq!(sent, bytes);
    assert_eq!(
        t.fake.st.lock().unwrap().received.values().next().unwrap(),
        &bytes,
        "TikTok has the whole file"
    );
    assert!(
        bucket_keys(&w).await.is_empty(),
        "the relay deleted the video"
    );

    // The computer is back: the result comes home.
    let r = t.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    assert_eq!(t.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(
        t.fake.requests("/v2/post/publish/video/init/").await.len(),
        1,
        "never sent again here"
    );
}
