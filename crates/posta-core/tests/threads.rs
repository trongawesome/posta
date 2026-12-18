//! The `threads` provider against a stateful fake of the Threads API on a
//! local wiremock server, with a fake media host, on simulated time. Nothing
//! here talks to Threads.
//!
//! Expected requests come from two sources, named at each assertion:
//! - Meta's Threads pages (checked 2026-12-10), cited by name:
//!   `get-access-tokens` (threads/get-started/get-access-tokens-and-permissions),
//!   `long-lived-tokens`, `posts` (threads/posts), `publishing`
//!   (reference/publishing), `user` (reference/user), `create-replies`,
//!   `troubleshooting`;
//! - Postiz `libraries/nestjs-libraries/src/integrations/social/threads.provider.ts`,
//!   cited as `threads.ts:L`.

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::Duration as D;
use common::platform::{FakeHost, query_of, redirect};
use common::t0;
use posta_core::oauth::{self, RedirectStyle};
use posta_core::providers::http::{Classified, HttpClient};
use posta_core::providers::threads::{Threads, classify, threads_length};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const UID: &str = "26000000000000001";
const BOUNCE: &str = "https://bounce.example/threads/";
const LIFE: i64 = 5_183_944; // Meta's sample `expires_in` (long-lived-tokens)
const WEEK: i64 = 7 * 24 * 3600;
const FORM: &str = "application/x-www-form-urlencoded";

// ------------------------------------------------------------------- fake

#[derive(Debug, Clone)]
struct Rec {
    method: String,
    path: String,
    query: HashMap<String, String>,
    auth: Option<String>,
    content_type: String,
    body: Vec<u8>,
}

impl Rec {
    /// The fields of an `application/x-www-form-urlencoded` body.
    fn form(&self) -> HashMap<String, String> {
        form_urlencoded::parse(&self.body).into_owned().collect()
    }
    /// The fields of a multipart/form-data body.
    fn multipart(&self) -> HashMap<String, String> {
        let boundary = self
            .content_type
            .split("boundary=")
            .nth(1)
            .expect("multipart boundary")
            .to_string();
        let text = String::from_utf8_lossy(&self.body).into_owned();
        let mut out = HashMap::new();
        for part in text.split(&format!("--{boundary}")) {
            let Some((head, value)) = part.split_once("\r\n\r\n") else {
                continue;
            };
            let Some(name) = head
                .split("name=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
            else {
                continue;
            };
            out.insert(name.to_string(), value.trim_end_matches("\r\n").to_string());
        }
        out
    }
    /// The token the request carries: query for GET, form field for POST.
    fn token(&self) -> String {
        if self.method == "GET" {
            self.query.get("access_token").cloned().unwrap_or_default()
        } else {
            self.form().get("access_token").cloned().unwrap_or_default()
        }
    }
}

struct St {
    codes: HashSet<String>,
    token: String,
    generation: u32,
    refresh_ok: bool,
    /// How many status checks answer IN_PROGRESS before FINISHED.
    in_progress: u32,
    checks: HashMap<String, u32>,
    /// (container id, creation form).
    containers: Vec<(String, HashMap<String, String>)>,
    /// container id -> media id.
    published: HashMap<String, String>,
    /// Published media ids, with whether each is a reply.
    media: Vec<(String, bool)>,
    /// container id -> (status, error_message).
    broken: HashMap<String, (String, String)>,
    fail_create: Option<(u16, Value)>,
    fail_publish: Vec<(u16, Value)>,
    graph_rejects: HashSet<String>,
    log: Vec<Rec>,
}

#[derive(Clone)]
struct Fake {
    server: Arc<MockServer>,
    st: Arc<Mutex<St>>,
}

fn err(status: u16, body: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(body)
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// Meta's expired-token answer (code 190), as Postiz's first handleErrors
/// rule expects it (threads.ts:56).
fn expired() -> ResponseTemplate {
    err(
        400,
        json!({"error": {"message": "Error validating access token: Session has expired on Monday", "type": "OAuthException", "code": 190, "error_subcode": 463}}),
    )
}

impl Fake {
    async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let st = Arc::new(Mutex::new(St {
            codes: HashSet::new(),
            token: String::new(),
            generation: 0,
            refresh_ok: true,
            in_progress: 1,
            checks: HashMap::new(),
            containers: Vec::new(),
            published: HashMap::new(),
            media: Vec::new(),
            broken: HashMap::new(),
            fail_create: None,
            fail_publish: Vec::new(),
            graph_rejects: HashSet::new(),
            log: Vec::new(),
        }));
        let s = st.clone();
        Mock::given(wiremock::matchers::any())
            .respond_with(move |req: &Request| handle(&mut s.lock().unwrap(), req))
            .mount(&server)
            .await;
        Self { server, st }
    }

    fn provider(&self) -> Threads {
        Threads::new(HttpClient::new(Arc::new(RecordingSleeper::new())))
            .with_base(&self.server.uri())
            .with_redirect(RedirectStyle::Bounce {
                url: BOUNCE.into(),
                path: "/callback".into(),
            })
    }

    fn log(&self) -> Vec<Rec> {
        self.st.lock().unwrap().log.clone()
    }

    fn clear_log(&self) {
        self.st.lock().unwrap().log.clear();
    }

    fn set(&self, f: impl FnOnce(&mut St)) {
        f(&mut self.st.lock().unwrap());
    }
}

fn handle(s: &mut St, req: &Request) -> ResponseTemplate {
    let rec = Rec {
        method: req.method.to_string(),
        path: req.url.path().to_string(),
        query: req.url.query_pairs().into_owned().collect(),
        auth: req
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(String::from),
        content_type: req
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string(),
        body: req.body.clone(),
    };
    s.log.push(rec.clone());
    let parts: Vec<&str> = rec.path.trim_start_matches('/').split('/').collect();
    let method = rec.method.as_str();

    // ---- tokens
    match (method, rec.path.as_str()) {
        ("POST", "/oauth/access_token") => {
            let f = rec.multipart();
            if !s
                .codes
                .remove(f.get("code").map(String::as_str).unwrap_or(""))
            {
                // get-access-tokens: the documented error shape.
                return err(
                    400,
                    json!({"error_type": "OAuthException", "code": 400, "error_message": "Matching code was not found or was already used"}),
                );
            }
            // get-access-tokens: `user_id` is a JSON number.
            return ok(
                json!({"access_token": "short-1", "token_type": "bearer", "user_id": 26000000000000001u64}),
            );
        }
        ("GET", "/access_token") => {
            if rec.query.get("access_token").map(String::as_str) != Some("short-1") {
                return expired();
            }
            s.generation += 1;
            s.token = format!("long-{}", s.generation);
            return ok(
                json!({"access_token": s.token, "token_type": "bearer", "expires_in": LIFE}),
            );
        }
        ("GET", "/refresh_access_token") => {
            if !s.refresh_ok || rec.query.get("access_token") != Some(&s.token) {
                return expired();
            }
            s.generation += 1;
            s.token = format!("long-{}", s.generation);
            return ok(
                json!({"access_token": s.token, "token_type": "bearer", "expires_in": LIFE}),
            );
        }
        _ => {}
    }

    // ---- graph
    if parts.first() != Some(&"v1.0") {
        return err(404, json!({"error": {"message": "unknown path"}}));
    }
    let token = rec.token();
    if token != s.token || s.graph_rejects.contains(&token) {
        return expired();
    }
    match (method, &parts[1..]) {
        ("GET", ["me"]) => ok(json!({
            "id": UID, "username": "maya.makes", "name": "Maya Makes",
            "threads_profile_picture_url": "https://cdn.example/maya.jpg",
        })),
        ("POST", [u, "threads"]) if *u == UID => {
            if let Some((st, body)) = s.fail_create.take() {
                return err(st, body);
            }
            let id = format!("c{}", s.containers.len() + 1);
            s.containers.push((id.clone(), rec.form()));
            ok(json!({ "id": id }))
        }
        ("POST", [u, "threads_publish"]) if *u == UID => {
            if !s.fail_publish.is_empty() {
                let (st, body) = s.fail_publish.remove(0);
                return err(st, body);
            }
            let creation = rec.form().get("creation_id").cloned().unwrap_or_default();
            if s.published.contains_key(&creation) {
                return err(400, json!({"error": {"message": "already published"}}));
            }
            let reply = s
                .containers
                .iter()
                .any(|(id, f)| *id == creation && f.contains_key("reply_to_id"));
            let m = format!("t{}", s.media.len() + 1);
            s.media.push((m.clone(), reply));
            s.published.insert(creation, m.clone());
            ok(json!({ "id": m }))
        }
        ("GET", [u, edge]) if *u == UID && (*edge == "threads" || *edge == "replies") => {
            let want_reply = *edge == "replies";
            let data: Vec<Value> = s
                .media
                .iter()
                .rev()
                .find(|(_, r)| *r == want_reply)
                .map(|(m, _)| json!({"id": m, "permalink": format!("https://www.threads.com/@maya.makes/post/{m}")}))
                .into_iter()
                .collect();
            ok(json!({ "data": data }))
        }
        ("GET", [id]) => {
            let fields = rec.query.get("fields").cloned().unwrap_or_default();
            if fields == "id,permalink" {
                return ok(
                    json!({"id": id, "permalink": format!("https://www.threads.com/@maya.makes/post/{id}")}),
                );
            }
            if s.published.contains_key(*id) {
                return ok(json!({"id": id, "status": "PUBLISHED"}));
            }
            if let Some((status, msg)) = s.broken.get(*id) {
                return ok(json!({"id": id, "status": status, "error_message": msg}));
            }
            let n = s.checks.entry(id.to_string()).or_default();
            *n += 1;
            let status = if *n <= s.in_progress {
                "IN_PROGRESS"
            } else {
                "FINISHED"
            };
            ok(json!({"id": id, "status": status}))
        }
        _ => err(404, json!({"error": {"message": "unknown path"}})),
    }
}

// -------------------------------------------------------------------- env

struct TEnv {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    host: Arc<FakeHost>,
    dir: tempfile::TempDir,
}

fn open(dir: &std::path::Path, clock: &MockClock, fake: &Fake) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(fake.provider()));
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

