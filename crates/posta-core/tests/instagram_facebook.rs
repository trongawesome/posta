//! The `instagram-facebook` provider (Instagram through Facebook Login)
//! against a stateful fake of graph.facebook.com on a local wiremock server,
//! with a fake media host, on simulated time. Nothing here talks to Meta.
//!
//! Expected requests come from Postiz `instagram.provider.ts` (the
//! `instagram` provider, Facebook Login), cited as `instagram.ts:L`, and from
//! Meta's content-publishing page (Instagram API with Facebook Login, checked
//! 2026-12-10). Postiz sends every parameter in the query; Posta sends the
//! token in the query and the rest as a JSON body (see the provider's module
//! docs).

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::Duration as D;
use common::platform::{FakeHost, query_of, redirect};
use common::t0;
use posta_core::providers::facebook::{Facebook, Hosts};
use posta_core::providers::http::{Classified, HttpClient};
use posta_core::providers::instagram_facebook::{
    COMMENT_SCOPE, InstagramFacebook, SCOPES, classify,
};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const IG: &str = "17841400000000077";
const IG2: &str = "17841400000000088";
const BOUNCE: &str = "https://bounce.example/oauth/";
const USER: &str = "user-long";
const PAGE: &str = "page-tok";
const DAYS_59: i64 = 59 * 24 * 3600;

// ------------------------------------------------------------------- fake

#[derive(Debug, Clone)]
struct Rec {
    method: String,
    path: String,
    query: HashMap<String, String>,
    content_type: String,
    body: Vec<u8>,
}

impl Rec {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

struct St {
    codes: HashSet<String>,
    permissions: Vec<&'static str>,
    pages: Vec<Value>,
    /// `debug_token`'s `granular_scopes`; `None` makes it fail.
    debug_scopes: Option<Value>,
    /// Pages readable by id with the list's fields (the `debug_token`
    /// fallback), though `/me/accounts` may not list them.
    by_id: Vec<Value>,
    /// Page id -> answers `access_token` when asked for it.
    page_token: bool,
    in_progress: u32,
    checks: HashMap<String, u32>,
    containers: Vec<(String, Value)>,
    published: HashMap<String, String>,
    media: Vec<String>,
    errored: HashMap<String, String>,
    fail_create: Option<(u16, Value)>,
    fail_publish: Option<(u16, Value)>,
    /// Tokens the graph refuses as invalid.
    rejects: HashSet<String>,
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

fn ok(v: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(v)
}

fn linked_page() -> Value {
    json!({
        "id": "p1", "name": "Maya Studio", "access_token": "listed-page-tok",
        "instagram_business_account": {"id": IG},
        "picture": {"data": {"url": "https://cdn.example/p1.jpg"}},
    })
}

fn unlinked_page() -> Value {
    json!({"id": "p2", "name": "Maya Blog", "access_token": "p2-tok"})
}

impl Fake {
    async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let st = Arc::new(Mutex::new(St {
            codes: HashSet::new(),
            // What /me/permissions reports: everything this provider can
            // ask for, as for the channel connected live on 2026-12-10.
            permissions: SCOPES.iter().copied().chain([COMMENT_SCOPE]).collect(),
            pages: vec![linked_page(), unlinked_page()],
            debug_scopes: None,
            by_id: Vec::new(),
            page_token: true,
            in_progress: 1,
            checks: HashMap::new(),
            containers: Vec::new(),
            published: HashMap::new(),
            media: Vec::new(),
            errored: HashMap::new(),
            fail_create: None,
            fail_publish: None,
            rejects: HashSet::new(),
            log: Vec::new(),
        }));
        let s = st.clone();
        Mock::given(wiremock::matchers::any())
            .respond_with(move |req: &Request| handle(&mut s.lock().unwrap(), req))
            .mount(&server)
            .await;
        Self { server, st }
    }

    fn hosts(&self) -> Hosts {
        Hosts {
            www: self.server.uri(),
            graph: self.server.uri(),
            graph_video: self.server.uri(),
        }
    }

