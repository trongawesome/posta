//! Browser sign-in (`begin_connect` / `finish_connect`) with the `mock-oauth`
//! provider against a local mock platform.

mod common;

use std::time::Duration;

use common::platform::*;
use posta_core::oauth::{Pkce, RedirectStyle};
use posta_core::*;
use serde_json::json;

fn app(id: &str) -> Fields {
    let mut f = Fields::new();
    f.insert("client_id".into(), json!(id));
    f
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_sign_in_always_says_cancelled() {
    // Cancelling drops the session, which stops its listener and closes the
    // answer channel; the wait used to report whichever it saw first ("the
    // sign-in listener stopped" on Linux CI).
    let e = OEnv::new().await;
    for _ in 0..20 {
        let start = e
            .posta
            .begin_connect("mock-oauth", app("cid"))
            .await
            .unwrap();
        let p = e.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        // The wait has taken the session (a cancel before it is "not found").
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        e.posta.cancel_connect(&start.session_id).await.unwrap();
        let err = waiting.await.unwrap().unwrap_err().to_string();
        assert!(err.contains("cancelled"), "{err}");
    }
}

#[tokio::test]
async fn sign_in_with_pkce_state_check_and_account_choice() {
    let e = OEnv::new().await;
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    assert!(
        start
            .auth_url
            .starts_with(&format!("{}/oauth/authorize?", e.platform.uri()))
    );
    assert_eq!(q["client_id"], "cid");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["scope"], "posts.write offline");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"].len(), 43, "base64url of a SHA-256");
    assert!(q["redirect_uri"].starts_with("http://127.0.0.1:"));
    assert!(q["redirect_uri"].ends_with("/callback"));
    assert_eq!(start.redirect_uri, q["redirect_uri"]);

    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });

    // A redirect with another state is refused and does not end the session.
    let status = redirect(&q, &[("code", "stolen"), ("state", "not-the-state")]).await;
    assert_eq!(status, 400);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());

    // The real redirect: the server checks the PKCE verifier against the
    // challenge the browser saw.
    let (_, status) = e.platform.browse(&start.auth_url).await;
    assert_eq!(status, 200);
    let outcome = waiting.await.unwrap().unwrap();
    let ConnectOutcome::ChooseAccount {
        session_id,
        accounts,
        ..
    } = outcome
    else {
        panic!("expected account choice");
    };
    assert_eq!(session_id, start.session_id);
    assert_eq!(
        accounts.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["a1", "a2"]
    );
    let form = e.platform.state.lock().unwrap().token_forms[0].clone();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["redirect_uri"], q["redirect_uri"]);
    assert_eq!(form["client_id"], "cid");
    assert_eq!(form["code_verifier"].len(), 64);

    let chans = e
        .posta
        .choose_accounts(&session_id, vec!["a1".into(), "a2".into()])
        .await
        .unwrap();
    assert_eq!(chans.len(), 2);
    assert_eq!(chans[0].name, "Page One");
    assert_eq!(chans[0].provider, "mock-oauth");
    let s = e.secrets(&chans[0].id);
    assert_eq!(s["accessToken"], json!("access-1"));
    assert_eq!(s["refreshToken"], json!("refresh-1"));
    assert_eq!(s["expiresAt"], json!(common::t0().timestamp() + 3600));
    assert_eq!(s["accountId"], json!("a1"));
    assert_eq!(s["app"]["client_id"], json!("cid"));

    // The session is gone once used.
    assert!(
        e.posta
            .choose_accounts(&session_id, vec!["a1".into()])
            .await
            .is_err()
    );
    // Connecting the same account again updates the channel (reconnect).
    let again = e.connect().await;
    assert_eq!(again.id, chans[0].id);
    assert_eq!(e.posta.channels().await.unwrap().len(), 2);
}

