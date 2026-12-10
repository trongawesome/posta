//! Mastodon "sign in on your server" (`begin_server_connect`) against a
//! stand-in server: app registration and its reuse, PKCE when the server
//! advertises it, the state check, a server that refuses registration,
//! address checks, token exchange failures and revoking on removal. No real
//! server is called.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use posta_core::oauth::RedirectStyle;
use posta_core::providers::http::HttpClient;
use posta_core::providers::mastodon::{Mastodon, SCOPES, check_server_address};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Env {
    posta: Posta,
    server: MockServer,
    dir: tempfile::TempDir,
}

impl Env {
    /// A Posta whose Mastodon may reach the stand-in server on this
    /// computer, with a free callback port.
    async fn new() -> Self {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let posta = open(dir.path(), true);
        Self { posta, server, dir }
    }

    fn base(&self) -> String {
        self.server.uri()
    }

    fn secrets(&self, key: &str) -> Option<serde_json::Map<String, Value>> {
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&std::fs::read(self.dir.path().join("secrets.json")).ok()?)
                .unwrap();
        all.get(key).cloned()
    }

    fn registration_key(&self) -> String {
        format!(
            "oauth-app:mastodon:{}",
            self.base().trim_start_matches("http://")
        )
    }

    async fn requests(&self, p: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.url.path() == p)
            .collect()
    }

    async fn mount_pkce(&self, s256: bool) {
        let doc = if s256 {
            ResponseTemplate::new(200).set_body_json(json!({
                "issuer": self.base(),
                "code_challenge_methods_supported": ["S256"],
            }))
        } else {
            ResponseTemplate::new(404).set_body_string("<html>not found</html>")
        };
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-authorization-server"))
            .respond_with(doc)
            .mount(&self.server)
            .await;
    }

    async fn mount_apps(&self) {
        Mock::given(method("POST"))
            .and(path("/api/v1/apps"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "123",
                "name": "Posta",
                "client_id": "cid",
                "client_secret": "csecret",
            })))
            .mount(&self.server)
            .await;
    }

    async fn mount_token(&self) {
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "tok-1",
                "token_type": "Bearer",
                "scope": SCOPES.join(" "),
                "created_at": 1_700_000_000,
            })))
            .mount(&self.server)
            .await;
    }

    async fn mount_account(&self) {
        Mock::given(method("GET"))
            .and(path("/api/v1/accounts/verify_credentials"))
            .and(header("authorization", "Bearer tok-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "42", "username": "me", "acct": "me", "display_name": "Me Myself",
                "avatar": "https://m.example/a.png"
            })))
            .mount(&self.server)
            .await;
    }

    async fn mount_all(&self, s256: bool) {
        self.mount_pkce(s256).await;
        self.mount_apps().await;
        self.mount_token().await;
        self.mount_account().await;
    }

    /// Signs in: begin, the browser comes back with a code, finish.
    async fn sign_in(&self) -> Channel {
        let start = self
            .posta
            .begin_server_connect("mastodon", &self.base())
            .await
            .unwrap();
        let q = query_of(&start.auth_url);
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        assert_eq!(
            back_to_posta(&q, &[("code", "the-code"), ("state", &q["state"])]).await,
            200
        );
        match waiting.await.unwrap().unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("expected a channel, got {other:?}"),
        }
    }
}

fn open(dir: &std::path::Path, allow_local: bool) -> Posta {
    let mut m = Mastodon::new(HttpClient::new(Arc::new(RecordingSleeper::new()))).with_redirect(
        RedirectStyle::LoopbackFixed {
            host: "127.0.0.1".into(),
            port: free_port(),
            path: "/mastodon/callback".into(),
        },
    );
    if allow_local {
        m = m.allow_local_servers_for_tests();
    }
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(m));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(MockClock::new(common::t0())),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

fn query_of(url: &str) -> HashMap<String, String> {
    let q = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    form_urlencoded::parse(q.as_bytes()).into_owned().collect()
}

fn form_of(r: &Request) -> HashMap<String, String> {
    form_urlencoded::parse(&r.body).into_owned().collect()
}

