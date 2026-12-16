//! The `linkedin` provider against a fake LinkedIn on a local wiremock
//! server, driven through `Posta` on simulated time. Nothing here talks to
//! LinkedIn. Every request the provider sends is checked for method, path,
//! the important headers and the body.
//!
//! Where an expected request comes from Postiz, the comment names
//! `linkedin.provider.ts` (reference/postiz-app/libraries/nestjs-libraries/
//! src/integrations/social/linkedin.provider.ts) and its lines.

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use chrono::Duration as D;
use common::platform::{query_of, redirect};
use common::t0;
use posta_core::oauth::RedirectStyle;
use posta_core::providers::http::HttpClient;
use posta_core::providers::linkedin::{self, Linkedin};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const BOUNCE: &str = "https://bounce.example/linkedin";
const PERSON: &str = "abc123";
const SIXTY_DAYS: i64 = 5_184_000;

// ------------------------------------------------------------ fake LinkedIn

struct St {
    access: String,
    generation: u32,
    /// Issue refresh tokens (LinkedIn does so only for selected partners).
    with_refresh: bool,
    refresh: String,
    refresh_ok: bool,
    scope: String,
    posts: u32,
    /// Answers for `POST /rest/posts`, used before the default 201.
    post_answers: VecDeque<ResponseTemplate>,
    /// Answers for `POST .../comments`, used before the default 201.
    comment_answers: VecDeque<ResponseTemplate>,
    /// Bodies for `GET /rest/videos/{urn}`; the last one repeats.
    video_status: VecDeque<Value>,
    images: u32,
}

struct Li {
    server: MockServer,
    st: Arc<Mutex<St>>,
}

fn bearer(r: &Request) -> String {
    hdr(r, "authorization")
        .strip_prefix("Bearer ")
        .unwrap_or_default()
        .to_string()
}

fn hdr(r: &Request, k: &str) -> String {
    r.headers
        .get(k)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn form(r: &Request) -> std::collections::HashMap<String, String> {
    form_urlencoded::parse(&r.body).into_owned().collect()
}

fn body(r: &Request) -> Value {
    serde_json::from_slice(&r.body).unwrap()
}

fn unauthorized() -> ResponseTemplate {
    ResponseTemplate::new(401)
        .set_body_json(json!({"status": 401, "serviceErrorCode": 65601, "code": "REVOKED_ACCESS_TOKEN", "message": "The token used in the request has been revoked by the user"}))
}

impl Li {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let uri = server.uri();
        let st = Arc::new(Mutex::new(St {
            access: String::new(),
            generation: 0,
            with_refresh: false,
            refresh: String::new(),
            refresh_ok: true,
            scope: "openid,profile,w_member_social".into(),
            posts: 0,
            post_answers: VecDeque::new(),
            comment_answers: VecDeque::new(),
            video_status: VecDeque::new(),
            images: 0,
        }));

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/oauth/v2/accessToken"))
            .respond_with(move |r: &Request| {
                let f = form(r);
                let mut s = s.lock().unwrap();
                match f.get("grant_type").map(String::as_str) {
                    Some("authorization_code") if f.get("code").map(String::as_str) == Some("good-code") => {}
                    Some("refresh_token") if s.refresh_ok && f.get("refresh_token") == Some(&s.refresh) => {}
                    _ => {
                        return ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant", "error_description": "authorization code expired"}));
                    }
                }
                s.generation += 1;
                s.access = format!("tok-{}", s.generation);
                let mut v = json!({"access_token": s.access, "expires_in": SIXTY_DAYS, "scope": s.scope});
                if s.with_refresh {
                    s.refresh = format!("ref-{}", s.generation);
                    v["refresh_token"] = json!(s.refresh);
                    v["refresh_token_expires_in"] = json!(31_536_000);
                }
                ResponseTemplate::new(200).set_body_json(v)
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v2/userinfo"))
            .respond_with(move |r: &Request| {
                if bearer(r) != s.lock().unwrap().access {
                    return unauthorized();
                }
                ResponseTemplate::new(200).set_body_json(json!({
                    "sub": PERSON, "name": "Ada Lovelace", "given_name": "Ada",
                    "family_name": "Lovelace", "picture": "https://media.example/ada.jpg", "locale": "en-US"
                }))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/rest/posts"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if bearer(r) != s.access {
                    return unauthorized();
                }
                if let Some(a) = s.post_answers.pop_front() {
                    return a;
                }
                s.posts += 1;
                ResponseTemplate::new(201)
                    .insert_header("x-restli-id", format!("urn:li:share:{}", s.posts).as_str())
            })
            .mount(&server)
            .await;

        let (s, u) = (st.clone(), uri.clone());
        Mock::given(method("POST"))
            .and(path("/rest/images"))
            .and(query_param("action", "initializeUpload"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if bearer(r) != s.access {
                    return unauthorized();
                }
                s.images += 1;
                ResponseTemplate::new(200).set_body_json(json!({"value": {
                    "uploadUrlExpiresAt": 1_650_567_510_704_i64,
                    "uploadUrl": format!("{u}/dms-uploads/image-{}/uploaded-image/0?ut=x", s.images),
                    "image": format!("urn:li:image:I{}", s.images),
                }}))
            })
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path_regex(r"^/dms-uploads/image-\d+/uploaded-image/0$"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;

        let u = uri.clone();
        Mock::given(method("POST"))
            .and(path("/rest/videos"))
            .and(query_param("action", "initializeUpload"))
            .respond_with(move |r: &Request| {
                let size = body(r)["initializeUploadRequest"]["fileSizeBytes"]
                    .as_u64()
                    .unwrap();
                let part = 4_194_304u64;
                let mut parts = Vec::new();
                let mut first = 0;
                let mut i = 0;
                while first < size {
                    let last = (first + part - 1).min(size - 1);
                    parts.push(json!({
                        "uploadUrl": format!("{u}/dms-uploads/V1/uploadedVideo/{i}?sau=x"),
                        "firstByte": first, "lastByte": last,
                    }));
                    first = last + 1;
                    i += 1;
                }
                ResponseTemplate::new(200).set_body_json(json!({"value": {
                    "uploadUrlsExpireAt": 1_633_234_498_985_i64,
                    "video": "urn:li:video:V1",
                    "uploadInstructions": parts,
                    "uploadToken": "upload-token-1",
                }}))
            })
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path_regex(r"^/dms-uploads/V1/uploadedVideo/\d+$"))
            .respond_with(|r: &Request| {
                let i = r.url.path().rsplit('/').next().unwrap().to_string();
                ResponseTemplate::new(200).insert_header(
                    "etag",
                    format!("\"/ambry-video/signedId/part-{i}.bin\"").as_str(),
                )
            })
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/rest/videos"))
            .and(query_param("action", "finalizeUpload"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let s = st.clone();
        Mock::given(method("GET"))
            .and(path_regex(r"^/rest/videos/"))
            .respond_with(move |_: &Request| {
                let mut s = s.lock().unwrap();
                let v = if s.video_status.len() > 1 {
                    s.video_status.pop_front().unwrap()
                } else {
                    s.video_status
                        .front()
                        .cloned()
                        .unwrap_or(json!({"status": "AVAILABLE"}))
                };
                ResponseTemplate::new(200).set_body_json(v)
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/rest/socialActions/[^/]+/comments$"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if bearer(r) != s.access {
                    return unauthorized();
                }
                if let Some(a) = s.comment_answers.pop_front() {
                    return a;
                }
                ResponseTemplate::new(201)
                    .insert_header("x-restli-id", "6636062862760562688")
                    .set_body_json(json!({
                        "actor": format!("urn:li:person:{PERSON}"),
                        "commentUrn": "urn:li:comment:(urn:li:activity:999,6636062862760562688)",
                        "id": "6636062862760562688",
                        "message": {"attributes": [], "text": "x"},
                        "object": "urn:li:activity:999",
                    }))
            })
            .mount(&server)
            .await;

        Self { server, st }
    }

    fn provider(&self) -> Linkedin {
        Linkedin::new(HttpClient::new(Arc::new(RecordingSleeper::new())))
            .with_urls(&self.server.uri(), &self.server.uri())
            .with_redirect(RedirectStyle::Bounce {
                url: BOUNCE.into(),
                path: "/callback".into(),
            })
    }

    /// Requests other than sign-in (token, userinfo).
    async fn api_requests(&self) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.url.path() != "/oauth/v2/accessToken" && r.url.path() != "/v2/userinfo")
            .collect()
    }

    async fn requests_to(&self, m: &str, p: &str) -> Vec<Request> {
        self.api_requests()
            .await
            .into_iter()
            .filter(|r| r.method.as_str() == m && r.url.path() == p)
            .collect()
    }

    fn revoke(&self) {
        self.st.lock().unwrap().access = "revoked".into();
    }
}