fn app() -> Fields {
    let mut f = Fields::new();
    f.insert("client_id".into(), json!("th-app-id"));
    f.insert("client_secret".into(), json!("th-secret"));
    f
}

impl TEnv {
    async fn new() -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let posta = open(dir.path(), &clock, &fake);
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

    /// Plays the browser: Threads issues a code and its redirect reaches the
    /// sign-in page, which forwards to the loopback port in `state`.
    async fn sign_in(&self) -> Result<ConnectOutcome> {
        let start = self.posta.begin_connect("threads", app()).await?;
        let q = query_of(&start.auth_url);
        let code = format!("code-{}", uuid::Uuid::new_v4().simple());
        self.fake.set(|s| {
            s.codes.insert(code.clone());
        });
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        redirect(&q, &[("code", &code), ("state", &q["state"])]).await;
        waiting.await.unwrap()
    }

    async fn connect(&self) -> Channel {
        let ch = match self.sign_in().await.unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("expected a channel, got {other:?}"),
        };
        self.fake.clear_log();
        ch
    }

    fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[channel].clone()
    }

    fn image(&self, name: &str, fmt: image::ImageFormat) -> std::path::PathBuf {
        let p = self.dir.path().join(name);
        image::RgbImage::from_pixel(4, 4, image::Rgb([10, 200, 10]))
            .save_with_format(&p, fmt)
            .unwrap();
        p
    }

    fn mp4(&self, name: &str) -> std::path::PathBuf {
        let p = self.dir.path().join(name);
        let mut b = vec![0u8, 0, 0, 0x18];
        b.extend_from_slice(b"ftypmp42");
        b.extend_from_slice(&[0, 0, 0, 0]);
        b.extend_from_slice(b"mp42isom");
        b.extend_from_slice(&[0u8; 64]);
        std::fs::write(&p, b).unwrap();
        p
    }

    async fn media(&self, path: std::path::PathBuf) -> String {
        self.posta.import_media(path).await.unwrap().id
    }

    async fn jpeg(&self, name: &str) -> String {
        self.media(self.image(name, image::ImageFormat::Jpeg)).await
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

    async fn create(&self, new: NewPost) -> Post {
        self.posta.create_post(new).await.unwrap().remove(0)
    }

    async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    /// One scheduler interval later.
    async fn next(&self) {
        self.clock.advance(D::seconds(20));
        self.posta.tick().await.unwrap();
    }

    fn url_of(&self, i: usize) -> String {
        format!(
            "https://fake.host/{}",
            self.host.uploads.lock().unwrap()[i].0
        )
    }
}

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A container creation: `POST /v1.0/{user-id}/threads` with a form body
/// whose fields are exactly `fields` plus `access_token` (posts,
/// publishing: `curl -d` with `access_token` in the body).
fn assert_create(r: &Rec, token: &str, fields: &[(&str, &str)]) {
    assert_eq!(r.method, "POST", "{r:?}");
    assert_eq!(r.path, format!("/v1.0/{UID}/threads"), "{r:?}");
    assert_eq!(r.content_type, FORM, "{r:?}");
    assert!(r.query.is_empty(), "nothing in the URL: {r:?}");
    assert_eq!(r.auth, None);
    let mut want = map(fields);
    want.insert("access_token".into(), token.into());
    assert_eq!(r.form(), want, "{r:?}");
}