/// The browser coming back to Posta's loopback listener.
async fn back_to_posta(q: &HashMap<String, String>, params: &[(&str, &str)]) -> u16 {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        ser.append_pair(k, v);
    }
    let url = format!("{}?{}", q["redirect_uri"], ser.finish());
    reqwest::get(&url).await.unwrap().status().as_u16()
}

#[tokio::test]
async fn registers_posta_signs_in_with_pkce_and_keeps_the_token() {
    let e = Env::new().await;
    e.mount_all(true).await;
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();

    // The registration: client name, the loopback redirect, the scopes.
    let apps = e.requests("/api/v1/apps").await;
    assert_eq!(apps.len(), 1);
    let body: Value = serde_json::from_slice(&apps[0].body).unwrap();
    assert_eq!(body["client_name"], "Posta");
    assert_eq!(body["scopes"], SCOPES.join(" "));
    let redirect = body["redirect_uris"].as_str().unwrap().to_string();
    assert!(redirect.starts_with("http://127.0.0.1:"), "{redirect}");
    assert!(redirect.ends_with("/mastodon/callback"), "{redirect}");

    // The authorize address is on the server, with PKCE (advertised).
    let q = query_of(&start.auth_url);
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/oauth/authorize?", e.base()))
    );
    assert_eq!(q["client_id"], "cid");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["redirect_uri"], redirect);
    assert_eq!(q["scope"], SCOPES.join(" "));
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"].len(), 43);
    assert_eq!(start.redirect_uri, redirect);

    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    assert_eq!(
        back_to_posta(&q, &[("code", "the-code"), ("state", &q["state"])]).await,
        200
    );
    let ConnectOutcome::Connected { channel, .. } = waiting.await.unwrap().unwrap() else {
        panic!("expected a channel");
    };
    assert_eq!(channel.provider, "mastodon");
    assert_eq!(channel.name, "Me Myself");
    assert_eq!(channel.username.as_deref(), Some("me"));

    // The code exchange: client credentials, redirect, PKCE verifier.
    let token = form_of(&e.requests("/oauth/token").await[0]);
    assert_eq!(token["grant_type"], "authorization_code");
    assert_eq!(token["code"], "the-code");
    assert_eq!(token["client_id"], "cid");
    assert_eq!(token["client_secret"], "csecret");
    assert_eq!(token["redirect_uri"], redirect);
    assert_eq!(token["code_verifier"].len(), 64);
    assert_eq!(
        posta_core::oauth::code_challenge(posta_core::oauth::Pkce::S256, &token["code_verifier"])
            .unwrap(),
        q["code_challenge"]
    );

    // What the channel keeps.
    let s = e.secrets(&channel.id).unwrap();
    assert_eq!(s["accessToken"], json!("tok-1"));
    assert_eq!(s["instanceUrl"], json!(e.base()));
    assert_eq!(s["app"]["client_id"], json!("cid"));
    assert_eq!(s["app"]["client_secret"], json!("csecret"));
    assert_eq!(s["grantedScopes"], json!(SCOPES));
    // The registration, per server.
    let reg = e.secrets(&e.registration_key()).unwrap();
    assert_eq!(reg["client_id"], json!("cid"));
    assert_eq!(reg["redirect_uri"], json!(redirect));
    // Nothing saved under the provider-wide key the own-keys platforms use.
    assert!(e.secrets("oauth-app:mastodon").is_none());

    // The provider list says how to sign in, and the scopes.
    let info = e
        .posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == "mastodon")
        .unwrap();
    let ssi = info.server_sign_in.unwrap();
    assert_eq!(ssi.scopes, SCOPES);
    assert_eq!(ssi.redirect_uri, redirect);
    assert!(info.revokes_access);
    assert_eq!(info.auth_kind, AuthKind::Fields, "the token fields stay");
}