/// The `/rest` headers Postiz sends on every call (linkedin.provider.ts:339-342,
/// 769-772), with the version checked on learn.microsoft.com.
fn assert_rest_headers(r: &Request, token: &str) {
    assert_eq!(
        hdr(r, "authorization"),
        format!("Bearer {token}"),
        "{}",
        r.url
    );
    assert_eq!(hdr(r, "linkedin-version"), "202611", "{}", r.url);
    assert_eq!(hdr(r, "x-restli-protocol-version"), "2.0.0", "{}", r.url);
}

/// The `/rest/posts` body of linkedin.provider.ts:730-745.
fn expected_post(commentary: &str, content: Option<Value>) -> Value {
    let mut v = json!({
        "author": format!("urn:li:person:{PERSON}"),
        "commentary": commentary,
        "visibility": "PUBLIC",
        "distribution": {
            "feedDistribution": "MAIN_FEED",
            "targetEntities": [],
            "thirdPartyDistributionChannels": [],
        },
        "lifecycleState": "PUBLISHED",
        "isReshareDisabledByAuthor": false,
    });
    if let Some(c) = content {
        v["content"] = c;
    }
    v
}

fn assert_create_post(r: &Request, token: &str, expected: &Value) {
    assert_eq!(r.method.as_str(), "POST");
    assert_eq!(r.url.path(), "/rest/posts");
    assert_eq!(r.url.query(), None);
    assert_rest_headers(r, token);
    assert_eq!(hdr(r, "content-type"), "application/json");
    assert_eq!(&body(r), expected);
}

// ------------------------------------------------------------------- Posta

struct Env {
    posta: Posta,
    li: Li,
    clock: MockClock,
    dir: tempfile::TempDir,
}

impl Env {
    async fn new() -> Self {
        Self::with(|_| {}).await
    }

    async fn with(setup: impl FnOnce(&mut St)) -> Self {
        let li = Li::start().await;
        setup(&mut li.st.lock().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(li.provider()));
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
        Self {
            posta,
            li,
            clock,
            dir,
        }
    }

    fn app() -> Fields {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!("cid"));
        f.insert("client_secret".into(), json!("csecret"));
        f
    }

    /// Plays the browser through the bounce page. Returns the authorize
    /// URL's query and the outcome.
    async fn try_connect(
        &self,
    ) -> (
        std::collections::HashMap<String, String>,
        posta_core::Result<ConnectOutcome>,
    ) {
        let start = self
            .posta
            .begin_connect("linkedin", Self::app())
            .await
            .unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        let q = query_of(&start.auth_url);
        assert_eq!(start.redirect_uri, BOUNCE);
        redirect(&q, &[("code", "good-code"), ("state", &q["state"])]).await;
        (q, waiting.await.unwrap())
    }

    async fn connect(&self) -> Channel {
        match self.try_connect().await.1.unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("expected a channel, got {other:?}"),
        }
    }

    fn secrets(&self, ch: &str) -> serde_json::Map<String, Value> {
        let all: std::collections::HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[ch].clone()
    }

    async fn post_now(
        &self,
        ch: &str,
        content: &str,
        media: Vec<String>,
        thread: Vec<ThreadItem>,
    ) -> Post {
        self.posta
            .create_post(NewPost {
                channel_ids: vec![ch.into()],
                content: content.into(),
                media,
                thread,
                mode: PostMode::Now,
                ..Default::default()
            })
            .await
            .unwrap()
            .remove(0)
    }

    async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    /// Ticks every 20 seconds (the pending interval) `n` times.
    async fn checks(&self, n: usize) {
        for _ in 0..n {
            self.clock.advance(D::seconds(20));
            self.posta.tick().await.unwrap();
        }
    }

    async fn image(&self, name: &str) -> String {
        let dir = self.dir.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let p = common::platform::png(&dir);
        self.posta.import_media(p).await.unwrap().id
    }
}

/// A 9,000,000-byte file that sniffs as MP4 (three 4 MiB parts).
fn mp4(dir: &std::path::Path) -> std::path::PathBuf {
    let mut b = vec![0u8; 9_000_000];
    b[..12].copy_from_slice(b"\0\0\0\x18ftypisom");
    for (i, x) in b.iter_mut().enumerate().skip(12) {
        *x = (i % 251) as u8;
    }
    let p = dir.join("clip.mp4");
    std::fs::write(&p, b).unwrap();
    p
}

// ------------------------------------------------------------------ sign-in

