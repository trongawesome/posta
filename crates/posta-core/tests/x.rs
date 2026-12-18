//! The X provider against a local fake of the X API (wiremock), on simulated
//! time. Nothing here talks to x.com.
//!
//! Every request the provider sends is checked for method, path, the
//! important headers and the body. Where the expected request comes from
//! Postiz, the comment names the lines of
//! `reference/postiz-app/libraries/nestjs-libraries/src/integrations/social/x.provider.ts`
//! ("x.provider.ts" below). Postiz signs with OAuth 1.0a; Posta sends the
//! same bodies with an OAuth 2.0 bearer token.

mod common;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use chrono::Duration as D;
use common::platform::{FakeHost, png, query_of, redirect};
use common::t0;
use posta_core::providers::RedirectStyle;
use posta_core::providers::http::HttpClient;
use posta_core::providers::x::{self, X};
use posta_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

// ------------------------------------------------------------ fake X API

struct State {
    codes: HashMap<String, String>,
    access: String,
    refresh: String,
    generation: u32,
    refresh_ok: bool,
    media: u32,
    tweets: u32,
    /// Scripted answers for the next `POST /2/tweets`, before the default.
    tweet_script: VecDeque<ResponseTemplate>,
    /// `processing_info` returned by FINALIZE (`None`: ready at once).
    finalize_info: Option<Value>,
    /// `processing_info` for each STATUS read, in order (then `succeeded`).
    status_script: VecDeque<Value>,
}

#[derive(Clone)]
struct Fake {
    server: Arc<MockServer>,
    state: Arc<Mutex<State>>,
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

/// X's 401 (a `Problem` object).
fn unauthorized() -> ResponseTemplate {
    ResponseTemplate::new(401).set_body_json(json!({
        "title": "Unauthorized", "type": "about:blank", "status": 401, "detail": "Unauthorized"
    }))
}

impl Fake {
    async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let state = Arc::new(Mutex::new(State {
            codes: HashMap::new(),
            access: String::new(),
            refresh: String::new(),
            generation: 0,
            refresh_ok: true,
            media: 0,
            tweets: 0,
            tweet_script: VecDeque::new(),
            finalize_info: None,
            status_script: VecDeque::new(),
        }));

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path("/2/oauth2/token"))
            .respond_with(move |req: &Request| {
                let f: HashMap<String, String> =
                    form_urlencoded::parse(&req.body).into_owned().collect();
                let mut s = st.lock().unwrap();
                match f.get("grant_type").map(String::as_str) {
                    Some("authorization_code") => {
                        let code = f.get("code").cloned().unwrap_or_default();
                        let Some(challenge) = s.codes.remove(&code) else {
                            return ResponseTemplate::new(400)
                                .set_body_json(json!({"error": "invalid_request"}));
                        };
                        let v = f.get("code_verifier").cloned().unwrap_or_default();
                        let got = base64::engine::general_purpose::URL_SAFE_NO_PAD
                            .encode(Sha256::digest(v.as_bytes()));
                        if got != challenge {
                            return ResponseTemplate::new(400)
                                .set_body_json(json!({"error": "invalid_request"}));
                        }
                    }
                    Some("refresh_token") => {
                        if !s.refresh_ok || f.get("refresh_token") != Some(&s.refresh) {
                            return ResponseTemplate::new(400).set_body_json(json!({
                                "error": "invalid_request",
                                "error_description": "Value passed for the token was invalid."
                            }));
                        }
                    }
                    _ => return ResponseTemplate::new(400).set_body_json(json!({"error": "x"})),
                }
                s.generation += 1;
                s.access = format!("access-{}", s.generation);
                s.refresh = format!("refresh-{}", s.generation);
                ResponseTemplate::new(200).set_body_json(json!({
                    "token_type": "bearer",
                    "expires_in": 7200,
                    "access_token": s.access,
                    "refresh_token": s.refresh,
                    "scope": "tweet.read tweet.write users.read media offline.access",
                }))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("GET"))
            .and(path("/2/users/me"))
            .respond_with(move |req: &Request| {
                if bearer(req) != st.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200).set_body_json(json!({"data": {
                    "id": "2244994945",
                    "name": "Posta Tester",
                    "username": "postatest",
                    "profile_image_url": "https://pbs.twimg.com/profile_images/1/a.jpg",
                    "verified": false,
                    "verified_type": "none",
                }}))
            })
            .mount(&server)
            .await;

