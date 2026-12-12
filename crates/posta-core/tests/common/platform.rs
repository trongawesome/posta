//! A stateful fake of the `mock-oauth` platform API (see
//! `src/providers/mock_oauth.rs`) on a local wiremock server, plus a fake
//! browser and a fake media host.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::Engine;
use posta_core::providers::http::HttpClient;
use posta_core::providers::mock_oauth::MockOAuth;
use posta_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PublishMode {
    /// `status: published` at once.
    Immediate,
    /// `status: processing`; the status check says `processing` this many
    /// times, then `ready` (needs `finalize`), or `published` if `finalize`
    /// is false.
    Processing { checks: u32, finalize: bool },
    /// Processing forever.
    Never,
    /// The status check says the post failed.
    Fails,
    /// The status service answers `unavailable`.
    StatusDown,
}

#[derive(Debug, Clone)]
pub struct PostRec {
    pub id: String,
    pub account: String,
    pub body: Value,
    pub token: String,
    pub checks: u32,
    pub finalized: u32,
}

#[derive(Debug)]
pub struct State {
    /// code -> PKCE challenge it was issued for.
    pub codes: HashMap<String, Option<String>>,
    pub access: String,
    pub refresh: String,
    pub generation: u32,
    pub expires_in: i64,
    pub refresh_ok: bool,
    pub refreshes: u32,
    pub token_forms: Vec<HashMap<String, String>>,
    pub mode: PublishMode,
    pub posts: Vec<PostRec>,
    pub check_calls: u32,
    pub finalize_calls: u32,
    /// `check_after` (seconds) in every `processing` answer.
    pub check_after: Option<u64>,
    /// Delay of every refresh answer (milliseconds).
    pub refresh_delay_ms: u64,
    /// `scope` in the token answer (what was granted), when set.
    pub granted_scope: Option<String>,
}

#[derive(Clone)]
pub struct Platform {
    pub server: Arc<MockServer>,
    pub state: Arc<Mutex<State>>,
}

fn form(req: &Request) -> HashMap<String, String> {
    form_urlencoded::parse(&req.body).into_owned().collect()
}

fn bearer(req: &Request) -> String {
    req.headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_string()
}

fn unauthorized() -> ResponseTemplate {
    ResponseTemplate::new(401).set_body_json(json!({"error": "invalid_token"}))
}

