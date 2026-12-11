//! The `instagram-unified` provider (Instagram API with Unified login,
//! Facebook Login for Business with a configuration) against a fake of
//! graph.facebook.com on a local wiremock server, with a fake media host, on
//! simulated time. Nothing here talks to Meta. Expected requests come from
//! Meta's Unified login pages (get-started, authentication, permissions;
//! read 2026-12-11).

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::Duration as D;
use common::platform::{FakeHost, query_of, redirect};
use common::t0;
use posta_core::providers::facebook::Hosts;
use posta_core::providers::http::HttpClient;
use posta_core::providers::instagram_unified::InstagramUnified;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const IG: &str = "17841400000000077";
const IG2: &str = "17841400000000088";
const BOUNCE: &str = "https://bounce.example/oauth/";
const SUAT: &str = "system-user-token";

#[derive(Debug, Clone)]
struct Rec {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

struct St {
    codes: HashSet<String>,
    /// What `/me/permissions` answers; `None`: it fails, as it may for a
    /// system user token.
    permissions: Option<Vec<&'static str>>,
    assigned: Vec<Value>,
    in_progress: u32,
    checks: HashMap<String, u32>,
    published: HashMap<String, String>,
    media: Vec<String>,
    containers: Vec<Value>,
    rejects: bool,
    log: Vec<Rec>,
}

#[derive(Clone)]
struct Fake {
    server: Arc<MockServer>,
    st: Arc<Mutex<St>>,
}

fn ok(v: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(v)
}

fn err(status: u16, v: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(v)
}

impl Fake {
    async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let st = Arc::new(Mutex::new(St {
            codes: HashSet::new(),
            permissions: Some(vec![
                "instagram_basic",
                "instagram_content_publish",
                "instagram_manage_comments",
            ]),
            assigned: vec![
                json!({"id": IG, "username": "maya.makes"}),
                json!({"id": IG2, "username": "maya.studio"}),
            ],
            in_progress: 1,
            checks: HashMap::new(),
            published: HashMap::new(),
            media: Vec::new(),
            containers: Vec::new(),
            rejects: false,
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

    fn set(&self, f: impl FnOnce(&mut St)) {
        f(&mut self.st.lock().unwrap());
    }

    fn log(&self) -> Vec<Rec> {
        self.st.lock().unwrap().log.clone()
    }

    fn clear_log(&self) {
        self.st.lock().unwrap().log.clear();
    }
}

fn handle(s: &mut St, req: &Request) -> ResponseTemplate {
    let rec = Rec {
        method: req.method.to_string(),
        path: req.url.path().to_string(),
        query: req.url.query_pairs().into_owned().collect(),
        body: req.body.clone(),
    };
    s.log.push(rec.clone());
    let parts: Vec<&str> = rec.path.trim_start_matches('/').split('/').collect();
    let q = |k: &str| rec.query.get(k).cloned().unwrap_or_default();
    if (rec.method.as_str(), &parts[1..]) == ("GET", &["oauth", "access_token"][..]) {
        if q("client_id") != "meta-app-id" || q("client_secret") != "meta-secret" {
            return err(
                400,
                json!({"error": {"message": "Error validating client secret."}}),
            );
        }
        if !s.codes.remove(&q("code")) {
            return err(
                400,
                json!({"error": {"message": "This authorization code has been used.", "code": 100}}),
            );
        }
        return ok(json!({"access_token": SUAT, "token_type": "bearer"}));
    }
    if s.rejects || q("access_token") != SUAT {
        return err(
            400,
            json!({"error": {"message": "Error validating access token: The session has been invalidated", "code": 190}}),
        );
    }
    let fields = q("fields");
    match (rec.method.as_str(), &parts[1..]) {
        ("GET", ["me", "permissions"]) => match &s.permissions {
            Some(p) => ok(
                json!({"data": p.iter().map(|p| json!({"permission": p, "status": "granted"})).collect::<Vec<_>>()}),
            ),
            None => err(
                400,
                json!({"error": {"message": "(#100) Unsupported for system users", "code": 100}}),
            ),
        },
        ("GET", ["me", "assigned_instagram_accounts"]) => ok(json!({"data": s.assigned})),
        ("POST", [ig, "media"]) if *ig == IG => {
            let id = format!("c{}", s.containers.len() + 1);
            s.containers
                .push(serde_json::from_slice(&rec.body).unwrap_or(Value::Null));
            ok(json!({ "id": id }))
        }
        ("POST", [ig, "media_publish"]) if *ig == IG => {
            let creation = serde_json::from_slice::<Value>(&rec.body).unwrap()["creation_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let m = format!("m{}", s.media.len() + 1);
            s.media.push(m.clone());
            s.published.insert(creation, m.clone());
            ok(json!({ "id": m }))
        }
        ("GET", [id]) if *id == IG || *id == IG2 => ok(json!({
            "id": id, "name": "Maya Makes", "username": if *id == IG { "maya.makes" } else { "maya.studio" },
            "profile_picture_url": "https://cdn.example/maya.jpg",
        })),
        ("GET", [id]) => {
            if fields == "permalink" {
                return ok(json!({"permalink": format!("https://www.instagram.com/p/{id}/")}));
            }
            if s.published.contains_key(*id) {
                return ok(json!({"status_code": "PUBLISHED"}));
            }
            let n = s.checks.entry(id.to_string()).or_default();
            *n += 1;
            ok(json!({"status_code": if *n <= s.in_progress { "IN_PROGRESS" } else { "FINISHED" }}))
        }
        _ => err(404, json!({"error": {"message": "unknown path"}})),
    }
}

struct E {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    host: Arc<FakeHost>,
    dir: tempfile::TempDir,
}

fn app() -> Fields {
    let mut f = Fields::new();
    f.insert("client_id".into(), json!("meta-app-id"));
    f.insert("client_secret".into(), json!("meta-secret"));
    f.insert("config_id".into(), json!("cfg-123"));
    f
}

impl E {
    async fn new() -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(InstagramUnified::new(
            HttpClient::new(Arc::new(RecordingSleeper::new())),
            fake.hosts(),
            BOUNCE,
        )));
        // The other Instagram methods, so the same account connected through
        // one of them is recognised.
        registry.register(Arc::new(
            posta_core::providers::instagram_facebook::InstagramFacebook::new(
                HttpClient::new(Arc::new(RecordingSleeper::new())),
                fake.hosts(),
                BOUNCE,
            ),
        ));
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

    async fn sign_in(&self) -> Result<ConnectOutcome> {
        let start = self.posta.begin_connect("instagram-unified", app()).await?;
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
}

#[tokio::test]
async fn sign_in_uses_the_configuration_and_finds_accounts_without_a_page() {
    let e = E::new().await;
    let start = e
        .posta
        .begin_connect("instagram-unified", app())
        .await
        .unwrap();
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/v27.0/dialog/oauth?", e.fake.server.uri())),
        "{}",
        start.auth_url
    );
    let q = query_of(&start.auth_url);
    assert_eq!(q["client_id"], "meta-app-id");
    assert_eq!(q["config_id"], "cfg-123");
    assert_eq!(q["redirect_uri"], BOUNCE);
    assert_eq!(q["response_type"], "code");
    // The configuration holds the permissions: no scope, no rerequest.
    assert!(!q.contains_key("scope"), "{q:?}");
    assert!(!q.contains_key("auth_type"), "{q:?}");
    e.posta.cancel_connect(&start.session_id).await.unwrap();

    let (sid, accounts) = match e.sign_in().await.unwrap() {
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts,
            ..
        } => (session_id, accounts),
        other => panic!("{other:?}"),
    };
    assert_eq!(accounts.len(), 2, "{accounts:?}");
    assert_eq!(accounts[0].id, IG);
    assert_eq!(accounts[0].username.as_deref(), Some("maya.makes"));

    let log = e.fake.log();
    // One code exchange (no long-lived exchange), with the Meta app keys.
    assert_eq!(log[0].path, "/v27.0/oauth/access_token");
    let mut keys: Vec<&str> = log[0].query.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["client_id", "client_secret", "code", "redirect_uri"]);
    assert!(
        !log.iter().any(|r| r.query.contains_key("grant_type")),
        "{log:#?}"
    );
    // Accounts come from the business assignment, never from Pages.
    assert!(
        log.iter()
            .any(|r| r.path == "/v27.0/me/assigned_instagram_accounts")
    );
    assert!(
        !log.iter().any(|r| r.path == "/v27.0/me/accounts"),
        "{log:#?}"
    );

    let ch = e
        .posta
        .choose_accounts(&sid, vec![IG.into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(ch.provider, "instagram-unified");
    assert_eq!(ch.username.as_deref(), Some("maya.makes"));
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!(SUAT));
    assert_eq!(s["userId"], json!(IG));
    // No expiry Meta didn't give, no refresh token.
    assert!(!s.contains_key("expiresAt"));
    assert!(!s.contains_key("refreshToken"));
    assert_eq!(s["app"]["config_id"], json!("cfg-123"));
}

#[tokio::test]
async fn a_system_token_without_a_permission_list_still_connects() {
    let e = E::new().await;
    e.fake.set(|s| s.permissions = None);
    let ch = e.connect().await;
    assert!(!e.secrets(&ch.id).contains_key("permissions"));
}

#[tokio::test]
async fn missing_posting_permission_is_explained() {
    let e = E::new().await;
    e.fake
        .set(|s| s.permissions = Some(vec!["instagram_basic"]));
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(
        err.contains("instagram_content_publish") && err.contains("configuration"),
        "{err}"
    );
}

#[tokio::test]
async fn no_assigned_account_is_explained() {
    let e = E::new().await;
    e.fake.set(|s| s.assigned.clear());
    let err = e.sign_in().await.unwrap_err().to_string();
    assert!(err.contains("no Instagram account"), "{err}");
}

#[tokio::test]
async fn an_image_is_published_with_the_business_token() {
    let e = E::new().await;
    let ch = e.connect().await;
    let path = e.dir.path().join("a.jpg");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        4,
        4,
        image::Rgba([10, 200, 10, 255]),
    ))
    .to_rgb8()
    .save_with_format(&path, image::ImageFormat::Jpeg)
    .unwrap();
    let m = e.posta.import_media(&path).await.unwrap().id;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hello".into(),
            media: vec![m],
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    e.posta.tick().await.unwrap();
    for _ in 0..3 {
        e.clock.advance(D::seconds(20));
        e.posta.tick().await.unwrap();
    }
    let got = e.posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    let log = e.fake.log();
    assert!(
        log.iter()
            .all(|r| r.query.get("access_token").map(String::as_str) == Some(SUAT)),
        "{log:#?}"
    );
    assert_eq!(log[0].path, format!("/v27.0/{IG}/media"));
    assert_eq!(e.host.uploads.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_ended_business_sign_in_asks_for_a_reconnect() {
    let e = E::new().await;
    let ch = e.connect().await;
    e.fake.set(|s| s.rejects = true);
    let path = e.dir.path().join("b.jpg");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        4,
        4,
        image::Rgba([1, 2, 3, 255]),
    ))
    .to_rgb8()
    .save_with_format(&path, image::ImageFormat::Jpeg)
    .unwrap();
    let m = e.posta.import_media(&path).await.unwrap().id;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hi".into(),
            media: vec![m],
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    e.posta.tick().await.unwrap();
    let got = e.posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Failed, "{got:?}");
    let ch = e
        .posta
        .channels()
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == ch.id)
        .unwrap();
    assert!(ch.needs_reconnect, "{ch:?}");
}