#[tokio::test]
async fn sign_in_asks_for_the_self_serve_scopes_through_the_bounce_page() {
    let e = Env::new().await;
    let info = e.posta.providers().await.remove(0);
    assert_eq!(info.id, "linkedin");
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert_eq!(info.editor, "normal");
    assert_eq!(info.max_length, 3000);
    assert!(!info.needs_media_host, "media is uploaded, not fetched");
    let oauth = info.oauth.unwrap();
    assert_eq!(oauth.redirect_uri, BOUNCE);
    assert_eq!(oauth.scopes, ["openid", "profile", "w_member_social"]);
    assert_eq!(info.fields[1].key, "client_secret");
    assert!(
        info.fields[1].required,
        "the standard flow needs the secret"
    );

    let (q, out) = e.try_connect().await;
    let ch = match out.unwrap() {
        ConnectOutcome::Connected { channel, .. } => channel,
        other => panic!("{other:?}"),
    };
    // Authorize URL: the documented authorization-code parameters. Postiz
    // builds the same (linkedin.provider.ts:190-194) but with its own scope
    // list and `prompt=none`; no PKCE on the standard flow.
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], "cid");
    assert_eq!(q["redirect_uri"], BOUNCE);
    assert_eq!(q["scope"], "openid profile w_member_social");
    assert!(
        q["state"]
            .rsplit('.')
            .next()
            .unwrap()
            .parse::<u16>()
            .is_ok()
    );
    assert!(!q.contains_key("code_challenge"));
    assert!(!q.contains_key("prompt"));

    // Token exchange: linkedin.provider.ts:207-231.
    let reqs = e.li.server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 2);
    let t = &reqs[0];
    assert_eq!(t.method.as_str(), "POST");
    assert_eq!(t.url.path(), "/oauth/v2/accessToken");
    assert_eq!(hdr(t, "content-type"), "application/x-www-form-urlencoded");
    let f = form(t);
    assert_eq!(f["grant_type"], "authorization_code");
    assert_eq!(f["code"], "good-code");
    assert_eq!(f["redirect_uri"], BOUNCE);
    assert_eq!(f["client_id"], "cid");
    assert_eq!(f["client_secret"], "csecret");
    assert!(!f.contains_key("code_verifier"));
    // Who am I: linkedin.provider.ts:236-246.
    let u = &reqs[1];
    assert_eq!(u.method.as_str(), "GET");
    assert_eq!(u.url.path(), "/v2/userinfo");
    assert_eq!(hdr(u, "authorization"), "Bearer tok-1");
    assert!(u.body.is_empty());

    assert_eq!(ch.provider, "linkedin");
    assert_eq!(ch.name, "Ada Lovelace");
    assert_eq!(
        ch.avatar_url.as_deref(),
        Some("https://media.example/ada.jpg")
    );
    let s = e.secrets(&ch.id);
    assert_eq!(s["personId"], json!(PERSON));
    assert_eq!(s["accessToken"], json!("tok-1"));
    assert_eq!(s["expiresAt"], json!(t0().timestamp() + SIXTY_DAYS));
    assert!(!s.contains_key("refreshToken"));
    assert_eq!(s["app"]["client_secret"], json!("csecret"));

    // Reconnecting the same member updates the channel.
    let again = e.connect().await;
    assert_eq!(again.id, ch.id);
}

#[tokio::test]
async fn sign_in_without_the_posting_permission_is_refused() {
    let e = Env::with(|s| s.scope = "openid,profile".into()).await;
    let (_, out) = e.try_connect().await;
    let err = out.unwrap_err().to_string();
    assert!(err.contains("Share on LinkedIn"), "{err}");
    assert!(e.posta.channels().await.unwrap().is_empty());
}

// --------------------------------------------------------------------- text

#[tokio::test]
async fn text_post_is_escaped_with_mentions_kept() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let p = e
        .post_now(
            &ch.id,
            "<p>Hi <span data-mention-id=\"2414183\" data-mention-label=\"Devtestco\">@Devtestco</span> #rust (v2) a_b*</p>",
            vec![],
            vec![],
        )
        .await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.linkedin.com/feed/update/urn:li:share:1")
    );
    let reqs = e.li.api_requests().await;
    assert_eq!(reqs.len(), 1, "text posts are created at once");
    // Mention in LinkedIn's format (posta-text, linkedin.provider.ts:1250),
    // everything else escaped like fixText (linkedin.provider.ts:503-536).
    assert_create_post(
        &reqs[0],
        "tok-1",
        &expected_post(
            "Hi @[Devtestco](urn:li:organization:2414183) \\#rust \\(v2\\) a\\_b\\*",
            None,
        ),
    );
}

#[tokio::test]
async fn comments_are_thread_replies_on_the_first_post() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let root = e
        .post_now(
            &ch.id,
            "first",
            vec![],
            vec![
                ThreadItem {
                    content: "a reply with (brackets) and a_b".into(),
                    ..Default::default()
                },
                ThreadItem {
                    content: "second reply".into(),
                    ..Default::default()
                },
            ],
        )
        .await;
    for _ in 0..3 {
        e.posta.tick().await.unwrap();
    }
    assert_eq!(e.post(&root.id).await.status, PostStatus::Published);
    let all = e.posta.list_posts(None, None, None).await.unwrap();
    assert!(
        all.iter().all(|p| p.status == PostStatus::Published),
        "{all:?}"
    );
    let reply = all
        .iter()
        .find(|p| p.content.starts_with("a reply"))
        .unwrap();
    assert_eq!(
        reply.release_url.as_deref(),
        Some("https://www.linkedin.com/feed/update/urn:li:share:1")
    );

    let comments: Vec<Request> =
        e.li.api_requests()
            .await
            .into_iter()
            .filter(|r| r.url.path().starts_with("/rest/socialActions/"))
            .collect();
    assert_eq!(comments.len(), 2);
    let texts = ["a reply with (brackets) and a_b", "second reply"];
    for (r, text) in comments.iter().zip(texts) {
        // linkedin.provider.ts:799-821: both comment on the first post; the
        // text is not escaped. Postiz pins LinkedIn-Version 202306 here,
        // which is past its support window; Posta uses 202611.
        assert_eq!(r.method.as_str(), "POST");
        assert_eq!(
            r.url.path(),
            "/rest/socialActions/urn%3Ali%3Ashare%3A1/comments"
        );
        assert_rest_headers(r, "tok-1");
        assert_eq!(hdr(r, "content-type"), "application/json");
        assert_eq!(
            body(r),
            json!({
                "actor": format!("urn:li:person:{PERSON}"),
                "object": "urn:li:share:1",
                "message": {"text": text},
            })
        );
    }
}

// -------------------------------------------------------------------- media

#[tokio::test]
async fn one_image_is_uploaded_then_posted_after_a_grace_check() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let m = e.image("a").await;
    // No public setter for alt text yet: set it in the database.
    posta_core::db::open(&e.dir.path().join("posta.db"))
        .unwrap()
        .execute("UPDATE media SET alt = 'a red square' WHERE id = ?1", [&m])
        .unwrap();
    let p = e.post_now(&ch.id, "pic", vec![m.clone()], vec![]).await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    // Grace cycle: a member token can't read images back
    // (linkedin.provider.ts:453-473), so nothing is created yet.
    e.checks(1).await;
    assert!(e.li.requests_to("POST", "/rest/posts").await.is_empty());
    e.checks(1).await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.linkedin.com/feed/update/urn:li:share:1")
    );

    let reqs = e.li.api_requests().await;
    assert_eq!(reqs.len(), 3, "{reqs:?}");
    // Initialize: linkedin.provider.ts:334-358 (no video fields for images).
    let init = &reqs[0];
    assert_eq!(init.method.as_str(), "POST");
    assert_eq!(init.url.path(), "/rest/images");
    assert_eq!(init.url.query(), Some("action=initializeUpload"));
    assert_rest_headers(init, "tok-1");
    assert_eq!(hdr(init, "content-type"), "application/json");
    assert_eq!(
        body(init),
        json!({"initializeUploadRequest": {"owner": format!("urn:li:person:{PERSON}")}})
    );
    // One PUT of the whole file: linkedin.provider.ts:407-424.
    let put = &reqs[1];
    assert_eq!(put.method.as_str(), "PUT");
    assert_eq!(put.url.path(), "/dms-uploads/image-1/uploaded-image/0");
    assert_eq!(put.url.query(), Some("ut=x"));
    assert_rest_headers(put, "tok-1");
    let file = std::fs::read(&e.posta.get_media(&m).await.unwrap().path).unwrap();
    assert_eq!(put.body, file, "PNG sent unchanged");
    // altText from the Images API docs (Postiz sends none).
    assert_create_post(
        &reqs[2],
        "tok-1",
        &expected_post(
            "pic",
            Some(json!({"media": {"id": "urn:li:image:I1", "altText": "a red square"}})),
        ),
    );
}