    fn provider(&self) -> InstagramFacebook {
        InstagramFacebook::new(
            HttpClient::new(Arc::new(RecordingSleeper::new())),
            self.hosts(),
            BOUNCE,
        )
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
    if parts.first() != Some(&"v27.0") {
        return err(404, json!({"error": {"message": "unknown path"}}));
    }
    let q = |k: &str| rec.query.get(k).cloned().unwrap_or_default();
    let method = rec.method.as_str();

    // ---- sign-in
    if (method, &parts[1..]) == ("GET", &["oauth", "access_token"][..]) {
        if q("grant_type") == "fb_exchange_token" {
            return if q("fb_exchange_token") == "short-1" {
                ok(json!({"access_token": USER, "token_type": "bearer", "expires_in": 5_183_944}))
            } else {
                err(
                    400,
                    json!({"error": {"message": "Invalid OAuth access token.", "code": 190}}),
                )
            };
        }
        if !s.codes.remove(&q("code")) {
            return err(
                400,
                json!({"error": {"message": "This authorization code has been used.", "type": "OAuthException", "code": 100}}),
            );
        }
        return ok(json!({"access_token": "short-1", "token_type": "bearer", "expires_in": 5000}));
    }

    // ---- graph: the token is in the query
    let token = q("access_token");
    if s.rejects.contains(&token) || (token != USER && token != PAGE) {
        return err(
            400,
            json!({"error": {"message": "Error validating access token: Session has expired on Monday", "type": "OAuthException", "code": 190, "error_subcode": 463}}),
        );
    }
    let fields = q("fields");
    match (method, &parts[1..]) {
        ("GET", ["me", "permissions"]) => {
            let data: Vec<Value> = s
                .permissions
                .iter()
                .map(|p| json!({"permission": p, "status": "granted"}))
                .chain([json!({"permission": "public_profile", "status": "granted"})])
                .collect();
            ok(json!({ "data": data }))
        }
        ("GET", ["me"]) => ok(json!({
            "id": "fb-user-1", "name": "Maya Lind",
            "picture": {"data": {"url": "https://cdn.example/me.jpg"}},
        })),
        ("GET", ["me", "accounts"]) => ok(json!({ "data": s.pages })),
        ("GET", ["debug_token"]) => match &s.debug_scopes {
            Some(g) if q("input_token") == token => ok(json!({"data": {
                "app_id": "meta-app-id", "type": "USER", "is_valid": true,
                "granular_scopes": g,
            }})),
            _ => err(
                400,
                json!({"error": {"message": "(#100) Missing Permission", "code": 100}}),
            ),
        },
        ("GET", [id])
            if fields.contains("instagram_business_account")
                && s.by_id.iter().any(|p| p["id"] == *id) =>
        {
            ok(s.by_id.iter().find(|p| p["id"] == *id).cloned().unwrap())
        }
        ("POST", [ig, "media"]) if *ig == IG => {
            if let Some((st, body)) = s.fail_create.take() {
                return err(st, body);
            }
            let id = format!("c{}", s.containers.len() + 1);
            s.containers.push((id.clone(), rec.json()));
            ok(json!({ "id": id }))
        }
        ("GET", [ig, "media"]) if *ig == IG => {
            let data: Vec<Value> = s
                .media
                .last()
                .map(|m| json!({"id": m, "permalink": format!("https://www.instagram.com/p/{m}/")}))
                .into_iter()
                .collect();
            ok(json!({ "data": data }))
        }
        ("POST", [ig, "media_publish"]) if *ig == IG => {
            if let Some((st, body)) = s.fail_publish.take() {
                return err(st, body);
            }
            let creation = rec.json()["creation_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if s.published.contains_key(&creation) {
                return err(400, json!({"error": {"message": "already published"}}));
            }
            let m = format!("m{}", s.media.len() + 1);
            s.media.push(m.clone());
            s.published.insert(creation, m.clone());
            ok(json!({ "id": m }))
        }
        ("POST", [media, "comments"]) => {
            if !s.media.iter().any(|m| m == media) {
                return err(400, json!({"error": {"message": "no such media"}}));
            }
            ok(json!({"id": format!("cm-{media}")}))
        }
        ("GET", [id]) if *id == IG || *id == IG2 => ok(json!({
            "id": id, "name": "Maya Makes", "username": "maya.makes",
            "profile_picture_url": "https://cdn.example/maya.jpg",
        })),
        ("GET", [id]) if id.starts_with('p') && !id.starts_with("p/") => {
            let mut v = json!({"id": id, "name": "Maya Studio"});
            if s.page_token {
                v["access_token"] = json!(PAGE);
            }
            ok(v)
        }
        ("GET", [id]) => {
            if fields == "permalink" {
                return ok(
                    json!({"permalink": format!("https://www.instagram.com/p/{id}/"), "id": id}),
                );
            }
            if s.published.contains_key(*id) {
                return ok(json!({"status_code": "PUBLISHED", "status": "Published"}));
            }
            if let Some(text) = s.errored.get(*id) {
                return ok(json!({"status_code": "ERROR", "status": text}));
            }
            let n = s.checks.entry(id.to_string()).or_default();
            *n += 1;
            let code = if *n <= s.in_progress {
                "IN_PROGRESS"
            } else {
                "FINISHED"
            };
            ok(json!({"status_code": code, "status": code}))
        }
        _ => err(404, json!({"error": {"message": "unknown path"}})),
    }
}

// -------------------------------------------------------------------- env

struct E {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    host: Arc<FakeHost>,
    dir: tempfile::TempDir,
}

fn open(dir: &std::path::Path, clock: &MockClock, fake: &Fake) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(fake.provider()));
    registry.register(Arc::new(Facebook::new(
        HttpClient::new(Arc::new(RecordingSleeper::new())),
        fake.hosts(),
        BOUNCE,
    )));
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
    f.insert("client_id".into(), json!("meta-app-id"));
    f.insert("client_secret".into(), json!("meta-secret"));
    f
}

impl E {
    async fn new() -> Self {
        Self::with_secrets(None).await
    }

    /// `secrets`: a secrets file to start with.
    async fn with_secrets(secrets: Option<Value>) -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        if let Some(s) = secrets {
            std::fs::write(dir.path().join("secrets.json"), s.to_string()).unwrap();
        }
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

    /// Plays the browser: Facebook issues a code and its redirect reaches
    /// the bounce page, which forwards to the loopback port in `state`.
    async fn sign_in_with(&self, fields: Fields) -> Result<ConnectOutcome> {
        self.sign_in_choosing(fields, &[]).await
    }

