//! The `instagram` provider against a stateful fake of Instagram's API on a
//! local wiremock server, with a fake media host, on simulated time. Nothing
//! here talks to Instagram.
//!
//! Expected requests come from two sources, named at each assertion:
//! - Meta's pages (checked 2026-12-10): `instagram-platform/content-publishing`
//!   and `instagram-api-with-instagram-login/business-login`;
//! - Postiz, `libraries/nestjs-libraries/src/integrations/social/`:
//!   `instagram.standalone.provider.ts` (sign-in, refresh) and
//!   `instagram.provider.ts` (publishing, errors), cited as `standalone.ts:L`
//!   and `instagram.ts:L`.

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::Duration as D;
use common::platform::{FakeHost, query_of, redirect};
use common::t0;
use posta_core::providers::http::{Classified, HttpClient};
use posta_core::providers::instagram::{Instagram, classify, to_jpeg};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const IG: &str = "17841400000000001";
const BOUNCE: &str = "https://bounce.example/instagram";
const LIFE: i64 = 5_184_000; // 60 days, Meta's sample answer
const WEEK: i64 = 7 * 24 * 3600;

// ------------------------------------------------------------------- fake

/// One request the fake received.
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
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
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
}

struct St {
    codes: HashSet<String>,
    /// The long-lived token Instagram accepts now.
    token: String,
    generation: u32,
    permissions: String,
    refresh_ok: bool,
    /// How many status checks answer IN_PROGRESS before FINISHED.
    in_progress: u32,
    checks: HashMap<String, u32>,
    /// container id -> creation body.
    containers: Vec<(String, Value)>,
    /// container id -> media id.
    published: HashMap<String, String>,
    media: Vec<String>,
    /// container id -> `status` text of an ERROR.
    errored: HashMap<String, String>,
    /// Next answer of these endpoints, once.
    fail_create: Option<(u16, Value)>,
    fail_publish: Option<(u16, Value)>,
    /// media_publish says "blocked" but publishes anyway.
    publish_blocked_but_live: bool,
    /// Tokens the graph refuses as expired (the refresh still takes them).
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
            permissions:
                "instagram_business_basic,instagram_business_content_publish,instagram_business_manage_comments"
                    .into(),
            refresh_ok: true,
            in_progress: 1,
            checks: HashMap::new(),
            containers: Vec::new(),
            published: HashMap::new(),
            media: Vec::new(),
            errored: HashMap::new(),
            fail_create: None,
            fail_publish: None,
            publish_blocked_but_live: false,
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

    fn provider(&self) -> Instagram {
        Instagram::new(HttpClient::new(Arc::new(RecordingSleeper::new())), BOUNCE)
            .with_base(&self.server.uri())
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

    // ---- sign-in hosts
    match (method, rec.path.as_str()) {
        ("POST", "/oauth/access_token") => {
            let f = rec.multipart();
            if !s
                .codes
                .remove(f.get("code").map(String::as_str).unwrap_or(""))
            {
                return err(
                    400,
                    json!({"error_type": "OAuthException", "code": 400, "error_message": "Matching code was not found or was already used"}),
                );
            }
            return ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "short-1", "user_id": 990, "permissions": s.permissions,
            }));
        }
        ("GET", "/access_token") => {
            if rec.query.get("access_token").map(String::as_str) != Some("short-1") {
                return expired();
            }
            s.generation += 1;
            s.token = format!("long-{}", s.generation);
            return ResponseTemplate::new(200).set_body_json(
                json!({"access_token": s.token, "token_type": "bearer", "expires_in": LIFE}),
            );
        }
        ("GET", "/refresh_access_token") => {
            if !s.refresh_ok || rec.query.get("access_token") != Some(&s.token) {
                return expired();
            }
            s.generation += 1;
            s.token = format!("long-{}", s.generation);
            return ResponseTemplate::new(200).set_body_json(
                json!({"access_token": s.token, "token_type": "bearer", "expires_in": LIFE}),
            );
        }
        _ => {}
    }

    // ---- graph
    if parts.first() != Some(&"v27.0") {
        return err(404, json!({"error": {"message": "unknown path"}}));
    }
    let auth = rec.auth.clone().unwrap_or_default();
    let token = auth.strip_prefix("Bearer ").unwrap_or_default();
    if token != s.token || s.graph_rejects.contains(token) {
        return expired();
    }
    match (method, &parts[1..]) {
        ("GET", ["me"]) => ResponseTemplate::new(200).set_body_json(json!({
            "user_id": IG, "username": "maya.makes", "name": "Maya Makes",
            "profile_picture_url": "https://cdn.example/maya.jpg",
        })),
        ("POST", [ig, "media"]) if *ig == IG => {
            if let Some((st, body)) = s.fail_create.take() {
                return err(st, body);
            }
            let id = format!("c{}", s.containers.len() + 1);
            s.containers.push((id.clone(), rec.json()));
            ResponseTemplate::new(200).set_body_json(json!({ "id": id }))
        }
        ("GET", [ig, "media"]) if *ig == IG => {
            let data: Vec<Value> = s
                .media
                .last()
                .map(|m| json!({"id": m, "permalink": format!("https://www.instagram.com/p/{m}/")}))
                .into_iter()
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({ "data": data }))
        }
        ("POST", [ig, "media_publish"]) if *ig == IG => {
            let creation = rec.json()["creation_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if s.publish_blocked_but_live {
                s.publish_blocked_but_live = false;
                let m = format!("m{}", s.media.len() + 1);
                s.media.push(m.clone());
                s.published.insert(creation, m);
                return err(
                    400,
                    json!({"error": {"message": "Action is blocked", "code": 9, "error_subcode": 2207051}}),
                );
            }
            if let Some((st, body)) = s.fail_publish.take() {
                return err(st, body);
            }
            if s.published.contains_key(&creation) {
                return err(400, json!({"error": {"message": "already published"}}));
            }
            let m = format!("m{}", s.media.len() + 1);
            s.media.push(m.clone());
            s.published.insert(creation, m.clone());
            ResponseTemplate::new(200).set_body_json(json!({ "id": m }))
        }
        ("POST", [media, "comments"]) => {
            if !s.media.iter().any(|m| m == media) {
                return err(400, json!({"error": {"message": "no such media"}}));
            }
            ResponseTemplate::new(200).set_body_json(json!({"id": format!("cm-{media}")}))
        }
        ("GET", [id]) => {
            let fields = rec.query.get("fields").cloned().unwrap_or_default();
            if fields == "permalink" {
                return ResponseTemplate::new(200).set_body_json(
                    json!({"permalink": format!("https://www.instagram.com/p/{id}/"), "id": id}),
                );
            }
            if s.published.contains_key(*id) {
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"status_code": "PUBLISHED", "status": "Published"}));
            }
            if let Some(text) = s.errored.get(*id) {
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"status_code": "ERROR", "status": text}));
            }
            let n = s.checks.entry(id.to_string()).or_default();
            *n += 1;
            let code = if *n <= s.in_progress {
                "IN_PROGRESS"
            } else {
                "FINISHED"
            };
            ResponseTemplate::new(200).set_body_json(json!({"status_code": code, "status": code}))
        }
        _ => err(404, json!({"error": {"message": "unknown path"}})),
    }
}