#[tokio::test]
async fn several_images_make_a_multi_image_post() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let a = e.image("a").await;
    let b = e.image("b").await;
    let p = e.post_now(&ch.id, "two", vec![a, b], vec![]).await;
    e.posta.tick().await.unwrap();
    e.checks(2).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    let reqs = e.li.api_requests().await;
    let kinds: Vec<(String, String)> = reqs
        .iter()
        .map(|r| (r.method.to_string(), r.url.path().to_string()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("POST".into(), "/rest/images".into()),
            ("PUT".into(), "/dms-uploads/image-1/uploaded-image/0".into()),
            ("POST".into(), "/rest/images".into()),
            ("PUT".into(), "/dms-uploads/image-2/uploaded-image/0".into()),
            ("POST".into(), "/rest/posts".into()),
        ]
    );
    // Sequential uploads (linkedin.provider.ts:608-659), then multiImage
    // (linkedin.provider.ts:713-719).
    assert_create_post(
        &reqs[4],
        "tok-1",
        &expected_post(
            "two",
            Some(json!({"multiImage": {"images": [
                {"id": "urn:li:image:I1"}, {"id": "urn:li:image:I2"}
            ]}})),
        ),
    );
}

#[tokio::test]
async fn webp_is_converted_to_jpeg_before_upload() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let src = e.dir.path().join("pic.webp");
    image::RgbImage::from_pixel(3, 2, image::Rgb([10, 200, 10]))
        .save(&src)
        .unwrap();
    let m = e.posta.import_media(&src).await.unwrap();
    assert_eq!(m.mime, "image/webp");
    e.post_now(&ch.id, "webp", vec![m.id], vec![]).await;
    e.posta.tick().await.unwrap();
    let put =
        e.li.requests_to("PUT", "/dms-uploads/image-1/uploaded-image/0")
            .await
            .remove(0);
    // Postiz turns anything but PNG/JPEG/GIF into JPEG (linkedin.provider.ts:675-694).
    assert_eq!(&put.body[..3], &[0xFF, 0xD8, 0xFF], "JPEG");
    let img = image::load_from_memory(&put.body).unwrap();
    assert_eq!((img.width(), img.height()), (3, 2));
}

#[tokio::test]
async fn video_is_uploaded_in_parts_and_posted_when_available() {
    let e = Env::with(|s| {
        s.video_status = [
            json!({"status": "PROCESSING"}),
            json!({"status": "AVAILABLE"}),
        ]
        .into();
    })
    .await;
    let ch = e.connect().await;
    let file = mp4(e.dir.path());
    let m = e.posta.import_media(&file).await.unwrap();
    assert_eq!(m.mime, "video/mp4");
    let p = e.post_now(&ch.id, "clip", vec![m.id.clone()], vec![]).await;
    e.posta.tick().await.unwrap();
    e.checks(1).await;
    assert_eq!(
        e.post(&p.id).await.status,
        PostStatus::Publishing,
        "still processing"
    );
    e.checks(1).await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);

    let reqs = e.li.api_requests().await;
    let bytes = std::fs::read(&e.posta.get_media(&m.id).await.unwrap().path).unwrap();
    // Initialize: linkedin.provider.ts:334-358.
    let init = &reqs[0];
    assert_eq!(init.method.as_str(), "POST");
    assert_eq!(init.url.path(), "/rest/videos");
    assert_eq!(init.url.query(), Some("action=initializeUpload"));
    assert_rest_headers(init, "tok-1");
    assert_eq!(hdr(init, "content-type"), "application/json");
    assert_eq!(
        body(init),
        json!({"initializeUploadRequest": {
            "owner": format!("urn:li:person:{PERSON}"),
            "fileSizeBytes": 9_000_000,
            "uploadCaptions": false,
            "uploadThumbnail": false,
        }})
    );
    // Parts: one PUT per upload instruction with its byte range (Videos API
    // docs). Headers as linkedin.provider.ts:386-392. Postiz cuts 2 MB
    // chunks and sends them all to the first URL instead.
    let ranges = [
        (0, 4_194_303),
        (4_194_304, 8_388_607),
        (8_388_608, 8_999_999),
    ];
    for (i, (first, last)) in ranges.iter().enumerate() {
        let r = &reqs[1 + i];
        assert_eq!(r.method.as_str(), "PUT");
        assert_eq!(r.url.path(), format!("/dms-uploads/V1/uploadedVideo/{i}"));
        assert_eq!(r.url.query(), Some("sau=x"));
        assert_rest_headers(r, "tok-1");
        assert_eq!(hdr(r, "content-type"), "application/octet-stream");
        assert_eq!(r.body, bytes[*first..=*last], "part {i}");
    }
    // Finalize: linkedin.provider.ts:428-446, with LinkedIn's upload token.
    let fin = &reqs[4];
    assert_eq!(fin.method.as_str(), "POST");
    assert_eq!(fin.url.path(), "/rest/videos");
    assert_eq!(fin.url.query(), Some("action=finalizeUpload"));
    assert_rest_headers(fin, "tok-1");
    assert_eq!(hdr(fin, "content-type"), "application/json");
    assert_eq!(
        body(fin),
        json!({"finalizeUploadRequest": {
            "video": "urn:li:video:V1",
            "uploadToken": "upload-token-1",
            "uploadedPartIds": [
                "/ambry-video/signedId/part-0.bin",
                "/ambry-video/signedId/part-1.bin",
                "/ambry-video/signedId/part-2.bin",
            ],
        }})
    );
    // Status reads: linkedin.provider.ts:487-500.
    for r in &reqs[5..7] {
        assert_eq!(r.method.as_str(), "GET");
        assert_eq!(r.url.path(), "/rest/videos/urn%3Ali%3Avideo%3AV1");
        assert_rest_headers(r, "tok-1");
        assert!(r.body.is_empty());
    }
    assert_eq!(reqs.len(), 8);
    assert_create_post(
        &reqs[7],
        "tok-1",
        &expected_post("clip", Some(json!({"media": {"id": "urn:li:video:V1"}}))),
    );
}

