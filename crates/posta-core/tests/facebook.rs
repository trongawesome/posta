//! The `facebook` provider against a fake Graph API on local wiremock servers
//! (one for graph.facebook.com, one for graph-video.facebook.com), driven
//! through `Posta` on simulated time. Nothing here talks to Facebook.
//!
//! Every request the provider sends is checked for method, path, query,
//! important headers and body. "Postiz:" comments name the lines of
//! reference/postiz-app/libraries/nestjs-libraries/src/integrations/social/
//! facebook.provider.ts the expected request was derived from; requests that
//! Postiz makes differently (binary uploads instead of URLs) cite the
//! developers.facebook.com page instead.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use chrono::Duration as D;
use common::platform::{query_of, redirect};
use common::t0;
use posta_core::providers::facebook::{self, Facebook, Hosts};
use posta_core::providers::http::{Classified, HttpClient};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const BOUNCE: &str = "https://bounce.example/fb";
const PAGE_TOKEN: &str = "page-token-1";
const USER_TOKEN: &str = "long-user-token";

// ------------------------------------------------------------------ fixture

struct Fb {
    posta: Posta,
    graph: MockServer,
    video: MockServer,
    clock: MockClock,
    dir: tempfile::TempDir,
}

fn ok(v: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(v)
}

/// A Graph API error body as Facebook sends it.
fn fb_error(status: u16, message: &str, code: u32, subcode: Option<u32>) -> ResponseTemplate {
    let mut e =
        json!({"message": message, "type": "OAuthException", "code": code, "fbtrace_id": "T"});
    if let Some(s) = subcode {
        e["error_subcode"] = json!(s);
    }
    ResponseTemplate::new(status).set_body_json(json!({ "error": e }))
}

impl Fb {
    async fn new() -> Self {
        let graph = MockServer::start().await;
        let video = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let provider = Facebook::new(
            HttpClient::new(Arc::new(RecordingSleeper::new())),
            Hosts {
                www: "https://www.facebook.com".into(),
                graph: graph.uri(),
                graph_video: video.uri(),
            },
            BOUNCE,
        );
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(provider));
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
            graph,
            video,
            clock,
            dir,
        }
    }

    /// The sign-in endpoints, with `perms` granted.
    async fn mount_sign_in(&self, perms: &[&str]) {
        // Postiz 389-401: code -> short-lived token, GET with query.
        Mock::given(method("GET"))
            .and(path("/v27.0/oauth/access_token"))
            .and(query_param("code", "code-1"))
            .respond_with(ok(
                json!({"access_token": "short-token", "token_type": "bearer", "expires_in": 5183}),
            ))
            .mount(&self.graph)
            .await;
        // Postiz 403-411: short-lived -> long-lived (fb_exchange_token).
        Mock::given(method("GET"))
            .and(path("/v27.0/oauth/access_token"))
            .and(query_param("grant_type", "fb_exchange_token"))
            .respond_with(ok(
                json!({"access_token": USER_TOKEN, "token_type": "bearer", "expires_in": 5184000}),
            ))
            .mount(&self.graph)
            .await;
        let mut data: Vec<Value> = perms
            .iter()
            .map(|p| json!({"permission": p, "status": "granted"}))
            .collect();
        data.push(json!({"permission": "public_profile", "status": "declined"}));
        // Postiz 413-422.
        Mock::given(method("GET"))
            .and(path("/v27.0/me/permissions"))
            .respond_with(ok(json!({ "data": data })))
            .mount(&self.graph)
            .await;
        // Postiz 424-428.
        Mock::given(method("GET"))
            .and(path("/v27.0/me"))
            .respond_with(ok(json!({"id": "u1", "name": "Ursula",
                "picture": {"data": {"url": "https://pic.example/u1"}}})))
            .mount(&self.graph)
            .await;
        // Postiz 464-466, 543-545: /me/accounts, paginated with paging.next.
        let next = format!(
            "{}/v27.0/me/accounts?after=cursor2&access_token={USER_TOKEN}",
            self.graph.uri()
        );
        Mock::given(method("GET"))
            .and(path("/v27.0/me/accounts"))
            .and(query_param("after", "cursor2"))
            .respond_with(ok(json!({"data": [
                // Listed without a token: never granted to the app.
                {"id": "p2", "name": "Not Granted", "username": "notgranted"},
            ]})))
            .with_priority(1)
            .mount(&self.graph)
            .await;
        Mock::given(method("GET"))
            .and(path("/v27.0/me/accounts"))
            .respond_with(ok(json!({
                "data": [{"id": "p1", "name": "Lindqvist Studio", "username": "lindqvist",
                          "access_token": PAGE_TOKEN,
                          "picture": {"data": {"url": "https://pic.example/p1"}}}],
                "paging": {"cursors": {"after": "cursor2"}, "next": next},
            })))
            .mount(&self.graph)
            .await;
    }

    fn app_fields() -> Fields {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!("app-1"));
        f.insert("client_secret".into(), json!("app-secret"));
        f
    }

    /// Plays the browser and the bounce page; returns the outcome and the
    /// sign-in address's query.
    async fn sign_in(&self) -> (Result<ConnectOutcome>, HashMap<String, String>) {
        self.sign_in_with(&[]).await
    }

    /// `sign_in` with sign-in choices (`begin_connect_with`).
    async fn sign_in_with(
        &self,
        options: &[&str],
    ) -> (Result<ConnectOutcome>, HashMap<String, String>) {
        let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
        let start = self
            .posta
            .begin_connect_with("facebook", Self::app_fields(), &options)
            .await
            .unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        let q = query_of(&start.auth_url);
        // The bounce page forwards to the port at the end of `state`.
        redirect(&q, &[("code", "code-1"), ("state", &q["state"])]).await;
        (waiting.await.unwrap(), q)
    }

    async fn connect(&self) -> Channel {
        self.connect_granting(&[
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement",
            "pages_manage_engagement",
        ])
        .await
    }

    /// Signs in (no sign-in choices) with `perms` granted and picks `p1`.
    async fn connect_granting(&self, perms: &[&str]) -> Channel {
        self.mount_sign_in(perms).await;
        match self.sign_in().await.0.unwrap() {
            ConnectOutcome::ChooseAccount {
                session_id,
                accounts,
                ..
            } => {
                assert_eq!(accounts.len(), 2);
                self.posta
                    .choose_accounts(&session_id, vec!["p1".into()])
                    .await
                    .unwrap()
                    .remove(0)
            }
            other => panic!("expected a Page choice, got {other:?}"),
        }
    }

    fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).unwrap())
                .unwrap();
        all[channel].clone()
    }

    async fn requests(&self, m: &str, p: &str) -> Vec<Request> {
        reqs(&self.graph, m, p).await
    }

    async fn create(&self, new: NewPost) -> Vec<Post> {
        self.posta.create_post(new).await.unwrap()
    }

    async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    async fn media(&self, file: std::path::PathBuf) -> String {
        self.posta.import_media(file).await.unwrap().id
    }

    async fn tick_until_done(&self, ids: &[String]) {
        for _ in 0..6 {
            self.posta.tick().await.unwrap();
            let mut done = true;
            for id in ids {
                let s = self.post(id).await.status;
                done &= !matches!(s, PostStatus::Scheduled | PostStatus::Publishing);
            }
            if done {
                return;
            }
        }
    }
}

fn now_post(ch: &str, text: &str, media: Vec<String>, settings: Value) -> NewPost {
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

async fn reqs(server: &MockServer, m: &str, p: &str) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == m && r.url.path() == p)
        .collect()
}

fn q(r: &Request) -> HashMap<String, String> {
    r.url.query_pairs().into_owned().collect()
}

fn header(r: &Request, name: &str) -> String {
    r.headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn json_body(r: &Request) -> Value {
    assert_eq!(header(r, "content-type"), "application/json");
    serde_json::from_slice(&r.body).unwrap()
}

/// The headers and value of one multipart part, by name.
fn part(r: &Request, name: &str) -> Option<(String, Vec<u8>)> {
    assert!(
        header(r, "content-type").starts_with("multipart/form-data; boundary="),
        "{}",
        header(r, "content-type")
    );
    let body = &r.body;
    let needle = format!("name=\"{name}\"");
    let start = find(body, needle.as_bytes(), 0)?;
    let line_start = body[..start]
        .windows(2)
        .rposition(|w| w == b"\r\n")
        .map(|i| i + 2)
        .unwrap_or(0);
    let head_end = find(body, b"\r\n\r\n", start)?;
    let value_start = head_end + 4;
    let value_end = find(body, b"\r\n--", value_start)?;
    Some((
        String::from_utf8_lossy(&body[line_start..head_end]).into_owned(),
        body[value_start..value_end].to_vec(),
    ))
}

fn text_part(r: &Request, name: &str) -> Option<String> {
    part(r, name).map(|(_, v)| String::from_utf8(v).unwrap())
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

fn png(dir: &std::path::Path, name: &str, red: u8) -> std::path::PathBuf {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([red, 10, 10]));
    let p = dir.join(name);
    img.save(&p).unwrap();
    p
}

fn webp(dir: &std::path::Path) -> std::path::PathBuf {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]));
    let p = dir.join("pic.webp");
    img.save(&p).unwrap();
    p
}