    /// `sign_in_with` with sign-in choices (`begin_connect_with`).
    async fn sign_in_choosing(&self, fields: Fields, options: &[&str]) -> Result<ConnectOutcome> {
        let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
        let start = self
            .posta
            .begin_connect_with("instagram-facebook", fields, &options)
            .await?;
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

    async fn sign_in(&self) -> Result<ConnectOutcome> {
        self.sign_in_with(app()).await
    }

    async fn connect(&self) -> Channel {
        let ch = match self.sign_in().await.unwrap() {
            ConnectOutcome::ChooseAccount { session_id, .. } => self
                .posta
                .choose_accounts(&session_id, vec![IG.into()])
                .await
                .unwrap()
                .remove(0),
            other => panic!("expected a choice, got {other:?}"),
        };
        self.fake.clear_log();
        ch
    }

    fn secrets(&self, key: &str) -> serde_json::Map<String, Value> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[key].clone()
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

    async fn jpg(&self, name: &str) -> String {
        self.posta
            .import_media(self.image(name, image::ImageFormat::Jpeg))
            .await
            .unwrap()
            .id
    }

    async fn video(&self, name: &str) -> String {
        self.posta.import_media(self.mp4(name)).await.unwrap().id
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

/// Asserts one Graph request: method, path, the token as `access_token` in
/// the query (and nothing else there but `query`), a JSON body for POSTs.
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
    let mut q: HashMap<String, String> = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    q.insert("access_token".into(), token.into());
    assert_eq!(r.query, q, "{r:?}");
    if method == "POST" {
        assert_eq!(r.content_type, "application/json", "{r:?}");
        assert_eq!(r.json(), body, "{r:?}");
    } else {
        assert!(r.body.is_empty(), "{r:?}");
    }
}

/// Postiz igContainerStatus (instagram.ts:706-714), with the user token
/// (`checkToken = userToken || accessToken`, instagram.ts:958-959).
fn status_check(r: &Rec, id: &str) {
    assert_graph(
        r,
        "GET",
        &format!("/v27.0/{id}"),
        USER,
        &[("fields", "status_code,status")],
        Value::Null,
    );
}

/// Postiz finalizePost media_publish (instagram.ts:1107-1114), Page token.
fn publish_call(r: &Rec, creation: &str) {
    assert_graph(
        r,
        "POST",
        &format!("/v27.0/{IG}/media_publish"),
        PAGE,
        &[],
        json!({ "creation_id": creation }),
    );
}

/// Postiz igPermalink (instagram.ts:787-792), user token.
fn permalink_call(r: &Rec, media: &str) {
    assert_graph(
        r,
        "GET",
        &format!("/v27.0/{media}"),
        USER,
        &[("fields", "permalink")],
        Value::Null,
    );
}

fn media_path() -> String {
    format!("/v27.0/{IG}/media")
}

// --------------------------------------------------------------- sign-in

#[tokio::test]
async fn sign_in_lists_the_linked_instagram_accounts_and_keeps_both_tokens() {
    let e = E::new().await;
    let start = e
        .posta
        .begin_connect("instagram-facebook", app())
        .await
        .unwrap();
    // Postiz generateAuthUrl (instagram.ts:497-514): the Facebook dialog,
    // comma scopes, auth_type=rerequest.
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/v27.0/dialog/oauth?", e.fake.server.uri())),
        "{}",
        start.auth_url
    );
    let q = query_of(&start.auth_url);
    assert_eq!(q["client_id"], "meta-app-id");
    assert_eq!(q["redirect_uri"], BOUNCE);
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["auth_type"], "rerequest");
    // instagram_manage_comments only with the `comments` choice: Meta
    // refuses the whole sign-in ("Invalid Scopes") when the app lacks it.
    assert_eq!(
        q["scope"],
        "instagram_basic,pages_show_list,pages_read_engagement,instagram_content_publish"
    );
    assert!(!q.contains_key("code_challenge"));
    e.posta.cancel_connect(&start.session_id).await.unwrap();