#[tokio::test]
async fn failed_video_processing_fails_the_post() {
    let e = Env::with(|s| {
        s.video_status = [
            json!({"status": "PROCESSING_FAILED", "processingFailureReason": "Video is too short"}),
        ]
        .into();
    })
    .await;
    let ch = e.connect().await;
    let m = e.posta.import_media(mp4(e.dir.path())).await.unwrap();
    let p = e.post_now(&ch.id, "clip", vec![m.id], vec![]).await;
    e.posta.tick().await.unwrap();
    e.checks(1).await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    // linkedin.provider.ts:959-976.
    assert_eq!(
        got.error.as_deref(),
        Some("LinkedIn video processing failed: Video is too short")
    );
    assert!(e.li.requests_to("POST", "/rest/posts").await.is_empty());
}

#[tokio::test]
async fn a_create_with_an_unknown_outcome_is_never_repeated() {
    // The create answers 201 without the post id: the post may exist.
    let e = Env::with(|s| s.post_answers = [ResponseTemplate::new(201)].into()).await;
    let ch = e.connect().await;
    let m = e.image("a").await;
    let p = e.post_now(&ch.id, "pic", vec![m], vec![]).await;
    e.posta.tick().await.unwrap();
    e.checks(10).await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview, "{:?}", got.error);
    // The unknown finalize is settled at once (it used to wait for the
    // next check, which then said "may have already published").
    assert!(got.error.unwrap().contains("did not return its id"));
    // Postiz's arm/confirm guard (linkedin.provider.ts:902-912, 1022-1030).
    assert_eq!(e.li.requests_to("POST", "/rest/posts").await.len(), 1);
}

// --------------------------------------------------------------- validation

#[tokio::test]
async fn postiz_media_rules_are_checked_before_scheduling() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let img = e.image("a").await;
    let vid = e.posta.import_media(mp4(e.dir.path())).await.unwrap().id;
    let base = NewPost {
        channel_ids: vec![ch.id.clone()],
        content: "x".into(),
        mode: PostMode::Now,
        ..Default::default()
    };
    let msg = |r: posta_core::Result<()>| r.unwrap_err().to_string();
    // linkedin.provider.ts:102-110.
    let mut both = base.clone();
    both.media = vec![img.clone(), vid];
    assert_eq!(
        msg(e.posta.validate_post(&both).await),
        "LinkedIn: Can have maximum 1 media when selecting a video."
    );
    let mut reply_media = base.clone();
    reply_media.thread = vec![ThreadItem {
        content: "r".into(),
        media: vec![img.clone()],
        ..Default::default()
    }];
    assert_eq!(
        msg(e.posta.validate_post(&reply_media).await),
        "LinkedIn: Comments can only contain text."
    );
    // maxLength 3000 (linkedin.provider.ts:84), in UTF-16 units like Postiz.
    let mut long = base.clone();
    long.content = "a".repeat(3001);
    assert!(msg(e.posta.validate_post(&long).await).contains("at most 3000"));
    long.content = "a".repeat(3000);
    assert!(e.posta.validate_post(&long).await.is_ok());
    // MultiImage takes at most 20 images (MultiImage API docs).
    let mut many = base.clone();
    many.media = vec![img; 21];
    assert!(msg(e.posta.validate_post(&many).await).contains("at most 20 images"));
}

// ------------------------------------------------------------------ errors

#[tokio::test]
async fn platform_errors_fail_the_post_with_linkedins_message() {
    let e = Env::with(|s| {
        s.post_answers = [ResponseTemplate::new(422).set_body_json(json!({
            "status": 422, "code": "UNPROCESSABLE_ENTITY",
            "message": "commentary length exceeds the allowed maximum"
        }))]
        .into()
    })
    .await;
    let ch = e.connect().await;
    let p = e.post_now(&ch.id, "x", vec![], vec![]).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .as_deref()
            .unwrap()
            .contains("commentary length exceeds the allowed maximum"),
        "{:?}",
        got.error
    );
    assert_eq!(e.li.requests_to("POST", "/rest/posts").await.len(), 1);
}

#[tokio::test]
async fn forbidden_resource_is_retried_like_postiz() {
    // handleErrors: "resource is forbidden" -> retry (linkedin.provider.ts:126-131).
    let e = Env::with(|s| {
        s.post_answers = [ResponseTemplate::new(403).set_body_json(json!({
            "status": 403,
            "message": "Accessing this image resource is forbidden. Please check your permissions for this resource"
        }))]
        .into()
    })
    .await;
    let ch = e.connect().await;
    let p = e.post_now(&ch.id, "x", vec![], vec![]).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let posts = e.li.requests_to("POST", "/rest/posts").await;
    assert_eq!(posts.len(), 2);
    assert_eq!(body(&posts[0]), body(&posts[1]), "same request again");
}

#[tokio::test]
async fn unable_to_obtain_activity_is_retried_then_fails() {
    // handleErrors: "Unable to obtain activity" -> retry (linkedin.provider.ts:119-124);
    // after the shared retry budget (3 retries) the post fails.
    let missing = || {
        ResponseTemplate::new(400).set_body_json(json!({
            "status": 400, "message": "Unable to obtain activity urn:li:share:1"
        }))
    };
    let e = Env::with(|s| s.comment_answers = (0..4).map(|_| missing()).collect()).await;
    let ch = e.connect().await;
    e.post_now(
        &ch.id,
        "root",
        vec![],
        vec![ThreadItem {
            content: "reply".into(),
            ..Default::default()
        }],
    )
    .await;
    e.posta.tick().await.unwrap();
    e.posta.tick().await.unwrap();
    let reply = e
        .posta
        .list_posts(None, None, None)
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.content == "reply")
        .unwrap();
    assert_eq!(reply.status, PostStatus::Failed);
    assert!(reply.error.unwrap().contains("Unable to obtain activity"));
    let comments: Vec<Request> =
        e.li.api_requests()
            .await
            .into_iter()
            .filter(|r| r.url.path().starts_with("/rest/socialActions/"))
            .collect();
    assert_eq!(comments.len(), 4);
}

// ------------------------------------------------------------------ tokens