#[test]
fn listed_as_a_third_way_to_connect_instagram() {
    let p = InstagramUnified::new(
        HttpClient::new(Arc::new(RecordingSleeper::new())),
        Hosts::default(),
        BOUNCE,
    );
    let m = posta_core::providers::Provider::connection_method(&p).unwrap();
    assert_eq!(m.group, "instagram");
    assert_eq!(m.rank, 3);
    let info = posta_core::providers::Provider::info(&p);
    assert!(
        info.fields
            .iter()
            .any(|f| f.key == "config_id" && f.required)
    );
}

#[tokio::test]
async fn the_same_account_through_another_method_stays_one_channel() {
    let e = E::new().await;
    // Connected through Facebook earlier, with a post.
    {
        let c = posta_core::db::open(&e.dir.path().join("posta.db")).unwrap();
        c.execute(
            "INSERT INTO channels (id, provider, external_id, name, username, created_at) \
             VALUES ('old', 'instagram-facebook', ?1, 'Maya Makes', 'maya.makes', '2026-01-01T00:00:00Z')",
            [IG],
        )
        .unwrap();
    }
    let draft = e
        .posta
        .create_post(NewPost {
            channel_ids: vec!["old".into()],
            content: "kept".into(),
            mode: PostMode::Draft,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);

    let ch = e.connect().await;
    // The existing channel, switched to Unified login, with its post.
    assert_eq!(ch.id, "old");
    assert_eq!(ch.provider, "instagram-unified");
    let all = e.posta.channels().await.unwrap();
    assert_eq!(
        all.iter().filter(|c| c.name == "Maya Makes").count(),
        1,
        "{all:?}"
    );
    assert_eq!(e.posta.get_post(&draft.id).await.unwrap().channel_id, "old");
    assert_eq!(e.secrets("old")["accessToken"], json!(SUAT));

    // A different account still makes its own channel.
    let other = match e.sign_in().await.unwrap() {
        ConnectOutcome::ChooseAccount { session_id, .. } => e
            .posta
            .choose_accounts(&session_id, vec![IG2.into()])
            .await
            .unwrap()
            .remove(0),
        other => panic!("{other:?}"),
    };
    assert_ne!(other.id, "old");
}