    let (sid, accounts) = match e.sign_in().await.unwrap() {
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts,
            ..
        } => (session_id, accounts),
        other => panic!("{other:?}"),
    };
    // Only the Page with a linked Instagram account (Postiz instagram.ts:635-637).
    assert_eq!(accounts.len(), 1, "{accounts:?}");
    assert_eq!(accounts[0].id, IG);
    assert_eq!(accounts[0].name, "Maya Makes");
    assert_eq!(
        accounts[0].avatar_url.as_deref(),
        Some("https://cdn.example/maya.jpg")
    );

    let log = e.fake.log();
    // The Page list is checked against the token's description too.
    assert_eq!(log.len(), 7, "{log:#?}");
    // 1-2. Code, then long-lived token (instagram.ts:521-543).
    assert_eq!(log[0].path, "/v27.0/oauth/access_token");
    let mut keys: Vec<&str> = log[0].query.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["client_id", "client_secret", "code", "redirect_uri"]);
    assert_eq!(log[0].query["redirect_uri"], BOUNCE);
    assert_eq!(log[0].query["client_secret"], "meta-secret");
    assert_eq!(
        log[1].query,
        HashMap::from([
            ("grant_type".into(), "fb_exchange_token".into()),
            ("client_id".into(), "meta-app-id".into()),
            ("client_secret".into(), "meta-secret".into()),
            ("fb_exchange_token".into(), "short-1".into()),
        ])
    );
    // 3. Permissions (instagram.ts:545-554); 4. the person (556-560).
    assert_graph(
        &log[2],
        "GET",
        "/v27.0/me/permissions",
        USER,
        &[],
        Value::Null,
    );
    assert_graph(
        &log[3],
        "GET",
        "/v27.0/me",
        USER,
        &[("fields", "id,name,picture")],
        Value::Null,
    );
    // 5. Pages (instagram.ts:597-599); 6. the Pages the sign-in covers;
    // 7. the linked account (642-646).
    assert_graph(
        &log[4],
        "GET",
        "/v27.0/me/accounts",
        USER,
        &[
            (
                "fields",
                "id,instagram_business_account,username,name,access_token,picture.type(large)",
            ),
            ("limit", "100"),
        ],
        Value::Null,
    );
    assert_eq!(log[5].path, "/v27.0/debug_token");
    assert_graph(
        &log[6],
        "GET",
        &format!("/v27.0/{IG}"),
        USER,
        &[("fields", "name,profile_picture_url")],
        Value::Null,
    );

    e.fake.clear_log();
    let ch = e
        .posta
        .choose_accounts(&sid, vec![IG.into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(ch.provider, "instagram-facebook");
    assert_eq!(ch.name, "Maya Makes");
    assert_eq!(ch.username.as_deref(), Some("maya.makes"));
    // fetchPageInformation (instagram.ts:661-691): Pages again (and the
    // Pages the sign-in covers), the Page token, the account.
    let log = e.fake.log();
    assert_eq!(log.len(), 4, "{log:#?}");
    assert_eq!(log[0].path, "/v27.0/me/accounts");
    assert_eq!(log[1].path, "/v27.0/debug_token");
    assert_graph(
        &log[2],
        "GET",
        "/v27.0/p1",
        USER,
        &[("fields", "access_token,name,picture.type(large)")],
        Value::Null,
    );
    assert_graph(
        &log[3],
        "GET",
        &format!("/v27.0/{IG}"),
        USER,
        &[("fields", "username,name,profile_picture_url")],
        Value::Null,
    );

    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!(PAGE));
    assert_eq!(s["userAccessToken"], json!(USER));
    assert_eq!(s["pageId"], json!("p1"));
    assert_eq!(s["userId"], json!(IG));
    assert_eq!(s["username"], json!("maya.makes"));
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + DAYS_59));
    assert_eq!(s["app"]["client_id"], json!("meta-app-id"));
    assert!(!s.contains_key("refreshToken"));
    assert!(
        s["permissions"]
            .as_array()
            .unwrap()
            .contains(&json!("instagram_manage_comments"))
    );
    // The app keys are saved for the next sign-in.
    assert_eq!(
        e.secrets("oauth-app:instagram-facebook")["client_id"],
        json!("meta-app-id")
    );
}

#[tokio::test]
async fn sign_in_without_a_posting_permission_is_refused() {
    let e = E::new().await;
    e.fake.set(|s| {
        s.permissions = vec![
            "instagram_basic",
            "pages_show_list",
            "pages_read_engagement",
        ]
    });
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(
        err.contains("Facebook did not grant instagram_content_publish"),
        "{err}"
    );
    assert!(err.contains("Instagram use case"), "{err}");
    assert!(e.posta.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn no_pages_at_all_is_explained() {
    let e = E::new().await;
    // debug_token fails (as /me/businesses did live): the list stays empty.
    e.fake.set(|s| s.pages.clear());
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(err.contains("Facebook shared no Pages with Posta"), "{err}");
    assert!(
        err.contains("linked to a Facebook Page you manage"),
        "{err}"
    );
    assert!(
        err.contains("Settings & privacy > Settings > Business integrations"),
        "{err}"
    );
    let log = e.fake.log();
    assert_eq!(
        log.iter()
            .filter(|r| r.path == "/v27.0/debug_token")
            .count(),
        1,
        "{log:#?}"
    );
}

/// Seen live (2026-12-10): `/me/accounts` returned `{"data":[]}` although
/// the token's `debug_token` `granular_scopes` named the Page under
/// `pages_show_list` and the Instagram account under the instagram_* scopes.
fn live_granular_scopes() -> Value {
    json!([
        {"scope": "pages_show_list", "target_ids": ["p1"]},
        {"scope": "pages_read_engagement", "target_ids": ["p1"]},
        {"scope": "instagram_basic", "target_ids": [IG]},
        {"scope": "instagram_content_publish", "target_ids": [IG]},
        {"scope": "public_profile"},
    ])
}

#[tokio::test]
async fn empty_page_list_falls_back_to_the_pages_the_sign_in_covers() {
    let e = E::new().await;
    e.fake.set(|s| {
        s.pages.clear();
        s.debug_scopes = Some(live_granular_scopes());
        s.by_id = vec![linked_page()];
    });
    let sid = match e.sign_in().await.unwrap() {
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts,
            ..
        } => {
            assert_eq!(accounts.len(), 1, "{accounts:?}");
            assert_eq!(accounts[0].id, IG);
            assert_eq!(accounts[0].name, "Maya Makes");
            session_id
        }
        other => panic!("{other:?}"),
    };
    let log = e.fake.log();
    let paths: Vec<&str> = log.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths[4..],
        [
            "/v27.0/me/accounts",
            "/v27.0/debug_token",
            "/v27.0/p1",
            &format!("/v27.0/{IG}"),
        ],
        "{log:#?}"
    );
    // The user token describes itself.
    assert_graph(
        &log[5],
        "GET",
        "/v27.0/debug_token",
        USER,
        &[("input_token", USER)],
        Value::Null,
    );
    // The Page by id, with the list's fields.
    assert_graph(
        &log[6],
        "GET",
        "/v27.0/p1",
        USER,
        &[(
            "fields",
            "id,instagram_business_account,username,name,access_token,picture.type(large)",
        )],
        Value::Null,
    );

    let ch = e
        .posta
        .choose_accounts(&sid, vec![IG.into()])
        .await
        .unwrap()
        .remove(0);
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!(PAGE));
    assert_eq!(s["pageId"], json!("p1"));
    assert_eq!(s["userId"], json!(IG));
}