/// A file `infer` sniffs as video/mp4 (an `ftyp` box, brand mp42).
fn mp4(dir: &std::path::Path) -> (std::path::PathBuf, Vec<u8>) {
    let mut b = vec![0, 0, 0, 0x18];
    b.extend_from_slice(b"ftypmp42");
    b.extend_from_slice(&[0, 0, 0, 0]);
    b.extend_from_slice(b"mp42isom");
    b.extend_from_slice(&[7u8; 64]);
    let p = dir.join("clip.mp4");
    std::fs::write(&p, &b).unwrap();
    (p, b)
}

async fn mount_feed(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/feed"))
        .respond_with(ok(json!({"id": "p1_100",
            "permalink_url": "https://www.facebook.com/lindqvist/posts/100"})))
        .mount(server)
        .await;
}

/// Photo uploads answer ph1, ph2, ...
async fn mount_photos(server: &MockServer) {
    let n = Arc::new(AtomicU32::new(0));
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/photos"))
        .respond_with(move |_: &Request| {
            let i = n.fetch_add(1, Ordering::SeqCst) + 1;
            ok(json!({"id": format!("ph{i}")}))
        })
        .mount(server)
        .await;
}

// ------------------------------------------------------------------ sign-in

#[tokio::test]
async fn sign_in_exchanges_for_a_long_lived_token_and_stores_the_page_token() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
        "pages_manage_engagement",
    ])
    .await;
    let (out, auth) = fb.sign_in().await;

    // The sign-in address. Postiz 347-364: dialog/oauth with client_id,
    // redirect_uri, state, comma-separated scope, auth_type=rerequest.
    let start = fb
        .posta
        .begin_connect("facebook", Fb::app_fields())
        .await
        .unwrap();
    assert!(
        start
            .auth_url
            .starts_with("https://www.facebook.com/v27.0/dialog/oauth?"),
        "{}",
        start.auth_url
    );
    assert_eq!(start.redirect_uri, BOUNCE);
    fb.posta.cancel_connect(&start.session_id).await.unwrap();
    assert_eq!(auth["client_id"], "app-1");
    assert_eq!(auth["redirect_uri"], BOUNCE);
    // The comment permissions are asked for only with the `comments`
    // choice: Meta refuses the whole sign-in ("Invalid Scopes") when the app
    // lacks a requested permission.
    assert_eq!(
        auth["scope"],
        "pages_show_list,pages_manage_posts,pages_read_engagement"
    );
    assert_eq!(auth["auth_type"], "rerequest");
    assert_eq!(auth["response_type"], "code");
    assert!(!auth.contains_key("code_challenge"), "no PKCE");
    let port: u16 = auth["state"].rsplit('.').next().unwrap().parse().unwrap();
    assert!(port > 0);

    // Code exchange. Postiz 389-401.
    let token_reqs = fb.requests("GET", "/v27.0/oauth/access_token").await;
    assert_eq!(token_reqs.len(), 2);
    let first = q(&token_reqs[0]);
    assert_eq!(
        first,
        HashMap::from([
            ("client_id".into(), "app-1".into()),
            ("redirect_uri".into(), BOUNCE.into()),
            ("client_secret".into(), "app-secret".into()),
            ("code".into(), "code-1".into()),
        ])
    );
    assert!(token_reqs[0].body.is_empty());
    // Long-lived exchange. Postiz 403-411 (Postiz also sends
    // `fields=access_token,expires_in`, which the Graph docs do not list).
    assert_eq!(
        q(&token_reqs[1]),
        HashMap::from([
            ("grant_type".into(), "fb_exchange_token".into()),
            ("client_id".into(), "app-1".into()),
            ("client_secret".into(), "app-secret".into()),
            ("fb_exchange_token".into(), "short-token".into()),
        ])
    );
    assert!(
        fb.requests("POST", "/v27.0/oauth/access_token")
            .await
            .is_empty()
    );

    // Permissions and profile with the long-lived token. Postiz 413-428.
    let perms = fb.requests("GET", "/v27.0/me/permissions").await;
    assert_eq!(perms.len(), 1);
    assert_eq!(q(&perms[0])["access_token"], USER_TOKEN);
    let me = fb.requests("GET", "/v27.0/me").await;
    assert_eq!(
        q(&me[0]),
        HashMap::from([
            ("fields".into(), "id,name,picture".into()),
            ("access_token".into(), USER_TOKEN.into()),
        ])
    );

    // The Page list, both pages of it. Postiz 464-466.
    let accounts = match out.unwrap() {
        ConnectOutcome::ChooseAccount { accounts, .. } => accounts,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        accounts
            .iter()
            .map(|a| (a.id.as_str(), a.name.as_str()))
            .collect::<Vec<_>>(),
        [("p1", "Lindqvist Studio"), ("p2", "Not Granted")]
    );
    assert_eq!(
        accounts[0].avatar_url.as_deref(),
        Some("https://pic.example/p1")
    );
    let pages = fb.requests("GET", "/v27.0/me/accounts").await;
    assert_eq!(pages.len(), 2);
    assert_eq!(
        q(&pages[0]),
        HashMap::from([
            (
                "fields".into(),
                "id,username,name,access_token,picture.type(large)".into()
            ),
            ("limit".into(), "100".into()),
            ("access_token".into(), USER_TOKEN.into()),
        ])
    );
    assert_eq!(q(&pages[1])["after"], "cursor2");
    // The token's description is read too (it names no other Page here).
    assert_eq!(fb.requests("GET", "/v27.0/debug_token").await.len(), 1);
}

#[tokio::test]
async fn chosen_page_becomes_a_channel_with_its_page_token() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    assert_eq!(ch.provider, "facebook");
    assert_eq!(ch.name, "Lindqvist Studio");
    let s = fb.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!(PAGE_TOKEN));
    assert_eq!(s["userAccessToken"], json!(USER_TOKEN));
    assert_eq!(s["pageId"], json!("p1"));
    // Postiz 435: expires in 59 days.
    assert_eq!(s["expiresAt"], json!((t0() + D::days(59)).timestamp()));
    assert!(s.get("refreshToken").is_none());
    assert_eq!(s["app"]["client_id"], json!("app-1"));
    assert_eq!(s["app"]["client_secret"], json!("app-secret"));
    // select_account looked the Page up again (Postiz 543-545).
    assert_eq!(fb.requests("GET", "/v27.0/me/accounts").await.len(), 4);
    assert_eq!(fb.requests("GET", "/v27.0/debug_token").await.len(), 2);
}

#[tokio::test]
async fn missing_permission_stops_the_sign_in() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&["pages_show_list", "pages_read_engagement"])
        .await;
    let err = fb.sign_in().await.0.unwrap_err().to_string();
    assert!(err.contains("did not grant pages_manage_posts"), "{err}");
    assert!(fb.requests("GET", "/v27.0/me/accounts").await.is_empty());
}

#[tokio::test]
async fn comments_choice_asks_for_both_comment_permissions() {
    let fb = Fb::new().await;
    let info = fb.posta.providers().await.remove(0);
    let opts = info.oauth.unwrap().optional_scopes;
    assert_eq!(opts.len(), 2);
    // The second choice is statistics (analytics.rs tests cover it).
    assert_eq!(opts[1].key, "analytics");
    assert_eq!(opts[1].scopes, ["read_insights"]);
    assert_eq!(opts[0].key, "comments");
    assert_eq!(opts[0].label, "Comments: post and reply");
    assert_eq!(
        opts[0].scopes,
        ["pages_manage_engagement", "pages_read_user_content"]
    );

    // pages_read_user_content was not granted: connected anyway, without
    // the choice, and the outcome says so.
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
        "pages_manage_engagement",
    ])
    .await;
    let (out, auth) = fb.sign_in_with(&["comments"]).await;
    assert_eq!(
        auth["scope"],
        "pages_show_list,pages_manage_posts,pages_read_engagement,pages_manage_engagement,pages_read_user_content"
    );
    let ConnectOutcome::ChooseAccount {
        session_id,
        declined,
        ..
    } = out.unwrap()
    else {
        panic!("expected a Page choice");
    };
    assert_eq!(declined.len(), 1);
    assert_eq!(declined[0].key, "comments");
    assert_eq!(declined[0].permissions, ["pages_read_user_content"]);
    assert_eq!(
        declined[0].message,
        "Connected without “Comments: post and reply”: pages_read_user_content was not granted at sign-in. To turn it on later, add pages_read_user_content to your Meta app, then reconnect the channel in Channels with that choice ticked."
    );
    assert_eq!(
        declined[0].message_coded.as_ref().unwrap().code,
        "option_not_granted"
    );
    let ch = fb
        .posta
        .choose_accounts(&session_id, vec!["p1".into()])
        .await
        .unwrap()
        .remove(0);
    // A reconnect starts with no choice ticked: comments were asked for,
    // not granted.
    assert!(fb.posta.granted_options(&ch.id).await.unwrap().is_empty());

    // An unknown choice is refused before anything is opened.
    let err = fb
        .posta
        .begin_connect_with("facebook", Fb::app_fields(), &["polls".into()])
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
}

