//! Posta's sign-in page (the HTTPS page that forwards a platform's redirect
//! to the loopback listener): one setting, used by every platform that
//! refuses `http://` redirects.

mod common;

use std::sync::Arc;

use common::platform::*;
use common::t0;
use posta_core::oauth::{self, RedirectStyle};
use posta_core::*;
use serde_json::json;

fn app(id: &str) -> Fields {
    let mut f = Fields::new();
    f.insert("client_id".into(), json!(id));
    f
}

/// `POSTA_OAUTH_BOUNCE_URL` is read when Posta opens; the built-in address
/// is only seen when it is unset.
fn env_var_unset() -> bool {
    std::env::var(oauth::BOUNCE_URL_ENV).is_err()
}

fn open_defaults() -> (Posta, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: Arc::new(MockClock::new(t0())),
            secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
            registry: ProviderRegistry::with_env(&posta_core::providers::ProviderEnv {
                http: posta_core::providers::http::HttpClient::default(),
                mock_enabled: false,
            }),
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    (posta, dir)
}

#[tokio::test]
async fn the_built_in_page_works_out_of_the_box() {
    if !env_var_unset() {
        return;
    }
    let (posta, _dir) = open_defaults();
    assert_eq!(
        posta.sign_in_page_url().await.unwrap().as_deref(),
        Some("https://posta.undivided.app/oauth/")
    );
    let infos = posta.providers().await;
    for id in ["linkedin", "facebook", "instagram"] {
        let o = infos.iter().find(|p| p.id == id).unwrap().oauth.clone();
        let o = o.unwrap();
        assert!(o.uses_sign_in_page);
        assert_eq!(o.redirect_uri, oauth::DEFAULT_SIGN_IN_PAGE_URL, "{id}");
        assert!(o.sign_in_page_missing.is_none());
    }
    let mut f = app("cid");
    f.insert("client_secret".into(), json!("secret"));
    let start = posta.begin_connect("linkedin", f).await.unwrap();
    assert_eq!(start.redirect_uri, "https://posta.undivided.app/oauth/");
    posta.cancel_connect(&start.session_id).await.unwrap();
}

#[tokio::test]
async fn meta_and_linkedin_are_listed_and_say_the_page_is_missing() {
    let (posta, _dir) = open_defaults();
    // Explicitly empty: no sign-in page.
    assert_eq!(posta.set_sign_in_page_url(Some("")).await.unwrap(), None);
    assert_eq!(posta.sign_in_page_url().await.unwrap(), None);
    let infos = posta.providers().await;
    for id in ["linkedin", "facebook", "instagram"] {
        let info = infos.iter().find(|p| p.id == id).expect(id);
        let o = info.oauth.as_ref().unwrap();
        assert!(o.uses_sign_in_page, "{id}");
        assert_eq!(o.redirect_uri, "", "{id}: no made-up address");
        let missing = o.sign_in_page_missing.as_deref().unwrap();
        assert_eq!(
            missing,
            format!(
                "Sign-in for {} needs Posta's sign-in page, which is not set up yet.",
                info.name
            )
        );
        let v = serde_json::to_value(info).unwrap();
        assert_eq!(v["oauth"]["usesSignInPage"], json!(true));
        assert_eq!(v["oauth"]["signInPageMissing"], json!(missing));

        // Connecting fails with a typed error before anything is opened.
        let mut f = app("cid");
        f.insert("client_secret".into(), json!("secret"));
        let err = posta.begin_connect(id, f).await.unwrap_err();
        assert!(matches!(err, Error::SignInPageMissing(_)), "{err:?}");
        assert_eq!(err.code(), "sign_in_page_missing");
        assert_eq!(err.to_string(), missing);
    }
    // Loopback platforms are unaffected.
    for id in ["x", "tiktok"] {
        let o = infos.iter().find(|p| p.id == id).unwrap().oauth.clone();
        let o = o.unwrap();
        assert!(!o.uses_sign_in_page && o.sign_in_page_missing.is_none());
    }
    // No placeholder domain anywhere.
    let all = serde_json::to_string(&infos).unwrap();
    assert!(!all.contains(".example"), "{all}");
    // Forgetting the saved value brings the environment or built-in back.
    assert!(posta.set_sign_in_page_url(None).await.unwrap().is_some() || !env_var_unset());
}