impl Platform {
    pub async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let state = Arc::new(Mutex::new(State {
            codes: HashMap::new(),
            access: String::new(),
            refresh: String::new(),
            generation: 0,
            expires_in: 3600,
            refresh_ok: true,
            refreshes: 0,
            token_forms: Vec::new(),
            mode: PublishMode::Immediate,
            posts: Vec::new(),
            check_calls: 0,
            finalize_calls: 0,
            check_after: None,
            refresh_delay_ms: 0,
            granted_scope: None,
        }));

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .respond_with(move |req: &Request| {
                let f = form(req);
                let mut s = st.lock().unwrap();
                let mut delay = 0;
                s.token_forms.push(f.clone());
                match f.get("grant_type").map(String::as_str) {
                    Some("authorization_code") => {
                        let code = f.get("code").cloned().unwrap_or_default();
                        let Some(challenge) = s.codes.remove(&code) else {
                            return ResponseTemplate::new(400)
                                .set_body_json(json!({"error": "invalid_grant"}));
                        };
                        if let Some(ch) = challenge {
                            let v = f.get("code_verifier").cloned().unwrap_or_default();
                            let got = base64::engine::general_purpose::URL_SAFE_NO_PAD
                                .encode(Sha256::digest(v.as_bytes()));
                            let hex = hex::encode(Sha256::digest(v.as_bytes()));
                            if got != ch && hex != ch {
                                return ResponseTemplate::new(400).set_body_json(
                                    json!({"error": "invalid_grant", "error_description": "PKCE"}),
                                );
                            }
                        }
                    }
                    Some("refresh_token") => {
                        let rt = f.get("refresh_token").cloned().unwrap_or_default();
                        if !s.refresh_ok || rt != s.refresh {
                            return ResponseTemplate::new(400)
                                .set_body_json(json!({"error": "invalid_grant"}));
                        }
                        s.refreshes += 1;
                        delay = s.refresh_delay_ms;
                    }
                    _ => {
                        return ResponseTemplate::new(400)
                            .set_body_json(json!({"error": "unsupported_grant_type"}));
                    }
                }
                s.generation += 1;
                s.access = format!("access-{}", s.generation);
                s.refresh = format!("refresh-{}", s.generation);
                let mut body = json!({
                    "access_token": s.access,
                    "refresh_token": s.refresh,
                    "expires_in": s.expires_in,
                    "token_type": "bearer",
                });
                if let Some(g) = &s.granted_scope {
                    body["scope"] = json!(g);
                }
                ResponseTemplate::new(200)
                    .set_body_json(body)
                    .set_delay(std::time::Duration::from_millis(delay))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("GET"))
            .and(path("/me"))
            .respond_with(move |req: &Request| {
                if bearer(req) != st.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200)
                    .set_body_json(json!({"id": "u1", "name": "Ursula", "username": "ursula"}))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("GET"))
            .and(path("/accounts"))
            .respond_with(move |req: &Request| {
                if bearer(req) != st.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200).set_body_json(json!({"data": [
                    {"id": "a1", "name": "Page One", "username": "one"},
                    {"id": "a2", "name": "Page Two", "username": "two"},
                ]}))
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("GET"))
            .and(path_regex(r"^/accounts/[^/]+/boards$"))
            .respond_with(move |req: &Request| {
                if bearer(req) != st.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200).set_body_json(
                    json!({"data": [{"id": "b1", "name": "Recipes"}, {"id": "b2", "name": "Travel"}]}),
                )
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/accounts/[^/]+/posts$"))
            .respond_with(move |req: &Request| {
                let mut s = st.lock().unwrap();
                let token = bearer(req);
                if token != s.access {
                    return unauthorized();
                }
                let account = req
                    .url
                    .path()
                    .split('/')
                    .nth(2)
                    .unwrap_or_default()
                    .to_string();
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                let id = format!("p{}", s.posts.len() + 1);
                s.posts.push(PostRec {
                    id: id.clone(),
                    account,
                    body: body.clone(),
                    token,
                    checks: 0,
                    finalized: 0,
                });
                let url = format!("https://mock.example/{id}");
                if body.get("reply_to").is_some() || s.mode == PublishMode::Immediate {
                    let status = if body.get("scheduled_at").is_some() {
                        "scheduled"
                    } else {
                        "published"
                    };
                    return ResponseTemplate::new(200)
                        .set_body_json(json!({"id": id, "status": status, "url": url}));
                }
                let mut answer = json!({"id": id, "status": "processing"});
                if let Some(a) = s.check_after {
                    answer["check_after"] = json!(a);
                }
                ResponseTemplate::new(200).set_body_json(answer)
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("GET"))
            .and(path_regex(r"^/posts/[^/]+$"))
            .respond_with(move |req: &Request| {
                let mut s = st.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                s.check_calls += 1;
                let mode = s.mode;
                let id = req
                    .url
                    .path()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let check_after = s.check_after;
                let Some(p) = s.posts.iter_mut().find(|p| p.id == id) else {
                    return ResponseTemplate::new(404).set_body_json(json!({"error": "no post"}));
                };
                p.checks += 1;
                let url = format!("https://mock.example/{id}");
                let mut body = match mode {
                    PublishMode::Immediate => json!({"status": "published", "url": url}),
                    PublishMode::Never => json!({"status": "processing"}),
                    PublishMode::Fails => json!({"status": "failed", "error": "video too short"}),
                    PublishMode::StatusDown => json!({"status": "unavailable"}),
                    PublishMode::Processing { checks, finalize } => {
                        if p.finalized > 0 {
                            json!({"status": "published", "url": url})
                        } else if p.checks <= checks {
                            json!({"status": "processing"})
                        } else if finalize {
                            json!({"status": "ready"})
                        } else {
                            json!({"status": "published", "url": url})
                        }
                    }
                };
                if let (Some(a), Some("processing")) = (check_after, body["status"].as_str()) {
                    body["check_after"] = json!(a);
                }
                ResponseTemplate::new(200).set_body_json(body)
            })
            .mount(&server)
            .await;

        let st = state.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/posts/[^/]+/publish$"))
            .respond_with(move |req: &Request| {
                let mut s = st.lock().unwrap();
                if bearer(req) != s.access {
                    return unauthorized();
                }
                s.finalize_calls += 1;
                let id = req
                    .url
                    .path()
                    .split('/')
                    .nth(2)
                    .unwrap_or_default()
                    .to_string();
                if let Some(p) = s.posts.iter_mut().find(|p| p.id == id) {
                    p.finalized += 1;
                }
                ResponseTemplate::new(200).set_body_json(
                    json!({"status": "published", "url": format!("https://mock.example/{id}")}),
                )
            })
            .mount(&server)
            .await;

        Self { server, state }
    }

    pub fn uri(&self) -> String {
        self.server.uri()
    }

    pub fn provider(&self) -> MockOAuth {
        MockOAuth::new(
            HttpClient::new(Arc::new(RecordingSleeper::new())),
            &self.uri(),
        )
    }

    pub fn set_mode(&self, m: PublishMode) {
        self.state.lock().unwrap().mode = m;
    }

    /// Invalidates the current access token (the next call gets 401).
    pub fn expire_access(&self) {
        self.state.lock().unwrap().access = "revoked".into();
    }

    pub fn refreshes(&self) -> u32 {
        self.state.lock().unwrap().refreshes
    }

    pub fn posts(&self) -> Vec<PostRec> {
        self.state.lock().unwrap().posts.clone()
    }

    /// Plays the browser: reads the authorize URL, issues a code for it (bound
    /// to its PKCE challenge), and follows the redirect to `redirect_uri` with
    /// `state`. Returns the authorize URL's query and the HTTP status the
    /// loopback page answered.
    pub async fn browse(&self, auth_url: &str) -> (HashMap<String, String>, u16) {
        let q = query_of(auth_url);
        let code = format!("code-{}", uuid::Uuid::new_v4().simple());
        self.state
            .lock()
            .unwrap()
            .codes
            .insert(code.clone(), q.get("code_challenge").cloned());
        let status = redirect(&q, &[("code", &code), ("state", &q["state"])]).await;
        (q, status)
    }
}

pub fn query_of(url: &str) -> HashMap<String, String> {
    let q = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    form_urlencoded::parse(q.as_bytes()).into_owned().collect()
}

/// Where the platform sends the browser: the loopback listener, directly or
/// (bounce) via the port in `state`.
pub fn loopback_target(q: &HashMap<String, String>) -> String {
    let r = &q["redirect_uri"];
    if r.starts_with("https://") {
        let port = q["state"].rsplit('.').next().unwrap();
        format!("http://127.0.0.1:{port}/callback")
    } else {
        r.clone()
    }
}

/// GET the loopback target with `params`; returns the HTTP status.
pub async fn redirect(q: &HashMap<String, String>, params: &[(&str, &str)]) -> u16 {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        ser.append_pair(k, v);
    }
    let url = format!("{}?{}", loopback_target(q), ser.finish());
    reqwest::get(&url).await.unwrap().status().as_u16()
}

/// A media host that records uploads and deletes.
#[derive(Default)]
pub struct FakeHost {
    pub uploads: Mutex<Vec<(String, String, usize)>>,
    /// The bytes of each upload, in the same order as `uploads`.
    pub bodies: Mutex<Vec<Vec<u8>>>,
    pub deletes: Mutex<Vec<String>>,
}

#[async_trait]
impl MediaHost for FakeHost {
    async fn upload(
        &self,
        key: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<String, ProviderError> {
        self.uploads
            .lock()
            .unwrap()
            .push((key.into(), content_type.into(), bytes.len()));
        self.bodies.lock().unwrap().push(bytes);
        Ok(format!("https://fake.host/{key}"))
    }
    async fn delete(&self, key: &str) -> Result<(), ProviderError> {
        self.deletes.lock().unwrap().push(key.into());
        Ok(())
    }
}

/// A 2x2 PNG on disk.
pub fn png(dir: &std::path::Path) -> std::path::PathBuf {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([200, 10, 10]));
    let p = dir.join("pic.png");
    img.save(&p).unwrap();
    p
}

/// A `Posta` with only the `mock-oauth` provider, on simulated time.
pub struct OEnv {
    pub posta: Posta,
    pub platform: Platform,
    pub clock: MockClock,
    pub host: Arc<FakeHost>,
    pub dir: tempfile::TempDir,
}

pub fn open_oauth(
    dir: &std::path::Path,
    clock: &MockClock,
    provider: MockOAuth,
    config: SchedulerConfig,
) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(provider));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config,
        },
    )
    .unwrap()
}