        // One-shot upload (pictures).
        let st = state.clone();
        Mock::given(method("POST"))
            .and(path("/2/media/upload"))
            .respond_with(move |req: &Request| {
                let mut s = st.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                s.media += 1;
                ResponseTemplate::new(200).set_body_json(json!({"data": {
                    "id": format!("11{}", s.media),
                    "media_key": format!("3_11{}", s.media),
                    "size": req.body.len(),
                }}))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path("/2/media/upload/initialize"))
            .respond_with(move |req: &Request| {
                if bearer(req) != st.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200).set_body_json(json!({"data": {
                    "id": "77", "media_key": "7_77", "expires_after_secs": 86400
                }}))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/2/media/upload/\d+/append$"))
            .respond_with(move |req: &Request| {
                if bearer(req) != st.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200).set_body_json(json!({"data": {"expires_at": 1}}))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/2/media/upload/\d+/finalize$"))
            .respond_with(move |req: &Request| {
                let s = st.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                let mut data = json!({"id": "77", "media_key": "7_77", "size": 1});
                if let Some(info) = &s.finalize_info {
                    data["processing_info"] = info.clone();
                }
                ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("GET"))
            .and(path("/2/media/upload"))
            .respond_with(move |req: &Request| {
                let mut s = st.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                let info = s
                    .status_script
                    .pop_front()
                    .unwrap_or(json!({"state": "succeeded", "progress_percent": 100}));
                ResponseTemplate::new(200)
                    .set_body_json(json!({"data": {"id": "77", "processing_info": info}}))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path("/2/tweets"))
            .respond_with(move |req: &Request| {
                let mut s = st.lock().unwrap();
                if let Some(r) = s.tweet_script.pop_front() {
                    return r;
                }
                if bearer(req) != s.access {
                    return unauthorized();
                }
                s.tweets += 1;
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                ResponseTemplate::new(201).set_body_json(json!({"data": {
                    "id": format!("190000000000000000{}", s.tweets),
                    "text": body["text"],
                    "edit_history_tweet_ids": [format!("190000000000000000{}", s.tweets)],
                }}))
            })
            .mount(&server)
            .await;

        Self { server, state }
    }

    fn uri(&self) -> String {
        self.server.uri()
    }

    async fn requests(&self, m: &str, p: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.method.as_str() == m && r.url.path() == p)
            .collect()
    }

    async fn tweets(&self) -> Vec<(Request, Value)> {
        self.requests("POST", "/2/tweets")
            .await
            .into_iter()
            .map(|r| {
                let v = serde_json::from_slice(&r.body).unwrap();
                (r, v)
            })
            .collect()
    }

    fn script_tweet(&self, r: ResponseTemplate) {
        self.state.lock().unwrap().tweet_script.push_back(r);
    }

    fn expire_access(&self) {
        self.state.lock().unwrap().access = "revoked".into();
    }
}

/// The fields of a multipart body, by name.
fn multipart(req: &Request) -> HashMap<String, Vec<u8>> {
    let ct = header(req, "content-type");
    assert!(ct.starts_with("multipart/form-data; boundary="), "{ct}");
    let boundary = format!("--{}", ct.split("boundary=").nth(1).unwrap());
    let body = &req.body;
    let mut out = HashMap::new();
    let b = boundary.as_bytes();
    let starts: Vec<usize> = (0..body.len().saturating_sub(b.len()))
        .filter(|&i| &body[i..i + b.len()] == b)
        .collect();
    for w in starts.windows(2) {
        let part = &body[w[0] + b.len() + 2..w[1] - 2];
        let split = part.windows(4).position(|x| x == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&part[..split]).to_string();
        let name = head
            .split("name=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string();
        out.insert(name, part[split + 4..].to_vec());
    }
    out
}

// ------------------------------------------------------------- the app

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct XEnv {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    dir: tempfile::TempDir,
    port: u16,
}

fn provider(fake: &Fake, port: u16) -> X {
    X::new(
        HttpClient::new(Arc::new(RecordingSleeper::new())),
        &fake.uri(),
        &fake.uri(),
    )
    .with_redirect(RedirectStyle::LoopbackFixed {
        host: "127.0.0.1".into(),
        port,
        path: "/callback".into(),
    })
}

impl XEnv {
    async fn new() -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let port = free_port();
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(provider(&fake, port)));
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
        posta.set_media_host(Some(Arc::new(FakeHost::default())));
        Self {
            posta,
            fake,
            clock,
            dir,
            port,
        }
    }

    /// The browser sign-in; returns the channel and the authorize query.
    async fn connect_with_query(&self) -> (Channel, HashMap<String, String>) {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!("cid-123"));
        let start = self.posta.begin_connect("x", f).await.unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        // Play the browser: X issues a code for this challenge and redirects.
        let q = query_of(&start.auth_url);
        let code = "VGNibzFWSWREZm01bjN1N3dicWlNUG1oa2xRRVNNdmVHelJGY2hPWGxNd2dxOjE2MjIxNjA4";
        self.fake
            .state
            .lock()
            .unwrap()
            .codes
            .insert(code.into(), q["code_challenge"].clone());
        let status = redirect(&q, &[("state", &q["state"]), ("code", code)]).await;
        assert_eq!(status, 200);
        match waiting.await.unwrap().unwrap() {
            ConnectOutcome::Connected { channel, .. } => (channel, q),
            other => panic!("{other:?}"),
        }
    }

    async fn connect(&self) -> Channel {
        self.connect_with_query().await.0
    }

    fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[channel].clone()
    }

    fn new_post(&self, ch: &str, text: &str, settings: Value, media: Vec<String>) -> NewPost {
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

    async fn send(&self, ch: &str, text: &str, settings: Value, media: Vec<String>) -> Post {
        let p = self
            .posta
            .create_post(self.new_post(ch, text, settings, media))
            .await
            .unwrap()
            .remove(0);
        self.posta.tick().await.unwrap();
        self.post(&p.id).await
    }

    async fn check(&self, ch: &str, text: String, s: Value, media: Vec<String>) -> Result<()> {
        self.posta
            .validate_post(&self.new_post(ch, &text, s, media))
            .await
    }

    async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    async fn media(&self, file: std::path::PathBuf) -> String {
        self.posta.import_media(file).await.unwrap().id
    }

    fn advance_secs(&self, s: i64) {
        self.clock.advance(D::seconds(s));
    }
}

/// An MP4 (valid `ftyp` header) of `len` bytes.
fn mp4(dir: &std::path::Path, len: usize) -> std::path::PathBuf {
    let mut b = vec![
        0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'm', b'p', b'4', b'2', 0, 0, 0, 0, b'i',
        b's', b'o', b'm', b'm', b'p', b'4', b'2',
    ];
    b.extend((0..len - b.len()).map(|i| (i % 251) as u8));
    let p = dir.join("clip.mp4");
    std::fs::write(&p, b).unwrap();
    p
}

fn assert_bearer(r: &Request, token: &str) {
    assert_eq!(header(r, "authorization"), format!("Bearer {token}"));
}

// ------------------------------------------------------------- sign-in

#[tokio::test]
async fn describes_itself_with_the_fixed_loopback_redirect() {
    let p = X::new(HttpClient::default(), "https://api.x.com", "https://x.com");
    let info = posta_core::providers::describe(&p);
    assert_eq!(info.id, "x");
    assert_eq!(info.name, "X");
    assert_eq!(info.max_length, 280);
    assert!(info.supports_threads && info.supports_media);
    assert!(!info.needs_media_host);
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert_eq!(info.editor, "normal");
    // docs/guides/x.md: the Client ID is the only value; a Native App has
    // no secret.
    let keys: Vec<&str> = info.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["client_id"]);
    let o = info.oauth.unwrap();
    assert_eq!(o.redirect_uri, "http://127.0.0.1:8723/callback");
    assert!(!o.any_port);
    assert_eq!(
        o.scopes,
        [
            "tweet.read",
            "tweet.write",
            "users.read",
            "media",
            "offline.access"
        ]
    );
    let spec = p.oauth().unwrap();
    assert_eq!(spec.auth_url, "https://x.com/i/oauth2/authorize");
    assert_eq!(spec.token_url, "https://api.x.com/2/oauth2/token");
    let keys: Vec<&str> = info
        .settings_fields
        .iter()
        .map(|f| f.key.as_str())
        .collect();
    assert_eq!(
        keys,
        [
            "who_can_reply_post",
            "community",
            "made_with_ai",
            "paid_partnership",
            "verified"
        ]
    );
    let who: Vec<&str> = info.settings_fields[0]
        .options
        .iter()
        .map(|o| o.value.as_str())
        .collect();
    // XDto.who_can_reply_post (x.dto.ts:24-30).
    assert_eq!(
        who,
        [
            "everyone",
            "following",
            "mentionedUsers",
            "subscribers",
            "verified"
        ]
    );
}