#[tokio::test]
async fn a_saved_registration_is_reused_and_signing_in_again_updates_the_channel() {
    let e = Env::new().await;
    e.mount_all(true).await;
    Mock::given(method("POST"))
        .and(path("/oauth/revoke"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&e.server)
        .await;
    let first = e.sign_in().await;
    let second = e.sign_in().await;
    assert_eq!(first.id, second.id, "the same account is the same channel");
    assert_eq!(e.requests("/api/v1/apps").await.len(), 1, "registered once");
    let grants: Vec<String> = e
        .requests("/oauth/token")
        .await
        .iter()
        .map(|r| form_of(r)["grant_type"].clone())
        .collect();
    // Before reusing it, Posta checks the server still knows the
    // registration (an app token), then revokes that app token.
    assert_eq!(
        grants,
        [
            "authorization_code",
            "client_credentials",
            "authorization_code"
        ]
    );
    let check = form_of(&e.requests("/oauth/token").await[1]);
    assert_eq!(check["client_id"], "cid");
    assert_eq!(check["client_secret"], "csecret");
    let revoked = form_of(&e.requests("/oauth/revoke").await[0]);
    assert_eq!(revoked["token"], "tok-1");
    assert_eq!(e.posta.channels().await.unwrap().len(), 1);

    // Another Posta with another callback port (another build): the saved
    // registration no longer fits and Posta registers again.
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(
        e.dir.path().join("secrets.json"),
        dir.path().join("secrets.json"),
    )
    .unwrap();
    let other = open(dir.path(), true);
    other
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    assert_eq!(e.requests("/api/v1/apps").await.len(), 2);
}

/// Mastodon deletes registrations nobody signed in with after a while: a
/// saved one the server no longer knows is replaced before the browser
/// opens (else the sign-in page would only say "unknown client").
#[tokio::test]
async fn a_registration_deleted_on_the_server_is_made_again() {
    let e = Env::new().await;
    e.mount_pkce(true).await;
    e.mount_apps().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_string_contains("grant_type=client_credentials"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "invalid_client",
            "error_description": "Client authentication failed due to unknown client"
        })))
        .mount(&e.server)
        .await;
    let first = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    assert_eq!(e.requests("/api/v1/apps").await.len(), 1);
    // Abandoned (the app cancels it); later the server has deleted it.
    e.posta.cancel_connect(&first.session_id).await.unwrap();
    e.posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    assert_eq!(e.requests("/api/v1/apps").await.len(), 2);
    assert!(e.requests("/oauth/revoke").await.is_empty());
}

#[tokio::test]
async fn without_advertised_pkce_the_plain_code_flow_is_used() {
    let e = Env::new().await;
    e.mount_all(false).await;
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    assert!(!q.contains_key("code_challenge"));
    assert!(!q.contains_key("code_challenge_method"));
    assert_eq!(q["state"].len(), 32);
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    back_to_posta(&q, &[("code", "c"), ("state", &q["state"])]).await;
    assert!(matches!(
        waiting.await.unwrap().unwrap(),
        ConnectOutcome::Connected { .. }
    ));
    let token = form_of(&e.requests("/oauth/token").await[0]);
    assert!(!token.contains_key("code_verifier"));
}