// -------------------------------------------------------------------- env

struct IEnv {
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
    f.insert("client_id".into(), json!("ig-app-id"));
    f.insert("client_secret".into(), json!("ig-secret"));
    f
}

impl IEnv {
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

    /// Plays the browser: Instagram issues a code and its redirect reaches
    /// the bounce page, which forwards to the loopback port in `state`.
    async fn sign_in(&self) -> Result<ConnectOutcome> {
        let start = self.posta.begin_connect("instagram", app()).await?;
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
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 200, 10, 255]));
        image::DynamicImage::ImageRgba8(img)
            .to_rgb8()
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

    fn uploads(&self) -> Vec<(String, String, usize)> {
        self.host.uploads.lock().unwrap().clone()
    }

    fn url_of(&self, i: usize) -> String {
        format!("https://fake.host/{}", self.uploads()[i].0)
    }
}

fn bearer(t: &str) -> Option<String> {
    Some(format!("Bearer {t}"))
}

/// Asserts one Graph request: method, path, Bearer token, JSON content type
/// for POSTs, the query, and the JSON body.
fn assert_graph(
    r: &Rec,
    method: &str,
    path: &str,
    token: &str,
    query: &[(&str, &str)],
    body: Value,
) {
    assert_eq!(r.method, method, "{r:?}");
    assert_eq!(r.path, path, "{r:?}");
    assert_eq!(r.auth, bearer(token), "{r:?}");
    let q: HashMap<String, String> = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(r.query, q, "{r:?}");
    assert!(
        !r.query.contains_key("access_token"),
        "token never in the URL"
    );
    if method == "POST" {
        assert_eq!(r.content_type, "application/json", "{r:?}");
        assert_eq!(r.json(), body, "{r:?}");
    } else {
        assert!(r.body.is_empty(), "{r:?}");
    }
}

fn status_check(r: &Rec, id: &str, token: &str) {
    // Postiz instagram.ts:706-714 asks for `status_code,status`; Meta's page
    // documents `GET /<IG_CONTAINER_ID>?fields=status_code`.
    assert_graph(
        r,
        "GET",
        &format!("/v27.0/{id}"),
        token,
        &[("fields", "status_code,status")],
        Value::Null,
    );
}

fn publish_call(r: &Rec, creation: &str, token: &str) {
    // Meta: `POST /<IG_ID>/media_publish` with `creation_id`; Postiz
    // instagram.ts:1107-1114.
    assert_graph(
        r,
        "POST",
        &format!("/v27.0/{IG}/media_publish"),
        token,
        &[],
        json!({ "creation_id": creation }),
    );
}

fn permalink_call(r: &Rec, media: &str, token: &str) {
    // Postiz igPermalink, instagram.ts:787-792.
    assert_graph(
        r,
        "GET",
        &format!("/v27.0/{media}"),
        token,
        &[("fields", "permalink")],
        Value::Null,
    );
}

// --------------------------------------------------------------- sign-in