/// A reconnect starts with the choices whose permissions were all granted
/// last time: comments needs both of its permissions.
#[tokio::test]
async fn reconnect_starts_with_the_granted_choices() {
    let fb = Fb::new().await;
    let partly = fb.connect().await;
    assert!(
        fb.posta
            .granted_options(&partly.id)
            .await
            .unwrap()
            .is_empty()
    );

    let fb = Fb::new().await;
    let ch = fb
        .connect_granting(&[
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement",
            "read_insights",
        ])
        .await;
    assert_eq!(
        fb.posta.granted_options(&ch.id).await.unwrap(),
        ["analytics"]
    );

    let fb = Fb::new().await;
    let ch = fb
        .connect_granting(&[
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement",
            "pages_manage_engagement",
            "pages_read_user_content",
            "read_insights",
        ])
        .await;
    assert_eq!(
        fb.posta.granted_options(&ch.id).await.unwrap(),
        ["comments", "analytics"]
    );
}

#[tokio::test]
async fn granted_permissions_are_kept_with_the_channel() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    assert_eq!(
        fb.secrets(&ch.id)["grantedScopes"],
        json!([
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement",
            "pages_manage_engagement"
        ])
    );
}

fn thread_post(ch: &str) -> NewPost {
    let mut new = now_post(ch, "root", vec![], json!({}));
    new.thread = vec![ThreadItem {
        content: "a reply".into(),
        ..Default::default()
    }];
    new
}

#[tokio::test]
async fn thread_without_the_comment_permission_is_refused_before_posting() {
    let fb = Fb::new().await;
    let ch = fb
        .connect_granting(&[
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement",
        ])
        .await;
    // A plain post is fine.
    fb.posta
        .validate_post(&now_post(&ch.id, "hello", vec![], json!({})))
        .await
        .unwrap();
    // A thread is refused, with what to do.
    let err = fb
        .posta
        .create_post(thread_post(&ch.id))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Reconnect it in Channels with \"Comments: post and reply\" turned on"),
        "{err}"
    );
    let checks = fb
        .posta
        .validate_post_all(&thread_post(&ch.id))
        .await
        .unwrap();
    assert_eq!(checks[0].problems.len(), 1);
    assert_eq!(checks[0].problems[0].post_index, Some(1));
    assert!(
        fb.posta
            .list_posts(None, None, None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn channels_connected_before_permissions_were_kept_still_take_threads() {
    let fb = Fb::new().await;
    let ch = fb
        .connect_granting(&[
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement",
        ])
        .await;
    // A channel from an earlier version: nothing recorded. Those sign-ins
    // required pages_manage_engagement, and otherwise Facebook decides.
    let file = fb.dir.path().join("secrets.json");
    let mut all: HashMap<String, serde_json::Map<String, Value>> =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    all.get_mut(&ch.id).unwrap().remove("grantedScopes");
    std::fs::write(&file, serde_json::to_vec(&all).unwrap()).unwrap();
    fb.posta.validate_post(&thread_post(&ch.id)).await.unwrap();
}

#[tokio::test]
async fn page_without_a_token_cannot_be_chosen() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
        "pages_manage_engagement",
    ])
    .await;
    let sid = match fb.sign_in().await.0.unwrap() {
        ConnectOutcome::ChooseAccount { session_id, .. } => session_id,
        other => panic!("{other:?}"),
    };
    let err = fb
        .posta
        .choose_accounts(&sid, vec!["p2".into()])
        .await
        .unwrap_err()
        .to_string();
    // Postiz 583-587.
    assert!(err.contains("no permission to manage this Page"), "{err}");
    assert!(fb.posta.channels().await.unwrap().is_empty());
}

/// `/me/accounts` answers `{"data":[]}` (seen live on 2026-12-10 with
/// Facebook Login for Business), ahead of `mount_sign_in`'s list.
async fn mount_empty_page_list(fb: &Fb) {
    Mock::given(method("GET"))
        .and(path("/v27.0/me/accounts"))
        .respond_with(ok(json!({"data": []})))
        .with_priority(2)
        .mount(&fb.graph)
        .await;
}

/// `debug_token` for the user token, answering `granular_scopes`.
async fn mount_debug_token(fb: &Fb, granular: Value) {
    Mock::given(method("GET"))
        .and(path("/v27.0/debug_token"))
        .and(query_param("input_token", USER_TOKEN))
        .and(query_param("access_token", USER_TOKEN))
        .respond_with(ok(json!({"data": {
            "app_id": "app-1", "type": "USER", "is_valid": true,
            "granular_scopes": granular,
        }})))
        .mount(&fb.graph)
        .await;
}

const PAGE_FIELDS: &str = "id,username,name,access_token,picture.type(large)";

#[tokio::test]
async fn empty_page_list_falls_back_to_the_pages_the_sign_in_covers() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
    ])
    .await;
    mount_empty_page_list(&fb).await;
    mount_debug_token(
        &fb,
        json!([
            {"scope": "pages_show_list", "target_ids": ["p1"]},
            {"scope": "pages_manage_posts", "target_ids": ["p1"]},
            {"scope": "public_profile"},
        ]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/v27.0/p1"))
        .and(query_param("fields", PAGE_FIELDS))
        .and(query_param("access_token", USER_TOKEN))
        .respond_with(ok(json!({"id": "p1", "name": "Lindqvist Studio",
            "username": "lindqvist", "access_token": PAGE_TOKEN,
            "picture": {"data": {"url": "https://pic.example/p1"}}})))
        .mount(&fb.graph)
        .await;
    let sid = match fb.sign_in().await.0.unwrap() {
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts,
            ..
        } => {
            assert_eq!(
                accounts
                    .iter()
                    .map(|a| (a.id.as_str(), a.name.as_str()))
                    .collect::<Vec<_>>(),
                [("p1", "Lindqvist Studio")]
            );
            session_id
        }
        other => panic!("{other:?}"),
    };
    let debug = fb.requests("GET", "/v27.0/debug_token").await;
    assert_eq!(debug.len(), 1);
    assert_eq!(
        q(&debug[0]),
        HashMap::from([
            ("input_token".into(), USER_TOKEN.into()),
            ("access_token".into(), USER_TOKEN.into()),
        ])
    );
    let ch = fb
        .posta
        .choose_accounts(&sid, vec!["p1".into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(ch.name, "Lindqvist Studio");
    assert_eq!(fb.secrets(&ch.id)["accessToken"], json!(PAGE_TOKEN));
}

/// Seen live: Pages held through a business portfolio were ticked in the
/// dialog but left out of `/me/accounts`; the token still covers them.
#[tokio::test]
async fn pages_left_out_of_the_page_list_are_added_from_the_sign_in() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
    ])
    .await;
    // The sign-in's Page list names p1 and p2; the token covers p9 too.
    mount_debug_token(
        &fb,
        json!([
            {"scope": "pages_show_list", "target_ids": ["p1", "p9"]},
            {"scope": "public_profile"},
        ]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/v27.0/p9"))
        .and(query_param("fields", PAGE_FIELDS))
        .respond_with(ok(json!({"id": "p9", "name": "Portfolio Page",
            "access_token": "page-9-token"})))
        .mount(&fb.graph)
        .await;
    let sid = match fb.sign_in().await.0.unwrap() {
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts,
            ..
        } => {
            assert_eq!(
                accounts
                    .iter()
                    .map(|a| (a.id.as_str(), a.name.as_str()))
                    .collect::<Vec<_>>(),
                [
                    ("p1", "Lindqvist Studio"),
                    ("p2", "Not Granted"),
                    ("p9", "Portfolio Page")
                ]
            );
            session_id
        }
        other => panic!("{other:?}"),
    };
    // p1 was listed already: only p9 is read by id.
    assert!(fb.requests("GET", "/v27.0/p1").await.is_empty());
    let ch = fb
        .posta
        .choose_accounts(&sid, vec!["p9".into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(ch.name, "Portfolio Page");
    assert_eq!(fb.secrets(&ch.id)["accessToken"], json!("page-9-token"));
}

#[tokio::test]
async fn empty_page_list_without_pages_in_debug_token_keeps_the_plain_message() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
    ])
    .await;
    mount_empty_page_list(&fb).await;
    mount_debug_token(&fb, json!([{"scope": "pages_show_list"}])).await;
    let err = fb.sign_in().await.0.unwrap_err().to_string();
    assert!(err.contains("has no accounts Posta can post to"), "{err}");
    assert_eq!(fb.requests("GET", "/v27.0/debug_token").await.len(), 1);
    assert!(fb.requests("GET", "/v27.0/p1").await.is_empty());
}