#[tokio::test]
async fn debug_token_naming_no_page_keeps_the_plain_message() {
    let e = E::new().await;
    e.fake.set(|s| {
        s.pages.clear();
        // Only the Instagram account, no pages_show_list target.
        s.debug_scopes = Some(json!([
            {"scope": "instagram_basic", "target_ids": [IG]},
            {"scope": "pages_show_list"},
        ]));
        s.by_id = vec![linked_page()];
    });
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(err.contains("Facebook shared no Pages with Posta"), "{err}");
    let log = e.fake.log();
    assert!(!log.iter().any(|r| r.path == "/v27.0/p1"), "{log:#?}");
}

#[tokio::test]
async fn comments_choice_adds_the_comment_permission() {
    let e = E::new().await;
    let info = e
        .posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == "instagram-facebook")
        .unwrap();
    let opts = info.oauth.unwrap().optional_scopes;
    assert_eq!(opts.len(), 2);
    assert_eq!(opts[1].key, "analytics");
    assert_eq!(opts[1].scopes, ["instagram_manage_insights"]);
    assert_eq!(opts[0].key, "comments");
    assert_eq!(opts[0].label, "Comments: post and reply");
    assert_eq!(opts[0].scopes, [COMMENT_SCOPE]);
    assert!(opts[0].hint.contains("instagram_manage_comments"));

    let start = e
        .posta
        .begin_connect_with("instagram-facebook", app(), &["comments".into()])
        .await
        .unwrap();
    assert_eq!(
        query_of(&start.auth_url)["scope"],
        "instagram_basic,pages_show_list,pages_read_engagement,instagram_content_publish,instagram_manage_comments"
    );
    e.posta.cancel_connect(&start.session_id).await.unwrap();

    // Chosen and granted: the channel takes first comments.
    let ch = match e.sign_in_choosing(app(), &["comments"]).await.unwrap() {
        ConnectOutcome::ChooseAccount { session_id, .. } => e
            .posta
            .choose_accounts(&session_id, vec![IG.into()])
            .await
            .unwrap()
            .remove(0),
        other => panic!("{other:?}"),
    };
    assert!(
        e.secrets(&ch.id)["permissions"]
            .as_array()
            .unwrap()
            .contains(&json!(COMMENT_SCOPE))
    );
    // A reconnect starts with comments ticked (granted), not statistics
    // (never granted).
    assert_eq!(e.posta.granted_options(&ch.id).await.unwrap(), ["comments"]);
}

/// The choice's permission was not granted: the channel is connected
/// without it, and the outcome says which choice is off.
#[tokio::test]
async fn choice_not_granted_connects_without_it() {
    let e = E::new().await;
    e.fake.set(|s| s.permissions = SCOPES.to_vec());
    let (session_id, declined) = match e
        .sign_in_choosing(app(), &["comments", "analytics"])
        .await
        .unwrap()
    {
        ConnectOutcome::ChooseAccount {
            session_id,
            declined,
            ..
        } => (session_id, declined),
        other => panic!("{other:?}"),
    };
    let keys: Vec<&str> = declined.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["comments", "analytics"]);
    assert_eq!(declined[1].permissions, ["instagram_manage_insights"]);
    assert_eq!(
        declined[1].message,
        "Connected without “Also read statistics (Analytics)”: instagram_manage_insights was not granted at sign-in. To turn it on later, add instagram_manage_insights to your Meta app, then reconnect the channel in Channels with that choice ticked."
    );
    let ch = e
        .posta
        .choose_accounts(&session_id, vec![IG.into()])
        .await
        .unwrap()
        .remove(0);
    assert!(e.posta.granted_options(&ch.id).await.unwrap().is_empty());
}

/// Channels connected before the choice existed keep the permissions under
/// this provider's own `permissions` key; with the comment permission there
/// they keep taking first comments.
#[tokio::test]
async fn channels_connected_before_the_choice_keep_first_comments() {
    let e = E::new().await;
    let ch = e.connect().await;
    assert!(
        e.secrets(&ch.id)["permissions"]
            .as_array()
            .unwrap()
            .contains(&json!(COMMENT_SCOPE))
    );
    assert!(!e.secrets(&ch.id).contains_key("grantedScopes"));
    let a = e.jpg("a.jpg").await;
    let mut new = e.new_post(&ch.id, "root", vec![a], json!({}));
    new.thread.push(ThreadItem {
        content: "a comment".into(),
        ..Default::default()
    });
    assert_eq!(e.posta.create_post(new).await.unwrap().len(), 2);
}