#[tokio::test]
async fn sign_in_exchanges_for_a_long_lived_token_and_reads_the_account() {
    let e = IEnv::new().await;
    let start = e.posta.begin_connect("instagram", app()).await.unwrap();
    // Postiz standalone.ts:128-146: www.instagram.com/oauth/authorize with
    // enable_fb_login=0, comma-separated scopes, no PKCE. Scopes are the two
    // in docs/guides/instagram.md step 7.
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/oauth/authorize?", e.fake.server.uri()))
    );
    let q = query_of(&start.auth_url);
    let port = q["state"].rsplit('.').next().unwrap();
    let mut keys: Vec<&str> = q.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "client_id",
            "enable_fb_login",
            "redirect_uri",
            "response_type",
            "scope",
            "state"
        ]
    );
    assert_eq!(q["client_id"], "ig-app-id");
    assert_eq!(q["redirect_uri"], BOUNCE);
    assert_eq!(start.redirect_uri, BOUNCE);
    assert_eq!(q["response_type"], "code");
    // The comment permission is asked for only with the `comments` choice.
    assert_eq!(
        q["scope"],
        "instagram_business_basic,instagram_business_content_publish"
    );
    assert_eq!(q["enable_fb_login"], "0");
    assert!(port.parse::<u16>().unwrap() > 0);
    e.posta.cancel_connect(&start.session_id).await.unwrap();

    let ch = match e.sign_in().await.unwrap() {
        ConnectOutcome::Connected { channel, .. } => channel,
        other => panic!("{other:?}"),
    };
    assert_eq!(ch.name, "Maya Makes");
    assert_eq!(ch.username.as_deref(), Some("maya.makes"));

    let log = e.fake.log();
    assert_eq!(log.len(), 3, "{log:#?}");
    // 1. Code exchange: Postiz standalone.ts:153-172 (multipart FormData),
    //    Meta step 2 (`curl -F`).
    let r = &log[0];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("POST", "/oauth/access_token")
    );
    assert!(
        r.content_type.starts_with("multipart/form-data; boundary="),
        "{r:?}"
    );
    assert_eq!(r.auth, None);
    assert!(r.query.is_empty());
    let f = r.multipart();
    assert_eq!(f.len(), 5, "{f:?}");
    assert_eq!(f["client_id"], "ig-app-id");
    assert_eq!(f["client_secret"], "ig-secret");
    assert_eq!(f["grant_type"], "authorization_code");
    assert_eq!(f["redirect_uri"], BOUNCE);
    assert!(f["code"].starts_with("code-"));
    // 2. Long-lived token: Meta step 3 (grant_type, client_secret,
    //    access_token); Postiz standalone.ts:184-192 also sends client_id.
    let r = &log[1];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("GET", "/access_token")
    );
    assert_eq!(r.auth, None);
    assert!(r.body.is_empty());
    assert_eq!(
        r.query,
        HashMap::from([
            ("grant_type".to_string(), "ig_exchange_token".to_string()),
            ("client_secret".to_string(), "ig-secret".to_string()),
            ("access_token".to_string(), "short-1".to_string()),
        ])
    );
    // 3. The account: Postiz standalone.ts:221-225 (fields), sent with the
    //    long-lived token as Bearer.
    let r = &log[2];
    assert_eq!(r.method, "GET");
    assert_eq!(r.path, "/v27.0/me");
    assert_eq!(r.auth, bearer("long-1"));
    assert_eq!(
        r.query,
        HashMap::from([(
            "fields".to_string(),
            "user_id,username,name,profile_picture_url".to_string()
        )])
    );

    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("long-1"));
    assert_eq!(s["userId"], json!(IG));
    assert_eq!(s["username"], json!("maya.makes"));
    assert_eq!(s["tokenExpiresAt"], json!(t0().timestamp() + LIFE));
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + LIFE - WEEK));
    assert_eq!(s["app"]["client_id"], json!("ig-app-id"));
    assert!(!s.contains_key("refreshToken"));

    let info = e.posta.providers().await.remove(0);
    assert_eq!(info.id, "instagram");
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert!(info.needs_media_host);
    assert_eq!(info.max_length, 2200);
    assert_eq!(info.editor, "normal");
    assert_eq!(info.fields[0].label, "Client ID");
    assert_eq!(info.fields[1].label, "Client secret");
    let o = info.oauth.unwrap();
    assert_eq!(o.redirect_uri, BOUNCE);
    assert!(!o.any_port);
}

#[tokio::test]
async fn sign_in_without_every_permission_is_refused() {
    let e = IEnv::new().await;
    e.fake
        .set(|s| s.permissions = "instagram_business_basic".into());
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(
        err.contains("Instagram did not grant instagram_business_content_publish"),
        "{err}"
    );
    assert!(e.posta.channels().await.unwrap().is_empty());
    // Stopped before the long-lived exchange.
    assert_eq!(e.fake.log().len(), 1);
}

#[tokio::test]
async fn comments_choice_adds_the_comment_permission() {
    let e = IEnv::new().await;
    let start = e
        .posta
        .begin_connect_with("instagram", app(), &["comments".into()])
        .await
        .unwrap();
    assert_eq!(
        query_of(&start.auth_url)["scope"],
        "instagram_business_basic,instagram_business_content_publish,instagram_business_manage_comments"
    );
    e.posta.cancel_connect(&start.session_id).await.unwrap();
}