#[tokio::test]
async fn empty_page_list_with_debug_token_failing_keeps_the_plain_message() {
    let fb = Fb::new().await;
    fb.mount_sign_in(&[
        "pages_show_list",
        "pages_manage_posts",
        "pages_read_engagement",
    ])
    .await;
    mount_empty_page_list(&fb).await;
    Mock::given(method("GET"))
        .and(path("/v27.0/debug_token"))
        .respond_with(fb_error(400, "(#100) Missing Permission", 100, None))
        .mount(&fb.graph)
        .await;
    let err = fb.sign_in().await.0.unwrap_err().to_string();
    assert!(err.contains("has no accounts Posta can post to"), "{err}");
    assert!(fb.requests("GET", "/v27.0/p1").await.is_empty());
}

#[tokio::test]
async fn declined_dialog_is_reported() {
    let fb = Fb::new().await;
    let start = fb
        .posta
        .begin_connect("facebook", Fb::app_fields())
        .await
        .unwrap();
    let p = fb.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    let qq = query_of(&start.auth_url);
    redirect(&qq, &[("error", "access_denied"), ("state", &qq["state"])]).await;
    let err = waiting.await.unwrap().unwrap_err().to_string();
    assert!(err.contains("declined"), "{err}");
    assert!(fb.graph.received_requests().await.unwrap().is_empty());
}

// --------------------------------------------------------------- publishing

#[tokio::test]
async fn text_post_goes_to_the_feed() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "<p>Hello <strong>Page</strong></p>",
            vec![],
            json!({}),
        ))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();

    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.facebook.com/lindqvist/posts/100")
    );
    // Postiz 1113-1131: POST /{page}/feed?access_token&fields=id,permalink_url
    // with JSON {message, published: true}.
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(feed.len(), 1);
    assert_eq!(
        q(&feed[0]),
        HashMap::from([
            ("access_token".into(), PAGE_TOKEN.into()),
            ("fields".into(), "id,permalink_url".into()),
        ])
    );
    // editor = 'normal': bold as Unicode letters, paragraphs as lines.
    assert_eq!(
        json_body(&feed[0]),
        json!({"message": "Hello 𝗣𝗮𝗴𝗲", "published": true})
    );
}

#[tokio::test]
async fn link_post_sends_the_link() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "Read this",
            vec![],
            json!({"url": "https://example.com/article"}),
        ))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    assert_eq!(fb.post(&p.id).await.status, PostStatus::Published);
    // Postiz 1123-1125: `link` from settings.url.
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(
        json_body(&feed[0]),
        json!({"message": "Read this", "link": "https://example.com/article", "published": true})
    );
}

#[tokio::test]
async fn photos_are_uploaded_unpublished_and_attached() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    mount_photos(&fb.graph).await;
    let a = png(fb.dir.path(), "a.png", 10);
    let b = png(fb.dir.path(), "b.png", 200);
    let ma = fb.media(a.clone()).await;
    let mb = fb.media(b.clone()).await;
    let p = fb
        .create(now_post(&ch.id, "two pics", vec![ma, mb], json!({})))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);

    // Postiz 1081-1094 posts {url, published: false} as JSON; a desktop app
    // has no URL, so the bytes go as multipart `source` (page/photos
    // reference: "Attach the photo as multipart/form-data").
    let photos = fb.requests("POST", "/v27.0/p1/photos").await;
    assert_eq!(photos.len(), 2);
    for (r, file) in photos.iter().zip([&a, &b]) {
        assert_eq!(
            q(r),
            HashMap::from([("access_token".into(), PAGE_TOKEN.into())])
        );
        assert_eq!(text_part(r, "published").as_deref(), Some("false"));
        assert_eq!(text_part(r, "temporary"), None, "only for scheduled posts");
        let (head, bytes) = part(r, "source").unwrap();
        assert!(head.contains("filename=\""), "{head}");
        assert!(head.contains("Content-Type: image/png"), "{head}");
        assert_eq!(bytes, std::fs::read(file).unwrap());
    }
    // Postiz 1120-1122: attached_media [{media_fbid}].
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(
        json_body(&feed[0]),
        json!({
            "message": "two pics",
            "attached_media": [{"media_fbid": "ph1"}, {"media_fbid": "ph2"}],
            "published": true
        })
    );
}

async fn mount_video(fb: &Fb) {
    Mock::given(method("POST"))
        .and(path("/v27.0/app-1/uploads"))
        .respond_with(ok(json!({"id": "upload:sess1"})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("POST"))
        .and(path("/v27.0/upload:sess1"))
        .respond_with(ok(json!({"h": "handle-1"})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/videos"))
        .respond_with(ok(json!({"id": "v77"})))
        .mount(&fb.video)
        .await;
}

#[tokio::test]
async fn video_uses_the_resumable_upload() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_video(&fb).await;
    let (file, bytes) = mp4(fb.dir.path());
    let m = fb.media(file).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "watch",
            vec![m],
            json!({"title": "My clip"}),
        ))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    // Postiz 1056: the release URL is /reel/{id}.
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.facebook.com/reel/v77")
    );

    // Video API publishing guide, step 1: POST /{app-id}/uploads with
    // file_name, file_length, file_type and the user token.
    let start = fb.requests("POST", "/v27.0/app-1/uploads").await;
    assert_eq!(start.len(), 1);
    let sq = q(&start[0]);
    assert!(sq["file_name"].ends_with(".mp4"), "{sq:?}");
    assert_eq!(sq["file_length"], bytes.len().to_string());
    assert_eq!(sq["file_type"], "video/mp4");
    assert_eq!(sq["access_token"], USER_TOKEN);
    assert_eq!(sq.len(), 4);
    assert!(start[0].body.is_empty());
    // Step 2: POST /upload:{session} with `Authorization: OAuth`, file_offset
    // 0 and the raw bytes.
    let up = fb.requests("POST", "/v27.0/upload:sess1").await;
    assert_eq!(up.len(), 1);
    assert_eq!(
        header(&up[0], "authorization"),
        format!("OAuth {USER_TOKEN}")
    );
    assert_eq!(header(&up[0], "file_offset"), "0");
    assert!(up[0].url.query().is_none());
    assert_eq!(up[0].body, bytes);
    // Step 3, on graph-video: multipart with the Page token and the handle.
    // Postiz 1037-1050 sends {file_url, description, title, published: true}.
    let pubs = reqs(&fb.video, "POST", "/v27.0/p1/videos").await;
    assert_eq!(pubs.len(), 1);
    let r = &pubs[0];
    assert!(r.url.query().is_none());
    assert_eq!(text_part(r, "access_token").as_deref(), Some(PAGE_TOKEN));
    assert_eq!(text_part(r, "description").as_deref(), Some("watch"));
    assert_eq!(text_part(r, "title").as_deref(), Some("My clip"));
    assert_eq!(
        text_part(r, "fbuploader_video_file_chunk").as_deref(),
        Some("handle-1")
    );
    assert_eq!(text_part(r, "published").as_deref(), Some("true"));
    assert_eq!(text_part(r, "scheduled_publish_time"), None);
    // Nothing went to the feed.
    assert!(fb.requests("POST", "/v27.0/p1/feed").await.is_empty());
}