#[tokio::test]
async fn expired_sign_in_without_refresh_token_needs_a_reconnect() {
    let e = Env::new().await;
    let ch = e.connect().await;
    // 60 days later the token has expired; self-serve apps get no refresh
    // token, so nothing is sent and the channel must be reconnected.
    e.clock.advance(D::days(60));
    let p = e.post_now(&ch.id, "late", vec![], vec![]).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    let err = got.error.unwrap();
    assert!(err.contains("60 days"), "{err}");
    assert!(err.contains("Reconnect LinkedIn"), "{err}");
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert!(e.li.api_requests().await.is_empty(), "nothing sent");

    // Signing in again clears it and posting works.
    let again = e.connect().await;
    assert_eq!(again.id, ch.id);
    assert!(!e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn revoked_token_without_refresh_token_disconnects() {
    let e = Env::new().await;
    let ch = e.connect().await;
    e.li.revoke();
    let p = e.post_now(&ch.id, "x", vec![], vec![]).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("60 days"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert_eq!(e.li.requests_to("POST", "/rest/posts").await.len(), 1);
}

#[tokio::test]
async fn refused_token_is_refreshed_when_linkedin_gave_a_refresh_token() {
    let e = Env::with(|s| s.with_refresh = true).await;
    let ch = e.connect().await;
    assert_eq!(e.secrets(&ch.id)["refreshToken"], json!("ref-1"));
    e.li.revoke();
    let p = e.post_now(&ch.id, "x", vec![], vec![]).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);

    // Refresh grant: linkedin.provider.ts:142-153.
    let reqs = e.li.server.received_requests().await.unwrap();
    let refresh = reqs
        .iter()
        .filter(|r| r.url.path() == "/oauth/v2/accessToken")
        .nth(1)
        .unwrap();
    assert_eq!(refresh.method.as_str(), "POST");
    assert_eq!(
        hdr(refresh, "content-type"),
        "application/x-www-form-urlencoded"
    );
    let f = form(refresh);
    assert_eq!(f["grant_type"], "refresh_token");
    assert_eq!(f["refresh_token"], "ref-1");
    assert_eq!(f["client_id"], "cid");
    assert_eq!(f["client_secret"], "csecret");
    // Rotated tokens saved; the retry used the new token.
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("tok-2"));
    assert_eq!(s["refreshToken"], json!("ref-2"));
    assert_eq!(s["personId"], json!(PERSON));
    let posts = e.li.requests_to("POST", "/rest/posts").await;
    assert_eq!(posts.len(), 2);
    assert_eq!(hdr(&posts[0], "authorization"), "Bearer tok-1");
    assert_create_post(&posts[1], "tok-2", &expected_post("x", None));
}

#[tokio::test]
async fn refused_refresh_disconnects() {
    let e = Env::with(|s| s.with_refresh = true).await;
    let ch = e.connect().await;
    e.li.revoke();
    e.li.st.lock().unwrap().refresh_ok = false;
    let p = e.post_now(&ch.id, "x", vec![], vec![]).await;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("reconnect"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[test]
fn classifier_matches_postiz_handle_errors() {
    use posta_core::providers::http::Classified;
    // linkedin.provider.ts:114-134.
    assert!(matches!(
        linkedin::classify("{\"message\":\"Unable to obtain activity\"}", 400),
        Some(Classified::Retry(_))
    ));
    assert!(matches!(
        linkedin::classify("this resource is forbidden", 403),
        Some(Classified::Retry(_))
    ));
    assert!(matches!(
        linkedin::classify("503 Service Unavailable", 503),
        Some(Classified::Retry(_))
    ));
    assert_eq!(linkedin::classify("{\"message\":\"nope\"}", 400), None);
}

// --------------------------------------- additions 0.15: per-platform extras
//
// PDF carousel: Postiz linkedin.provider.ts checkValidity (88-112),
// uploadPicture with a .pdf (304-475), convertImagesToPdfCarousel
// (538-591), buildPostContent (697-711), postPending (853-887); LinkedinDto.

impl Env {
    async fn carousel_post(&self, ch: &str, media: Vec<String>, settings: Value) -> NewPost {
        NewPost {
            channel_ids: vec![ch.into()],
            content: "slides".into(),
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

    async fn mount_documents(&self, init: ResponseTemplate) {
        Mock::given(method("POST"))
            .and(path("/rest/documents"))
            .and(query_param("action", "initializeUpload"))
            .respond_with(init)
            .mount(&self.li.server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/dms-uploads/document-1"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&self.li.server)
            .await;
    }
}

fn document_ok(server: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"value": {
        "uploadUrlExpiresAt": 1_650_567_510_704_i64,
        "uploadUrl": format!("{server}/dms-uploads/document-1"),
        "document": "urn:li:document:D1",
    }}))
}

#[tokio::test]
async fn images_become_one_pdf_document_post() {
    let e = Env::new().await;
    let ch = e.connect().await;
    e.mount_documents(document_ok(&e.li.server.uri())).await;
    let a = e.image("a").await;
    let b = e.image("b").await;
    let new = e
        .carousel_post(
            &ch.id,
            vec![a, b],
            json!({"post_as_images_carousel": true, "carousel_name": "Q3 results"}),
        )
        .await;
    let p = e.posta.create_post(new).await.unwrap().remove(0);
    e.posta.tick().await.unwrap();
    // A member token can't read documents back: one grace check.
    e.checks(2).await;
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);

    let reqs = e.li.api_requests().await;
    assert_eq!(reqs.len(), 3, "{reqs:?}");
    // Initialize on /rest/documents with the owner only (no video fields).
    let init = &reqs[0];
    assert_eq!(init.url.path(), "/rest/documents");
    assert_eq!(init.url.query(), Some("action=initializeUpload"));
    assert_rest_headers(init, "tok-1");
    assert_eq!(
        body(init),
        json!({"initializeUploadRequest": {"owner": format!("urn:li:person:{PERSON}")}})
    );
    // One PUT of the whole PDF, Content-Type application/pdf (Postiz
    // 407-424).
    let put = &reqs[1];
    assert_eq!(put.method.as_str(), "PUT");
    assert_eq!(put.url.path(), "/dms-uploads/document-1");
    assert_rest_headers(put, "tok-1");
    assert_eq!(hdr(put, "content-type"), "application/pdf");
    assert!(put.body.starts_with(b"%PDF-1.4"));
    let text = String::from_utf8_lossy(&put.body);
    assert!(text.contains("/Count 2"), "one page per image");
    assert!(text.trim_end().ends_with("%%EOF"));
    // content.media {title, id} (Postiz 697-711).
    assert_create_post(
        &reqs[2],
        "tok-1",
        &expected_post(
            "slides",
            Some(json!({"media": {"title": "Q3 results", "id": "urn:li:document:D1"}})),
        ),
    );
}

#[tokio::test]
async fn carousel_without_a_title_is_called_slides() {
    let e = Env::new().await;
    let ch = e.connect().await;
    e.mount_documents(document_ok(&e.li.server.uri())).await;
    let a = e.image("a").await;
    let b = e.image("b").await;
    let new = e
        .carousel_post(
            &ch.id,
            vec![a, b],
            json!({"post_as_images_carousel": true, "carousel_name": "  "}),
        )
        .await;
    e.posta.create_post(new).await.unwrap();
    e.posta.tick().await.unwrap();
    e.checks(2).await;
    let posts = e.li.requests_to("POST", "/rest/posts").await;
    assert_eq!(
        body(&posts[0])["content"],
        json!({"media": {"title": "slides", "id": "urn:li:document:D1"}})
    );
}

#[tokio::test]
async fn refused_document_fails_with_linkedins_message() {
    let e = Env::new().await;
    let ch = e.connect().await;
    e.mount_documents(ResponseTemplate::new(422).set_body_json(json!({
        "status": 422, "message": "Document is too large"
    })))
    .await;
    let a = e.image("a").await;
    let b = e.image("b").await;
    let new = e
        .carousel_post(&ch.id, vec![a, b], json!({"post_as_images_carousel": true}))
        .await;
    let p = e.posta.create_post(new).await.unwrap().remove(0);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("Document is too large"));
    assert!(e.li.requests_to("POST", "/rest/posts").await.is_empty());
}

#[tokio::test]
async fn document_upload_without_permission_fails_with_linkedins_message() {
    let e = Env::new().await;
    let ch = e.connect().await;
    e.mount_documents(ResponseTemplate::new(403).set_body_json(json!({
        "status": 403, "serviceErrorCode": 100,
        "message": "Not enough permissions to access: documents.initializeUpload"
    })))
    .await;
    let a = e.image("a").await;
    let b = e.image("b").await;
    let new = e
        .carousel_post(&ch.id, vec![a, b], json!({"post_as_images_carousel": true}))
        .await;
    let p = e.posta.create_post(new).await.unwrap().remove(0);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("Not enough permissions"));
}