#[tokio::test]
async fn first_comment_needs_the_comment_permission() {
    let e = IEnv::new().await;
    e.fake.set(|s| {
        s.permissions = "instagram_business_basic,instagram_business_content_publish".into()
    });
    let ch = e.connect().await;
    assert_eq!(
        e.secrets(&ch.id)["grantedScopes"],
        json!([
            "instagram_business_basic",
            "instagram_business_content_publish"
        ])
    );
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    let mut new = e.new_post(&ch.id, "root", vec![a], json!({}));
    e.posta.validate_post(&new).await.unwrap();
    new.thread.push(ThreadItem {
        content: "first comment".into(),
        ..Default::default()
    });
    let err = e.posta.validate_post(&new).await.unwrap_err().to_string();
    assert!(
        err.contains("connected without permission to comment"),
        "{err}"
    );
}

#[tokio::test]
async fn a_used_code_shows_instagrams_message() {
    let e = IEnv::new().await;
    let start = e.posta.begin_connect("instagram", app()).await.unwrap();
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
            "Instagram refused the sign-in: Matching code was not found or was already used"
        ),
        "{err}"
    );
}

// ---------------------------------------------------------- single image

#[tokio::test]
async fn single_jpeg_is_a_container_polled_then_published() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let m = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    posta_core::db::open(&e.dir.path().join("posta.db"))
        .unwrap()
        .execute("UPDATE media SET alt = 'green square' WHERE id = ?1", [&m])
        .unwrap();
    let p = e
        .create(e.new_post(
            &ch.id,
            "<p>Hello <strong>you</strong></p>",
            vec![m],
            json!({}),
        ))
        .await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let up = e.uploads();
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].1, "image/jpeg");
    assert!(up[0].0.ends_with(".jpg"));
    let log = e.fake.log();
    assert_eq!(log.len(), 1);
    // Meta: `POST /<IG_ID>/media` with image_url (and caption, alt_text);
    // Postiz instagram.ts:823-856 (caption for a single item, alt_text on
    // images). Caption converted by posta-text (normal editor: bold letters).
    assert_graph(
        &log[0],
        "POST",
        &format!("/v27.0/{IG}/media"),
        "long-1",
        &[],
        json!({"image_url": e.url_of(0), "caption": "Hello 𝘆𝗼𝘂", "alt_text": "green square"}),
    );

    e.next().await; // IN_PROGRESS
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    e.next().await; // FINISHED -> media_publish
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 5, "{log:#?}");
    status_check(&log[1], "c1", "long-1");
    status_check(&log[2], "c1", "long-1");
    publish_call(&log[3], "c1", "long-1");
    permalink_call(&log[4], "m1", "long-1");
    // The hosted copy is deleted once published.
    assert_eq!(
        e.host.deletes.lock().unwrap().clone(),
        vec![up[0].0.clone()]
    );
}

#[tokio::test]
async fn png_is_converted_to_jpeg_before_upload() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let m = e.media(e.image("a.png", image::ImageFormat::Png)).await;
    e.create(e.new_post(&ch.id, "png", vec![m], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    let up = e.uploads();
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].1, "image/jpeg", "uploaded as JPEG");
    assert!(up[0].0.ends_with(".jpg"), "{}", up[0].0);
    assert_eq!(e.fake.log()[0].json()["image_url"], json!(e.url_of(0)));
}

#[test]
fn to_jpeg_puts_transparency_on_white() {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let jpeg = to_jpeg(&png).unwrap();
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "a JPEG");
    let back = image::load_from_memory(&jpeg).unwrap().to_rgb8();
    assert!(back.get_pixel(0, 0).0.iter().all(|c| *c > 245));
    assert!(to_jpeg(b"not an image").is_err());
}

// ------------------------------------------------------------ video, reel

#[tokio::test]
async fn single_video_is_a_reel() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let m = e.media(e.mp4("v.mp4")).await;
    let p = e
        .create(e.new_post(&ch.id, "reel", vec![m], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.uploads()[0].1, "video/mp4");
    // Meta: media_type REELS with video_url; Postiz instagram.ts:831-841.
    assert_graph(
        &e.fake.log()[0],
        "POST",
        &format!("/v27.0/{IG}/media"),
        "long-1",
        &[],
        json!({"video_url": e.url_of(0), "media_type": "REELS", "caption": "reel"}),
    );
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    let log = e.fake.log();
    assert_eq!(log.len(), 4);
    status_check(&log[1], "c1", "long-1");
    publish_call(&log[2], "c1", "long-1");
    permalink_call(&log[3], "m1", "long-1");
}

// --------------------------------------------------------------- carousel