/// troubleshooting: `GET /{threads-container-id}?fields=status,error_message`
/// (Postiz threads.ts:200-204 asks for the same fields).
fn status_check(r: &Rec, id: &str, token: &str) {
    assert_eq!(r.method, "GET", "{r:?}");
    assert_eq!(r.path, format!("/v1.0/{id}"), "{r:?}");
    assert_eq!(
        r.query,
        map(&[("fields", "status,error_message"), ("access_token", token)])
    );
    assert!(r.body.is_empty());
    assert_eq!(r.auth, None);
}

/// posts / publishing: `POST /{threads-user-id}/threads_publish` with
/// `creation_id` (Postiz threads.ts:641-648).
fn publish_call(r: &Rec, creation: &str, token: &str) {
    assert_eq!(r.method, "POST", "{r:?}");
    assert_eq!(r.path, format!("/v1.0/{UID}/threads_publish"), "{r:?}");
    assert_eq!(r.content_type, FORM);
    assert!(r.query.is_empty());
    assert_eq!(
        r.form(),
        map(&[("creation_id", creation), ("access_token", token)])
    );
}

/// Postiz threadPermalink, threads.ts:464-468: `?fields=id,permalink`.
fn permalink_call(r: &Rec, media: &str, token: &str) {
    assert_eq!(r.method, "GET", "{r:?}");
    assert_eq!(r.path, format!("/v1.0/{media}"));
    assert_eq!(
        r.query,
        map(&[("fields", "id,permalink"), ("access_token", token)])
    );
}

fn permalink(m: &str) -> String {
    format!("https://www.threads.com/@maya.makes/post/{m}")
}

// --------------------------------------------------------------- sign-in

#[tokio::test]
async fn sign_in_exchanges_for_a_long_lived_token_and_reads_the_account() {
    let e = TEnv::new().await;
    let start = e.posta.begin_connect("threads", app()).await.unwrap();
    // get-access-tokens: `/oauth/authorize` with client_id, redirect_uri,
    // scope (comma-separated), response_type=code and state; no PKCE
    // (Postiz threads.ts:128-146 sends the same, without response_type).
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/oauth/authorize?", e.fake.server.uri()))
    );
    let q = query_of(&start.auth_url);
    let mut keys: Vec<&str> = q.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "client_id",
            "redirect_uri",
            "response_type",
            "scope",
            "state"
        ]
    );
    assert_eq!(q["client_id"], "th-app-id");
    assert_eq!(q["redirect_uri"], BOUNCE);
    assert_eq!(q["response_type"], "code");
    // threads_manage_replies: create-replies, "Required for creating replies
    // with the reply_to_id parameter".
    assert_eq!(
        q["scope"],
        "threads_basic,threads_content_publish,threads_manage_replies"
    );
    assert!(
        q["state"]
            .rsplit('.')
            .next()
            .unwrap()
            .parse::<u16>()
            .unwrap()
            > 0
    );
    e.posta.cancel_connect(&start.session_id).await.unwrap();

    let ch = match e.sign_in().await.unwrap() {
        ConnectOutcome::Connected { channel, .. } => channel,
        other => panic!("{other:?}"),
    };
    assert_eq!(ch.name, "Maya Makes");
    assert_eq!(ch.username.as_deref(), Some("maya.makes"));

    let log = e.fake.log();
    assert_eq!(log.len(), 3, "{log:#?}");
    // 1. get-access-tokens: `POST https://graph.threads.com/oauth/access_token`
    //    with client_id, client_secret, code, grant_type, redirect_uri as
    //    `curl -F` fields (Postiz threads.ts:153-168 puts them in a GET query).
    let r = &log[0];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("POST", "/oauth/access_token")
    );
    assert!(r.content_type.starts_with("multipart/form-data; boundary="));
    assert!(r.query.is_empty());
    assert_eq!(r.auth, None);
    let f = r.multipart();
    assert_eq!(f.len(), 5, "{f:?}");
    assert_eq!(f["client_id"], "th-app-id");
    assert_eq!(f["client_secret"], "th-secret");
    assert_eq!(f["grant_type"], "authorization_code");
    assert_eq!(f["redirect_uri"], BOUNCE);
    assert!(f["code"].starts_with("code-"));
    // 2. long-lived-tokens: `GET /access_token?grant_type=th_exchange_token
    //    &client_secret&access_token` (Postiz threads.ts:170-177).
    let r = &log[1];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("GET", "/access_token")
    );
    assert!(r.body.is_empty());
    assert_eq!(
        r.query,
        map(&[
            ("grant_type", "th_exchange_token"),
            ("client_secret", "th-secret"),
            ("access_token", "short-1"),
        ])
    );
    // 3. user: `GET /me?fields=...` with the long-lived token (Postiz
    //    threads.ts:253-256 asks for id,username,threads_profile_picture_url).
    let r = &log[2];
    assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", "/v1.0/me"));
    assert_eq!(
        r.query,
        map(&[
            ("fields", "id,username,name,threads_profile_picture_url"),
            ("access_token", "long-1"),
        ])
    );
    assert_eq!(r.auth, None);

    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("long-1"));
    assert_eq!(s["userId"], json!(UID));
    assert_eq!(s["username"], json!("maya.makes"));
    assert_eq!(s["tokenExpiresAt"], json!(t0().timestamp() + LIFE));
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + LIFE - WEEK));
    assert_eq!(s["app"]["client_id"], json!("th-app-id"));
    assert!(!s.contains_key("refreshToken"));
    assert_eq!(
        e.posta
            .get_channel(&ch.id)
            .await
            .unwrap()
            .avatar_url
            .as_deref(),
        Some("https://cdn.example/maya.jpg")
    );

    let info = e.posta.providers().await.remove(0);
    assert_eq!(info.id, "threads");
    assert_eq!(info.name, "Threads");
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert!(!info.needs_media_host, "text posts need no bucket");
    assert_eq!(info.max_length, 500);
    assert_eq!(info.editor, "normal");
    assert_eq!(info.fields[0].label, "Client ID");
    assert_eq!(info.fields[1].label, "Client secret");
    assert_eq!(info.settings_fields[0].key, "made_with_ai");
    assert_eq!(info.oauth.unwrap().redirect_uri, BOUNCE);
}