#[tokio::test]
async fn an_abandoned_sign_in_does_not_hold_the_fixed_port() {
    // X listens on one fixed port. A sign-in started and abandoned (the
    // window closed, nobody waits for it) kept listening past its time, so
    // the next "Connect X" failed with "could not listen on port".
    let e = XEnv::new().await;
    let mut f = Fields::new();
    f.insert("client_id".into(), json!("cid-123"));
    e.posta.set_connect_timeout(Duration::from_millis(100));
    let _ = e.posta.begin_connect("x", f.clone()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    // The listener stopped by itself at the deadline...
    let free = std::net::TcpListener::bind(("127.0.0.1", e.port));
    assert!(free.is_ok(), "the port is free after the time ran out");
    drop(free);
    // ...and the next sign-in can listen on the port.
    let _ = e.posta.begin_connect("x", f.clone()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    e.posta.set_connect_timeout(Duration::from_secs(300));
    let (ch, _) = e.connect_with_query().await;
    assert_eq!(ch.provider, "x");
}

#[test]
fn a_token_answer_without_an_access_token_never_quotes_tokens() {
    let err = posta_core::oauth::TokenSet::from_json(json!({
        "refresh_token": "rt-SECRET-1",
        "id_token": "eyJ-SECRET-2",
        "data": {"token": "SECRET-3", "secret": "SECRET-4"},
        "token_type": "bearer",
    }))
    .unwrap_err()
    .to_string();
    assert!(!err.contains("SECRET"), "{err}");
    assert!(err.contains("did not return an access token"), "{err}");
}

#[tokio::test]
async fn browser_sign_in_with_pkce_as_a_public_client() {
    let e = XEnv::new().await;
    let (ch, q) = e.connect_with_query().await;

    // The authorize address (docs.x.com OAuth 2.0 authorization code flow).
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], "cid-123");
    assert_eq!(
        q["redirect_uri"],
        format!("http://127.0.0.1:{}/callback", e.port)
    );
    assert_eq!(
        q["scope"],
        "tweet.read tweet.write users.read media offline.access"
    );
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"].len(), 43);
    assert!(!q["state"].is_empty());

    // The code exchange: a form with client_id, no secret, no Basic auth.
    let tok = e.fake.requests("POST", "/2/oauth2/token").await;
    assert_eq!(tok.len(), 1);
    assert_eq!(
        header(&tok[0], "content-type"),
        "application/x-www-form-urlencoded"
    );
    assert_eq!(header(&tok[0], "authorization"), "");
    let f: HashMap<String, String> = form_urlencoded::parse(&tok[0].body).into_owned().collect();
    assert_eq!(f["grant_type"], "authorization_code");
    assert_eq!(f["client_id"], "cid-123");
    assert_eq!(f["redirect_uri"], q["redirect_uri"]);
    assert_eq!(f["code_verifier"].len(), 64);
    assert!(!f.contains_key("client_secret"));

    // The account lookup, with Postiz's user.fields (x.provider.ts:493-503).
    let me = e.fake.requests("GET", "/2/users/me").await;
    assert_eq!(me.len(), 1);
    assert_bearer(&me[0], "access-1");
    let mq: HashMap<String, String> = me[0].url.query_pairs().into_owned().collect();
    assert_eq!(
        mq["user.fields"],
        "username,verified,verified_type,profile_image_url,name"
    );

    assert_eq!(ch.provider, "x");
    assert_eq!(ch.name, "Posta Tester");
    assert_eq!(ch.username.as_deref(), Some("postatest"));
    assert_eq!(
        ch.avatar_url.as_deref(),
        Some("https://pbs.twimg.com/profile_images/1/a.jpg")
    );
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("access-1"));
    assert_eq!(s["refreshToken"], json!("refresh-1"));
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + 7200));
    assert_eq!(s["userId"], json!("2244994945"));
    assert_eq!(s["username"], json!("postatest"));
    assert_eq!(s["app"], json!({"client_id": "cid-123"}));
}

// ------------------------------------------------------------- posting

#[tokio::test]
async fn text_post_is_sent_to_v2_tweets() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let p = e
        .send(&ch.id, "<p>Hello <strong>X</strong></p>", json!({}), vec![])
        .await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(
        p.release_url.as_deref(),
        Some("https://x.com/postatest/status/1900000000000000001")
    );
    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 1);
    let (r, body) = &t[0];
    assert_bearer(r, "access-1");
    assert_eq!(header(r, "content-type"), "application/json");
    // finalizePost's body (x.provider.ts:1324-1343): no reply_settings for
    // everyone, the disclosure flags always present. The text is the
    // `normal` conversion (toTweetText, x.provider.ts:125-133).
    assert_eq!(
        body,
        &json!({"text": "Hello 𝗫", "made_with_ai": false, "paid_partnership": false})
    );
}

#[tokio::test]
async fn reply_settings_community_and_disclosures_are_sent() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    for (who, expected) in [
        ("everyone", None),
        ("following", Some("following")),
        ("mentionedUsers", Some("mentionedUsers")),
        ("subscribers", Some("subscribers")),
        ("verified", Some("verified")),
    ] {
        let p = e
            .send(&ch.id, who, json!({"who_can_reply_post": who}), vec![])
            .await;
        assert_eq!(p.status, PostStatus::Published);
        let (_, body) = e.fake.tweets().await.pop().unwrap();
        // x.provider.ts:1325-1330.
        assert_eq!(body.get("reply_settings").and_then(Value::as_str), expected);
    }
    let p = e
        .send(
            &ch.id,
            "community",
            json!({
                "who_can_reply_post": "following",
                "community": "https://x.com/i/communities/1493446837214187523",
                "made_with_ai": true,
                "paid_partnership": true,
            }),
            vec![],
        )
        .await;
    assert_eq!(p.status, PostStatus::Published);
    let (_, body) = e.fake.tweets().await.pop().unwrap();
    // x.provider.ts:1331-1342.
    assert_eq!(
        body,
        json!({
            "reply_settings": "following",
            "share_with_followers": true,
            "community_id": "1493446837214187523",
            "text": "community",
            "made_with_ai": true,
            "paid_partnership": true,
        })
    );
}