impl OEnv {
    pub async fn new() -> Self {
        Self::with(|p| p, SchedulerConfig::default()).await
    }

    pub async fn with(tweak: impl FnOnce(MockOAuth) -> MockOAuth, config: SchedulerConfig) -> Self {
        let platform = Platform::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(super::t0());
        let posta = open_oauth(dir.path(), &clock, tweak(platform.provider()), config);
        let host = Arc::new(FakeHost::default());
        posta.set_media_host(Some(host.clone()));
        Self {
            posta,
            platform,
            clock,
            host,
            dir,
        }
    }

    /// The whole browser sign-in, picking account `a1`.
    pub async fn connect(&self) -> Channel {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!("cid"));
        let start = self.posta.begin_connect("mock-oauth", f).await.unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        let (_, status) = self.platform.browse(&start.auth_url).await;
        assert_eq!(status, 200);
        match waiting.await.unwrap().unwrap() {
            ConnectOutcome::ChooseAccount {
                session_id,
                accounts,
                ..
            } => {
                assert_eq!(accounts.len(), 2);
                self.posta
                    .choose_accounts(&session_id, vec!["a1".into()])
                    .await
                    .unwrap()
                    .remove(0)
            }
            other => panic!("expected account choice, got {other:?}"),
        }
    }

    pub fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[channel].clone()
    }

    pub async fn schedule(
        &self,
        channel: &str,
        text: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Post {
        self.posta
            .create_post(NewPost {
                channel_ids: vec![channel.into()],
                content: text.into(),
                per_channel: [(
                    channel.to_string(),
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
            .unwrap()
            .remove(0)
    }

    pub async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    pub fn advance_secs(&self, s: i64) {
        self.clock.advance(chrono::Duration::seconds(s));
    }
}