#[tokio::test]
async fn thread_replies_are_comments_on_the_previous_post() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1_100/comments"))
        .respond_with(ok(json!({"id": "p1_100_c1",
            "permalink_url": "https://www.facebook.com/c1"})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1_100_c1/comments"))
        .respond_with(ok(json!({"id": "p1_100_c2"})))
        .mount(&fb.graph)
        .await;
    let pic = png(fb.dir.path(), "reply.png", 50);
    let m = fb.media(pic.clone()).await;
    let mut new = now_post(&ch.id, "root", vec![], json!({}));
    new.thread = vec![
        ThreadItem {
            content: "first reply".into(),
            ..Default::default()
        },
        ThreadItem {
            content: "with a photo".into(),
            media: vec![m],
            ..Default::default()
        },
    ];
    let posts = fb.create(new).await;
    let ids: Vec<String> = posts.iter().map(|p| p.id.clone()).collect();
    fb.tick_until_done(&ids).await;
    for id in &ids {
        let p = fb.post(id).await;
        assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    }

    // Postiz 1212-1231: POST /{lastCommentId || postId}/comments with
    // fields=id,permalink_url and JSON {message}.
    let c1 = fb.requests("POST", "/v27.0/p1_100/comments").await;
    assert_eq!(c1.len(), 1);
    assert_eq!(
        q(&c1[0]),
        HashMap::from([
            ("access_token".into(), PAGE_TOKEN.into()),
            ("fields".into(), "id,permalink_url".into()),
        ])
    );
    assert_eq!(json_body(&c1[0]), json!({"message": "first reply"}));
    // The photo comment: Postiz sends `attachment_url`; here the photo goes
    // as multipart `source` (object/comments reference).
    let c2 = fb.requests("POST", "/v27.0/p1_100_c1/comments").await;
    assert_eq!(c2.len(), 1);
    assert_eq!(q(&c2[0])["access_token"], PAGE_TOKEN);
    assert_eq!(
        text_part(&c2[0], "message").as_deref(),
        Some("with a photo")
    );
    let (head, bytes) = part(&c2[0], "source").unwrap();
    assert!(head.contains("Content-Type: image/png"), "{head}");
    assert_eq!(bytes, std::fs::read(&pic).unwrap());
    // No permalink in the answer: the reply links to its parent.
    let last = fb.post(&ids[2]).await;
    assert_eq!(
        last.release_url.as_deref(),
        Some("https://www.facebook.com/c1")
    );
}

// ------------------------------------------------- platform-side scheduling

#[tokio::test]
async fn far_enough_posts_are_scheduled_on_facebook() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    mount_photos(&fb.graph).await;
    let at = t0() + D::hours(2);
    let m = fb.media(png(fb.dir.path(), "s.png", 1)).await;
    let mut new = now_post(&ch.id, "later", vec![m], json!({}));
    new.mode = PostMode::Schedule;
    new.publish_at = Some(at);
    let p = fb.create(new).await.remove(0);
    assert_eq!(p.send_from, SendFrom::Platform);
    fb.posta.tick().await.unwrap();

    // Pages API posts guide: published=false with scheduled_publish_time;
    // page/photos: "If the photo is used in a scheduled post, temporary=true
    // must be used." (Postiz never schedules on Facebook.)
    let photos = fb.requests("POST", "/v27.0/p1/photos").await;
    assert_eq!(text_part(&photos[0], "published").as_deref(), Some("false"));
    assert_eq!(text_part(&photos[0], "temporary").as_deref(), Some("true"));
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(feed.len(), 1);
    assert_eq!(
        json_body(&feed[0]),
        json!({
            "message": "later",
            "attached_media": [{"media_fbid": "ph1"}],
            "published": false,
            "scheduled_publish_time": at.timestamp(),
        })
    );
    assert_eq!(fb.post(&p.id).await.status, PostStatus::Scheduled);
    fb.clock.set(at);
    fb.posta.tick().await.unwrap();
    assert_eq!(fb.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(fb.requests("POST", "/v27.0/p1/feed").await.len(), 1);
}

#[tokio::test]
async fn scheduled_video_is_handed_over_with_its_time() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_video(&fb).await;
    let at = t0() + D::days(3);
    let m = fb.media(mp4(fb.dir.path()).0).await;
    let mut new = now_post(&ch.id, "soon", vec![m], json!({}));
    new.mode = PostMode::Schedule;
    new.publish_at = Some(at);
    let p = fb.create(new).await.remove(0);
    fb.posta.tick().await.unwrap();
    assert_eq!(fb.post(&p.id).await.status, PostStatus::Scheduled);
    let pubs = reqs(&fb.video, "POST", "/v27.0/p1/videos").await;
    assert_eq!(pubs.len(), 1);
    assert_eq!(text_part(&pubs[0], "published").as_deref(), Some("false"));
    assert_eq!(
        text_part(&pubs[0], "scheduled_publish_time"),
        Some(at.timestamp().to_string())
    );
    assert_eq!(text_part(&pubs[0], "title"), None);
}

#[tokio::test]
async fn soon_posts_are_sent_from_this_computer() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    let at = t0() + D::minutes(5);
    let mut new = now_post(&ch.id, "soon", vec![], json!({}));
    new.mode = PostMode::Schedule;
    new.publish_at = Some(at);
    let p = fb.create(new).await.remove(0);
    assert_eq!(p.send_from, SendFrom::ThisComputer);
    fb.clock.set(at);
    fb.posta.tick().await.unwrap();
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(
        json_body(&feed[0]),
        json!({"message": "soon", "published": true})
    );
}

// ------------------------------------------------------- tokens and errors

#[tokio::test]
async fn expired_sign_in_asks_for_a_reconnect() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    // 59 days later the stored token is due; Facebook has no refresh.
    fb.clock.advance(D::days(59));
    let p = fb
        .create(now_post(&ch.id, "late", vec![], json!({})))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error.unwrap().contains("Reconnect"),
        "reconnect message"
    );
    assert!(fb.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert!(fb.requests("POST", "/v27.0/p1/feed").await.is_empty());
}

async fn publish_against(fb: &Fb, ch: &Channel, resp: ResponseTemplate) -> Post {
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/feed"))
        .respond_with(resp)
        .mount(&fb.graph)
        .await;
    let p = fb
        .create(now_post(&ch.id, "x", vec![], json!({})))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    fb.post(&p.id).await
}

#[tokio::test]
async fn invalid_token_disconnects_the_channel() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    let got = publish_against(
        &fb,
        &ch,
        fb_error(
            400,
            "Error validating access token: The session has been invalidated",
            190,
            Some(460),
        ),
    )
    .await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some("Facebook no longer accepts this sign-in. Reconnect the Facebook Page channel")
    );
    assert!(fb.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert_eq!(fb.requests("POST", "/v27.0/p1/feed").await.len(), 1);
}

#[tokio::test]
async fn missing_page_permission_fails_the_post() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    let got = publish_against(
        &fb,
        &ch,
        fb_error(
            403,
            "(#200) The user hasn't authorized the application",
            200,
            None,
        ),
    )
    .await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .unwrap()
            .starts_with("Facebook rejected the post due to missing permissions")
    );
    assert!(!fb.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn unclassified_refusal_keeps_facebooks_message() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    let got = publish_against(&fb, &ch, fb_error(400, "Invalid parameter", 100, None)).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(
        got.error.as_deref(),
        Some("HTTP 400: Invalid parameter"),
        "the shared helper reads Facebook's nested error.message"
    );
    assert_eq!(fb.requests("POST", "/v27.0/p1/feed").await.len(), 1);
}

#[tokio::test]
async fn posting_too_fast_is_retried() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    // Two refusals with subcode 1390008, then success (Postiz: 'retry').
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/feed"))
        .respond_with(fb_error(
            400,
            "Temporarily blocked for policies violations",
            368,
            Some(1390008),
        ))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&fb.graph)
        .await;
    mount_feed(&fb.graph).await;
    let p = fb
        .create(now_post(&ch.id, "x", vec![], json!({})))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(feed.len(), 3);
    for r in &feed {
        assert_eq!(json_body(r), json!({"message": "x", "published": true}));
    }
}

#[tokio::test]
async fn photo_rejection_fails_before_the_feed_post() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/photos"))
        .respond_with(fb_error(400, "Invalid image", 100, Some(1366046)))
        .mount(&fb.graph)
        .await;
    let m = fb.media(png(fb.dir.path(), "big.png", 3)).await;
    let p = fb
        .create(now_post(&ch.id, "x", vec![m], json!({})))
        .await
        .remove(0);
    fb.posta.tick().await.unwrap();
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .unwrap()
            .starts_with("Photos should be smaller than 4 MB")
    );
    assert!(fb.requests("POST", "/v27.0/p1/feed").await.is_empty());
}