#[tokio::test]
async fn thread_replies_chain_to_the_previous_post() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let mut n = e.new_post(
        &ch.id,
        "root",
        json!({"who_can_reply_post": "following"}),
        vec![],
    );
    n.thread = vec![
        ThreadItem {
            content: "first reply".into(),
            ..Default::default()
        },
        ThreadItem {
            content: "second reply".into(),
            ..Default::default()
        },
    ];
    let posts = e.posta.create_post(n).await.unwrap();
    for _ in 0..3 {
        e.posta.tick().await.unwrap();
    }
    for p in &posts {
        assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    }
    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 3);
    assert_eq!(t[0].1["reply_settings"], "following");
    // comment() (x.provider.ts:1471-1485): reply to the last comment, or
    // the post; no reply settings on replies.
    assert_eq!(
        t[1].1,
        json!({
            "text": "first reply",
            "reply": {"in_reply_to_tweet_id": "1900000000000000001"},
            "made_with_ai": false,
            "paid_partnership": false,
        })
    );
    assert_eq!(
        t[2].1["reply"],
        json!({"in_reply_to_tweet_id": "1900000000000000002"})
    );
    assert!(t[2].1.get("reply_settings").is_none());
    for (r, _) in &t {
        assert_bearer(r, "access-1");
    }
}

#[tokio::test]
async fn pictures_are_uploaded_then_attached() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let file = png(e.dir.path());
    let bytes = std::fs::read(&file).unwrap();
    let m1 = e.media(file.clone()).await;
    let m2 = e.media(file).await;
    let p = e.send(&ch.id, "two pics", json!({}), vec![m1, m2]).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);

    let ups = e.fake.requests("POST", "/2/media/upload").await;
    assert_eq!(ups.len(), 2);
    for r in &ups {
        assert_bearer(r, "access-1");
        let f = multipart(r);
        assert_eq!(f["media_category"], b"tweet_image");
        assert_eq!(f["media"], bytes, "the file as it is");
        assert_eq!(f.len(), 2);
    }
    let (_, body) = e.fake.tweets().await.pop().unwrap();
    // x.provider.ts:1340.
    assert_eq!(body["media"], json!({"media_ids": ["111", "112"]}));
    assert_eq!(body["text"], "two pics");
}

#[tokio::test]
async fn video_is_uploaded_in_chunks_and_waits_for_processing() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let len = 1024 * 1024 + 300_000;
    let file = mp4(e.dir.path(), len);
    let bytes = std::fs::read(&file).unwrap();
    let m = e.media(file).await;
    {
        let mut s = e.fake.state.lock().unwrap();
        s.finalize_info = Some(json!({"state": "pending", "check_after_secs": 1}));
        s.status_script =
            [json!({"state": "in_progress", "check_after_secs": 5, "progress_percent": 40})].into();
    }
    let p = e.send(&ch.id, "a video", json!({}), vec![m]).await;
    assert_eq!(p.status, PostStatus::Publishing, "{:?}", p.error);
    assert!(
        e.fake.tweets().await.is_empty(),
        "not before processing ends"
    );

    // INIT (x.provider.ts:597-604): JSON with type, size and category.
    let init = e.fake.requests("POST", "/2/media/upload/initialize").await;
    assert_eq!(init.len(), 1);
    assert_bearer(&init[0], "access-1");
    assert_eq!(header(&init[0], "content-type"), "application/json");
    assert_eq!(
        serde_json::from_slice::<Value>(&init[0].body).unwrap(),
        json!({"media_type": "video/mp4", "total_bytes": len, "media_category": "tweet_video"})
    );
    // APPEND per 1 MB (x.provider.ts:607-623): segment_index and media.
    let app = e.fake.requests("POST", "/2/media/upload/77/append").await;
    assert_eq!(app.len(), 2);
    let a0 = multipart(&app[0]);
    let a1 = multipart(&app[1]);
    assert_eq!(a0["segment_index"], b"0");
    assert_eq!(a1["segment_index"], b"1");
    assert_eq!(a0["media"], bytes[..1024 * 1024]);
    assert_eq!(a1["media"], bytes[1024 * 1024..]);
    assert_bearer(&app[1], "access-1");
    // FINALIZE (x.provider.ts:626-631), no body.
    let fin = e.fake.requests("POST", "/2/media/upload/77/finalize").await;
    assert_eq!(fin.len(), 1);
    assert_bearer(&fin[0], "access-1");
    assert!(fin[0].body.is_empty());

    // First check: still in progress.
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    // Second check: succeeded, the post is created.
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://x.com/postatest/status/1900000000000000001")
    );

    // STATUS (x.provider.ts:671): GET with command and media_id.
    let st = e.fake.requests("GET", "/2/media/upload").await;
    assert_eq!(st.len(), 2);
    for r in &st {
        assert_bearer(r, "access-1");
        let q: Vec<(String, String)> = r.url.query_pairs().into_owned().collect();
        assert_eq!(
            q,
            [
                ("command".to_string(), "STATUS".to_string()),
                ("media_id".to_string(), "77".to_string())
            ]
        );
    }
    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 1, "created once");
    assert_eq!(
        t[0].1,
        json!({"text": "a video", "media": {"media_ids": ["77"]}, "made_with_ai": false, "paid_partnership": false})
    );
}

#[tokio::test]
async fn video_ready_at_finalize_is_posted_at_once() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let m = e.media(mp4(e.dir.path(), 1000)).await;
    e.fake.state.lock().unwrap().finalize_info = Some(json!({"state": "succeeded"}));
    let p = e.send(&ch.id, "", json!({}), vec![m]).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(
        e.fake
            .requests("POST", "/2/media/upload/77/append")
            .await
            .len(),
        1
    );
    assert!(e.fake.requests("GET", "/2/media/upload").await.is_empty());
    let (_, body) = e.fake.tweets().await.pop().unwrap();
    // No text: left out (X takes media alone).
    assert_eq!(
        body,
        json!({"media": {"media_ids": ["77"]}, "made_with_ai": false, "paid_partnership": false})
    );
}

#[tokio::test]
async fn failed_video_processing_fails_the_post() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let m = e.media(mp4(e.dir.path(), 1000)).await;
    {
        let mut s = e.fake.state.lock().unwrap();
        s.finalize_info = Some(json!({"state": "pending"}));
        s.status_script =
            [json!({"state": "failed", "error": {"code": 1, "message": "InvalidMedia"}})].into();
    }
    let p = e.send(&ch.id, "bad video", json!({}), vec![m]).await;
    assert_eq!(p.status, PostStatus::Publishing);
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    // x.provider.ts:972-980.
    assert_eq!(
        got.error.as_deref(),
        Some("X failed to process the uploaded video: InvalidMedia")
    );
    assert!(e.fake.tweets().await.is_empty());
}