#[tokio::test]
async fn carousel_children_then_parent_then_publish() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    let b = e.media(e.image("b.webp", image::ImageFormat::WebP)).await;
    let v = e.media(e.mp4("v.mp4")).await;
    let p = e
        .create(e.new_post(&ch.id, "three", vec![a, b, v], json!({"post_type": "post"})))
        .await;
    e.posta.tick().await.unwrap();
    let up = e.uploads();
    assert_eq!(
        up.iter().map(|u| u.1.as_str()).collect::<Vec<_>>(),
        ["image/jpeg", "image/jpeg", "video/mp4"],
        "WebP converted"
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 3);
    // Children: is_carousel_item, no caption, video as VIDEO (Meta; Postiz
    // instagram.ts:823-849).
    let media = format!("/v27.0/{IG}/media");
    assert_graph(
        &log[0],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"image_url": e.url_of(0), "is_carousel_item": true}),
    );
    assert_graph(
        &log[1],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"image_url": e.url_of(1), "is_carousel_item": true}),
    );
    assert_graph(
        &log[2],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"video_url": e.url_of(2), "media_type": "VIDEO", "is_carousel_item": true}),
    );

    // Children finished: the parent container (Postiz instagram.ts:1069-1097).
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let log = e.fake.log();
    assert_eq!(log.len(), 7, "{log:#?}");
    status_check(&log[3], "c1", "long-1");
    status_check(&log[4], "c2", "long-1");
    status_check(&log[5], "c3", "long-1");
    assert_graph(
        &log[6],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"media_type": "CAROUSEL", "children": "c1,c2,c3", "caption": "three"}),
    );

    // Parent finished: publish it.
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 10, "{log:#?}");
    status_check(&log[7], "c4", "long-1");
    publish_call(&log[8], "c4", "long-1");
    permalink_call(&log[9], "m1", "long-1");
}

// ---------------------------------------------------------------- stories

#[tokio::test]
async fn stories_image_and_video() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    let p = e
        .create(e.new_post(&ch.id, "story", vec![a], json!({"post_type": "story"})))
        .await;
    e.posta.tick().await.unwrap();
    // Meta: media_type STORIES; Postiz instagram.ts:842-849 (the caption is
    // sent for a single item, stories included).
    let media = format!("/v27.0/{IG}/media");
    assert_graph(
        &e.fake.log()[0],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"image_url": e.url_of(0), "media_type": "STORIES", "caption": "story"}),
    );
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);

    // Two items as stories: each published on its own (Postiz
    // instagram.ts:1030-1067), no carousel.
    e.fake.clear_log();
    let img = e.media(e.image("b.jpg", image::ImageFormat::Jpeg)).await;
    let vid = e.media(e.mp4("v.mp4")).await;
    let p = e
        .create(e.new_post(&ch.id, "two", vec![img, vid], json!({"post_type": "story"})))
        .await;
    e.posta.tick().await.unwrap();
    let log = e.fake.log();
    assert_eq!(log.len(), 2);
    assert_graph(
        &log[0],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"image_url": e.url_of(1), "media_type": "STORIES"}),
    );
    assert_graph(
        &log[1],
        "POST",
        &media,
        "long-1",
        &[],
        json!({"video_url": e.url_of(2), "media_type": "STORIES"}),
    );
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 10, "{log:#?}");
    // check_status: both FINISHED; finalize: each checked again, published.
    status_check(&log[2], "c2", "long-1");
    status_check(&log[3], "c3", "long-1");
    status_check(&log[4], "c2", "long-1");
    publish_call(&log[5], "c2", "long-1");
    permalink_call(&log[6], "m2", "long-1");
    status_check(&log[7], "c3", "long-1");
    publish_call(&log[8], "c3", "long-1");
    permalink_call(&log[9], "m3", "long-1");
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m3/")
    );
}

// ---------------------------------------------------------- first comment

#[tokio::test]
async fn first_comment_goes_on_the_published_post() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    let mut new = e.new_post(&ch.id, "root", vec![a], json!({}));
    new.thread.push(ThreadItem {
        content: "#first #comment".into(),
        ..Default::default()
    });
    let posts = e.create_all(new).await;
    e.posta.tick().await.unwrap();
    e.next().await; // root published
    e.posta.tick().await.unwrap(); // reply due now
    let reply = e.post(&posts[1].id).await;
    assert_eq!(reply.status, PostStatus::Published, "{:?}", reply.error);
    assert_eq!(
        reply.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    let log = e.fake.log();
    let last = log.last().unwrap();
    // Postiz instagram.ts:1222-1231: POST /{postId}/comments with message.
    assert_graph(
        last,
        "POST",
        "/v27.0/m1/comments",
        "long-1",
        &[],
        json!({"message": "#first #comment"}),
    );
    assert_eq!(log.len(), 5, "no extra permalink lookup: {log:#?}");
}

impl IEnv {
    async fn create_all(&self, new: NewPost) -> Vec<Post> {
        self.posta.create_post(new).await.unwrap()
    }
}

// ------------------------------------------------------------- validation

#[tokio::test]
async fn validation_rules() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let msg = |r: Result<Vec<Post>>| r.unwrap_err().to_string();
    // Text only (Postiz checkValidity, instagram.ts:77-79).
    assert_eq!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "just text", vec![], json!({})))
            .await),
        "Instagram: Instagram posts need at least one photo or video"
    );
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    // More than 20 items (Meta: 20 children; Postiz instagram.ts:80-82).
    let many = vec![a.clone(); 21];
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "x", many, json!({})))
            .await)
        .contains("at most 20 photos or videos")
    );
    assert!(
        e.posta
            .validate_post(&e.new_post(&ch.id, "x", vec![a.clone(); 20], json!({})))
            .await
            .is_ok()
    );
    // Caption length.
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, &"a".repeat(2201), vec![a.clone()], json!({})))
            .await)
        .contains("at most 2200 characters (this one has 2201)")
    );
    // Unknown post type.
    assert_eq!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "x", vec![a.clone()], json!({"post_type": "reel"})))
            .await),
        "Instagram: Post as has an unknown choice `reel`"
    );
    // A first comment with media.
    let mut new = e.new_post(&ch.id, "x", vec![a.clone()], json!({}));
    new.thread.push(ThreadItem {
        content: "c".into(),
        media: vec![a.clone()],
        ..Default::default()
    });
    assert!(msg(e.posta.create_post(new).await).contains("the first comment can only be text"));
    // Drafts are not checked.
    let mut draft = e.new_post(&ch.id, "draft", vec![], json!({}));
    draft.mode = PostMode::Draft;
    assert!(e.posta.create_post(draft).await.is_ok());
    assert!(e.fake.log().is_empty(), "nothing sent");
}