/// Postiz `handleErrors`, line by line (facebook.provider.ts 108-333).
#[test]
fn error_texts_map_like_postiz() {
    let body = |code: u32, sub: u32, msg: &str| {
        json!({"error": {"message": msg, "code": code, "error_subcode": sub}}).to_string()
    };
    let kind = |c: Option<Classified>| match c {
        Some(Classified::Disconnect(_)) => "reconnect",
        Some(Classified::BadBody(_)) => "bad",
        Some(Classified::Retry(_)) => "retry",
        Some(Classified::Unclear(_)) => "unclear",
        Some(Classified::RefreshToken(_)) => "refresh",
        None => "none",
    };
    let cases: &[(&str, u16, &str)] = &[
        ("Error validating access token: expired", 400, "reconnect"),
        ("REVOKED_ACCESS_TOKEN", 400, "reconnect"),
        (
            "Unpublished posts must be posted to a page as the page itself",
            400,
            "reconnect",
        ),
        ("(#200) Permissions error", 403, "bad"),
        ("x 1366046", 400, "bad"),
        ("x 1390008", 400, "retry"),
        ("x 1346003", 400, "bad"),
        ("x 1404006", 400, "bad"),
        ("x 2069019", 400, "bad"),
        ("x 1404102", 400, "bad"),
        ("x 1404078", 400, "reconnect"),
        ("x 1366051", 400, "bad"),
        ("x 1609008", 400, "bad"),
        ("x 2061006", 400, "bad"),
        ("x 1349125", 400, "bad"),
        ("x 1404112", 400, "bad"),
        ("Name parameter too long", 400, "bad"),
        ("x 1363047", 500, "bad"),
        ("x 1609010", 500, "bad"),
        ("x 4854002", 400, "bad"),
        ("(#100) No permission to publish the video", 400, "bad"),
        (
            "pages_manage_posts must be granted before impersonating",
            400,
            "reconnect",
        ),
        ("Sorry, something went wrong", 500, "unclear"),
    ];
    for (text, status, want) in cases {
        let c = facebook::classify(&body(1, 0, text), *status);
        assert_eq!(kind(c), *want, "{text}");
    }
    // Subcode checks.
    assert_eq!(
        kind(facebook::classify(&body(1, 459, "checkpoint"), 400)),
        "bad"
    );
    assert_eq!(kind(facebook::classify(&body(1, 492, "role"), 400)), "bad");
    assert_eq!(
        kind(facebook::classify(
            &body(100, 33, "Object does not exist"),
            400
        )),
        "bad"
    );
    assert_eq!(
        kind(facebook::classify(&body(190, 490, "x"), 400)),
        "reconnect"
    );
    // Postiz matches a bare "490" anywhere; here only the subcode counts.
    assert_eq!(
        kind(facebook::classify(&body(1, 0, "id 14900 failed"), 500)),
        "none"
    );
    // Postiz: a 401 is bad-body, not a refresh.
    assert_eq!(kind(facebook::classify("{}", 401)), "bad");
    // Unclassified: left to the shared rules (4xx keeps Facebook's nested
    // message through `platform_message`; 429/5xx are retried).
    assert_eq!(
        kind(facebook::classify(&body(100, 0, "Bad thing"), 400)),
        "none"
    );
    assert_eq!(
        posta_core::providers::http::platform_message(&body(100, 0, "Bad thing")),
        "Bad thing"
    );
    assert_eq!(kind(facebook::classify(&body(4, 0, "limit"), 429)), "none");
    assert_eq!(kind(facebook::classify(&body(2, 0, "down"), 500)), "none");
    assert_eq!(kind(facebook::classify("not json", 400)), "none");
}

// --------------------------------------------------------------- validation

#[tokio::test]
async fn media_rules_are_checked_before_scheduling() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    let pic = fb.media(png(fb.dir.path(), "v.png", 9)).await;
    let vid = fb.media(mp4(fb.dir.path()).0).await;
    let wp = fb.media(webp(fb.dir.path())).await;
    let err = |r: Result<()>| r.unwrap_err().to_string();

    let mixed = now_post(&ch.id, "x", vec![vid.clone(), pic.clone()], json!({}));
    assert_eq!(
        err(fb.posta.validate_post(&mixed).await),
        "Facebook Page: a Facebook post can have one video, or photos, but not both"
    );
    let webp_post = now_post(&ch.id, "x", vec![wp], json!({}));
    assert!(
        err(fb.posta.validate_post(&webp_post).await)
            .contains("JPEG, PNG, GIF, BMP and TIFF photos, not image/webp")
    );
    let bad_link = now_post(&ch.id, "x", vec![], json!({"url": "example.com"}));
    assert!(err(fb.posta.validate_post(&bad_link).await).contains("http:// or https://"));
    let empty = now_post(&ch.id, "  ", vec![], json!({}));
    assert!(err(fb.posta.validate_post(&empty).await).contains("empty"));
    let long = now_post(&ch.id, &"a".repeat(63207), vec![], json!({}));
    assert!(err(fb.posta.validate_post(&long).await).contains("at most 63206"));
    let fine = now_post(&ch.id, &"a".repeat(63206), vec![], json!({}));
    fb.posta.validate_post(&fine).await.unwrap();

    let mut video_reply = now_post(&ch.id, "x", vec![], json!({}));
    video_reply.thread.push(ThreadItem {
        content: "r".into(),
        media: vec![vid.clone()],
        ..Default::default()
    });
    assert!(
        err(fb.posta.validate_post(&video_reply).await).contains("comments can't contain a video")
    );
    let mut two_photo_reply = now_post(&ch.id, "x", vec![], json!({}));
    two_photo_reply.thread.push(ThreadItem {
        content: "r".into(),
        media: vec![pic.clone(), pic.clone()],
        ..Default::default()
    });
    assert!(err(fb.posta.validate_post(&two_photo_reply).await).contains("at most one photo"));
    // Nothing was sent.
    assert!(fb.requests("POST", "/v27.0/p1/feed").await.is_empty());
}

#[tokio::test]
async fn description_declares_browser_sign_in_and_platform_scheduling() {
    let fb = Fb::new().await;
    let info = fb.posta.providers().await.remove(0);
    assert_eq!(info.id, "facebook");
    assert_eq!(info.name, "Facebook Page");
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert_eq!(info.editor, "normal");
    assert!(info.account_selection);
    assert!(!info.needs_media_host, "media is uploaded as bytes");
    assert!(info.supports_threads && info.supports_media);
    assert_eq!(
        info.platform_scheduling,
        Some(PlatformScheduling {
            min_lead_minutes: 10,
            max_lead_minutes: 43200
        })
    );
    let v = serde_json::to_value(&info).unwrap();
    assert_eq!(v["oauth"]["redirectUri"], json!(BOUNCE));
    assert_eq!(v["oauth"]["anyPort"], json!(false));
    assert_eq!(
        v["oauth"]["scopes"],
        json!([
            "pages_show_list",
            "pages_manage_posts",
            "pages_read_engagement"
        ])
    );
    assert_eq!(v["oauth"]["optionalScopes"][0]["key"], json!("comments"));
    assert_eq!(v["fields"][0]["key"], json!("client_id"));
    assert_eq!(v["fields"][1]["key"], json!("client_secret"));
    assert_eq!(v["fields"][1]["required"], json!(true));
    let keys: Vec<&str> = v["settingsFields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        [
            "post_type",
            "url",
            "title",
            "text_format_preset_id",
            "made_with_ai"
        ]
    );
}

#[tokio::test]
async fn registered_by_default() {
    let r = ProviderRegistry::with_env(&posta_core::providers::ProviderEnv {
        http: HttpClient::default(),
        mock_enabled: false,
    });
    let p = r.get("facebook").expect("facebook is registered");
    let spec = p.oauth().unwrap();
    assert_eq!(spec.auth_url, "https://www.facebook.com/v27.0/dialog/oauth");
    assert_eq!(
        spec.token_url,
        "https://graph.facebook.com/v27.0/oauth/access_token"
    );
}

// ------------------------------------------- additions 0.15: per-platform extras
//
// Postiz: facebook.provider.ts (stories 620-840, background 1094-1181, AI
// label 911-1018) and dtos/posts/providers-settings/facebook.dto.ts.

impl Fb {
    /// Ticks, then moves the clock 20 seconds, until the posts leave
    /// `scheduled` / `publishing` (pending checks included), at most `n`
    /// times.
    async fn settle(&self, ids: &[&str], n: usize) {
        for _ in 0..n {
            self.posta.tick().await.unwrap();
            let mut done = true;
            for id in ids {
                let s = self.post(id).await.status;
                done &= !matches!(s, PostStatus::Scheduled | PostStatus::Publishing);
            }
            if done {
                return;
            }
            self.clock.advance(D::seconds(20));
        }
    }