// ------------------------------------------------------------ validation

#[tokio::test]
async fn weighted_length_and_the_premium_setting() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let check = |text: String, s: Value| e.check(&ch.id, text, s, vec![]);
    assert!(check("a".repeat(280), json!({})).await.is_ok());
    let err = check("a".repeat(281), json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("at most 280 characters"), "{err}");
    assert!(err.contains("this one has 281"), "{err}");
    assert!(err.contains("Verified account"), "{err}");
    // CJK counts double, links 23 (twitter-text, through posta-text).
    assert!(check("日".repeat(140), json!({})).await.is_ok());
    assert!(check("日".repeat(141), json!({})).await.is_err());
    let link = format!(
        "{} https://example.com/{}",
        "a".repeat(256),
        "x".repeat(300)
    );
    assert!(check(link, json!({})).await.is_ok());
    // Verified (Premium) raises the limit to 4000 (x.provider.ts:94-106).
    let premium = json!({"verified": true});
    assert!(check("a".repeat(4000), premium.clone()).await.is_ok());
    let err = check("a".repeat(4001), premium)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("at most 4000"), "{err}");
    assert!(!err.contains("turn on"), "{err}");
}

#[tokio::test]
async fn media_rules_settings_and_empty_posts() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let pic = png(e.dir.path());
    let mut pics = Vec::new();
    for _ in 0..5 {
        pics.push(e.media(pic.clone()).await);
    }
    let video = e.media(mp4(e.dir.path(), 500)).await;
    let video2 = e.media(mp4(e.dir.path(), 600)).await;
    let check =
        |media: Vec<String>, s: Value, text: &str| e.check(&ch.id, text.to_string(), s, media);
    let msg = |r: Result<()>| r.unwrap_err().to_string();
    assert!(check(pics[..4].to_vec(), json!({}), "x").await.is_ok());
    assert_eq!(
        msg(check(pics.clone(), json!({}), "x").await),
        "X: X posts can have at most 4 pictures"
    );
    assert!(check(vec![video.clone()], json!({}), "x").await.is_ok());
    assert_eq!(
        msg(check(vec![video.clone(), video2], json!({}), "x").await),
        "X: X posts can have up to 4 pictures or one video, not both"
    );
    assert_eq!(
        msg(check(vec![video, pics[0].clone()], json!({}), "x").await),
        "X: X posts can have up to 4 pictures or one video, not both"
    );
    assert_eq!(
        msg(check(vec![], json!({}), "  ").await),
        "X: add some text or media: X does not accept an empty post"
    );
    assert!(check(vec![pics[0].clone()], json!({}), "").await.is_ok());
    assert_eq!(
        msg(check(vec![], json!({"who_can_reply_post": "nobody"}), "x").await),
        "X: Who can reply has an unknown choice `nobody`"
    );
    assert_eq!(
        msg(check(
            vec![],
            json!({"community": "https://x.com/i/communities/abc"}),
            "x"
        )
        .await),
        "X: Invalid X community URL. It should be in the format: https://x.com/i/communities/1493446837214187523"
    );
    assert!(
        check(
            vec![],
            json!({"community": "https://x.com/i/communities/12"}),
            "x"
        )
        .await
        .is_ok()
    );
    assert_eq!(
        msg(check(vec![], json!({"made_with_ai": "yes"}), "x").await),
        "X: Made with AI must be on or off"
    );
}

// ------------------------------------------------------------- errors

async fn failing_with(status: u16, body: Value) -> (XEnv, Post) {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    e.fake
        .script_tweet(ResponseTemplate::new(status).set_body_json(body));
    let p = e.send(&ch.id, "hello", json!({}), vec![]).await;
    (e, p)
}

#[tokio::test]
async fn duplicate_content_fails_with_postiz_message() {
    // handleErrors, x.provider.ts:204-209.
    let (e, p) = failing_with(
        403,
        json!({"detail": "You are not allowed to create a Tweet with duplicate content.",
               "type": "about:blank", "title": "Forbidden", "status": 403}),
    )
    .await;
    assert_eq!(p.status, PostStatus::Failed);
    assert_eq!(
        p.error.as_deref(),
        Some("You are not allowed to create a post with duplicate content")
    );
    assert_eq!(e.fake.tweets().await.len(), 1, "not retried");
}

#[tokio::test]
async fn other_postiz_error_texts_fail_the_post() {
    for (body, expected) in [
        // x.provider.ts:211-216
        (
            json!({"title": "UsageCapExceeded", "type": "https://api.twitter.com/2/problems/usage-capped", "detail": "Usage cap exceeded"}),
            "Posting failed - capped reached. Please try again later",
        ),
        // x.provider.ts:166-172
        (
            json!({"detail": "You are not permitted to perform this action.", "title": "Forbidden"}),
            "There is a problem posting, please edit your post and check character count and media attachments",
        ),
        // x.provider.ts:281-287
        (
            json!({"detail": "Your media IDs are invalid.", "title": "Invalid Request"}),
            "X rejected the attached media, please re-upload the media and try again",
        ),
    ] {
        let (_, p) = failing_with(400, body).await;
        assert_eq!(p.status, PostStatus::Failed);
        assert_eq!(p.error.as_deref(), Some(expected));
    }
}

#[tokio::test]
async fn unknown_errors_carry_the_platform_text() {
    let (_, p) = failing_with(400, json!({"detail": "Something new", "title": "Invalid"})).await;
    assert_eq!(p.status, PostStatus::Failed);
    assert_eq!(p.error.as_deref(), Some("HTTP 400: Something new"));
}

#[tokio::test]
async fn suspended_account_disconnects_the_channel() {
    // x.provider.ts:218-224 (Postiz fails the post; Posta also marks the
    // channel for reconnection, as the message asks).
    let (e, p) = failing_with(
        403,
        json!({"title": "Forbidden", "type": "https://api.twitter.com/2/problems/user-suspended", "detail": "suspended"}),
    )
    .await;
    assert_eq!(p.status, PostStatus::Failed);
    assert_eq!(
        p.error.as_deref(),
        Some("Your X account has been suspended, please reconnect with another account")
    );
    assert!(
        e.posta
            .get_channel(&p.channel_id)
            .await
            .unwrap()
            .needs_reconnect
    );
}