#[tokio::test]
async fn without_a_bucket_media_host_required() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    e.posta.set_media_host(None);
    let err = e
        .posta
        .create_post(e.new_post(&ch.id, "x", vec![a.clone()], json!({})))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "media_host_required");

    // Scheduled with a bucket, sent without: the provider's typed error.
    e.posta.set_media_host(Some(e.host.clone()));
    let p = e.create(e.new_post(&ch.id, "x", vec![a], json!({}))).await;
    e.posta.set_media_host(None);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some(
            "Instagram fetches media from a web address. Connect a storage bucket in Settings, then try again"
        )
    );
    assert!(e.fake.log().is_empty());
}

// ----------------------------------------------------------------- errors

async fn published_single(e: &IEnv, ch: &str) -> Post {
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    e.create(e.new_post(ch, "x", vec![a], json!({}))).await
}

#[tokio::test]
async fn daily_limit_is_a_clear_failure() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.in_progress = 0;
        s.fail_publish = Some((
            400,
            json!({"error": {"message": "Application request limit reached", "code": 9, "error_subcode": 2207042}}),
        ));
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some(
            "Instagram allows 100 posts in 24 hours through its API, and this account has reached that limit. Try again later"
        )
    );
    assert!(e.fake.st.lock().unwrap().published.is_empty());
}

#[tokio::test]
async fn container_error_fails_with_postiz_text() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.fake.set(|s| {
        s.errored
            .insert("c1".into(), "Error: 2207026 unsupported".into());
    });
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(got.error.as_deref(), Some("Unsupported video format"));
    assert_eq!(
        e.host.deletes.lock().unwrap().len(),
        1,
        "hosted copy removed"
    );
}

#[tokio::test]
async fn media_fetch_failure_is_retried() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            400,
            json!({"error": {"message": "Media download has failed", "code": 9004, "error_subcode": 2207052}}),
        ));
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    // Retry classification: the HTTP client sent it again at once.
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let log = e.fake.log();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].json(), log[1].json());
    assert_eq!(e.fake.st.lock().unwrap().containers.len(), 1);
}

#[tokio::test]
async fn invalidated_session_disconnects() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            400,
            json!({"error": {"message": "The session has been invalidated because the user changed their password", "code": 190, "error_subcode": 460}}),
        ));
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("session has been invalidated"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn unclassified_refusal_shows_metas_message() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            400,
            json!({"error": {"message": "Invalid parameter", "code": 100, "error_user_msg": "The image URL could not be read."}}),
        ));
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some("Instagram refused the request: The image URL could not be read.")
    );
}

#[tokio::test]
async fn blocked_publish_that_went_live_completes() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.in_progress = 0;
        s.publish_blocked_but_live = true;
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 5, "{log:#?}");
    publish_call(&log[2], "c1", "long-1");
    // Postiz igPublishedMediaId (instagram.ts:741-777): status, latest media.
    status_check(&log[3], "c1", "long-1");
    assert_graph(
        &log[4],
        "GET",
        &format!("/v27.0/{IG}/media"),
        "long-1",
        &[("fields", "id,permalink"), ("limit", "1")],
        Value::Null,
    );
}

#[test]
fn classification_follows_postiz_handle_errors() {
    use Classified::*;
    let c = |b: &str| classify(b, 400);
    // Postiz instagram.ts:135-140.
    assert!(matches!(
        classify("An unknown error occurred", 500),
        Some(Unclear(_))
    ));
    assert_eq!(c("x 2207042 x"), Some(BadBody("Instagram allows 100 posts in 24 hours through its API, and this account has reached that limit. Try again later".into())));
    assert_eq!(
        c("2207009"),
        Some(BadBody(
            "Aspect ratio not supported, must be between 4:5 to 1.91:1".into()
        ))
    );
    assert_eq!(
        c("2207001"),
        Some(BadBody(
            "Instagram detected that your post is spam, please try again with different content"
                .into()
        ))
    );
    assert!(matches!(c("2207027"), Some(Retry(_))));
    assert!(matches!(c("2207082"), Some(Retry(_))));
    assert!(matches!(c("REVOKED_ACCESS_TOKEN"), Some(Disconnect(_))));
    assert!(matches!(c("{\"error_subcode\":33}"), Some(Disconnect(_))));
    assert!(matches!(
        c("The user is not an Instagram Business"),
        Some(Disconnect(_))
    ));
    assert!(matches!(
        c("You cannot access the app till you log in to www.instagram.com"),
        Some(Disconnect(_))
    ));
    // Expired session: refresh (Postiz's `190,` rule would say permissions).
    assert!(matches!(
        c("{\"error\":{\"message\":\"Session has expired\",\"code\":190,\"error_subcode\":463}}"),
        Some(RefreshToken(_))
    ));
    assert!(
        matches!(c("{\"code\":190,\"error_subcode\":467}"), Some(BadBody(m)) if m.contains("missing some permissions"))
    );
    assert!(
        matches!(c("(#200) Permissions error"), Some(BadBody(m)) if m.contains("missing permissions"))
    );
    // Defaults left to the HTTP client: 401 (refresh), 429 and 500 (retry).
    assert_eq!(classify("{}", 401), None);
    assert_eq!(classify("{}", 429), None);
    assert_eq!(classify("{}", 500), None);
}