#[tokio::test]
async fn the_real_provider_uses_postas_sign_in_page() {
    let fake = Fake::start().await;
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(
        Threads::new(HttpClient::default()).with_base(&fake.server.uri()),
    ));
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: Arc::new(MockClock::new(t0())),
            secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    posta
        .set_sign_in_page_url(Some("https://pages.example/oauth/"))
        .await
        .unwrap();
    let o = posta.providers().await.remove(0).oauth.unwrap();
    assert!(o.uses_sign_in_page);
    assert_eq!(o.redirect_uri, "https://pages.example/oauth/");
    let start = posta.begin_connect("threads", app()).await.unwrap();
    assert_eq!(
        query_of(&start.auth_url)["redirect_uri"],
        "https://pages.example/oauth/"
    );
    assert_eq!(oauth::SIGN_IN_PAGE_PATH, "/callback");
}

#[tokio::test]
async fn a_used_code_shows_threads_message() {
    let e = TEnv::new().await;
    let start = e.posta.begin_connect("threads", app()).await.unwrap();
    let q = query_of(&start.auth_url);
    let url = format!("http://127.0.0.1/x?code=never-issued&state={}", q["state"]);
    let err = e
        .posta
        .finish_connect_with_url(&start.session_id, &url)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(
            "Threads refused the sign-in: Matching code was not found or was already used"
        ),
        "{err}"
    );
    assert!(e.posta.channels().await.unwrap().is_empty());
}

// ------------------------------------------------------------- text post

#[tokio::test]
async fn text_post_needs_no_bucket_and_is_polled_then_published() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.posta.set_media_host(None);
    let p = e
        .create(e.new_post(
            &ch.id,
            "<p>Hello <strong>you</strong></p>",
            vec![],
            json!({}),
        ))
        .await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let log = e.fake.log();
    assert_eq!(log.len(), 1);
    // posts: media_type=TEXT with text (Postiz createTextContent,
    // threads.ts:360-382). Text converted by posta-text (normal editor).
    assert_create(
        &log[0],
        "long-1",
        &[("media_type", "TEXT"), ("text", "Hello 𝘆𝗼𝘂")],
    );

    e.next().await; // IN_PROGRESS
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    e.next().await; // FINISHED -> threads_publish
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.release_url.as_deref(), Some(permalink("t1").as_str()));
    let log = e.fake.log();
    assert_eq!(log.len(), 5, "{log:#?}");
    status_check(&log[1], "c1", "long-1");
    status_check(&log[2], "c1", "long-1");
    publish_call(&log[3], "c1", "long-1");
    permalink_call(&log[4], "t1", "long-1");
}

#[tokio::test]
async fn made_with_ai_is_sent_on_the_container() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.create(e.new_post(&ch.id, "ai", vec![], json!({"made_with_ai": true})))
        .await;
    e.posta.tick().await.unwrap();
    // publishing: is_made_with_ai on the container (Postiz threads.ts:365-367).
    assert_create(
        &e.fake.log()[0],
        "long-1",
        &[
            ("media_type", "TEXT"),
            ("text", "ai"),
            ("is_made_with_ai", "true"),
        ],
    );
}

// ---------------------------------------------------------- single media

#[tokio::test]
async fn single_image_with_alt_text() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let m = e.jpeg("a.jpg").await;
    posta_core::db::open(&e.dir.path().join("posta.db"))
        .unwrap()
        .execute("UPDATE media SET alt = 'green square' WHERE id = ?1", [&m])
        .unwrap();
    let p = e
        .create(e.new_post(&ch.id, "pic", vec![m], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    let up = e.host.uploads.lock().unwrap().clone();
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].1, "image/jpeg");
    // posts: media_type=IMAGE, image_url (public), text (Postiz
    // threads.ts:276-290); alt_text from publishing (not sent by Postiz).
    assert_create(
        &e.fake.log()[0],
        "long-1",
        &[
            ("media_type", "IMAGE"),
            ("image_url", &e.url_of(0)),
            ("text", "pic"),
            ("alt_text", "green square"),
        ],
    );
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 4);
    status_check(&log[1], "c1", "long-1");
    publish_call(&log[2], "c1", "long-1");
    permalink_call(&log[3], "t1", "long-1");
    assert_eq!(
        e.host.deletes.lock().unwrap().clone(),
        vec![up[0].0.clone()],
        "hosted copy deleted once published"
    );
}

#[tokio::test]
async fn single_video() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 2);
    let v = e.media(e.mp4("v.mp4")).await;
    let p = e
        .create(e.new_post(&ch.id, "clip", vec![v], json!({"made_with_ai": true})))
        .await;
    e.posta.tick().await.unwrap();
    // posts: media_type=VIDEO with video_url (Postiz threads.ts:276-290).
    assert_create(
        &e.fake.log()[0],
        "long-1",
        &[
            ("media_type", "VIDEO"),
            ("video_url", &e.url_of(0)),
            ("text", "clip"),
            ("is_made_with_ai", "true"),
        ],
    );
    for _ in 0..3 {
        e.next().await;
    }
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 6, "{log:#?}");
    publish_call(&log[4], "c1", "long-1");
}