#[tokio::test]
async fn rate_limit_fails_the_post_without_sending_again() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    // x.provider.ts:179-184. Postiz re-sends; X has no idempotency key, so
    // Posta fails the post (nothing was published) for the user to send
    // again later.
    e.fake
        .script_tweet(ResponseTemplate::new(429).set_body_json(
            json!({"title": "Too Many Requests", "detail": "Too Many Requests", "status": 429}),
        ));
    let p = e.send(&ch.id, "again", json!({}), vec![]).await;
    assert_eq!(p.status, PostStatus::Failed, "{:?}", p.error);
    let err = p.error.unwrap();
    assert!(err.starts_with("X rate limit reached"), "{err}");
    assert!(err.contains("Nothing was published"), "{err}");
    assert_eq!(e.fake.tweets().await.len(), 1);
}

#[tokio::test]
async fn service_unavailable_is_an_unknown_outcome_sent_once() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    for _ in 0..4 {
        e.fake
            .script_tweet(ResponseTemplate::new(503).set_body_string("Service Unavailable"));
    }
    let p = e.send(&ch.id, "down", json!({}), vec![]).await;
    // A 503 may come from a gateway after X created the post: never sent
    // again (Postiz re-sends up to 3 times, x.provider.ts:173-178).
    assert_eq!(p.status, PostStatus::NeedsReview, "{:?}", p.error);
    assert!(p.error.unwrap().contains("HTTP 503"));
    assert_eq!(e.fake.tweets().await.len(), 1);
}

// --------------------------------------------------------- token refresh

#[tokio::test]
async fn expired_token_is_refreshed_with_rotation() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    e.fake.expire_access();
    // The fake still knows refresh-1; refreshing issues access-2/refresh-2.
    let p = e.send(&ch.id, "after refresh", json!({}), vec![]).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);

    let tok = e.fake.requests("POST", "/2/oauth2/token").await;
    assert_eq!(tok.len(), 2);
    let r = &tok[1];
    assert_eq!(
        header(r, "content-type"),
        "application/x-www-form-urlencoded"
    );
    assert_eq!(
        header(r, "authorization"),
        "",
        "public client: no Basic auth"
    );
    let f: HashMap<String, String> = form_urlencoded::parse(&r.body).into_owned().collect();
    assert_eq!(
        f,
        HashMap::from([
            ("grant_type".into(), "refresh_token".into()),
            ("refresh_token".into(), "refresh-1".into()),
            ("client_id".into(), "cid-123".into()),
        ])
    );
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("access-2"));
    assert_eq!(s["refreshToken"], json!("refresh-2"), "rotated token saved");

    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 2);
    assert_bearer(&t[0].0, "access-1");
    assert_bearer(&t[1].0, "access-2");

    // The next refresh uses the rotated token.
    e.fake.expire_access();
    let p = e.send(&ch.id, "again", json!({}), vec![]).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let tok = e.fake.requests("POST", "/2/oauth2/token").await;
    let f: HashMap<String, String> = form_urlencoded::parse(&tok[2].body).into_owned().collect();
    assert_eq!(f["refresh_token"], "refresh-2");
}

#[tokio::test]
async fn token_expiring_soon_is_refreshed_before_posting() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    // X tokens last two hours.
    e.clock.advance(D::hours(3));
    let p = e.send(&ch.id, "later", json!({}), vec![]).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 1, "no 401 round trip");
    assert_bearer(&t[0].0, "access-2");
}

#[tokio::test]
async fn unsupported_authentication_text_refreshes() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    // x.provider.ts:197-202: a 403 with this text means refresh.
    e.fake
        .script_tweet(ResponseTemplate::new(403).set_body_json(json!({
            "title": "Unsupported Authentication",
            "detail": "Authenticating with Unknown is forbidden for this endpoint.",
            "type": "https://api.twitter.com/2/problems/unsupported-authentication",
            "status": 403
        })));
    let p = e.send(&ch.id, "x", json!({}), vec![]).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(e.fake.requests("POST", "/2/oauth2/token").await.len(), 2);
}

#[tokio::test]
async fn refused_refresh_disconnects_the_channel() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    e.fake.expire_access();
    e.fake.state.lock().unwrap().refresh_ok = false;
    let p = e.send(&ch.id, "x", json!({}), vec![]).await;
    assert_eq!(p.status, PostStatus::Failed);
    assert!(p.error.unwrap().contains("reconnect"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn token_refused_when_creating_after_processing_is_renewed() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let m = e.media(mp4(e.dir.path(), 1000)).await;
    e.fake.state.lock().unwrap().finalize_info = Some(json!({"state": "pending"}));
    let p = e.send(&ch.id, "video", json!({}), vec![m]).await;
    assert_eq!(p.status, PostStatus::Publishing);

    // Processing is done, but the create is refused with 401.
    e.fake.script_tweet(unauthorized());
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    assert_eq!(e.fake.tweets().await.len(), 1);

    // Next check: the sign-in is probed (401), renewed, then the post made.
    e.fake.expire_access();
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let me = e.fake.requests("GET", "/2/users/me").await;
    assert_eq!(me.len(), 3, "sign-in, probe refused, probe accepted");
    assert_bearer(&me[2], "access-2");
    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 2);
    assert_bearer(&t[1].0, "access-2");
    assert_eq!(t[0].1, t[1].1);
}

// ----------------------------------------- pending data, called directly

fn secrets() -> serde_json::Map<String, Value> {
    let mut s = serde_json::Map::new();
    s.insert("accessToken".into(), json!("access-1"));
    s
}