#[tokio::test]
async fn pages_without_a_linked_instagram_account_are_explained() {
    let e = E::new().await;
    e.fake.set(|s| s.pages = vec![unlinked_page()]);
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(
        err.contains(
            "None of the Facebook Pages shared with Posta (Maya Blog) has an Instagram professional account linked to it"
        ),
        "{err}"
    );
    assert!(err.contains("Business integrations"), "{err}");
}

#[tokio::test]
async fn page_without_a_token_cannot_be_chosen() {
    let e = E::new().await;
    e.fake.set(|s| s.page_token = false);
    let sid = match e.sign_in().await.unwrap() {
        ConnectOutcome::ChooseAccount { session_id, .. } => session_id,
        other => panic!("{other:?}"),
    };
    let err = e
        .posta
        .choose_accounts(&sid, vec![IG.into()])
        .await
        .unwrap_err()
        .to_string();
    // Postiz fetchPageInformation (instagram.ts:672-676).
    assert!(err.contains("no permission to manage this page"), "{err}");
    assert!(e.posta.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn facebook_app_keys_are_offered_and_reused() {
    let e = E::with_secrets(Some(json!({
        "oauth-app:facebook": {"client_id": "fb-app-id", "client_secret": "fb-secret"}
    })))
    .await;
    let st = e.posta.oauth_app("instagram-facebook").await.unwrap();
    assert!(!st.configured);
    assert_eq!(st.shared_from.as_deref(), Some("Facebook Page"));
    assert_eq!(st.fields.get("client_id"), Some(&json!("fb-app-id")));
    assert!(!st.fields.contains_key("client_secret"), "never returned");

    // Empty fields: Facebook's keys are used.
    match e.sign_in_with(Fields::new()).await.unwrap() {
        ConnectOutcome::ChooseAccount { .. } => {}
        other => panic!("{other:?}"),
    }
    let log = e.fake.log();
    assert_eq!(log[0].query["client_id"], "fb-app-id");
    assert_eq!(log[0].query["client_secret"], "fb-secret");
    assert_eq!(
        e.secrets("oauth-app:instagram-facebook")["client_id"],
        json!("fb-app-id")
    );
    // Saved for Instagram now: no longer "shared".
    let st = e.posta.oauth_app("instagram-facebook").await.unwrap();
    assert!(st.configured);
    assert_eq!(st.shared_from, None);
    // Facebook itself shares with nobody.
    assert_eq!(
        e.posta.oauth_app("facebook").await.unwrap().shared_from,
        None
    );
}

#[tokio::test]
async fn without_saved_keys_the_fields_are_required() {
    let e = E::new().await;
    let st = e.posta.oauth_app("instagram-facebook").await.unwrap();
    assert!(!st.configured);
    assert_eq!(st.shared_from, None);
    let err = e
        .posta
        .begin_connect("instagram-facebook", Fields::new())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Enter the client id"), "{err}");
}

// ---------------------------------------------------------------- publish

#[tokio::test]
async fn single_image_is_a_container_polled_then_published() {
    let e = E::new().await;
    let ch = e.connect().await;
    let m = e.jpg("a.jpg").await;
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
    let log = e.fake.log();
    assert_eq!(log.len(), 1);
    // Postiz postPending (instagram.ts:821-907): image_url and caption, Page
    // token (`accessToken`, instagram.ts:806).
    assert_graph(
        &log[0],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"image_url": e.url_of(0), "caption": "Hello 𝘆𝗼𝘂"}),
    );
    e.next().await; // IN_PROGRESS
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    e.next().await; // FINISHED -> publish
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 5, "{log:#?}");
    status_check(&log[1], "c1");
    status_check(&log[2], "c1");
    publish_call(&log[3], "c1");
    permalink_call(&log[4], "m1");
    assert_eq!(e.host.deletes.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn single_video_is_a_reel() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let v = e.video("v.mp4").await;
    let p = e
        .create(e.new_post(&ch.id, "reel", vec![v], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    // instagram.ts:831-841.
    assert_graph(
        &e.fake.log()[0],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"video_url": e.url_of(0), "media_type": "REELS", "caption": "reel"}),
    );
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    let log = e.fake.log();
    assert_eq!(log.len(), 4);
    status_check(&log[1], "c1");
    publish_call(&log[2], "c1");
    permalink_call(&log[3], "m1");
}