// --------------------------------------------------------------- carousel

#[tokio::test]
async fn carousel_children_then_parent_then_publish() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.jpeg("a.jpg").await;
    let b = e.media(e.image("b.png", image::ImageFormat::Png)).await;
    let v = e.media(e.mp4("v.mp4")).await;
    let p = e
        .create(e.new_post(
            &ch.id,
            "three",
            vec![a, b, v],
            json!({"made_with_ai": true}),
        ))
        .await;
    e.posta.tick().await.unwrap();
    let up = e.host.uploads.lock().unwrap().clone();
    assert_eq!(
        up.iter().map(|u| u.1.as_str()).collect::<Vec<_>>(),
        ["image/jpeg", "image/png", "video/mp4"],
        "PNG is sent as it is"
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 3);
    // posts: carousel items with is_carousel_item=true; is_made_with_ai only
    // on the parent ("Setting it on a carousel item errors", publishing;
    // Postiz threads.ts:284-286). No text on items: Postiz sends the post
    // text on each item too (threads.ts:498-503).
    assert_create(
        &log[0],
        "long-1",
        &[
            ("media_type", "IMAGE"),
            ("image_url", &e.url_of(0)),
            ("is_carousel_item", "true"),
        ],
    );
    assert_create(
        &log[1],
        "long-1",
        &[
            ("media_type", "IMAGE"),
            ("image_url", &e.url_of(1)),
            ("is_carousel_item", "true"),
        ],
    );
    assert_create(
        &log[2],
        "long-1",
        &[
            ("media_type", "VIDEO"),
            ("video_url", &e.url_of(2)),
            ("is_carousel_item", "true"),
        ],
    );

    // Children finished: the parent (Postiz finalizePost, threads.ts:617-638).
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let log = e.fake.log();
    assert_eq!(log.len(), 7, "{log:#?}");
    status_check(&log[3], "c1", "long-1");
    status_check(&log[4], "c2", "long-1");
    status_check(&log[5], "c3", "long-1");
    assert_create(
        &log[6],
        "long-1",
        &[
            ("media_type", "CAROUSEL"),
            ("children", "c1,c2,c3"),
            ("text", "three"),
            ("is_made_with_ai", "true"),
        ],
    );

    // Parent finished: publish it.
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 10, "{log:#?}");
    status_check(&log[7], "c4", "long-1");
    publish_call(&log[8], "c4", "long-1");
    permalink_call(&log[9], "t1", "long-1");
    assert_eq!(e.host.deletes.lock().unwrap().len(), 3);
}

// ---------------------------------------------------------------- threads

#[tokio::test]
async fn thread_replies_answer_the_previous_post() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let img = e.jpeg("r.jpg").await;
    let mut new = e.new_post(&ch.id, "one", vec![], json!({}));
    new.thread.push(ThreadItem {
        content: "two".into(),
        ..Default::default()
    });
    new.thread.push(ThreadItem {
        content: "three".into(),
        media: vec![img],
        ..Default::default()
    });
    let posts = e.posta.create_post(new).await.unwrap();
    assert_eq!(posts.len(), 3);
    for _ in 0..8 {
        e.next().await;
    }
    for p in &posts {
        let got = e.post(&p.id).await;
        assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    }
    assert_eq!(
        e.post(&posts[2].id).await.release_url.as_deref(),
        Some(permalink("t3").as_str())
    );
    let creates: Vec<Rec> = e
        .fake
        .log()
        .into_iter()
        .filter(|r| r.path.ends_with("/threads") && r.method == "POST")
        .collect();
    assert_eq!(creates.len(), 3);
    assert_create(
        &creates[0],
        "long-1",
        &[("media_type", "TEXT"), ("text", "one")],
    );
    // create-replies: reply_to_id on the container; Postiz comment
    // (threads.ts:748): the previous post of the thread.
    assert_create(
        &creates[1],
        "long-1",
        &[
            ("media_type", "TEXT"),
            ("text", "two"),
            ("reply_to_id", "t1"),
        ],
    );
    assert_create(
        &creates[2],
        "long-1",
        &[
            ("media_type", "IMAGE"),
            ("image_url", &e.url_of(0)),
            ("text", "three"),
            ("reply_to_id", "t2"),
        ],
    );
    let s = e.fake.st.lock().unwrap();
    assert_eq!(s.media.len(), 3, "each published once");
}

#[tokio::test]
async fn a_reply_with_a_carousel_puts_reply_to_id_on_the_parent() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.jpeg("a.jpg").await;
    let b = e.jpeg("b.jpg").await;
    let mut new = e.new_post(&ch.id, "root", vec![], json!({}));
    new.thread.push(ThreadItem {
        content: "pics".into(),
        media: vec![a, b],
        ..Default::default()
    });
    let posts = e.posta.create_post(new).await.unwrap();
    for _ in 0..8 {
        e.next().await;
    }
    let got = e.post(&posts[1].id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let s = e.fake.st.lock().unwrap();
    // Postiz createCarouselContent (threads.ts:331-338): reply_to_id on the
    // carousel container, not on the items.
    assert!(!s.containers[1].1.contains_key("reply_to_id"));
    assert!(!s.containers[2].1.contains_key("reply_to_id"));
    assert_eq!(s.containers[3].1["media_type"], "CAROUSEL");
    assert_eq!(s.containers[3].1["reply_to_id"], "t1");
    assert_eq!(s.containers[3].1["children"], "c2,c3");
}

// ------------------------------------------------------------- validation