#[tokio::test]
async fn app_credentials_are_asked_once_per_provider() {
    let e = OEnv::new().await;
    let err = e
        .posta
        .begin_connect("mock-oauth", Fields::new())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert_eq!(
        err.to_string(),
        "Enter the client id of your Mock OAuth (testing) app"
    );
    let st = e.posta.oauth_app("mock-oauth").await.unwrap();
    assert!(!st.configured);

    let mut f = app("cid");
    f.insert("client_secret".into(), json!("shh"));
    let start = e.posta.begin_connect("mock-oauth", f).await.unwrap();
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    e.platform.browse(&start.auth_url).await;
    assert!(matches!(
        waiting.await.unwrap().unwrap(),
        ConnectOutcome::ChooseAccount { .. }
    ));
    let form = e.platform.state.lock().unwrap().token_forms[0].clone();
    assert_eq!(form["client_secret"], "shh");

    // Saved: the next sign-in needs no fields, and the secret is not shown.
    let st = e.posta.oauth_app("mock-oauth").await.unwrap();
    assert!(st.configured);
    assert_eq!(st.fields.get("client_id"), Some(&json!("cid")));
    assert!(!st.fields.contains_key("client_secret"));
    let start = e
        .posta
        .begin_connect("mock-oauth", Fields::new())
        .await
        .unwrap();
    assert_eq!(query_of(&start.auth_url)["client_id"], "cid");
    e.posta.cancel_connect(&start.session_id).await.unwrap();

    e.posta.clear_oauth_app("mock-oauth").await.unwrap();
    assert!(!e.posta.oauth_app("mock-oauth").await.unwrap().configured);
}

#[tokio::test]
async fn timeout_cancel_and_declined() {
    let e = OEnv::new().await;
    e.posta.set_connect_timeout(Duration::from_millis(150));
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let err = e.posta.finish_connect(&start.session_id).await.unwrap_err();
    assert_eq!(err.code(), "connect");
    assert!(
        err.to_string().starts_with("The sign-in timed out"),
        "{err}"
    );
    // The session is gone and its listener closed.
    assert!(e.posta.finish_connect(&start.session_id).await.is_err());
    let q = query_of(&start.auth_url);
    assert!(reqwest::get(&q["redirect_uri"]).await.is_err());

    e.posta.set_connect_timeout(Duration::from_secs(30));
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    e.posta.cancel_connect(&start.session_id).await.unwrap();
    let err = waiting.await.unwrap().unwrap_err();
    assert_eq!(err.to_string(), "The sign-in was cancelled");

    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    let status = redirect(&q, &[("error", "access_denied"), ("state", &q["state"])]).await;
    assert_eq!(status, 400);
    let err = waiting.await.unwrap().unwrap_err();
    assert_eq!(err.to_string(), "The sign-in was declined in the browser");
    assert!(e.posta.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn finish_by_pasting_the_redirected_url() {
    let e = OEnv::new().await;
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    e.platform
        .state
        .lock()
        .unwrap()
        .codes
        .insert("pasted".into(), Some(q["code_challenge"].clone()));

    let bad = format!("{}?code=pasted&state=other", q["redirect_uri"]);
    let err = e
        .posta
        .finish_connect_with_url(&start.session_id, &bad)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("state does not match"), "{err}");

    let good = format!("{}?code=pasted&state={}", q["redirect_uri"], q["state"]);
    let out = e
        .posta
        .finish_connect_with_url(&start.session_id, &good)
        .await
        .unwrap();
    assert!(matches!(out, ConnectOutcome::ChooseAccount { .. }));
}

#[tokio::test]
async fn fixed_port_and_bounce_redirects() {
    // A free port for the fixed-port style.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let e = OEnv::with(
        |p| {
            p.with_redirect(RedirectStyle::LoopbackFixed {
                host: "127.0.0.1".into(),
                port,
                path: "/callback".into(),
            })
        },
        SchedulerConfig::default(),
    )
    .await;
    let info = e.posta.providers().await.remove(0);
    assert_eq!(
        info.oauth.unwrap().redirect_uri,
        format!("http://127.0.0.1:{port}/callback")
    );
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    assert_eq!(
        start.redirect_uri,
        format!("http://127.0.0.1:{port}/callback")
    );
    // The port is taken while the session is open.
    let err = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains(&format!("port {port}")), "{err}");
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    e.platform.browse(&start.auth_url).await;
    assert!(waiting.await.unwrap().is_ok());

    let e = OEnv::with(
        |p| {
            p.with_redirect(RedirectStyle::Bounce {
                url: "https://bounce.example/posta".into(),
                path: "/callback".into(),
            })
        },
        SchedulerConfig::default(),
    )
    .await;
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    assert_eq!(q["redirect_uri"], "https://bounce.example/posta");
    let port: u16 = q["state"].rsplit('.').next().unwrap().parse().unwrap();
    assert!(port > 0);
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    // The bounce page forwards to the loopback port named in `state`.
    e.platform.browse(&start.auth_url).await;
    assert!(waiting.await.unwrap().is_ok());
    let form = e.platform.state.lock().unwrap().token_forms[0].clone();
    assert_eq!(form["redirect_uri"], "https://bounce.example/posta");
}