#[tokio::test]
async fn a_redirect_with_another_state_is_refused() {
    let e = Env::new().await;
    e.mount_all(true).await;
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });

    // Another state: refused, nothing exchanged, the sign-in still waits.
    let status = back_to_posta(&q, &[("code", "stolen"), ("state", "not-ours")]).await;
    assert_eq!(status, 400);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());
    assert!(e.requests("/oauth/token").await.is_empty());

    // A pasted address with another state is refused too.
    let err = e
        .posta
        .finish_connect_with_url(
            &start.session_id,
            &format!("{}?code=x&state=not-ours", q["redirect_uri"]),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "connect");
    assert!(err.to_string().contains("state does not match"), "{err}");
    e.posta.cancel_connect(&start.session_id).await.unwrap();
    assert!(waiting.await.unwrap().is_err());
    assert!(e.posta.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_server_that_refuses_registration_points_to_the_token_method() {
    let e = Env::new().await;
    e.mount_pkce(false).await;
    Mock::given(method("POST"))
        .and(path("/api/v1/apps"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"error": "This method requires an authenticated user"})),
        )
        .mount(&e.server)
        .await;
    let err = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap_err();
    let m = err.to_string();
    assert!(m.contains("did not let Posta register"), "{m}");
    assert!(
        m.contains("This method requires an authenticated user"),
        "{m}"
    );
    assert!(m.contains("access token instead (Advanced)"), "{m}");
    assert!(e.secrets(&e.registration_key()).is_none());

    // A web page that answers 200 without credentials is not a Mastodon server.
    let e = Env::new().await;
    e.mount_pkce(false).await;
    Mock::given(method("POST"))
        .and(path("/api/v1/apps"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>hello</html>"))
        .mount(&e.server)
        .await;
    let m = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap_err()
        .to_string();
    assert!(m.contains("does not look like a Mastodon server"), "{m}");
    assert!(m.contains("access token instead (Advanced)"), "{m}");
}

#[tokio::test]
async fn redirects_and_oversized_answers_are_refused() {
    let e = Env::new().await;
    e.mount_pkce(false).await;
    Mock::given(method("POST"))
        .and(path("/api/v1/apps"))
        .respond_with(
            ResponseTemplate::new(307).insert_header("Location", "http://169.254.169.254/latest"),
        )
        .mount(&e.server)
        .await;
    let m = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap_err()
        .to_string();
    assert!(m.contains("sent Posta to another address"), "{m}");

    let e = Env::new().await;
    e.mount_pkce(false).await;
    Mock::given(method("POST"))
        .and(path("/api/v1/apps"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(2 * 1024 * 1024)))
        .mount(&e.server)
        .await;
    let m = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap_err()
        .to_string();
    assert!(m.contains("much larger answer"), "{m}");
}

#[tokio::test]
async fn addresses_are_checked_strictly() {
    for good in [
        "mastodon.social",
        " https://Mastodon.Social/ ",
        "@me@mastodon.social",
        "me@fosstodon.org",
        "social.example.co.uk.",
    ] {
        let base = check_server_address(good, false).unwrap_or_else(|e| panic!("{good}: {e}"));
        assert!(base.starts_with("https://"), "{base}");
        assert!(!base.ends_with('/') && !base.ends_with('.'), "{base}");
    }
    assert_eq!(
        check_server_address("@me@Mastodon.Social", false).unwrap(),
        "https://mastodon.social"
    );
    for bad in [
        "",
        "http://mastodon.social",
        "ftp://mastodon.social",
        "https://user:pw@mastodon.social",
        "https://user@mastodon.social/",
        "mastodon.social/about",
        "mastodon.social/@me",
        "mastodon.social?x=1",
        "mastodon.social#top",
        "mastodon.social:8443",
        // This computer and private, link-local and shared ranges.
        "127.0.0.1",
        "localhost",
        "10.0.0.5",
        "192.168.1.10",
        "172.16.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "[::1]",
        "[fe80::1]",
        "[fd00::1]",
        "8.8.8.8",
        // Names of this computer or a local network.
        "nas",
        "printer.local",
        "router.lan",
        "box.home.arpa",
        "app.localhost",
        "svc.internal",
    ] {
        assert!(
            check_server_address(bad, false).is_err(),
            "{bad} should be refused"
        );
    }

    // Through the facade: the app's Mastodon (no test allowance) refuses a
    // stand-in server on this computer before sending anything.
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let p = open(dir.path(), false);
    for typed in [server.uri(), "127.0.0.1".into(), "localhost".into()] {
        let err = p
            .begin_server_connect("mastodon", &typed)
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid", "{typed}: {err}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn token_exchange_failures_are_explained() {
    // A refused code: a plain message, the registration kept.
    let e = Env::new().await;
    e.mount_pkce(true).await;
    e.mount_apps().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant",
            "error_description": "The provided authorization grant is invalid, expired, revoked"
        })))
        .mount(&e.server)
        .await;
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let err = e
        .posta
        .finish_connect_with_url(
            &start.session_id,
            &format!("{}?code=old&state={}", q["redirect_uri"], q["state"]),
        )
        .await
        .unwrap_err();
    let m = err.to_string();
    assert!(m.contains("refused the sign-in"), "{m}");
    assert!(m.contains("authorization grant is invalid"), "{m}");
    assert!(e.secrets(&e.registration_key()).is_some());
    assert!(e.posta.channels().await.unwrap().is_empty());

    // An unknown client (the registration was deleted on the server): the
    // registration is forgotten, so the next sign-in registers again.
    let e = Env::new().await;
    e.mount_pkce(true).await;
    e.mount_apps().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "invalid_client",
            "error_description": "Client authentication failed due to unknown client"
        })))
        .mount(&e.server)
        .await;
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let m = e
        .posta
        .finish_connect_with_url(
            &start.session_id,
            &format!("{}?code=c&state={}", q["redirect_uri"], q["state"]),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(m.contains("no longer knows Posta's registration"), "{m}");
    assert!(e.secrets(&e.registration_key()).is_none());
    e.posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    assert_eq!(e.requests("/api/v1/apps").await.len(), 2);

    // A token answer without a token, and a declined sign-in.
    let e = Env::new().await;
    e.mount_pkce(true).await;
    e.mount_apps().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token_type": "Bearer"})))
        .mount(&e.server)
        .await;
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let m = e
        .posta
        .finish_connect_with_url(
            &start.session_id,
            &format!("{}?code=c&state={}", q["redirect_uri"], q["state"]),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(m.contains("did not return an access token"), "{m}");
    let start = e
        .posta
        .begin_server_connect("mastodon", &e.base())
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let m = e
        .posta
        .finish_connect_with_url(
            &start.session_id,
            &format!(
                "{}?error=access_denied&state={}",
                q["redirect_uri"], q["state"]
            ),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(m.contains("declined"), "{m}");
}

#[tokio::test]
async fn removing_the_channel_revokes_the_token() {
    let e = Env::new().await;
    e.mount_all(true).await;
    Mock::given(method("POST"))
        .and(path("/oauth/revoke"))
        .and(body_string_contains("token=tok-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&e.server)
        .await;
    let ch = e.sign_in().await;
    let removed = e.posta.disconnect_channel(&ch.id).await.unwrap();
    assert!(removed.revoke_supported);
    assert!(removed.revoked, "{:?}", removed.revoke_error);
    let form = form_of(&e.requests("/oauth/revoke").await[0]);
    assert_eq!(form["client_id"], "cid");
    assert_eq!(form["client_secret"], "csecret");
    assert_eq!(form["token"], "tok-1");
    assert!(e.posta.channels().await.unwrap().is_empty());
    assert!(e.secrets(&ch.id).is_none());
    // The registration stays for the next account on that server.
    assert!(e.secrets(&e.registration_key()).is_some());

    // The server refuses: the channel is removed anyway and the result says why.
    let e = Env::new().await;
    e.mount_all(true).await;
    Mock::given(method("POST"))
        .and(path("/oauth/revoke"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "error": "unauthorized_client",
            "error_description": "You are not authorized to revoke this token"
        })))
        .mount(&e.server)
        .await;
    let ch = e.sign_in().await;
    let removed = e.posta.disconnect_channel(&ch.id).await.unwrap();
    assert!(!removed.revoked);
    let why = removed.revoke_error.unwrap();
    assert!(why.contains("not authorized to revoke"), "{why}");
    assert!(why.contains("Authorized apps"), "{why}");
    assert!(e.posta.channels().await.unwrap().is_empty());

    // A pasted token has no registration to revoke with: said plainly,
    // nothing sent.
    let e = Env::new().await;
    e.mount_account().await;
    let mut f = Fields::new();
    f.insert("instanceUrl".into(), json!(e.base()));
    f.insert("accessToken".into(), json!("tok-1"));
    let ch = e.posta.add_channel("mastodon", f).await.unwrap();
    let removed = e.posta.disconnect_channel(&ch.id).await.unwrap();
    assert!(!removed.revoked);
    assert!(
        removed
            .revoke_error
            .unwrap()
            .contains("pasted access token")
    );
    assert!(e.requests("/oauth/revoke").await.is_empty());
}

#[tokio::test]
async fn the_browser_sign_in_of_other_platforms_is_not_offered_for_mastodon() {
    let e = Env::new().await;
    let err = e
        .posta
        .begin_connect("mastodon", Fields::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("own server"), "{err}");
}