#[tokio::test]
async fn validation_rules() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    let msg = |r: Result<Vec<Post>>| r.unwrap_err().to_string();
    // posts: "Text posts are limited to 500 characters"; the core's check.
    assert_eq!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, &"a".repeat(501), vec![], json!({})))
            .await),
        "Threads: Threads posts can be at most 500 characters (this one has 501)"
    );
    assert!(
        e.posta
            .validate_post(&e.new_post(&ch.id, &"a".repeat(500), vec![], json!({})))
            .await
            .is_ok()
    );
    // "Emojis count as their UTF-8 byte length": 496 + one 4-byte emoji.
    let text = format!("{}😀", "a".repeat(497));
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, &text, vec![], json!({})))
            .await)
        .contains("at most 500 characters (this one has 501)")
    );
    // Thread replies are checked too.
    let mut new = e.new_post(&ch.id, "ok", vec![], json!({}));
    new.thread.push(ThreadItem {
        content: "b".repeat(501),
        ..Default::default()
    });
    assert!(msg(e.posta.create_post(new).await).contains("thread replies can be at most 500"));
    // Empty text without media.
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, " ", vec![], json!({})))
            .await)
        .contains("needs text")
    );
    // More than 20 items (posts: "limited to 20").
    let a = e.jpeg("a.jpg").await;
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "x", vec![a.clone(); 21], json!({})))
            .await)
        .contains("at most 20 photos or videos")
    );
    assert!(
        e.posta
            .validate_post(&e.new_post(&ch.id, "x", vec![a.clone(); 20], json!({})))
            .await
            .is_ok()
    );
    // Overview: JPEG and PNG only.
    let gif = e.media(e.image("g.gif", image::ImageFormat::Gif)).await;
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "x", vec![gif], json!({})))
            .await)
        .contains("JPEG and PNG photos")
    );
    // posts: at most 5 links.
    let links = (1..=6)
        .map(|i| format!("https://e{i}.example/"))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, &links, vec![], json!({})))
            .await)
        .contains("at most 5 links")
    );
    let same = "https://e.example/ https://e.example/ https://a.example https://b.example https://c.example https://d.example";
    assert!(
        e.posta
            .validate_post(&e.new_post(&ch.id, same, vec![], json!({})))
            .await
            .is_ok(),
        "a repeated link counts once"
    );
    assert!(e.fake.log().is_empty(), "nothing sent");
}

#[test]
fn length_counts_emoji_as_utf8_bytes() {
    assert_eq!(threads_length("hello"), 5);
    assert_eq!(threads_length("é漢"), 2, "other characters count once");
    assert_eq!(threads_length("😀"), 4);
    assert_eq!(threads_length("❤️"), 6, "U+2764 and U+FE0F, 3 bytes each");
}

#[tokio::test]
async fn media_needs_a_bucket_text_does_not() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    let a = e.jpeg("a.jpg").await;
    e.posta.set_media_host(None);
    let err = e
        .posta
        .create_post(e.new_post(&ch.id, "x", vec![a.clone()], json!({})))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "media_host_required");
    assert!(
        e.posta
            .validate_post(&e.new_post(&ch.id, "text only", vec![], json!({})))
            .await
            .is_ok()
    );

    // Scheduled with a bucket, sent without: the typed error, nothing sent.
    e.posta.set_media_host(Some(e.host.clone()));
    let p = e.create(e.new_post(&ch.id, "x", vec![a], json!({}))).await;
    e.posta.set_media_host(None);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some(
            "Threads fetches media from a web address. Connect a storage bucket in Settings, then try again"
        )
    );
    assert!(e.fake.log().is_empty());
}

// ----------------------------------------------------------------- errors

#[tokio::test]
async fn container_error_fails_with_a_sentence() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    let v = e.media(e.mp4("v.mp4")).await;
    let p = e.create(e.new_post(&ch.id, "x", vec![v], json!({}))).await;
    e.posta.tick().await.unwrap();
    // troubleshooting: status ERROR with an error_message value.
    e.fake.set(|s| {
        s.broken.insert(
            "c1".into(),
            ("ERROR".into(), "FAILED_PROCESSING_VIDEO".into()),
        );
    });
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some(
            "Threads could not process the video. Check its format (MP4 or MOV, H.264 or HEVC) and try again"
        )
    );
    assert_eq!(
        e.host.deletes.lock().unwrap().len(),
        1,
        "hosted copy removed"
    );
    assert!(e.fake.st.lock().unwrap().published.is_empty());
}

#[tokio::test]
async fn expired_container_fails() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    e.fake.set(|s| {
        s.broken
            .insert("c1".into(), ("EXPIRED".into(), String::new()));
    });
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .unwrap()
            .contains("expired before it was published")
    );
}

#[tokio::test]
async fn invalid_link_attachment_is_postiz_text() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            400,
            json!({"error": {"message": "Invalid parameter", "code": 100, "error_subcode": 4279047}}),
        ));
    });
    let p = e
        .create(e.new_post(&ch.id, "https://bad.example", vec![], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some(
            "Threads rejected the link in this post as an invalid link attachment, please check the link and try again"
        )
    );
}

#[tokio::test]
async fn container_not_found_yet_is_retried_at_publish() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.in_progress = 0;
        s.fail_publish = vec![(
            400,
            json!({"error": {"message": "Media Not Found", "code": 24, "error_subcode": 4279009}}),
        )];
    });
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    // Postiz threads.ts:89-95 (`retry`): the HTTP client sent it again.
    publish_call(&log[2], "c1", "long-1");
    publish_call(&log[3], "c1", "long-1");
    assert_eq!(e.fake.st.lock().unwrap().media.len(), 1);
}

#[tokio::test]
async fn unclassified_refusal_shows_metas_message() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            400,
            json!({"error": {"message": "Invalid parameter", "code": 100, "error_user_msg": "The topic tag is not valid."}}),
        ));
    });
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some("Threads refused the request: The topic tag is not valid.")
    );
}

#[test]
fn classification_follows_postiz_handle_errors() {
    use Classified::*;
    let c = |b: &str| classify(b, 400);
    // threads.ts:56-58.
    assert!(matches!(
        c("Error validating access token: Session has expired"),
        Some(RefreshToken(_))
    ));
    // threads.ts:60-66, 68-74, 75-81.
    assert_eq!(
        c("x 2207051 x"),
        Some(BadBody(
            "Error from Meta: We restrict certain activity to protect our community".into()
        ))
    );
    assert_eq!(c("4279013"), Some(BadBody("User restricted".into())));
    assert!(matches!(c("4279047"), Some(BadBody(m)) if m.contains("invalid link attachment")));
    // threads.ts:82-88 (reworded for Posta's bucket).
    assert!(
        matches!(c("The media could not be fetched from this URI"), Some(BadBody(m)) if m.contains("storage bucket"))
    );
    // threads.ts:89-95.
    assert!(matches!(c("4279009"), Some(Retry(_))));
    // threads.ts:96-101.
    assert_eq!(
        c("Param text must be at most 500 characters long."),
        Some(BadBody("Post text exceeds 500 characters limit".into()))
    );
    // posts: the link limit code.
    assert!(
        matches!(c("THREADS_API__LINK_LIMIT_EXCEEDED"), Some(BadBody(m)) if m.contains("5 links"))
    );
    // Defaults left to the HTTP client: 401 (refresh), 429 and 500 (retry).
    assert_eq!(classify("{}", 401), None);
    assert_eq!(classify("{}", 429), None);
    assert_eq!(classify("{}", 500), None);
}