#[tokio::test]
async fn an_interrupted_create_is_never_repeated() {
    let fake = Fake::start().await;
    let p = provider(&fake, 1);
    let ctx = ProviderContext::new(HttpClient::default());
    // finalize was handed this data and never reported back.
    let data = json!({"tweet": {"text": "t"}, "processingIds": [], "attempting": true});
    let err = p.check_status(&ctx, &secrets(), &data).await.unwrap_err();
    assert!(matches!(&err, ProviderError::Unknown(m) if m.contains("may have already published")));
    assert!(fake.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn ready_data_is_marked_before_the_create() {
    let fake = Fake::start().await;
    fake.state.lock().unwrap().access = "access-1".into();
    let p = provider(&fake, 1);
    let ctx = ProviderContext::new(HttpClient::default());
    let data = json!({"tweet": {"text": "t"}, "username": "u", "processingIds": ["77"]});
    match p.check_status(&ctx, &secrets(), &data).await.unwrap() {
        PendingCheck::Ready(d) => {
            assert_eq!(d["attempting"], json!(true));
            assert_eq!(d["processingIds"], json!([]));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn next_check_waits_what_x_asks() {
    let fake = Fake::start().await;
    {
        let mut s = fake.state.lock().unwrap();
        s.access = "access-1".into();
        s.status_script = [json!({"state": "in_progress", "check_after_secs": 5})].into();
    }
    let p = provider(&fake, 1);
    let ctx = ProviderContext::new(HttpClient::default());
    let data = json!({"tweet": {"text": "t"}, "username": "u", "processingIds": ["77"],
        "checkAfterSecs": 1});
    let d = match p.check_status(&ctx, &secrets(), &data).await.unwrap() {
        PendingCheck::Pending(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        p.pending_check_after(&d),
        Some(std::time::Duration::from_secs(5))
    );
    // Processing done: no wish left for the scheduler.
    match p.check_status(&ctx, &secrets(), &d).await.unwrap() {
        PendingCheck::Ready(d) => assert_eq!(p.pending_check_after(&d), None),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn create_that_never_connected_is_tried_again() {
    // Nothing listens on port 9: the connection is refused, nothing posted.
    let p = X::new(
        HttpClient::new(Arc::new(RecordingSleeper::new())),
        "http://127.0.0.1:9",
        "http://127.0.0.1:9",
    );
    let ctx = ProviderContext::new(HttpClient::default());
    let data =
        json!({"tweet": {"text": "t"}, "username": "u", "processingIds": [], "attempting": true});
    match p.finalize(&ctx, &secrets(), &data).await.unwrap() {
        PendingCheck::Pending(d) => assert_eq!(d["attempting"], json!(false)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn classifier_maps_postiz_texts() {
    use posta_core::providers::http::Classified;
    assert_eq!(
        x::classify("{\"title\":\"Unauthorized\"}", 401),
        Some(Classified::RefreshToken(
            "X rejected the connected account, please reconnect your account".into()
        ))
    );
    assert_eq!(
        x::classify("maximum of one cashtag", 400),
        Some(Classified::BadBody(
            "There can be maximum of one cashtag ($SYMBOL) per post".into()
        ))
    );
    assert_eq!(x::classify("{}", 400), None);
}

#[test]
fn classifier_explains_depleted_credits() {
    use posta_core::providers::http::Classified;
    let want = Some(Classified::BadBody(
        "Your X API credits have run out. Buy credits or raise your spending limit in the X Developer Console (Billing, then Credits), then try again".into(),
    ));
    // X answers 402 Payment Required; the body's wording is not documented.
    assert_eq!(x::classify("{\"detail\":\"credits depleted\"}", 402), want);
    assert_eq!(x::classify("{}", 402), want);
    assert_eq!(x::classify("Credits Depleted", 403), want);
}

#[tokio::test]
async fn premium_length_applies_to_thread_replies() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let reply = |text: String| ThreadItem {
        content: text,
        ..Default::default()
    };
    let long = "a".repeat(1000);
    // Replies have no settings of their own: the first post's "Verified
    // account" applies to the whole thread.
    let mut premium = e.new_post(&ch.id, "first", json!({"verified": true}), vec![]);
    premium.thread = vec![reply(long.clone())];
    assert!(e.posta.validate_post(&premium).await.is_ok());
    let mut plain = e.new_post(&ch.id, "first", json!({}), vec![]);
    plain.thread = vec![reply(long.clone())];
    let err = e.posta.validate_post(&plain).await.unwrap_err().to_string();
    assert!(
        err.starts_with("X: X thread replies can be at most 280 characters (this one has 1000)"),
        "{err}"
    );
    assert!(err.contains("Verified account"), "{err}");
    let mut too_long = premium.clone();
    too_long.thread = vec![reply("a".repeat(4001))];
    let err = e
        .posta
        .validate_post(&too_long)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("at most 4000"), "{err}");

    // Editing a reply later is checked with the first post's settings too.
    premium.thread = vec![reply("short".into())];
    let posts = e.posta.create_post(premium).await.unwrap();
    let reply_id = posts[1].id.clone();
    let edit = |c: &str| PostPatch {
        content: Some(c.into()),
        ..Default::default()
    };
    assert!(e.posta.update_post(&reply_id, edit(&long)).await.is_ok());
    let posts = e.posta.create_post(plain_thread(&e, &ch.id)).await.unwrap();
    let err = e
        .posta
        .update_post(&posts[1].id, edit(&long))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("at most 280"), "{err}");
}

fn plain_thread(e: &XEnv, ch: &str) -> NewPost {
    let mut p = e.new_post(ch, "first", json!({}), vec![]);
    p.thread = vec![ThreadItem {
        content: "short".into(),
        ..Default::default()
    }];
    p
}

#[tokio::test]
async fn a_verified_account_saved_at_sign_in_allows_4000() {
    use posta_core::providers::{OutgoingPost, ValidationContext, check_post, public_channel_data};
    let e = XEnv::new().await;
    let p = provider(&e.fake, e.port);
    let post = OutgoingPost {
        post_id: "p".into(),
        content: "a".repeat(1000),
        media: vec![],
        settings: json!({}),
    };
    let mut ctx = ValidationContext::default();
    assert!(check_post(&p, &ctx, &post).is_err());
    let mut stored = serde_json::Map::new();
    stored.insert("verified".into(), json!(true));
    stored.insert("access_token".into(), json!("secret-token"));
    stored.insert("refresh_token".into(), json!("r"));
    stored.insert("app".into(), json!({"client_id": "c"}));
    ctx.channel = public_channel_data(&stored);
    assert_eq!(ctx.channel.len(), 1, "credentials are not passed to checks");
    assert!(check_post(&p, &ctx, &post).is_ok());
}

// ------------------------------------------------------------ mentions

/// `GET /2/users/by/username/{name}` (Postiz `userByUsername`,
/// x.provider.ts:1740-1769): `ada_dev` exists; any other name is X's
/// "Not Found Error" (a 200 without `data`).
async fn mount_user_lookup(e: &XEnv) {
    let st = e.fake.state.clone();
    Mock::given(method("GET"))
        .and(path_regex(r"^/2/users/by/username/[^/]+$"))
        .respond_with(move |req: &Request| {
            if bearer(req) != st.lock().unwrap().access {
                return unauthorized();
            }
            let name = req.url.path().rsplit('/').next().unwrap().to_string();
            if name.eq_ignore_ascii_case("ada_dev") {
                ResponseTemplate::new(200).set_body_json(json!({"data": {
                    "id": "17", "name": "Ada Lovelace", "username": "ada_dev",
                    "profile_image_url": "https://pbs.twimg.com/ada.jpg"
                }}))
            } else {
                ResponseTemplate::new(200).set_body_json(json!({"errors": [{
                    "value": name, "detail": format!("Could not find user with username: [{name}]."),
                    "title": "Not Found Error", "resource_type": "user", "parameter": "username",
                    "resource_id": name, "type": "https://api.twitter.com/2/problems/resource-not-found"
                }]}))
            }
        })
        .mount(&e.fake.server)
        .await;
}

async fn lookups(e: &XEnv) -> Vec<Request> {
    e.fake
        .server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path().starts_with("/2/users/by/username/"))
        .collect()
}

#[tokio::test]
async fn mention_search_finds_the_exact_username_and_remembers_it() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    mount_user_lookup(&e).await;
    let info = e
        .posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == "x")
        .unwrap();
    assert!(info.mention_search);

    let r = e.posta.search_mentions(&ch.id, "@ada_dev").await.unwrap();
    assert_eq!(r.message, None);
    assert_eq!(
        r.items,
        vec![MentionCandidate {
            id: "ada_dev".into(),
            label: "Ada Lovelace".into(),
            handle: Some("@ada_dev".into()),
            avatar_url: Some("https://pbs.twimg.com/ada.jpg".into()),
        }]
    );
    let reqs = lookups(&e).await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url.path(), "/2/users/by/username/ada_dev");
    assert_eq!(
        query_of(reqs[0].url.as_str())["user.fields"],
        "username,name,profile_image_url"
    );
    assert_bearer(&reqs[0], "access-1");

    // Part of the name: X finds nothing, the account found before is offered.
    let r = e.posta.search_mentions(&ch.id, "love").await.unwrap();
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.items[0].id, "ada_dev");
    assert_eq!(r.message, None);
}

#[tokio::test]
async fn mention_search_with_nothing_found_or_nothing_to_ask() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    mount_user_lookup(&e).await;
    let r = e
        .posta
        .search_mentions(&ch.id, "nobody_here")
        .await
        .unwrap();
    assert!(r.items.is_empty());
    assert_eq!(r.message, None);
    assert_eq!(lookups(&e).await.len(), 1);
    // Too short, or not something a username can be: X is not asked.
    for q in ["a", "@a", "  ", "ada lovelace", "way_too_long_for_x_names"] {
        let r = e.posta.search_mentions(&ch.id, q).await.unwrap();
        assert!(r.items.is_empty(), "{q}");
        assert_eq!(r.message, None, "{q}");
    }
    assert_eq!(lookups(&e).await.len(), 1);
}

#[tokio::test]
async fn mention_search_rate_limit_is_not_retried_and_says_so() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    mount_user_lookup(&e).await;
    e.posta.search_mentions(&ch.id, "ada_dev").await.unwrap();
    e.fake.server.reset().await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/2/users/by/username/"))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "title": "Too Many Requests", "detail": "Too Many Requests", "type": "about:blank", "status": 429
        })))
        .mount(&e.fake.server)
        .await;
    let r = e.posta.search_mentions(&ch.id, "ada").await.unwrap();
    assert_eq!(
        r.message.as_deref(),
        Some("X is limiting searches right now. Wait a minute, then type again.")
    );
    assert_eq!(r.items.len(), 1, "accounts found before are still offered");
    assert_eq!(lookups(&e).await.len(), 1, "no retry while someone types");
}