#[tokio::test]
async fn tiktok_style_hex_pkce() {
    let e = OEnv::with(|p| p.with_pkce(Pkce::HexSha256), SchedulerConfig::default()).await;
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    assert_eq!(q["code_challenge"].len(), 64);
    assert!(q["code_challenge"].chars().all(|c| c.is_ascii_hexdigit()));
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    e.platform.browse(&start.auth_url).await;
    assert!(
        waiting.await.unwrap().is_ok(),
        "server accepted the hex challenge"
    );
}

#[tokio::test]
async fn fields_providers_refuse_browser_sign_in_and_vice_versa() {
    let e = OEnv::new().await;
    let err = e
        .posta
        .add_channel("mock-oauth", app("cid"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("through the browser"), "{err}");
    let ce = common::env();
    let err = ce
        .posta
        .begin_connect("mock", Fields::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("connects with fields"), "{err}");
    let err = ce
        .posta
        .begin_connect("nope", Fields::new())
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "Unknown platform `nope`");
}

/// Starts a sign-in with `options` and waits for it in the background.
async fn start_with(
    e: &OEnv,
    options: &[&str],
) -> (
    std::collections::HashMap<String, String>,
    tokio::task::JoinHandle<Result<ConnectOutcome>>,
) {
    let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
    let start = e
        .posta
        .begin_connect_with("mock-oauth", app("cid"), &options)
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    (q, tokio::spawn(async move { p.finish_connect(&sid).await }))
}

/// The platform sends the browser back with an error about permissions
/// while a choice was on: the core names the permission with its own code,
/// so the app never reads the platform's words.
#[tokio::test]
async fn a_refused_permission_comes_back_as_its_own_message() {
    let e = OEnv::new().await;
    let (q, waiting) = start_with(&e, &["analytics"]).await;
    assert_eq!(q["scope"], "posts.write offline stats.read");
    redirect(
        &q,
        &[
            ("error", "invalid_scope"),
            ("error_description", "Invalid Scopes: stats.read"),
            ("state", &q["state"]),
        ],
    )
    .await;
    let err = waiting.await.unwrap().unwrap_err();
    assert_eq!(err.code(), "connect");
    assert_eq!(
        err.to_string(),
        "The sign-in was refused because your Mock app doesn't have stats.read yet. Add it there first, or connect again without that choice"
    );
    let coded = messages::recognise(&err.to_string()).unwrap();
    assert_eq!(coded.code, "sign_in_scope_refused");
    assert_eq!(coded.params["permission"], "stats.read");

    // Words about permissions without naming one: every chosen permission.
    let (q, waiting) = start_with(&e, &["analytics"]).await;
    redirect(
        &q,
        &[
            ("error", "server_error"),
            ("error_description", "This app has no permission for that"),
            ("state", &q["state"]),
        ],
    )
    .await;
    let err = waiting.await.unwrap().unwrap_err().to_string();
    assert!(err.contains("doesn't have stats.read yet"), "{err}");

    // Facebook's "Permissions error" for a person who said no is a decline.
    let (q, waiting) = start_with(&e, &["analytics"]).await;
    redirect(
        &q,
        &[
            ("error", "access_denied"),
            ("error_description", "Permissions error"),
            ("state", &q["state"]),
        ],
    )
    .await;
    let err = waiting.await.unwrap().unwrap_err().to_string();
    assert_eq!(err, "The sign-in was declined in the browser");

    // Without a choice turned on, the platform's words are kept.
    let (q, waiting) = start_with(&e, &[]).await;
    redirect(
        &q,
        &[
            ("error", "invalid_scope"),
            ("error_description", "Invalid Scopes: posts.write"),
            ("state", &q["state"]),
        ],
    )
    .await;
    let err = waiting.await.unwrap().unwrap_err().to_string();
    assert_eq!(
        err,
        "The platform did not sign you in: Invalid Scopes: posts.write"
    );
}