#[tokio::test]
async fn carousel_children_then_parent_then_publish() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.jpg("a.jpg").await;
    let b = e
        .posta
        .import_media(e.image("b.png", image::ImageFormat::Png))
        .await
        .unwrap()
        .id;
    let v = e.video("v.mp4").await;
    let p = e
        .create(e.new_post(&ch.id, "three", vec![a, b, v], json!({"post_type": "post"})))
        .await;
    e.posta.tick().await.unwrap();
    let up: Vec<String> = e
        .host
        .uploads
        .lock()
        .unwrap()
        .iter()
        .map(|u| u.1.clone())
        .collect();
    assert_eq!(
        up,
        ["image/jpeg", "image/jpeg", "video/mp4"],
        "PNG converted"
    );
    let log = e.fake.log();
    assert_eq!(log.len(), 3);
    // Children (instagram.ts:823-849).
    assert_graph(
        &log[0],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"image_url": e.url_of(0), "is_carousel_item": true}),
    );
    assert_graph(
        &log[1],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"image_url": e.url_of(1), "is_carousel_item": true}),
    );
    assert_graph(
        &log[2],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"video_url": e.url_of(2), "media_type": "VIDEO", "is_carousel_item": true}),
    );
    // The parent (instagram.ts:1069-1097).
    e.next().await;
    let log = e.fake.log();
    assert_eq!(log.len(), 7, "{log:#?}");
    status_check(&log[3], "c1");
    status_check(&log[4], "c2");
    status_check(&log[5], "c3");
    assert_graph(
        &log[6],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"media_type": "CAROUSEL", "children": "c1,c2,c3", "caption": "three"}),
    );
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 10, "{log:#?}");
    status_check(&log[7], "c4");
    publish_call(&log[8], "c4");
    permalink_call(&log[9], "m1");
}

#[tokio::test]
async fn stories_are_published_one_by_one() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.jpg("a.jpg").await;
    let v = e.video("v.mp4").await;
    let p = e
        .create(e.new_post(&ch.id, "two", vec![a, v], json!({"post_type": "story"})))
        .await;
    e.posta.tick().await.unwrap();
    let log = e.fake.log();
    assert_eq!(log.len(), 2);
    // instagram.ts:842-849: STORIES, no carousel.
    assert_graph(
        &log[0],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"image_url": e.url_of(0), "media_type": "STORIES"}),
    );
    assert_graph(
        &log[1],
        "POST",
        &media_path(),
        PAGE,
        &[],
        json!({"video_url": e.url_of(1), "media_type": "STORIES"}),
    );
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let log = e.fake.log();
    assert_eq!(log.len(), 10, "{log:#?}");
    // instagram.ts:1030-1067.
    status_check(&log[4], "c1");
    publish_call(&log[5], "c1");
    permalink_call(&log[6], "m1");
    status_check(&log[7], "c2");
    publish_call(&log[8], "c2");
    permalink_call(&log[9], "m2");
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m2/")
    );
}

#[tokio::test]
async fn first_comment_goes_on_the_published_post() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 0);
    let a = e.jpg("a.jpg").await;
    let mut new = e.new_post(&ch.id, "root", vec![a], json!({}));
    new.thread.push(ThreadItem {
        content: "#first #comment".into(),
        ..Default::default()
    });
    let posts = e.posta.create_post(new).await.unwrap();
    e.posta.tick().await.unwrap();
    e.next().await;
    e.posta.tick().await.unwrap();
    let reply = e.post(&posts[1].id).await;
    assert_eq!(reply.status, PostStatus::Published, "{:?}", reply.error);
    assert_eq!(
        reply.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    // instagram.ts:1222-1231, Page token.
    assert_graph(
        e.fake.log().last().unwrap(),
        "POST",
        "/v27.0/m1/comments",
        PAGE,
        &[],
        json!({"message": "#first #comment"}),
    );
}

#[tokio::test]
async fn posting_works_without_the_comment_permission_but_comments_are_refused() {
    let e = E::new().await;
    e.fake.set(|s| {
        s.permissions = vec![
            "instagram_basic",
            "pages_show_list",
            "pages_read_engagement",
            "instagram_content_publish",
        ];
        s.in_progress = 0;
    });
    let ch = e.connect().await;
    let a = e.jpg("a.jpg").await;
    let mut new = e.new_post(&ch.id, "root", vec![a.clone()], json!({}));
    new.thread.push(ThreadItem {
        content: "a comment".into(),
        ..Default::default()
    });
    let err = e.posta.create_post(new).await.unwrap_err().to_string();
    assert!(
        err.contains("first comments need the instagram_manage_comments permission"),
        "{err}"
    );
    let p = e
        .create(e.new_post(&ch.id, "plain", vec![a], json!({})))
        .await;
    e.posta.tick().await.unwrap();
    e.next().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn validation_rules_are_instagrams() {
    let e = E::new().await;
    let ch = e.connect().await;
    let msg = |r: Result<Vec<Post>>| r.unwrap_err().to_string();
    assert_eq!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "text", vec![], json!({})))
            .await),
        "Instagram: Instagram posts need at least one photo or video"
    );
    let a = e.jpg("a.jpg").await;
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, "x", vec![a.clone(); 21], json!({})))
            .await)
        .contains("at most 20 photos or videos")
    );
    assert!(
        msg(e
            .posta
            .create_post(e.new_post(&ch.id, &"a".repeat(2201), vec![a.clone()], json!({})))
            .await)
        .contains("at most 2200 characters")
    );
    e.posta.set_media_host(None);
    assert_eq!(
        e.posta
            .create_post(e.new_post(&ch.id, "x", vec![a], json!({})))
            .await
            .unwrap_err()
            .code(),
        "media_host_required"
    );
    assert!(e.fake.log().is_empty(), "nothing sent");
}

// ----------------------------------------------------------------- errors