// ---------------------------------------------------------------- refresh

#[tokio::test]
async fn token_is_refreshed_in_its_last_week() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    // Day 52: no refresh yet.
    e.clock.advance(D::days(52));
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.fake.log()[0].auth, bearer("long-1"));
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);

    // Day 54: inside the last week, refreshed before the call.
    e.fake.clear_log();
    e.clock.advance(D::days(2));
    published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let log = e.fake.log();
    // Meta: GET refresh_access_token?grant_type=ig_refresh_token&access_token=;
    // Postiz standalone.ts:99-104.
    let r = &log[0];
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("GET", "/refresh_access_token")
    );
    assert_eq!(r.auth, None);
    assert!(r.body.is_empty());
    assert_eq!(
        r.query,
        HashMap::from([
            ("grant_type".to_string(), "ig_refresh_token".to_string()),
            ("access_token".to_string(), "long-1".to_string()),
        ])
    );
    assert_eq!(log[1].auth, bearer("long-2"), "the new token is used");
    let now = e.clock.now().timestamp();
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("long-2"));
    assert_eq!(s["tokenExpiresAt"], json!(now + LIFE));
    assert_eq!(s["expiresAt"], json!(now + LIFE - WEEK));
    assert_eq!(s["userId"], json!(IG), "account kept");
}

#[tokio::test]
async fn expired_session_answer_refreshes_and_retries() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    // The graph refuses the stored token (code 190, subcode 463) although it
    // can still be refreshed.
    e.fake.set(|s| {
        s.graph_rejects.insert("long-1".into());
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let log = e.fake.log();
    assert_eq!(log.len(), 3, "{log:#?}");
    assert_eq!(log[0].auth, bearer("long-1"));
    assert_eq!(log[1].path, "/refresh_access_token");
    assert_eq!(log[1].query["grant_type"], "ig_refresh_token");
    assert_eq!(log[1].query["access_token"], "long-1");
    // The retry uploads the file again; both copies are deleted with the
    // post's other hosted files.
    assert_eq!(e.uploads().len(), 2);
    assert_graph(
        &log[2],
        "POST",
        &format!("/v27.0/{IG}/media"),
        "long-2",
        &[],
        json!({"image_url": e.url_of(1), "caption": "x"}),
    );
    assert_eq!(e.secrets(&ch.id)["accessToken"], json!("long-2"));
}

#[tokio::test]
async fn refused_refresh_disconnects() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.graph_rejects.insert("long-1".into());
        s.refresh_ok = false;
    });
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(
        err.contains("Instagram refused to renew the sign-in"),
        "{err}"
    );
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert_eq!(e.fake.log().len(), 2);
}

#[tokio::test]
async fn token_past_sixty_days_is_not_refreshed() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.clock.advance(D::days(61));
    let p = published_single(&e, &ch.id).await;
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
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 2);
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.next().await; // IN_PROGRESS
    assert_eq!(e.fake.log().len(), 2);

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

    for _ in 0..2 {
        e.clock.advance(D::seconds(20));
        posta.tick().await.unwrap();
    }
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 6, "{log:#?}");
    status_check(&log[2], "c1", "long-1"); // IN_PROGRESS, after restart
    status_check(&log[3], "c1", "long-1"); // FINISHED
    publish_call(&log[4], "c1", "long-1");
    let s = e.fake.st.lock().unwrap();
    assert_eq!(s.containers.len(), 1, "container created once");
    assert_eq!(s.media.len(), 1, "published once");
}

#[tokio::test]
async fn container_already_published_after_a_crash_is_not_published_again() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let p = published_single(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    // A finalize published it, then the app died before recording it.
    e.fake.set(|s| {
        s.media.push("m1".into());
        s.published.insert("c1".into(), "m1".into());
    });
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    let posta = open(&dir, &e.clock, &e.fake);
    posta.set_media_host(Some(e.host.clone()));
    posta.recover_interrupted().await.unwrap();
    e.clock.advance(D::seconds(20));
    posta.tick().await.unwrap();
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 3, "{log:#?}");
    status_check(&log[1], "c1", "long-1");
    assert_graph(
        &log[2],
        "GET",
        &format!("/v27.0/{IG}/media"),
        "long-1",
        &[("fields", "id,permalink"), ("limit", "1")],
        Value::Null,
    );
    assert!(log.iter().all(|r| !r.path.ends_with("media_publish")));
}