    fn with_bucket(&self) -> Arc<common::platform::FakeHost> {
        let host = Arc::new(common::platform::FakeHost::default());
        self.posta.set_media_host(Some(host.clone()));
        host
    }
}

const PRESET: &str = "106018623298955";

#[tokio::test]
async fn background_goes_with_short_text_only_posts() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    mount_photos(&fb.graph).await;
    let settings = json!({"text_format_preset_id": PRESET});
    let short = fb
        .create(now_post(&ch.id, "Happy Friday", vec![], settings.clone()))
        .await
        .remove(0);
    let long = fb
        .create(now_post(&ch.id, &"x".repeat(131), vec![], settings.clone()))
        .await
        .remove(0);
    let m = fb.media(png(fb.dir.path(), "bg.png", 3)).await;
    let photo = fb
        .create(now_post(&ch.id, "pic", vec![m], settings))
        .await
        .remove(0);
    fb.settle(&[&short.id, &long.id, &photo.id], 3).await;
    for id in [&short.id, &long.id, &photo.id] {
        assert_eq!(fb.post(id).await.status, PostStatus::Published);
    }
    // Postiz 1097-1103, 1118-1120: only a text-only post of at most 130
    // characters carries `text_format_preset_id`.
    let bodies: Vec<Value> = fb
        .requests("POST", "/v27.0/p1/feed")
        .await
        .iter()
        .map(json_body)
        .collect();
    assert_eq!(bodies.len(), 3);
    let with: Vec<&Value> = bodies
        .iter()
        .filter(|b| b.get("text_format_preset_id").is_some())
        .collect();
    assert_eq!(with.len(), 1, "{bodies:?}");
    assert_eq!(
        *with[0],
        json!({"message": "Happy Friday", "text_format_preset_id": PRESET, "published": true})
    );
}

#[tokio::test]
async fn refused_background_is_dropped_and_the_post_goes_out_as_text() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    // Postiz 1131-1135: a malformed id gets HTTP 400 code 100 naming the
    // field.
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/feed"))
        .and(wiremock::matchers::body_partial_json(
            json!({"text_format_preset_id": PRESET}),
        ))
        .respond_with(fb_error(
            400,
            "(#100) Param text_format_preset_id must be a valid preset",
            100,
            None,
        ))
        .with_priority(1)
        .mount(&fb.graph)
        .await;
    mount_feed(&fb.graph).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "Hello",
            vec![],
            json!({"text_format_preset_id": PRESET}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 3).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(feed.len(), 2, "one try with the background, one without");
    assert_eq!(
        json_body(&feed[1]),
        json!({"message": "Hello", "published": true})
    );
}

#[tokio::test]
async fn background_post_with_an_unknown_error_is_sent_once() {
    // Facebook's unknown error (HTTP 500, code 1) does not say whether the
    // post was created: before the fix it was sent 4 times with the
    // background and once more without it.
    for (status, text) in [
        (500, "An unknown error has occurred."),
        (400, "Sorry, something went wrong"),
        (503, "(#2) Service temporarily unavailable"),
    ] {
        let fb = Fb::new().await;
        let ch = fb.connect().await;
        Mock::given(method("POST"))
            .and(path("/v27.0/p1/feed"))
            .respond_with(fb_error(status, text, 1, None))
            .mount(&fb.graph)
            .await;
        let p = fb
            .create(now_post(
                &ch.id,
                "Hello",
                vec![],
                json!({"text_format_preset_id": PRESET}),
            ))
            .await
            .remove(0);
        fb.settle(&[&p.id], 3).await;
        let got = fb.post(&p.id).await;
        assert_eq!(
            got.status,
            PostStatus::NeedsReview,
            "{text}: {:?}",
            got.error
        );
        assert_eq!(
            fb.requests("POST", "/v27.0/p1/feed").await.len(),
            1,
            "{text}: sent once"
        );
    }
}

#[tokio::test]
async fn background_is_not_retried_on_a_sign_in_problem() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/feed"))
        .respond_with(fb_error(400, "Error validating access token", 190, None))
        .mount(&fb.graph)
        .await;
    let p = fb
        .create(now_post(
            &ch.id,
            "Hello",
            vec![],
            json!({"text_format_preset_id": PRESET}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 2).await;
    assert_ne!(fb.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(fb.requests("POST", "/v27.0/p1/feed").await.len(), 1);
}

#[tokio::test]
async fn made_with_ai_labels_the_live_feed_post() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1_100"))
        .respond_with(ok(json!({"success": true})))
        .mount(&fb.graph)
        .await;
    let p = fb
        .create(now_post(
            &ch.id,
            "made by a model",
            vec![],
            json!({"made_with_ai": true}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 2).await;
    assert_eq!(fb.post(&p.id).await.status, PostStatus::Published);
    // Postiz 915-930: POST /v27.0/{post-id}?access_token with JSON
    // {is_ai_generated: true}, after the feed publish (which has no AI field).
    let feed = fb.requests("POST", "/v27.0/p1/feed").await;
    assert_eq!(
        json_body(&feed[0]),
        json!({"message": "made by a model", "published": true})
    );
    let label = fb.requests("POST", "/v27.0/p1_100").await;
    assert_eq!(label.len(), 1);
    assert_eq!(
        q(&label[0]),
        HashMap::from([("access_token".into(), PAGE_TOKEN.into())])
    );
    assert_eq!(json_body(&label[0]), json!({"is_ai_generated": true}));
}

#[tokio::test]
async fn refused_ai_label_keeps_the_post_published() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_feed(&fb.graph).await;
    // The edit refused for a missing permission: (#200).
    Mock::given(method("POST"))
        .and(path("/v27.0/p1_100"))
        .respond_with(fb_error(403, "(#200) Permissions error", 200, None))
        .mount(&fb.graph)
        .await;
    let p = fb
        .create(now_post(&ch.id, "x", vec![], json!({"made_with_ai": true})))
        .await
        .remove(0);
    fb.settle(&[&p.id], 2).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(fb.requests("POST", "/v27.0/p1/feed").await.len(), 1);
}

#[tokio::test]
async fn made_with_ai_video_is_labelled_once_it_is_ready() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_video(&fb).await;
    let checks = Arc::new(AtomicU32::new(0));
    let c = checks.clone();
    // Postiz 954-976: GET /{video}?fields=status until video_status ready.
    Mock::given(method("GET"))
        .and(path("/v27.0/v77"))
        .and(query_param("fields", "status"))
        .respond_with(move |_: &Request| {
            let state = if c.fetch_add(1, Ordering::SeqCst) == 0 {
                "processing"
            } else {
                "ready"
            };
            ok(json!({"status": {"video_status": state}, "id": "v77"}))
        })
        .mount(&fb.graph)
        .await;
    // Postiz 998-1010: the video's post id, then the label on {page}_{post}.
    Mock::given(method("GET"))
        .and(path("/v27.0/v77"))
        .and(query_param("fields", "post_id"))
        .respond_with(ok(json!({"post_id": "555", "id": "v77"})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1_555"))
        .respond_with(ok(json!({"success": true})))
        .mount(&fb.graph)
        .await;
    let m = fb.media(mp4(fb.dir.path()).0).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "clip",
            vec![m],
            json!({"made_with_ai": true}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 8).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.facebook.com/reel/v77")
    );
    assert!(checks.load(Ordering::SeqCst) >= 2);
    let label = fb.requests("POST", "/v27.0/p1_555").await;
    assert_eq!(label.len(), 1);
    assert_eq!(json_body(&label[0]), json!({"is_ai_generated": true}));
    assert_eq!(reqs(&fb.video, "POST", "/v27.0/p1/videos").await.len(), 1);
}

#[tokio::test]
async fn ai_labelled_and_story_posts_are_sent_from_this_computer() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    let m = fb.media(png(fb.dir.path(), "s.png", 1)).await;
    let at = t0() + D::hours(2);
    for (settings, want) in [
        (json!({"made_with_ai": true}), SendFrom::ThisComputer),
        (json!({"post_type": "story"}), SendFrom::ThisComputer),
        (json!({}), SendFrom::Platform),
    ] {
        let mut new = now_post(&ch.id, "later", vec![m.clone()], settings.clone());
        new.mode = PostMode::Schedule;
        new.publish_at = Some(at);
        let p = fb.create(new).await.remove(0);
        assert_eq!(p.send_from, want, "{settings}");
    }
}

async fn mount_photo_stories(fb: &Fb, reply: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/photo_stories"))
        .respond_with(reply)
        .mount(&fb.graph)
        .await;
}

#[tokio::test]
async fn photo_story_publishes_one_story_per_photo() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_photos(&fb.graph).await;
    let n = Arc::new(AtomicU32::new(0));
    let c = n.clone();
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/photo_stories"))
        .respond_with(move |_: &Request| {
            let i = c.fetch_add(1, Ordering::SeqCst) + 1;
            ok(json!({"success": true, "post_id": format!("st{i}")}))
        })
        .mount(&fb.graph)
        .await;
    let a = fb.media(png(fb.dir.path(), "a.png", 1)).await;
    let b = fb.media(png(fb.dir.path(), "b.png", 2)).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "ignored",
            vec![a, b],
            json!({"post_type": "story", "made_with_ai": true}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 12).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.facebook.com/stories/st2")
    );
    // Postiz 659-673: each photo uploaded unpublished (here as bytes).
    let photos = fb.requests("POST", "/v27.0/p1/photos").await;
    assert_eq!(photos.len(), 2);
    assert_eq!(text_part(&photos[0], "published").as_deref(), Some("false"));
    // Postiz 806-816: POST /{page}/photo_stories?photo_id&is_ai_generated
    // &access_token, one call per photo, each exactly once.
    let stories = fb.requests("POST", "/v27.0/p1/photo_stories").await;
    assert_eq!(stories.len(), 2);
    for (r, photo) in stories.iter().zip(["ph1", "ph2"]) {
        assert_eq!(
            q(r),
            HashMap::from([
                ("photo_id".into(), photo.into()),
                ("is_ai_generated".into(), "true".into()),
                ("access_token".into(), PAGE_TOKEN.into()),
            ])
        );
        assert!(r.body.is_empty());
    }
    // A story is never a feed post, and the label rides on the story call.
    assert!(fb.requests("POST", "/v27.0/p1/feed").await.is_empty());
}