async fn one_image(e: &E, ch: &str) -> Post {
    let a = e.jpg("x.jpg").await;
    e.create(e.new_post(ch, "x", vec![a], json!({}))).await
}

#[tokio::test]
async fn container_error_fails_with_postiz_text() {
    let e = E::new().await;
    let ch = e.connect().await;
    let p = one_image(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.fake.set(|s| {
        s.errored
            .insert("c1".into(), "Error: 2207026 unsupported".into());
    });
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(got.error.as_deref(), Some("Unsupported video format"));
}

#[tokio::test]
async fn missing_page_access_uses_postiz_text() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.fail_create = Some((
            403,
            json!({"error": {"message": "(#200) Requires pages_read_engagement permission", "code": 200}}),
        ));
    });
    let p = one_image(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    // Postiz instagram.ts:344-350.
    assert_eq!(
        got.error.as_deref(),
        Some(
            "Facebook rejected the post due to missing permissions. Make sure your Facebook account has full content access to the Page linked to this Instagram account, then reconnect the channel"
        )
    );
}

#[tokio::test]
async fn daily_limit_is_a_clear_failure() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.in_progress = 0;
        s.fail_publish = Some((
            400,
            json!({"error": {"message": "Application request limit reached", "code": 9, "error_subcode": 2207042}}),
        ));
    });
    let p = one_image(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.next().await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("100 posts in 24 hours"));
}

#[tokio::test]
async fn invalid_sign_in_disconnects_the_channel() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| {
        s.rejects.insert(PAGE.into());
    });
    let p = one_image(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .unwrap()
            .contains("Facebook sign-in behind this Instagram channel is no longer valid")
    );
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert_eq!(e.fake.log().len(), 1, "no refresh request: there is none");
}

#[tokio::test]
async fn sign_in_past_its_59_days_asks_for_a_reconnect_without_a_request() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.clock.advance(D::days(59));
    let p = one_image(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("about 60 days"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert!(e.fake.log().is_empty(), "no request sent");
}

#[test]
fn classification() {
    use Classified::*;
    let c = |b: &str| classify(b, 400);
    assert!(matches!(
        c(
            "{\"error\":{\"message\":\"Error validating access token: The user has not authorized application\",\"code\":190,\"error_subcode\":458}}"
        ),
        Some(Disconnect(_))
    ));
    assert!(
        matches!(c("(#200) Permissions error"), Some(BadBody(m)) if m.contains("Page linked to this Instagram account"))
    );
    // Everything else as `instagram` (Postiz handleErrors, instagram.ts:126-471).
    assert_eq!(
        c("2207026"),
        Some(BadBody("Unsupported video format".into()))
    );
    assert!(matches!(c("2207052"), Some(Retry(_))));
    assert!(matches!(
        c("The user is not an Instagram Business"),
        Some(Disconnect(_))
    ));
    assert!(matches!(
        classify("An unknown error occurred", 500),
        Some(Unclear(_))
    ));
    assert_eq!(classify("{}", 429), None);
}

// ---------------------------------------------------------------- restart

#[tokio::test]
async fn restart_while_polling_resumes_and_publishes_once() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.in_progress = 2);
    let p = one_image(&e, &ch.id).await;
    e.posta.tick().await.unwrap();
    e.next().await; // IN_PROGRESS
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    let posta = open(&dir, &e.clock, &e.fake);
    posta.set_media_host(Some(e.host.clone()));
    posta.recover_interrupted().await.unwrap();
    for _ in 0..2 {
        e.clock.advance(D::seconds(20));
        posta.tick().await.unwrap();
    }
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(e.fake.st.lock().unwrap().published.len(), 1);
}

// --------------------------------------------------------------- registry

#[tokio::test]
async fn registered_by_default_as_a_method_of_instagram() {
    let reg = ProviderRegistry::with_env(&posta_core::providers::ProviderEnv {
        http: HttpClient::default(),
        mock_enabled: false,
    });
    let p = reg.get("instagram-facebook").expect("registered");
    let info = posta_core::providers::describe(p.as_ref());
    assert_eq!(info.name, "Instagram");
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert!(info.account_selection);
    assert!(info.needs_media_host);
    assert_eq!(info.max_length, 2200);
    assert_eq!(info.editor, "normal");
    assert_eq!(info.shares_app_with.as_deref(), Some("facebook"));
    let m = info.connection_method.unwrap();
    assert_eq!(
        (m.group.as_str(), m.label.as_str(), m.rank),
        ("instagram", "Through Facebook", 1)
    );
    let o = info.oauth.unwrap();
    assert!(o.uses_sign_in_page);
    assert_eq!(o.scopes, SCOPES);
    assert_eq!(info.settings_fields[0].key, "post_type");
    // The other method of the same platform, shown second.
    let ig = posta_core::providers::describe(reg.get("instagram").unwrap().as_ref());
    let m = ig.connection_method.unwrap();
    assert_eq!(
        (m.group.as_str(), m.label.as_str(), m.rank),
        ("instagram", "Through Instagram", 2)
    );
    assert_eq!(ig.shares_app_with, None);
    // Facebook and the rest are platforms of their own.
    let fb = posta_core::providers::describe(reg.get("facebook").unwrap().as_ref());
    assert_eq!(fb.connection_method, None);
}