// ---------------------------------------------------------------- refresh

#[tokio::test]
async fn token_is_refreshed_in_its_last_week() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    // Day 52: no refresh yet.
    e.clock.advance(D::days(52));
    let p = e.create(e.new_post(&ch.id, "a", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.fake.log()[0].token(), "long-1");
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);

    // Day 54: inside the last week, refreshed before the call.
    e.fake.clear_log();
    e.clock.advance(D::days(2));
    e.create(e.new_post(&ch.id, "b", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    let log = e.fake.log();
    // long-lived-tokens: `GET /refresh_access_token?grant_type=th_refresh_token
    // &access_token=` (Postiz threads.ts:107-111).
    let r = &log[0];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("GET", "/refresh_access_token")
    );
    assert!(r.body.is_empty());
    assert_eq!(
        r.query,
        map(&[
            ("grant_type", "th_refresh_token"),
            ("access_token", "long-1")
        ])
    );
    assert_create(&log[1], "long-2", &[("media_type", "TEXT"), ("text", "b")]);
    let now = e.clock.now().timestamp();
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("long-2"));
    assert_eq!(s["tokenExpiresAt"], json!(now + LIFE));
    assert_eq!(s["expiresAt"], json!(now + LIFE - WEEK));
    assert_eq!(s["userId"], json!(UID), "account kept");
}

#[tokio::test]
async fn expired_token_answer_refreshes_and_retries() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.graph_rejects.insert("long-1".into());
    });
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let log = e.fake.log();
    assert_eq!(log.len(), 3, "{log:#?}");
    assert_eq!(log[0].token(), "long-1");
    assert_eq!(log[1].path, "/refresh_access_token");
    assert_create(&log[2], "long-2", &[("media_type", "TEXT"), ("text", "x")]);
    assert_eq!(e.secrets(&ch.id)["accessToken"], json!("long-2"));
}

#[tokio::test]
async fn expired_token_while_polling_refreshes_and_continues() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    e.fake.set(|s| {
        s.graph_rejects.insert("long-1".into());
    });
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log[2].path, "/refresh_access_token");
    status_check(&log[3], "c1", "long-2");
    publish_call(&log[4], "c1", "long-2");
}

#[tokio::test]
async fn refused_refresh_disconnects() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.graph_rejects.insert("long-1".into());
        s.refresh_ok = false;
    });
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(
        err.contains("Threads refused to renew the sign-in"),
        "{err}"
    );
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert_eq!(e.fake.log().len(), 2);
}

#[tokio::test]
async fn token_past_sixty_days_is_not_refreshed() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.clock.advance(D::days(61));
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("expired after 60 days"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert!(e.fake.log().is_empty(), "no request sent");
}

// ---------------------------------------------------------------- restart

#[tokio::test]
async fn restart_while_polling_resumes_and_publishes_once() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 2);
    let a = e.jpeg("a.jpg").await;
    let b = e.jpeg("b.jpg").await;
    let p = e
        .create(e.new_post(&ch.id, "two", vec![a, b], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    e.next().await; // c1 IN_PROGRESS
    assert_eq!(e.fake.log().len(), 3);

    // The app quits in the middle of polling and starts again.
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    let posta = open(&dir, &e.clock, &e.fake);
    posta.set_media_host(Some(e.host.clone()));
    assert_eq!(posta.recover_interrupted().await.unwrap(), 0);
    assert_eq!(
        posta.get_post(&p.id).await.unwrap().status,
        PostStatus::Publishing
    );
    // c1 needs two more checks, c2 three, then the parent three.
    for _ in 0..8 {
        e.clock.advance(D::seconds(20));
        posta.tick().await.unwrap();
    }
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.release_url.as_deref(), Some(permalink("t1").as_str()));
    let s = e.fake.st.lock().unwrap();
    assert_eq!(
        s.containers.len(),
        3,
        "two items and one parent, each created once"
    );
    assert_eq!(s.media.len(), 1, "published once");
    assert_eq!(
        s.log
            .iter()
            .filter(|r| r.path.ends_with("threads_publish"))
            .count(),
        1
    );
    assert_eq!(e.host.uploads.lock().unwrap().len(), 2, "uploaded once");
}

#[tokio::test]
async fn container_already_published_after_a_crash_is_not_published_again() {
    let e = TEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let p = e.create(e.new_post(&ch.id, "x", vec![], json!({}))).await;
    e.posta.tick().await.unwrap();
    // A finalize published it, then the app died before recording it.
    e.fake.set(|s| {
        s.media.push(("t1".into(), false));
        s.published.insert("c1".into(), "t1".into());
    });
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    let posta = open(&dir, &e.clock, &e.fake);
    posta.recover_interrupted().await.unwrap();
    e.clock.advance(D::seconds(20));
    posta.tick().await.unwrap();
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.release_url.as_deref(), Some(permalink("t1").as_str()));
    let log = e.fake.log();
    assert_eq!(log.len(), 3, "{log:#?}");
    status_check(&log[1], "c1", "long-1");
    // user: `GET /{threads-user-id}/threads` (Postiz answers with the
    // container id instead, threads.ts:592-597).
    let r = &log[2];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("GET", &*format!("/v1.0/{UID}/threads"))
    );
    assert_eq!(
        r.query,
        map(&[
            ("fields", "id,permalink"),
            ("limit", "1"),
            ("access_token", "long-1")
        ])
    );
    assert!(log.iter().all(|r| !r.path.ends_with("threads_publish")));
}

// ------------------------------------------------ Connect with Posta (broker)