#[tokio::test]
async fn mention_search_errors_are_plain_sentences() {
    for (status, body, want) in [
        (
            403,
            json!({"title": "Forbidden", "detail": "You are not permitted to use this endpoint."}),
            "X refused the search: You are not permitted to use this endpoint.",
        ),
        (
            503,
            json!({"title": "Service Unavailable"}),
            "X is having trouble right now (HTTP 503). Try again in a moment.",
        ),
    ] {
        let e = XEnv::new().await;
        let ch = e.connect().await;
        Mock::given(method("GET"))
            .and(path_regex(r"^/2/users/by/username/"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&e.fake.server)
            .await;
        let r = e.posta.search_mentions(&ch.id, "ada_dev").await.unwrap();
        assert!(r.items.is_empty());
        assert_eq!(r.message.as_deref(), Some(want));
    }
}

#[tokio::test]
async fn mention_search_renews_an_expired_sign_in_once() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    mount_user_lookup(&e).await;
    e.fake.expire_access();
    let r = e.posta.search_mentions(&ch.id, "ada_dev").await.unwrap();
    assert_eq!(r.items.len(), 1, "{:?}", r.message);
    let reqs = lookups(&e).await;
    assert_eq!(reqs.len(), 2);
    assert_bearer(&reqs[1], "access-2");

    // A refused renewal: a sentence, nothing thrown.
    e.fake.expire_access();
    e.fake.state.lock().unwrap().refresh_ok = false;
    let r = e
        .posta
        .search_mentions(&ch.id, "nobody_else")
        .await
        .unwrap();
    let m = r.message.unwrap();
    assert!(m.contains("Reconnect"), "{m}");
}

#[tokio::test]
async fn picked_mentions_are_sent_as_handles_and_others_as_text() {
    let e = XEnv::new().await;
    let ch = e.connect().await;
    let html = r#"<p>Thanks <span data-mention-id="ada_dev" data-mention-label="Ada Lovelace" data-mention-platform="x">@Ada Lovelace</span> and <span data-mention-id="bob.bsky.social" data-mention-label="Bob" data-mention-platform="bluesky">@Bob</span></p>"#;
    let reply = r#"<p>cc <span data-mention-id="ada_dev" data-mention-label="Ada Lovelace" data-mention-platform="x">@Ada Lovelace</span></p>"#;
    let count = e
        .posta
        .character_count(&ch.id, html, &json!({}), false)
        .await
        .unwrap();
    assert_eq!(count.count, "Thanks @ada_dev and @Bob".len());
    let mut new = e.new_post(&ch.id, html, json!({}), vec![]);
    new.thread = vec![ThreadItem {
        content: reply.into(),
        ..Default::default()
    }];
    let first = e.posta.create_post(new).await.unwrap().remove(0);
    for _ in 0..3 {
        e.posta.tick().await.unwrap();
        e.advance_secs(60);
    }
    assert_eq!(e.post(&first.id).await.status, PostStatus::Published);
    let t = e.fake.tweets().await;
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].1["text"], "Thanks @ada_dev and @Bob");
    assert_eq!(t[1].1["text"], "cc @ada_dev");
}