#[tokio::test]
async fn carousel_needs_two_images_and_no_video() {
    let e = Env::new().await;
    let ch = e.connect().await;
    let a = e.image("a").await;
    let v = e.posta.import_media(mp4(e.dir.path())).await.unwrap().id;
    for media in [vec![a.clone()], vec![a.clone(), v]] {
        let new = e
            .carousel_post(&ch.id, media, json!({"post_as_images_carousel": true}))
            .await;
        let err = e.posta.create_post(new).await.unwrap_err().to_string();
        assert!(
            err.contains("Carousel can only be created with 2 or more images and no videos."),
            "{err}"
        );
    }
}

#[test]
fn pdf_pages_take_the_largest_image_and_center_the_rest() {
    let png = |w: u32, h: u32| {
        let mut c = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([1, 2, 3])))
            .write_to(&mut c, image::ImageFormat::Png)
            .unwrap();
        c.into_inner()
    };
    let pdf = linkedin::images_to_pdf(&[png(100, 50), png(40, 40)]).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert_eq!(text.matches("/MediaBox [0 0 100 50]").count(), 2);
    // 100x50 fills its page; 40x40 is scaled to 50x50 and centered.
    assert!(text.contains("q 100.00 0 0 50.00 0.00 0.00 cm /Im0 Do Q"));
    assert!(text.contains("q 50.00 0 0 50.00 25.00 0.00 cm /Im0 Do Q"));
    assert_eq!(text.matches("/Filter /DCTDecode").count(), 2);
    // The cross-reference offsets point at the objects.
    let xref = text.find("\nxref\n").unwrap() + 1;
    let first = text[xref..].lines().nth(3).unwrap();
    let off: usize = first[..10].parse().unwrap();
    assert!(pdf[off..].starts_with(b"1 0 obj"));
}

// --------------------------------------------------------------- the relay

/// End to end (0.25): a LinkedIn thread compiled here, held by the real
/// relay Worker under Node and sent to this fake LinkedIn while the
/// computer is off: the post's id read from `x-restli-id`, the reply a
/// comment on it. Skipped, with a note, without Node 18 or later.
#[tokio::test]
async fn a_linkedin_thread_goes_out_from_the_real_worker() {
    use base64::Engine;
    use common::worker::{control, node_ok, start};
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[5u8; 32]), b64(&[6u8; 32]));
    let w = start(&auth, &data);
    let e = Env::new().await;
    let ch = e.connect().await;
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    let set_time = |t: chrono::DateTime<chrono::Utc>| {
        e.clock.set(t);
        control(&w, "/__time", json!({ "ms": t.timestamp_millis() }))
    };
    set_time(t0()).await;
    let at = t0() + D::hours(1);
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hello (world) #posta".into(),
            thread: vec![ThreadItem {
                content: "a comment (plain)".into(),
                delay_minutes: Some(2),
                ..Default::default()
            }],
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    // A relay older than version 6 can't read the post's id: it says so.
    e.posta.relay_set_deployed_version(5).unwrap();
    let (from, why) = e.posta.relay_route(&posts[0].id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert_eq!(
        why.as_deref(),
        Some("your relay needs an update to send LinkedIn posts (Settings, Relay, Update relay)")
    );
    e.posta
        .relay_set_deployed_version(relay::RELAY_VERSION)
        .unwrap();
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");

    // The computer is off. At its time the post; the comment waits its two
    // minutes, then two cron runs at once send it once.
    set_time(at + D::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    assert_eq!(e.li.requests_to("POST", "/rest/posts").await.len(), 1);
    set_time(at + D::minutes(3)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    let sent = e.li.requests_to("POST", "/rest/posts").await;
    assert_eq!(sent.len(), 1);
    let token = e.secrets(&ch.id)["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    assert_create_post(
        &sent[0],
        &token,
        &expected_post("Hello \\(world\\) \\#posta", None),
    );
    let comments: Vec<Request> =
        e.li.api_requests()
            .await
            .into_iter()
            .filter(|r| r.url.path().ends_with("/comments"))
            .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(
        comments[0].url.path(),
        "/rest/socialActions/urn%3Ali%3Ashare%3A1/comments"
    );
    assert_rest_headers(&comments[0], &token);
    assert_eq!(
        body(&comments[0]),
        json!({
            "actor": format!("urn:li:person:{PERSON}"),
            "object": "urn:li:share:1",
            "message": {"text": "a comment (plain)"},
        })
    );

    // The computer is back: the results come home, nothing is sent again.
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 2, "{r:?}");
    let first = e.post(&posts[0].id).await;
    assert_eq!(first.status, PostStatus::Published);
    assert_eq!(
        first.release_url.as_deref(),
        Some("https://www.linkedin.com/feed/update/urn:li:share:1")
    );
    assert_eq!(first.send_from, SendFrom::Relay);
    let reply = e.post(&posts[1].id).await;
    assert_eq!(reply.status, PostStatus::Published);
    e.posta.tick().await.unwrap();
    e.checks(3).await;
    assert_eq!(e.li.requests_to("POST", "/rest/posts").await.len(), 1);
}

/// The real Worker with the R2 bucket bound, and Posta's media bucket the
/// same one (as Settings sets it up).
async fn relay_with_bucket(e: &Env) -> common::worker::Worker {
    use base64::Engine;
    use common::worker::{WorkerBucket, r2_bucket, start};
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[9u8; 32]), b64(&[10u8; 32]));
    let w = start(&auth, &data);
    e.posta.set_media_bucket(r2_bucket()).await.unwrap();
    e.posta
        .set_media_host(Some(Arc::new(WorkerBucket { url: w.url.clone() })));
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    w
}

/// Posta's clock and the Worker's, together.
async fn at_time(e: &Env, w: &common::worker::Worker, t: chrono::DateTime<chrono::Utc>) {
    e.clock.set(t);
    common::worker::worker_time(w, t).await;
}