/// A stand-in for Posta's broker (`server/broker`): checks the licence and
/// the placeholder, then answers the two token requests as Threads would.
/// Records every forward it receives.
async fn fake_broker(fake: &Fake, licence: &'static str) -> (MockServer, Arc<Mutex<Vec<Value>>>) {
    let server = MockServer::start().await;
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (st, log) = (fake.st.clone(), seen.clone());
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/broker/forward"))
        .respond_with(move |req: &Request| {
            let f: Value = serde_json::from_slice(&req.body).unwrap();
            log.lock().unwrap().push(f.clone());
            if f["licence"] != licence {
                return err(401, json!({"error": "licence_invalid", "message": "the licence key is not valid"}));
            }
            let url = reqwest::Url::parse(f["url"].as_str().unwrap()).unwrap();
            let body = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                f["body"].as_str().unwrap_or(""),
            )
            .unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let platform = |status: u16, v: Value| {
                ok(json!({"status": status, "contentType": "application/json", "body": v.to_string()}))
            };
            match url.path() {
                "/oauth/access_token" => {
                    assert!(body.contains(posta_core::broker::PLACEHOLDER));
                    let code = body
                        .split("name=\"code\"\r\n\r\n")
                        .nth(1)
                        .and_then(|r| r.split("\r\n").next())
                        .unwrap_or("")
                        .to_string();
                    if !st.lock().unwrap().codes.remove(&code) {
                        return platform(400, json!({"error_message": "Matching code was not found or was already used"}));
                    }
                    platform(200, json!({"access_token": "short-1", "token_type": "bearer", "user_id": 26000000000000001u64}))
                }
                "/access_token" => {
                    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
                    assert_eq!(q["client_secret"], posta_core::broker::PLACEHOLDER);
                    let mut s = st.lock().unwrap();
                    s.generation += 1;
                    s.token = format!("long-{}", s.generation);
                    platform(200, json!({"access_token": s.token, "token_type": "bearer", "expires_in": LIFE}))
                }
                other => panic!("the broker was sent {other}"),
            }
        })
        .mount(&server)
        .await;
    (server, seen)
}

const LICENCE: &str = "posta_abcdefghijklmnopqrstuvwxyz";

/// Posta with the Threads stand-in, its HTTP client pointed at `broker`.
fn open_with_broker(dir: &std::path::Path, fake: &Fake, broker: &MockServer) -> Posta {
    let http = HttpClient::new(Arc::new(RecordingSleeper::new()));
    http.broker().set_url(&format!("{}/broker", broker.uri()));
    let provider = Threads::new(http.clone())
        .with_base(&fake.server.uri())
        .with_redirect(RedirectStyle::Bounce {
            url: BOUNCE.into(),
            path: "/callback".into(),
        });
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(provider));
    registry.set_broker(http.broker().clone());
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(MockClock::new(t0())),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

#[tokio::test]
async fn connect_with_posta_signs_in_through_the_broker_without_the_secret() {
    // SAFETY: only this test reads POSTA_APP_THREADS.
    unsafe { std::env::set_var("POSTA_APP_THREADS", r#"{"client_id":"posta-threads-app"}"#) };
    let fake = Fake::start().await;
    let (broker, seen) = fake_broker(&fake, LICENCE).await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_with_broker(dir.path(), &fake, &broker);

    // No licence yet: Posta says so before opening the browser.
    let e = posta.begin_posta_connect("threads", &[]).await.unwrap_err();
    assert!(e.to_string().contains("needs an active licence"), "{e}");
    assert!(posta.set_licence("not-a-key").is_err());
    let status = posta.set_licence(LICENCE).unwrap();
    assert!(status.saved);
    assert_eq!(status.ends_with.as_deref(), Some("wxyz"));

    let start = posta.begin_posta_connect("threads", &[]).await.unwrap();
    let q = query_of(&start.auth_url);
    assert_eq!(q["client_id"], "posta-threads-app", "Posta's app signs in");
    let code = "code-posta-1".to_string();
    fake.set(|s| {
        s.codes.insert(code.clone());
    });
    let p = posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    redirect(&q, &[("code", &code), ("state", &q["state"])]).await;
    let channel = match waiting.await.unwrap().unwrap() {
        ConnectOutcome::Connected { channel, .. } => channel,
        other => panic!("expected a channel, got {other:?}"),
    };
    assert_eq!(channel.name, "Maya Makes");

    // Both token requests went through the broker with the licence...
    let forwards = seen.lock().unwrap().clone();
    assert_eq!(forwards.len(), 2);
    assert!(forwards.iter().all(|f| f["licence"] == LICENCE));
    // ...and none reached Threads directly; the profile read did.
    let paths: Vec<String> = fake.log().into_iter().map(|r| r.path).collect();
    assert!(
        !paths.iter().any(|p| p.ends_with("access_token")),
        "{paths:?}"
    );
    assert!(paths.contains(&"/v1.0/me".to_string()), "{paths:?}");
    // The channel keeps the placeholder, never a secret.
    let all: HashMap<String, serde_json::Map<String, Value>> =
        serde_json::from_slice(&std::fs::read(dir.path().join("secrets.json")).unwrap()).unwrap();
    assert_eq!(
        all[&channel.id]["app"]["client_secret"],
        posta_core::broker::PLACEHOLDER
    );
    // The person's own app settings for Threads are untouched.
    assert!(!all.contains_key("oauth-app:threads"));
}

#[tokio::test]
async fn a_refused_licence_is_a_sentence_not_a_disconnect() {
    unsafe { std::env::set_var("POSTA_APP_THREADS", r#"{"client_id":"posta-threads-app"}"#) };
    let fake = Fake::start().await;
    let (broker, _) = fake_broker(&fake, "posta_zzzzzzzzzzzzzzzzzzzzzzzzzz").await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_with_broker(dir.path(), &fake, &broker);
    posta.set_licence(LICENCE).unwrap();
    let start = posta.begin_posta_connect("threads", &[]).await.unwrap();
    let q = query_of(&start.auth_url);
    fake.set(|s| {
        s.codes.insert("c".into());
    });
    let p = posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    redirect(&q, &[("code", "c"), ("state", &q["state"])]).await;
    let e = waiting.await.unwrap().unwrap_err();
    assert!(e.to_string().contains("needs an active licence"), "{e}");
}