#[tokio::test]
async fn cancelled_and_timed_out_sign_ins_have_codes() {
    let e = OEnv::new().await;
    e.posta.set_connect_timeout(Duration::from_millis(1));
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let err = e.posta.finish_connect(&start.session_id).await.unwrap_err();
    assert_eq!(
        messages::recognise(&err.to_string()).unwrap().code,
        "sign_in_timed_out"
    );
    assert_eq!(
        messages::recognise("The sign-in was cancelled")
            .unwrap()
            .code,
        "sign_in_cancelled"
    );
}

/// An optional permission asked for but not granted: connected anyway,
/// and the outcome names the choice that is off.
#[tokio::test]
async fn a_choice_not_granted_connects_without_it() {
    let e = OEnv::new().await;
    e.platform.state.lock().unwrap().granted_scope = Some("posts.write offline".into());
    let start = e
        .posta
        .begin_connect_with("mock-oauth", app("cid"), &["analytics".into()])
        .await
        .unwrap();
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    e.platform.browse(&start.auth_url).await;
    let ConnectOutcome::ChooseAccount {
        session_id,
        declined,
        ..
    } = waiting.await.unwrap().unwrap()
    else {
        panic!("expected account choice");
    };
    assert_eq!(declined.len(), 1);
    assert_eq!(declined[0].key, "analytics");
    assert_eq!(declined[0].permissions, ["stats.read"]);
    let coded = declined[0].message_coded.clone().unwrap();
    assert_eq!(coded.code, "option_not_granted");
    assert_eq!(coded.params["option"], "Also read statistics (Analytics)");
    // JSON: `declined` travels with the outcome.
    let v = serde_json::to_value(ConnectOutcome::ChooseAccount {
        session_id: session_id.clone(),
        accounts: vec![],
        declined: declined.clone(),
    })
    .unwrap();
    assert_eq!(v["declined"][0]["key"], "analytics");
    assert_eq!(
        v["declined"][0]["messageCoded"]["code"],
        "option_not_granted"
    );

    let ch = e
        .posta
        .choose_accounts(&session_id, vec!["a1".into()])
        .await
        .unwrap()
        .remove(0);
    // Asked for, not granted: a reconnect starts with it off.
    assert!(e.posta.granted_options(&ch.id).await.unwrap().is_empty());

    // Granted this time: no notice, and a reconnect starts with it on.
    e.platform.state.lock().unwrap().granted_scope = Some("posts.write offline stats.read".into());
    let start = e
        .posta
        .begin_connect_with("mock-oauth", app("cid"), &["analytics".into()])
        .await
        .unwrap();
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    e.platform.browse(&start.auth_url).await;
    let ConnectOutcome::ChooseAccount {
        session_id,
        declined,
        ..
    } = waiting.await.unwrap().unwrap()
    else {
        panic!("expected account choice");
    };
    assert!(declined.is_empty());
    let again = e
        .posta
        .choose_accounts(&session_id, vec!["a1".into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(again.id, ch.id);
    assert_eq!(
        e.posta.granted_options(&ch.id).await.unwrap(),
        ["analytics"]
    );
    // No choice outcome without a channel's record.
    assert!(e.posta.granted_options("nope").await.is_err());
}