#[tokio::test]
async fn the_saved_address_fills_every_platform_and_can_be_cleared() {
    let (posta, _dir) = open_defaults();
    let before = posta.sign_in_page_url().await.unwrap();
    // Checked: HTTPS only (http://localhost for development), no query.
    for bad in [
        "http://bounce.example.org/x",
        "bounce.example.org",
        "https://bounce.example.org/x?a=1",
        "ftp://bounce.example.org",
    ] {
        let err = posta.set_sign_in_page_url(Some(bad)).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{bad}: {err:?}");
    }
    assert_eq!(posta.sign_in_page_url().await.unwrap(), before);
    let page = "https://sign-in.example.org/posta/";
    assert_eq!(
        posta
            .set_sign_in_page_url(Some(&format!("  {page} ")))
            .await
            .unwrap()
            .as_deref(),
        Some(page)
    );
    for info in posta.providers().await {
        let Some(o) = info.oauth else { continue };
        if o.uses_sign_in_page {
            assert_eq!(o.redirect_uri, page, "{}", info.id);
            assert!(o.sign_in_page_missing.is_none());
        }
    }
    let mut f = app("cid");
    f.insert("client_secret".into(), json!("secret"));
    let start = posta.begin_connect("facebook", f).await.unwrap();
    assert_eq!(start.redirect_uri, page);
    let q = query_of(&start.auth_url);
    assert_eq!(q["redirect_uri"], page);
    posta.cancel_connect(&start.session_id).await.unwrap();

    // Forgotten: back to what applied before. Blank: "not set up".
    assert_eq!(posta.set_sign_in_page_url(None).await.unwrap(), before);
    assert_eq!(posta.set_sign_in_page_url(Some(" ")).await.unwrap(), None);
    let fb = posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == "facebook")
        .unwrap();
    assert!(fb.oauth.unwrap().sign_in_page_missing.is_some());
}

#[tokio::test]
async fn the_page_forwards_to_the_port_at_the_end_of_state() {
    // A provider that uses the shared page, against a stand-in platform: the
    // stand-in "browser" plays the page by redirecting to
    // http://127.0.0.1:<last part of state>/callback (what docs/bounce does).
    let e = OEnv::with(
        |p| p.with_redirect(RedirectStyle::sign_in_page()),
        SchedulerConfig::default(),
    )
    .await;
    e.posta.set_sign_in_page_url(Some("")).await.unwrap();
    let info = e.posta.providers().await.remove(0);
    {
        assert!(info.oauth.unwrap().sign_in_page_missing.is_some());
        let err = e
            .posta
            .begin_connect("mock-oauth", app("cid"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::SignInPageMissing(_)));
    }
    e.posta
        .set_sign_in_page_url(Some("https://sign-in.example.org/posta"))
        .await
        .unwrap();
    let start = e
        .posta
        .begin_connect("mock-oauth", app("cid"))
        .await
        .unwrap();
    let q = query_of(&start.auth_url);
    assert_eq!(q["redirect_uri"], "https://sign-in.example.org/posta");
    let port: u16 = q["state"].rsplit('.').next().unwrap().parse().unwrap();
    assert!(oauth::SIGN_IN_PAGE_PORTS.contains(&port), "{port}");
    let p = e.posta.clone();
    let sid = start.session_id.clone();
    let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
    e.platform.browse(&start.auth_url).await;
    assert!(waiting.await.unwrap().is_ok());
    let form = e.platform.state.lock().unwrap().token_forms[0].clone();
    assert_eq!(form["redirect_uri"], "https://sign-in.example.org/posta");
}

#[test]
fn address_rules() {
    use oauth::{check_sign_in_page_url as check, resolve_sign_in_page as resolve};
    assert_eq!(check(" https://a.org/x ").unwrap(), "https://a.org/x");
    assert!(
        check("http://localhost:8080/x").is_ok(),
        "local development"
    );
    assert!(check("http://127.0.0.1/x").is_ok());
    assert!(check("http://a.org/x").is_err());
    assert!(check("https://a.org/x#f").is_err());
    assert_eq!(
        resolve(Some("https://s"), Some("https://e")).as_deref(),
        Some("https://s")
    );
    assert_eq!(
        resolve(None, Some("https://e")).as_deref(),
        Some("https://e")
    );
    // Present but blank: explicitly no page.
    assert_eq!(resolve(Some(" "), Some("https://e")), None);
    assert_eq!(resolve(None, Some("")), None);
    assert_eq!(
        resolve(None, None).as_deref(),
        Some("https://posta.undivided.app/oauth/")
    );
    assert!(check(oauth::DEFAULT_SIGN_IN_PAGE_URL).is_ok());
    assert!(RedirectStyle::sign_in_page().uses_sign_in_page());
    assert!(
        !RedirectStyle::Bounce {
            url: "https://a.org".into(),
            path: "/callback".into()
        }
        .uses_sign_in_page()
    );
}