// --------------------------------------- additions 0.15: per-platform extras
//
// Postiz instagram.provider.ts postPending (799-943), finalizePost
// (1073-1084), checkValidity (73-110), stripHandle (693-697); InstagramDto.
// Postiz puts these in the query string; Posta's container calls send a
// JSON body, so the same values go there (`collaborators` and
// `trial_params` as the JSON text Postiz encodes).

#[tokio::test]
async fn single_reel_carries_collaborators_trial_and_ai_label() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let m = e.media(e.mp4("t.mp4")).await;
    let p = e
        .create(e.new_post(
            &ch.id,
            "trial",
            vec![m],
            json!({
                "collaborators": "@ana.b, @@cole",
                "is_trial_reel": true,
                "graduation_strategy": "SS_PERFORMANCE",
                "made_with_ai": true,
            }),
        ))
        .await;
    e.posta.tick().await.unwrap();
    assert_graph(
        &e.fake.log()[0],
        "POST",
        &format!("/v27.0/{IG}/media"),
        "long-1",
        &[],
        json!({
            "video_url": e.url_of(0),
            "media_type": "REELS",
            "collaborators": "[\"ana.b\",\"cole\"]",
            "is_ai_generated": true,
            "trial_params": "{\"graduation_strategy\":\"SS_PERFORMANCE\"}",
            "caption": "trial",
        }),
    );
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn carousel_puts_collaborators_and_ai_label_on_the_parent() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.media(e.image("a.jpg", image::ImageFormat::Jpeg)).await;
    let b = e.media(e.image("b.jpg", image::ImageFormat::Jpeg)).await;
    let p = e
        .create(e.new_post(
            &ch.id,
            "two",
            vec![a, b],
            json!({"collaborators": ["@ana.b"], "made_with_ai": true}),
        ))
        .await;
    e.posta.tick().await.unwrap();
    let media = format!("/v27.0/{IG}/media");
    // Neither goes on a carousel item.
    for (i, r) in e.fake.log()[..2].iter().enumerate() {
        assert_graph(
            r,
            "POST",
            &media,
            "long-1",
            &[],
            json!({"image_url": e.url_of(i), "is_carousel_item": true}),
        );
    }
    e.next().await;
    let log = e.fake.log();
    assert_graph(
        &log[4],
        "POST",
        &media,
        "long-1",
        &[],
        json!({
            "media_type": "CAROUSEL",
            "children": "c1,c2",
            "caption": "two",
            "collaborators": "[\"ana.b\"]",
            "is_ai_generated": true,
        }),
    );
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn story_takes_the_ai_label_but_no_collaborators() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let a = e.media(e.image("s.jpg", image::ImageFormat::Jpeg)).await;
    e.create(e.new_post(
        &ch.id,
        "",
        vec![a],
        json!({"post_type": "story", "collaborators": "ana.b", "made_with_ai": true}),
    ))
    .await;
    e.posta.tick().await.unwrap();
    assert_graph(
        &e.fake.log()[0],
        "POST",
        &format!("/v27.0/{IG}/media"),
        "long-1",
        &[],
        json!({"image_url": e.url_of(0), "media_type": "STORIES", "is_ai_generated": true, "caption": ""}),
    );
}

#[tokio::test]
async fn refused_collaborator_fails_with_postiz_text() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            400,
            json!({"error": {"message": "Invalid parameter", "code": 100, "error_subcode": 2207018}}),
        ))
    });
    let m = e.media(e.image("c.jpg", image::ImageFormat::Jpeg)).await;
    let p = e
        .create(e.new_post(&ch.id, "x", vec![m], json!({"collaborators": "nobody"})))
        .await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .unwrap()
            .contains("collaborators could not be tagged"),
        "Postiz handleErrors 2207018"
    );
}

#[tokio::test]
async fn ai_label_without_permission_says_so() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            403,
            json!({"error": {"message": "(#200) Requires permission", "code": 200}}),
        ))
    });
    let m = e.media(e.image("d.jpg", image::ImageFormat::Jpeg)).await;
    let p = e
        .create(e.new_post(&ch.id, "x", vec![m], json!({"made_with_ai": true})))
        .await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("missing permissions"));
}

#[tokio::test]
async fn trial_reel_and_collaborator_rules() {
    let e = IEnv::new().await;
    let ch = e.connect().await;
    let img = e.media(e.image("r.jpg", image::ImageFormat::Jpeg)).await;
    let v = e.media(e.mp4("r.mp4")).await;
    let cases = [
        // Postiz 83-93.
        (
            json!({"is_trial_reel": true}),
            vec![img.clone()],
            "must be a video",
        ),
        (
            json!({"is_trial_reel": true}),
            vec![v.clone(), img.clone()],
            "only have one video",
        ),
        // Postiz composer: "Collaborators (max 3)".
        (
            json!({"collaborators": "a, b, c, d"}),
            vec![img],
            "at most 3 collaborators",
        ),
    ];
    for (settings, media, want) in cases {
        let new = e.new_post(&ch.id, "x", media, settings);
        let err = e.posta.create_post(new).await.unwrap_err().to_string();
        assert!(err.contains(want), "{err}");
    }
    assert!(e.fake.log().iter().all(|r| !r.path.ends_with("/media")));
}