#[tokio::test]
async fn a_linkedin_video_goes_out_from_the_real_worker_as_from_this_computer() {
    use common::worker::{bucket_keys, control, node_ok};
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let e = Env::with(|s| {
        s.video_status = [
            json!({"status": "PROCESSING"}),
            json!({"status": "PROCESSING"}),
            json!({"status": "AVAILABLE"}),
        ]
        .into();
    })
    .await;
    let ch = e.connect().await;
    let w = relay_with_bucket(&e).await;
    at_time(&e, &w, t0()).await;
    let m = e.posta.import_media(mp4(e.dir.path())).await.unwrap();
    let bytes = std::fs::read(&e.posta.get_media(&m.id).await.unwrap().path).unwrap();
    let at = t0() + D::hours(1);
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "clip (relay)".into(),
            media: vec![m.id.clone()],
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    // A version 7 relay can't send LinkedIn media: it says so.
    e.posta
        .relay_record_old_deploy_for_tests(Some("posta-media"), 7)
        .unwrap();
    let (from, why) = e.posta.relay_route(&posts[0].id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert_eq!(
        why.as_deref(),
        Some("your relay needs an update to send LinkedIn posts (Settings, Relay, Update relay)")
    );
    // Updated: the composer's prediction says the relay, and it is handed over.
    e.posta
        .relay_record_deploy_for_tests(Some("posta-media"))
        .unwrap();
    let predicted = e
        .posta
        .predict_send_from(&NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "clip (relay)".into(),
            media: vec![m.id.clone()],
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(predicted[&ch.id], SendFrom::Relay);
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    let keys = bucket_keys(&w).await;
    assert_eq!(keys.len(), 1, "{keys:?}");

    // The computer is off. At its time: initialized, the three parts, finalized,
    // still processing.
    at_time(&e, &w, at + D::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    assert!(e.li.requests_to("POST", "/rest/posts").await.is_empty());
    // A minute later (two cron runs at once): available, posted once.
    at_time(&e, &w, at + D::minutes(2)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    at_time(&e, &w, at + D::minutes(4)).await;
    control(&w, "/__run", json!({})).await;

    let reqs = e.li.api_requests().await;
    let token = e.secrets(&ch.id)["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    let init = &reqs[0];
    assert_eq!(init.url.path(), "/rest/videos");
    assert_eq!(init.url.query(), Some("action=initializeUpload"));
    assert_rest_headers(init, &token);
    assert_eq!(
        body(init),
        json!({"initializeUploadRequest": {
            "owner": format!("urn:li:person:{PERSON}"),
            "fileSizeBytes": 9_000_000,
            "uploadCaptions": false,
            "uploadThumbnail": false,
        }})
    );
    let ranges = [
        (0, 4_194_303),
        (4_194_304, 8_388_607),
        (8_388_608, 8_999_999),
    ];
    for (i, (first, last)) in ranges.iter().enumerate() {
        let r = &reqs[1 + i];
        assert_eq!(r.method.as_str(), "PUT");
        assert_eq!(r.url.path(), format!("/dms-uploads/V1/uploadedVideo/{i}"));
        assert_eq!(r.url.query(), Some("sau=x"));
        assert_rest_headers(r, &token);
        assert_eq!(hdr(r, "content-type"), "application/octet-stream");
        assert_eq!(r.body, bytes[*first..=*last], "part {i}");
    }
    let fin = &reqs[4];
    assert_eq!(fin.url.query(), Some("action=finalizeUpload"));
    assert_eq!(
        body(fin),
        json!({"finalizeUploadRequest": {
            "video": "urn:li:video:V1",
            "uploadToken": "upload-token-1",
            "uploadedPartIds": [
                "/ambry-video/signedId/part-0.bin",
                "/ambry-video/signedId/part-1.bin",
                "/ambry-video/signedId/part-2.bin",
            ],
        }})
    );
    let statuses: Vec<&Request> = reqs.iter().filter(|r| r.method.as_str() == "GET").collect();
    assert!(statuses.len() >= 3, "polled until AVAILABLE");
    for r in &statuses {
        assert_eq!(r.url.path(), "/rest/videos/urn%3Ali%3Avideo%3AV1");
        assert_rest_headers(r, &token);
    }
    let sent = e.li.requests_to("POST", "/rest/posts").await;
    assert_eq!(sent.len(), 1);
    assert_create_post(
        &sent[0],
        &token,
        &expected_post(
            "clip \\(relay\\)",
            Some(json!({"media": {"id": "urn:li:video:V1"}})),
        ),
    );
    // Only uploads went more than once: each part once.
    assert_eq!(
        reqs.iter().filter(|r| r.method.as_str() == "PUT").count(),
        3
    );

    // The computer is back: the result comes home, nothing is sent again.
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 1, "{r:?}");
    let got = e.post(&posts[0].id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.send_from, SendFrom::Relay);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.linkedin.com/feed/update/urn:li:share:1")
    );
    e.posta.tick().await.unwrap();
    e.checks(3).await;
    assert_eq!(e.li.requests_to("POST", "/rest/posts").await.len(), 1);
}

#[tokio::test]
async fn linkedin_pictures_go_out_from_the_real_worker_after_the_wait() {
    use common::worker::{control, node_ok};
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let e = Env::new().await;
    let ch = e.connect().await;
    let w = relay_with_bucket(&e).await;
    at_time(&e, &w, t0()).await;
    e.posta
        .relay_record_deploy_for_tests(Some("posta-media"))
        .unwrap();
    let webp = e.dir.path().join("pic.webp");
    image::RgbImage::from_pixel(3, 2, image::Rgb([10, 200, 10]))
        .save(&webp)
        .unwrap();
    let png = common::platform::png(e.dir.path());
    let a = e.posta.import_media(&webp).await.unwrap();
    let b = e.posta.import_media(png).await.unwrap();
    e.posta
        .set_media_details(
            &b.id,
            MediaDetailsInput {
                alt: Some("a green square".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let at = t0() + D::hours(1);
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "two pics https://example.com".into(),
            media: vec![a.id.clone(), b.id.clone()],
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");

    // At its time: both pictures go up; the post waits for LinkedIn to
    // process them.
    at_time(&e, &w, at + D::seconds(10)).await;
    control(&w, "/__run", json!({})).await;
    assert_eq!(
        e.li.requests_to("PUT", "/dms-uploads/image-1/uploaded-image/0")
            .await
            .len(),
        1
    );
    assert_eq!(
        e.li.requests_to("PUT", "/dms-uploads/image-2/uploaded-image/0")
            .await
            .len(),
        1
    );
    at_time(&e, &w, at + D::seconds(40)).await;
    control(&w, "/__run", json!({})).await;
    assert!(
        e.li.requests_to("POST", "/rest/posts").await.is_empty(),
        "still waiting"
    );
    at_time(&e, &w, at + D::seconds(75)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;

    let put =
        e.li.requests_to("PUT", "/dms-uploads/image-1/uploaded-image/0")
            .await
            .remove(0);
    assert_eq!(
        &put.body[..3],
        &[0xFF, 0xD8, 0xFF],
        "WebP sent as JPEG, as from this computer"
    );
    let img = image::load_from_memory(&put.body).unwrap();
    assert_eq!((img.width(), img.height()), (3, 2));
    let token = e.secrets(&ch.id)["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    assert_rest_headers(&put, &token);
    let sent = e.li.requests_to("POST", "/rest/posts").await;
    assert_eq!(sent.len(), 1);
    assert_create_post(
        &sent[0],
        &token,
        &expected_post(
            "two pics https://example.com",
            Some(json!({"multiImage": {"images": [
                {"id": "urn:li:image:I1"},
                {"id": "urn:li:image:I2", "altText": "a green square"},
            ]}})),
        ),
    );
    e.posta.relay_sync().await.unwrap();
    assert_eq!(e.post(&posts[0].id).await.status, PostStatus::Published);
}