#[tokio::test]
async fn video_story_needs_a_bucket_and_hands_facebook_the_address() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    let m = fb.media(mp4(fb.dir.path()).0).await;
    let story = json!({"post_type": "story"});
    // Postiz 634-655 hands Facebook a `file_url`: without a bucket the post
    // is refused before anything is sent.
    let err = fb
        .posta
        .create_post(now_post(&ch.id, "v", vec![m.clone()], story.clone()))
        .await
        .unwrap_err();
    assert!(err.to_string().to_lowercase().contains("bucket"), "{err}");

    let host = fb.with_bucket();
    let upload_url = format!("{}/video-upload/v27.0/vs1", fb.graph.uri());
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/video_stories"))
        .and(query_param("upload_phase", "start"))
        .respond_with(ok(json!({"video_id": "vs1", "upload_url": upload_url})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("POST"))
        .and(path("/video-upload/v27.0/vs1"))
        .respond_with(ok(json!({"success": true})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("GET"))
        .and(path("/v27.0/vs1"))
        .and(query_param("fields", "status"))
        .respond_with(ok(json!({"status": {"video_status": "upload_complete"}})))
        .mount(&fb.graph)
        .await;
    Mock::given(method("POST"))
        .and(path("/v27.0/p1/video_stories"))
        .and(query_param("upload_phase", "finish"))
        .respond_with(ok(json!({"success": true, "post_id": "vst1"})))
        .mount(&fb.graph)
        .await;
    let p = fb
        .create(now_post(&ch.id, "v", vec![m], story))
        .await
        .remove(0);
    fb.settle(&[&p.id], 12).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(
        got.release_url.as_deref(),
        Some("https://www.facebook.com/stories/vst1")
    );
    let all = reqs(&fb.graph, "POST", "/v27.0/p1/video_stories").await;
    let phase = |phase: &str| -> Vec<Request> {
        all.iter()
            .filter(|r| q(r)["upload_phase"] == phase)
            .cloned()
            .collect()
    };
    let start = phase("start");
    assert_eq!(start.len(), 1);
    assert_eq!(
        q(&start[0]),
        HashMap::from([
            ("upload_phase".into(), "start".into()),
            ("access_token".into(), PAGE_TOKEN.into()),
        ])
    );
    // Postiz 644-655: POST upload_url with `Authorization: OAuth` and the
    // `file_url` header.
    let up = reqs(&fb.graph, "POST", "/video-upload/v27.0/vs1").await;
    assert_eq!(up.len(), 1);
    assert_eq!(
        header(&up[0], "authorization"),
        format!("OAuth {PAGE_TOKEN}")
    );
    let key = host.uploads.lock().unwrap()[0].0.clone();
    assert_eq!(
        header(&up[0], "file_url"),
        format!("https://fake.host/{key}")
    );
    // Postiz 804-806: finish with the video id; no AI flag when unset.
    let finish = phase("finish");
    assert_eq!(finish.len(), 1);
    assert_eq!(
        q(&finish[0]),
        HashMap::from([
            ("upload_phase".into(), "finish".into()),
            ("video_id".into(), "vs1".into()),
            ("access_token".into(), PAGE_TOKEN.into()),
        ])
    );
}

#[tokio::test]
async fn story_rules_follow_postiz() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    // Postiz 100-103: "Story should have at least one media".
    let err = fb
        .posta
        .create_post(now_post(
            &ch.id,
            "text",
            vec![],
            json!({"post_type": "story"}),
        ))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("at least one photo or video"),
        "{err}"
    );
    // A story has nothing to comment on.
    let m = fb.media(png(fb.dir.path(), "r.png", 9)).await;
    let mut new = now_post(&ch.id, "s", vec![m], json!({"post_type": "story"}));
    new.thread = vec![ThreadItem {
        content: "reply".into(),
        ..Default::default()
    }];
    let err = fb.posta.create_post(new).await.unwrap_err();
    assert!(
        err.to_string().contains("can't have thread replies"),
        "{err}"
    );
}

#[tokio::test]
async fn story_refused_by_facebook_fails_the_post() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_photos(&fb.graph).await;
    mount_photo_stories(
        &fb,
        fb_error(400, "(#100) Invalid photo for a story", 100, None),
    )
    .await;
    let m = fb.media(png(fb.dir.path(), "f.png", 4)).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "s",
            vec![m],
            json!({"post_type": "story"}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 10).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed, "{:?}", got.error);
    assert!(got.error.unwrap().contains("Invalid photo"));
    assert_eq!(
        fb.requests("POST", "/v27.0/p1/photo_stories").await.len(),
        1
    );
}

#[tokio::test]
async fn story_without_the_page_permission_says_so() {
    let fb = Fb::new().await;
    let ch = fb.connect().await;
    mount_photos(&fb.graph).await;
    mount_photo_stories(
        &fb,
        fb_error(
            403,
            "(#200) Requires pages_manage_posts permission",
            200,
            None,
        ),
    )
    .await;
    let m = fb.media(png(fb.dir.path(), "g.png", 5)).await;
    let p = fb
        .create(now_post(
            &ch.id,
            "s",
            vec![m],
            json!({"post_type": "story"}),
        ))
        .await
        .remove(0);
    fb.settle(&[&p.id], 10).await;
    let got = fb.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed, "{:?}", got.error);
    assert!(got.error.unwrap().contains("missing permissions"));
}

#[tokio::test]
async fn interrupted_story_publish_is_never_repeated() {
    use posta_core::providers::{PendingCheck, Provider, ProviderContext};
    let fb = Fb::new().await;
    let p = Facebook::new(
        HttpClient::new(Arc::new(RecordingSleeper::new())),
        Hosts {
            www: "https://www.facebook.com".into(),
            graph: fb.graph.uri(),
            graph_video: fb.video.uri(),
        },
        BOUNCE,
    );
    let mut secrets = posta_core::providers::Secrets::new();
    secrets.insert("accessToken".into(), json!(PAGE_TOKEN));
    secrets.insert("pageId".into(), json!("p1"));
    let ctx = ProviderContext::new(HttpClient::default());
    let base = json!({"postType": "story", "items": [{"kind": "photo", "mediaId": "ph1"}],
        "publishedCount": 0, "lastPostId": "", "madeWithAi": false,
        "attempting": null, "confirmed": false});
    // finalize first arms the attempt and sends nothing.
    let armed = match p.finalize(&ctx, &secrets, &base).await.unwrap() {
        PendingCheck::Pending(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(armed["attempting"], json!(0));
    assert_eq!(armed["confirmed"], json!(false));
    // The check witnesses it.
    let confirmed = match p.check_status(&ctx, &secrets, &armed).await.unwrap() {
        PendingCheck::Ready(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(confirmed["confirmed"], json!(true));
    // Seen again (the publish died without reporting): stop, never repeat.
    let err = p
        .check_status(&ctx, &secrets, &confirmed)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("may have already published"),
        "{err}"
    );
    assert!(
        fb.requests("POST", "/v27.0/p1/photo_stories")
            .await
            .is_empty()
    );
}
