//! The command layer against a real `Posta` on a temp data dir, with the mock
//! provider and file secrets. No window is needed: the Tauri commands are thin
//! wrappers over these `ops` functions.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use posta_core::providers::http::HttpClient;
use posta_core::providers::mock_oauth::MockOAuth;
use posta_core::{
    MemorySecretStore, NewPost, PostMode, PostPatch, PostStatus, Posta, PostaOptions,
    ProviderRegistry, SchedulerConfig, SendFrom, SystemClock, ThreadItem,
};
use posta_desktop_lib::changes;
use posta_desktop_lib::commands::{
    ops, AddChannelArgs, BeginConnectArgs, BucketArgs, ChannelAnalyticsArgs, ChooseAccountsArgs,
    FinishWithUrlArgs, IdArgs, ImportMediaArgs, ListPostsArgs, PostAnalyticsArgs, ProviderArgs,
    RunToolArgs, SearchMentionsArgs, SessionArgs, SetChannelDisabledArgs, SetLateWindowArgs,
    TestBucketArgs, UpdatePostArgs,
};
use serde_json::{json, Value};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A 1x1 transparent PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn open(dir: &std::path::Path) -> Posta {
    // Same values in every test, so parallel tests do not disagree.
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    Posta::open(dir).expect("open posta")
}

#[tokio::test(flavor = "multi_thread")]
async fn mock_channel_post_now_publishes_after_a_tick() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());

    let providers = ops::providers(&posta).await.unwrap();
    assert!(
        providers.iter().any(|p| p.id == "mock"),
        "mock provider listed"
    );

    let fields = json!({ "name": "Tester" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    assert_eq!(ch.provider, "mock");
    assert_eq!(ops::channels(&posta).await.unwrap().len(), 1);

    let png = dir.path().join("pic.png");
    std::fs::write(&png, PNG).unwrap();
    let media = ops::import_media(
        &posta,
        ImportMediaArgs {
            path: png.to_string_lossy().into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(media.mime, "image/png");
    assert!(std::path::Path::new(&media.path).exists());
    assert!(media
        .path
        .starts_with(&*dir.path().join("media").to_string_lossy()));
    assert_eq!(ops::list_media(&posta).await.unwrap().len(), 1);

    let created = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hello from the command layer".into(),
            media: vec![media.id.clone()],
            thread: vec![ThreadItem {
                content: "and a reply".into(),
                media: vec![],
                delay_minutes: Some(0),
            }],
            mode: PostMode::Now,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(created.len(), 2);
    assert_eq!(created[0].media[0].id, media.id);
    assert_eq!(created[0].media[0].mime, "image/png");

    // Root first, then the reply once its parent is published.
    posta.tick().await.unwrap();
    posta.tick().await.unwrap();

    let all = ops::list_posts(&posta, ListPostsArgs::default())
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    for p in &all {
        assert_eq!(p.status, PostStatus::Published, "{p:?}");
        assert!(p.published_at.is_some());
    }
    let published = ops::list_posts(
        &posta,
        ListPostsArgs {
            status: Some(PostStatus::Published),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(published.len(), 2);

    // Published posts can't be edited; the message is readable.
    let err = ops::update_post(
        &posta,
        UpdatePostArgs {
            id: created[0].id.clone(),
            patch: PostPatch {
                content: Some("changed".into()),
                ..Default::default()
            },
        },
    )
    .await
    .unwrap_err();
    assert!(err.message.starts_with("A published post"), "{err}");

    let status = ops::scheduler_status(&posta).await.unwrap();
    assert_eq!(status.late_count, 0);
    assert!(ops::late_posts(&posta).await.unwrap().is_empty());

    ops::delete_media(&posta, IdArgs { id: media.id })
        .await
        .unwrap();
    assert!(ops::list_media(&posta).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn drafts_patch_and_late_window() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Drafter" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();

    let draft = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "draft".into(),
            mode: PostMode::Draft,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .remove(0);
    assert_eq!(draft.status, PostStatus::Draft);

    // The patch shape the frontend sends deserializes into PostPatch.
    let patch: PostPatch = serde_json::from_value(json!({
        "content": "edited",
        "media": [],
        "publishAt": "2099-01-01T10:00:00.000Z",
        "status": "scheduled"
    }))
    .unwrap();
    let p = ops::update_post(
        &posta,
        UpdatePostArgs {
            id: draft.id.clone(),
            patch,
        },
    )
    .await
    .unwrap();
    assert_eq!(p.content, "edited");
    assert_eq!(p.status, PostStatus::Scheduled);

    // list_posts args from the frontend: bounds optional, null allowed.
    let args: ListPostsArgs = serde_json::from_value(
        json!({ "from": "2098-12-31T00:00:00.000Z", "to": null, "status": null }),
    )
    .unwrap();
    assert_eq!(ops::list_posts(&posta, args).await.unwrap().len(), 1);

    assert_eq!(ops::late_window_minutes(&posta).await.unwrap(), 10);
    ops::set_late_window_minutes(&posta, SetLateWindowArgs { minutes: 30 })
        .await
        .unwrap();
    assert_eq!(ops::late_window_minutes(&posta).await.unwrap(), 30);
    let err = ops::set_late_window_minutes(&posta, SetLateWindowArgs { minutes: -1 })
        .await
        .unwrap_err();
    assert_eq!(err.message, "The window can't be negative");
    assert_eq!(err.code, "invalid");

    ops::remove_channel(&posta, IdArgs { id: ch.id })
        .await
        .unwrap();
    assert!(ops::list_posts(&posta, ListPostsArgs::default())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn watcher_reports_status_changes() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Watcher" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();

    let hits = Arc::new(AtomicUsize::new(0));
    let (stop, rx) = tokio::sync::watch::channel(false);
    let h = hits.clone();
    let task = tokio::spawn(changes::watch_changes(
        posta.clone(),
        rx,
        Duration::from_millis(50),
        move || {
            h.fetch_add(1, Ordering::SeqCst);
        },
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no change, no event");

    ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id],
            content: "now".into(),
            mode: PostMode::Now,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    posta.tick().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(hits.load(Ordering::SeqCst) >= 1, "event after publish");

    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_can_be_turned_off_and_on() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Switch" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    assert!(!ch.disabled);

    // The args shape the frontend sends.
    let args: SetChannelDisabledArgs =
        serde_json::from_value(json!({ "id": ch.id, "disabled": true })).unwrap();
    let off = ops::set_channel_disabled(&posta, args).await.unwrap();
    assert!(off.disabled);
    assert!(ops::channels(&posta).await.unwrap()[0].disabled);

    let on = ops::set_channel_disabled(
        &posta,
        SetChannelDisabledArgs {
            id: ch.id.clone(),
            disabled: false,
        },
    )
    .await
    .unwrap();
    assert!(!on.disabled);

    let missing = ops::set_channel_disabled(
        &posta,
        SetChannelDisabledArgs {
            id: "nope".into(),
            disabled: true,
        },
    )
    .await
    .unwrap_err();
    assert!(missing.message.starts_with("Could not find"), "{missing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn attempts_lists_the_send_log() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Logger" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    let post = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "log me".into(),
            mode: PostMode::Now,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .remove(0);

    // Nothing tried yet.
    let none = ops::attempts(
        &posta,
        IdArgs {
            id: post.id.clone(),
        },
    )
    .await
    .unwrap();
    assert!(none.is_empty(), "{none:?}");

    posta.tick().await.unwrap();
    let log = ops::attempts(
        &posta,
        IdArgs {
            id: post.id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].attempt, 1);
    // camelCase JSON for the UI.
    let v = serde_json::to_value(&log[0]).unwrap();
    assert!(v.get("attempt").is_some() && v.get("outcome").is_some() && v.get("message").is_some());

    let err = ops::attempts(&posta, IdArgs { id: "nope".into() })
        .await
        .unwrap_err();
    assert!(err.message.starts_with("Could not find"), "{err}");
    assert_eq!(err.code, "not_found");
}

// ------------------------------------------------------------------ mock-oauth

/// A fake of the `mock-oauth` platform API (see posta-core's
/// `providers/mock_oauth.rs`): token exchange, the signed-in user, two
/// accounts, boards, and posting.
async fn fake_platform() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access-1",
            "refresh_token": "refresh-1",
            "expires_in": 3600,
            "token_type": "bearer",
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "u1", "name": "Ursula", "username": "ursula"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/accounts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": "a1", "name": "Page One", "username": "one"},
            {"id": "a2", "name": "Page Two", "username": "two"},
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/accounts/[^/]+/boards$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"data": [{"id": "b1", "name": "Recipes"}, {"id": "b2", "name": "Travel"}]}),
        ))
        .mount(&server)
        .await;
    server
}

/// Posta with the default providers plus `mock-oauth` talking to `base`.
/// Built explicitly (not from POSTA_MOCK_OAUTH_URL) so parallel tests each
/// get their own fake platform.
fn open_oauth(dir: &std::path::Path, base: &str) -> Posta {
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    let http = HttpClient::default();
    let mut registry = ProviderRegistry::with_defaults(http.clone());
    registry.register(Arc::new(MockOAuth::new(http, base)));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(SystemClock),
            secrets: Box::new(MemorySecretStore::default()),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .expect("open posta")
}

/// A query parameter of a URL, as written (the tests only read plain values).
fn query_param(url: &str, key: &str) -> String {
    let q = url.split_once('?').map(|(_, q)| q).unwrap_or_default();
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| panic!("no {key} in {url}"))
}

/// The browser coming back to Posta after the user approved.
async fn browser_returns(redirect_uri: &str, code: &str, state: &str) -> u16 {
    reqwest::get(format!("{redirect_uri}?code={code}&state={state}"))
        .await
        .expect("loopback listener answers")
        .status()
        .as_u16()
}

/// A connected mock-oauth channel (account a1), through the commands.
async fn connect_mock_oauth(posta: &Posta) -> posta_core::Channel {
    let start = ops::begin_connect(
        posta,
        serde_json::from_value(
            json!({"provider": "mock-oauth", "appFields": {"client_id": "cid"}}),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let p = posta.clone();
    let sid = start.session_id.clone();
    let waiting =
        tokio::spawn(async move { ops::finish_connect(&p, SessionArgs { session_id: sid }).await });
    let state = query_param(&start.auth_url, "state");
    assert_eq!(
        browser_returns(&start.redirect_uri, "code-1", &state).await,
        200
    );
    waiting.await.unwrap().unwrap();
    ops::choose_accounts(
        posta,
        ChooseAccountsArgs {
            session_id: start.session_id,
            account_ids: vec!["a1".into()],
        },
    )
    .await
    .unwrap()
    .remove(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn providers_describe_oauth_settings_and_media_host() {
    let platform = fake_platform().await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_oauth(dir.path(), &platform.uri());
    let all = ops::providers(&posta).await.unwrap();
    let info = all.iter().find(|p| p.id == "mock-oauth").expect("listed");
    // The JSON the UI reads.
    let v = serde_json::to_value(info).unwrap();
    assert_eq!(v["authKind"], "oauth");
    assert_eq!(v["needsMediaHost"], true);
    assert_eq!(v["accountSelection"], true);
    assert!(v["oauth"]["redirectUri"]
        .as_str()
        .unwrap()
        .starts_with("http://127.0.0.1"));
    assert_eq!(v["platformScheduling"]["minLeadMinutes"], 10);
    let keys: Vec<_> = v["settingsFields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(keys, ["visibility", "title", "board"]);
    assert_eq!(v["settingsFields"][2]["optionsTool"], "boards");
    assert_eq!(v["fields"][1]["required"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_sign_in_end_to_end_with_account_choice() {
    let platform = fake_platform().await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_oauth(dir.path(), &platform.uri());

    // Missing app credentials: a readable sentence.
    let err = ops::begin_connect(
        &posta,
        BeginConnectArgs {
            provider: "mock-oauth".into(),
            app_fields: Default::default(),
            options: vec![],
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert_eq!(
        err.message,
        "Enter the client id of your Mock OAuth (testing) app"
    );
    let status = ops::oauth_app(
        &posta,
        ProviderArgs {
            provider: "mock-oauth".into(),
        },
    )
    .await
    .unwrap();
    assert!(!status.configured);

    // The args shape the frontend sends.
    let args: BeginConnectArgs = serde_json::from_value(
        json!({"provider": "mock-oauth", "appFields": {"client_id": "cid", "client_secret": ""}}),
    )
    .unwrap();
    let start = ops::begin_connect(&posta, args).await.unwrap();
    let start_json = serde_json::to_value(&start).unwrap();
    assert!(start_json["sessionId"].is_string());
    assert!(start_json["authUrl"]
        .as_str()
        .unwrap()
        .starts_with(&format!("{}/oauth/authorize?", platform.uri())));
    assert_eq!(query_param(&start.auth_url, "client_id"), "cid");

    // Waiting does not block: the call runs as a task while we play the browser.
    let p = posta.clone();
    let sid = start.session_id.clone();
    let waiting =
        tokio::spawn(async move { ops::finish_connect(&p, SessionArgs { session_id: sid }).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());
    let state = query_param(&start.auth_url, "state");
    assert_eq!(
        browser_returns(&start.redirect_uri, "code-1", &state).await,
        200
    );
    let outcome = waiting.await.unwrap().unwrap();
    let out = serde_json::to_value(&outcome).unwrap();
    assert_eq!(out["status"], "chooseAccount");
    assert_eq!(out["sessionId"], start.session_id.as_str());
    assert_eq!(out["accounts"][0]["id"], "a1");
    assert_eq!(out["accounts"][1]["name"], "Page Two");

    let args: ChooseAccountsArgs =
        serde_json::from_value(json!({"sessionId": start.session_id, "accountIds": ["a1", "a2"]}))
            .unwrap();
    let chans = ops::choose_accounts(&posta, args).await.unwrap();
    assert_eq!(chans.len(), 2);
    assert_eq!(chans[0].name, "Page One");
    assert_eq!(chans[0].provider, "mock-oauth");
    assert_eq!(ops::channels(&posta).await.unwrap().len(), 2);

    // The app credentials are remembered (the secret is never returned).
    let status = ops::oauth_app(
        &posta,
        ProviderArgs {
            provider: "mock-oauth".into(),
        },
    )
    .await
    .unwrap();
    assert!(status.configured);
    assert_eq!(status.fields.get("client_id"), Some(&json!("cid")));

    // The session is gone; cancelling it again is not an error.
    ops::cancel_connect(
        &posta,
        SessionArgs {
            session_id: start.session_id,
        },
    )
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_sign_in_can_be_cancelled_and_pasted_address_works() {
    let platform = fake_platform().await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_oauth(dir.path(), &platform.uri());
    let begin = || {
        ops::begin_connect(
            &posta,
            BeginConnectArgs {
                provider: "mock-oauth".into(),
                app_fields: json!({"client_id": "cid"}).as_object().unwrap().clone(),
                options: vec![],
            },
        )
    };

    // Cancel while waiting: the waiting call ends with a `connect` error.
    let start = begin().await.unwrap();
    let p = posta.clone();
    let sid = start.session_id.clone();
    let waiting =
        tokio::spawn(async move { ops::finish_connect(&p, SessionArgs { session_id: sid }).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    ops::cancel_connect(
        &posta,
        SessionArgs {
            session_id: start.session_id.clone(),
        },
    )
    .await
    .unwrap();
    let err = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .expect("cancel ends the wait")
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code, "connect");
    assert_eq!(err.message, "The sign-in was cancelled");
    assert_eq!(err.coded.unwrap().code, "sign_in_cancelled");

    // Pasting the address the browser ended on: a wrong state is refused,
    // the right one connects.
    let start = begin().await.unwrap();
    let err = ops::finish_connect_with_url(
        &posta,
        FinishWithUrlArgs {
            session_id: start.session_id.clone(),
            url: format!("{}?code=c&state=nope", start.redirect_uri),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "connect");
    let state = query_param(&start.auth_url, "state");
    let args: FinishWithUrlArgs = serde_json::from_value(json!({
        "sessionId": start.session_id,
        "url": format!("{}?code=c&state={state}", start.redirect_uri),
    }))
    .unwrap();
    let outcome = ops::finish_connect_with_url(&posta, args).await.unwrap();
    assert_eq!(
        serde_json::to_value(&outcome).unwrap()["status"],
        "chooseAccount"
    );

    // An unknown session reads as "not found".
    let err = ops::finish_connect(
        &posta,
        SessionArgs {
            session_id: "nope".into(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "not_found");
}

/// A sign-in choice the developer app lacks: the platform comes back with
/// an error about scopes, and the app gets `sign_in_scope_refused` with the
/// permission (never the platform's words to match). A reconnect starts
/// with only the granted choices.
#[tokio::test(flavor = "multi_thread")]
async fn refused_choice_has_a_code_and_reconnect_starts_with_granted_choices() {
    let platform = fake_platform().await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_oauth(dir.path(), &platform.uri());

    let info = ops::providers(&posta).await.unwrap();
    let mock = info.iter().find(|p| p.id == "mock-oauth").unwrap();
    let opts = serde_json::to_value(&mock.oauth.as_ref().unwrap().optional_scopes).unwrap();
    assert_eq!(opts[0]["key"], "analytics");
    assert_eq!(opts[0]["app"], "Mock app");
    assert_eq!(opts[0]["steps"][1], "Find stats.read and add it.");
    assert_eq!(opts[0]["guideAnchor"], "");

    let args: BeginConnectArgs = serde_json::from_value(json!({
        "provider": "mock-oauth",
        "appFields": {"client_id": "cid"},
        "options": ["analytics"],
    }))
    .unwrap();
    let start = ops::begin_connect(&posta, args).await.unwrap();
    assert_eq!(
        query_param(&start.auth_url, "scope"),
        "posts.write+offline+stats.read"
    );
    let p = posta.clone();
    let sid = start.session_id.clone();
    let waiting =
        tokio::spawn(async move { ops::finish_connect(&p, SessionArgs { session_id: sid }).await });
    let state = query_param(&start.auth_url, "state");
    reqwest::get(format!(
        "{}?error=invalid_scope&error_description=Invalid%20Scopes%3A%20stats.read&state={state}",
        start.redirect_uri
    ))
    .await
    .unwrap();
    let err = waiting.await.unwrap().unwrap_err();
    assert_eq!(err.code, "connect");
    let coded = err.coded.unwrap();
    assert_eq!(coded.code, "sign_in_scope_refused");
    assert_eq!(coded.params["permission"], "stats.read");
    assert_eq!(coded.params["app"], "Mock app");

    // The fake platform does not say what it granted: nothing is ticked.
    let ch = connect_mock_oauth(&posta).await;
    assert!(ops::granted_options(&posta, IdArgs { id: ch.id })
        .await
        .unwrap()
        .is_empty());
    let err = ops::granted_options(&posta, IdArgs { id: "nope".into() })
        .await
        .unwrap_err();
    assert_eq!(err.code, "not_found");
}

#[tokio::test(flavor = "multi_thread")]
async fn validate_predict_tool_and_media_host_required() {
    let platform = fake_platform().await;
    let dir = tempfile::tempdir().unwrap();
    let posta = open_oauth(dir.path(), &platform.uri());
    let ch = connect_mock_oauth(&posta).await;

    let in_2h = chrono::Utc::now() + chrono::Duration::hours(2);
    let post = |settings: Value, media: Vec<String>, thread: Vec<ThreadItem>| -> NewPost {
        serde_json::from_value(json!({
            "channelIds": [ch.id],
            "content": "<p>Hello <strong>there</strong></p>",
            "perChannel": { (ch.id.clone()): { "settings": settings } },
            "media": media,
            "thread": thread,
            "publishAt": in_2h,
            "mode": "schedule",
        }))
        .unwrap()
    };

    // Settings are checked against the provider's fields.
    let err = ops::validate_post(&posta, post(json!({}), vec![], vec![]))
        .await
        .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert_eq!(err.message, "Mock OAuth (testing): Visibility is required");
    ops::validate_post(
        &posta,
        post(json!({"visibility": "public"}), vec![], vec![]),
    )
    .await
    .unwrap();

    // Media on a platform that fetches by URL, with no bucket: typed error.
    let png = dir.path().join("pic.png");
    std::fs::write(&png, PNG).unwrap();
    let m = ops::import_media(
        &posta,
        ImportMediaArgs {
            path: png.to_string_lossy().into(),
        },
    )
    .await
    .unwrap();
    let err = ops::validate_post(
        &posta,
        post(json!({"visibility": "public"}), vec![m.id.clone()], vec![]),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "media_host_required");
    assert!(err.message.contains("storage bucket"), "{err}");

    // Two hours ahead: the platform holds it. With a thread: this computer.
    let from = ops::predict_send_from(&posta, post(json!({}), vec![], vec![]))
        .await
        .unwrap();
    assert_eq!(from[&ch.id], SendFrom::Platform);
    assert_eq!(
        serde_json::to_value(&from).unwrap()[&ch.id],
        json!("platform")
    );
    let reply = ThreadItem {
        content: "more".into(),
        media: vec![],
        delay_minutes: Some(5),
    };
    let from = ops::predict_send_from(&posta, post(json!({}), vec![], vec![reply]))
        .await
        .unwrap();
    assert_eq!(from[&ch.id], SendFrom::ThisComputer);

    // A dynamic setting list through the provider tool.
    let args: RunToolArgs =
        serde_json::from_value(json!({"channelId": ch.id, "tool": "boards"})).unwrap();
    let boards = ops::run_provider_tool(&posta, args).await.unwrap();
    assert_eq!(
        boards,
        json!([{"value": "b1", "label": "Recipes"}, {"value": "b2", "label": "Travel"}])
    );
    let err = ops::run_provider_tool(
        &posta,
        RunToolArgs {
            channel_id: ch.id.clone(),
            tool: "nope".into(),
            input: Value::Null,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "invalid");

    // Mention search: this platform has none, which is said in a sentence.
    let args: SearchMentionsArgs =
        serde_json::from_value(json!({"channelId": ch.id, "query": "@ada"})).unwrap();
    let err = ops::search_mentions(&posta, args).await.unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("can't search"), "{}", err.message);
}

#[tokio::test(flavor = "multi_thread")]
async fn media_bucket_settings_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    assert_eq!(ops::media_bucket(&posta).await.unwrap(), None);

    // Testing with nothing saved: the typed "set one up" error.
    let err = ops::test_media_bucket(&posta, TestBucketArgs::default())
        .await
        .unwrap_err();
    assert_eq!(err.code, "media_host_required");

    // The shape the frontend sends.
    let args: BucketArgs = serde_json::from_value(json!({"config": {
        "endpoint": "http://127.0.0.1:9",
        "region": "auto",
        "bucket": "posta-media",
        "accessKeyId": "AKID",
        "secretAccessKey": "shh",
        "publicBaseUrl": null,
    }}))
    .unwrap();
    let saved = ops::set_media_bucket(&posta, args).await.unwrap();
    assert_eq!(saved.bucket, "posta-media");
    assert_eq!(saved.secret_access_key, "", "the secret is never returned");
    let back = ops::media_bucket(&posta).await.unwrap().expect("saved");
    assert_eq!(back.access_key_id, "AKID");
    assert_eq!(back.secret_access_key, "");

    // Nothing listens on port 9: the test fails with a sentence.
    let err = ops::test_media_bucket(&posta, TestBucketArgs { config: None })
        .await
        .unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(!err.message.is_empty());

    ops::clear_media_bucket(&posta).await.unwrap();
    assert_eq!(ops::media_bucket(&posta).await.unwrap(), None);
}

// ------------------------------------------------------------------ through IPC

/// The sign-in driven through Tauri's IPC (mock runtime): the
/// `#[tauri::command]` wrappers, the `{ args }` JSON the frontend sends, and
/// the `{ code, message }` errors it receives. `finish_connect` waits on its
/// own thread while the test plays the browser, as the UI does.
#[test]
fn sign_in_through_tauri_ipc() {
    use posta_desktop_lib::commands;
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;

    let platform = tauri::async_runtime::block_on(fake_platform());
    let dir = tempfile::tempdir().unwrap();
    let posta = open_oauth(dir.path(), &platform.uri());
    let app = mock_builder()
        .manage(posta)
        .invoke_handler(tauri::generate_handler![
            commands::providers,
            commands::channels,
            commands::begin_connect,
            commands::finish_connect,
            commands::finish_connect_with_url,
            commands::cancel_connect,
            commands::choose_accounts,
            commands::oauth_app,
            commands::channel_analytics,
            commands::post_analytics,
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let invoke = |w: &tauri::WebviewWindow<tauri::test::MockRuntime>, cmd: &str, args: Value| {
        get_ipc_response(
            w,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                // The app's own origin, so the command counts as local.
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(json!({ "args": args })),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
    };

    let providers = invoke(&webview, "providers", json!({})).unwrap();
    assert!(providers
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == "mock-oauth" && p["authKind"] == "oauth"));

    // A structured error crosses the boundary.
    let err = invoke(
        &webview,
        "begin_connect",
        json!({"provider": "mock-oauth", "appFields": {}}),
    )
    .unwrap_err();
    assert_eq!(err["code"], "invalid");
    assert_eq!(
        err["message"],
        "Enter the client id of your Mock OAuth (testing) app"
    );

    let start = invoke(
        &webview,
        "begin_connect",
        json!({"provider": "mock-oauth", "appFields": {"client_id": "cid"}}),
    )
    .unwrap();
    let session = start["sessionId"].as_str().unwrap().to_string();
    let auth_url = start["authUrl"].as_str().unwrap().to_string();
    let redirect = start["redirectUri"].as_str().unwrap().to_string();

    let w = webview.clone();
    let sid = session.clone();
    let waiting =
        std::thread::spawn(move || invoke(&w, "finish_connect", json!({ "sessionId": sid })));
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !waiting.is_finished(),
        "finish_connect waits for the browser"
    );
    let state = query_param(&auth_url, "state");
    let status = tauri::async_runtime::block_on(browser_returns(&redirect, "code-ipc", &state));
    assert_eq!(status, 200);
    let outcome = waiting.join().unwrap().unwrap();
    assert_eq!(outcome["status"], "chooseAccount");
    assert_eq!(outcome["accounts"].as_array().unwrap().len(), 2);

    let chans = invoke(
        &webview,
        "choose_accounts",
        json!({ "sessionId": session, "accountIds": ["a2"] }),
    )
    .unwrap();
    assert_eq!(chans[0]["name"], "Page Two");
    assert_eq!(chans[0]["provider"], "mock-oauth");
    let all = invoke(&webview, "channels", json!({})).unwrap();
    assert_eq!(all.as_array().unwrap().len(), 1);

    // Statistics through IPC, with the camelCase args the frontend sends.
    let stats = invoke(
        &webview,
        "channel_analytics",
        json!({ "channelId": chans[0]["id"], "days": 7 }),
    )
    .unwrap();
    assert_eq!(stats["status"], "notAvailable");
    assert_eq!(stats["channelId"], chans[0]["id"]);
    let err = invoke(
        &webview,
        "post_analytics",
        json!({ "postId": "nope", "refresh": true }),
    )
    .unwrap_err();
    assert_eq!(err["code"], "not_found");

    // Cancel a waiting sign-in through IPC.
    let start = invoke(
        &webview,
        "begin_connect",
        json!({"provider": "mock-oauth", "appFields": {}}),
    )
    .unwrap();
    let session = start["sessionId"].as_str().unwrap().to_string();
    let w = webview.clone();
    let sid = session.clone();
    let waiting =
        std::thread::spawn(move || invoke(&w, "finish_connect", json!({ "sessionId": sid })));
    std::thread::sleep(Duration::from_millis(100));
    invoke(&webview, "cancel_connect", json!({ "sessionId": session })).unwrap();
    let err = waiting.join().unwrap().unwrap_err();
    assert_eq!(err["code"], "connect");
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_threads_family_sign_in_page_and_disconnect() {
    use posta_desktop_lib::commands::{SaveThreadArgs, SignInPageArgs};
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Threader" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    let posts = ops::create_post(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "first".into(),
            mode: PostMode::Draft,
            thread: vec![ThreadItem {
                content: "second".into(),
                media: vec![],
                delay_minutes: Some(5),
            }],
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // The shape the frontend sends.
    let args: SaveThreadArgs = serde_json::from_value(json!({
        "rootId": posts[0].id,
        "items": [
            { "id": posts[1].id, "content": "second, edited", "media": [], "delayMinutes": 15 },
            { "content": "third", "media": [], "delayMinutes": 0 }
        ]
    }))
    .unwrap();
    let saved = ops::save_thread(&posta, args).await.unwrap();
    assert_eq!(saved.len(), 3);
    let fam = ops::post_family(
        &posta,
        IdArgs {
            id: posts[0].id.clone(),
        },
    )
    .await
    .unwrap();
    let v = serde_json::to_value(&fam).unwrap();
    assert_eq!(v["thread"][1]["delayMinutes"], 15);
    assert_eq!(v["thread"][2]["content"], "third");

    // Validation per channel.
    let checks = ops::validate_post_all(
        &posta,
        NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "x".repeat(501),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(checks[0].problems.len(), 1);

    // Sign-in page: set, turn off, reset.
    let set: SignInPageArgs =
        serde_json::from_value(json!({ "url": "https://example.org/oauth/" })).unwrap();
    assert_eq!(
        ops::set_sign_in_page_url(&posta, set)
            .await
            .unwrap()
            .as_deref(),
        Some("https://example.org/oauth/")
    );
    let off: SignInPageArgs = serde_json::from_value(json!({ "url": "" })).unwrap();
    assert_eq!(ops::set_sign_in_page_url(&posta, off).await.unwrap(), None);
    assert_eq!(ops::sign_in_page_url(&posta).await.unwrap(), None);
    let bad: SignInPageArgs =
        serde_json::from_value(json!({ "url": "http://example.org/" })).unwrap();
    assert_eq!(
        ops::set_sign_in_page_url(&posta, bad)
            .await
            .unwrap_err()
            .code,
        "invalid"
    );
    let reset: SignInPageArgs = serde_json::from_value(json!({ "url": null })).unwrap();
    assert!(ops::set_sign_in_page_url(&posta, reset)
        .await
        .unwrap()
        .is_some());

    // Disconnecting the mock: no revoke endpoint.
    let r = ops::disconnect_channel(&posta, IdArgs { id: ch.id.clone() })
        .await
        .unwrap();
    assert!(!r.revoke_supported);
    assert!(ops::channels(&posta).await.unwrap().is_empty());
}

/// What the app says before a scheduled post is deleted, or its channel
/// removed, when the platform already holds the post.
#[tokio::test(flavor = "multi_thread")]
async fn the_app_can_ask_what_the_platform_holds() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Studio", "pieces": "1" });
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock-upload".into(),
            fields: fields.as_object().unwrap().clone(),
        },
    )
    .await
    .unwrap();
    let n: NewPost = serde_json::from_value(json!({
        "channelIds": [ch.id],
        "content": "tomorrow",
        "mode": "schedule",
        "publishAt": chrono::Utc::now() + chrono::Duration::days(1),
    }))
    .unwrap();
    let post = ops::create_post(&posta, n).await.unwrap().remove(0);
    let id = |s: &str| IdArgs { id: s.into() };
    assert_eq!(ops::held_by(&posta, id(&post.id)).await.unwrap(), None);
    assert_eq!(ops::held_count(&posta, id(&ch.id)).await.unwrap(), 0);

    for _ in 0..200 {
        posta.tick().await.unwrap();
        if ops::held_by(&posta, id(&post.id)).await.unwrap().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let held = ops::held_by(&posta, id(&post.id)).await.unwrap();
    assert_eq!(
        serde_json::to_value(held).unwrap(),
        json!({ "platform": "Mock uploads (testing)", "deletedThere": true })
    );
    assert_eq!(ops::held_count(&posta, id(&ch.id)).await.unwrap(), 1);
}

/// Series, copies and the library through the commands, with the JSON the
/// frontend sends.
#[tokio::test(flavor = "multi_thread")]
async fn series_copies_and_library_through_commands() {
    use posta_desktop_lib::commands::{
        CopyPostArgs, CreateSeriesArgs, SaveSetArgs, SaveSignatureArgs, SaveTagArgs,
        SaveTemplateArgs, SetPostTagsArgs, UpdateSeriesArgs,
    };
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Repeater" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    let first = chrono::Utc::now() + chrono::Duration::days(1);

    let args: CreateSeriesArgs = serde_json::from_value(json!({
        "post": {
            "channelIds": [ch.id],
            "content": "weekly tip",
            "mode": "schedule",
            "publishAt": first,
        },
        "repeat": { "kind": "days", "every": 7 },
        "tags": ["Tips"],
    }))
    .unwrap();
    let made = ops::create_series(&posta, args).await.unwrap();
    assert_eq!(made.posts.len(), 1);
    let v = serde_json::to_value(&made).unwrap();
    assert_eq!(v["posts"][0]["seriesId"], v["series"]["id"]);
    assert_eq!(v["posts"][0]["tags"][0], "Tips");
    assert_eq!(v["series"]["upcoming"].as_array().unwrap().len(), 5);
    let sid = made.series.id.clone();
    assert_eq!(ops::list_series(&posta).await.unwrap().len(), 1);

    // Tag filter on list_posts.
    let tagged: ListPostsArgs = serde_json::from_value(json!({ "tag": "tips" })).unwrap();
    assert_eq!(ops::list_posts(&posta, tagged).await.unwrap().len(), 1);
    let other: ListPostsArgs = serde_json::from_value(json!({ "tag": "news" })).unwrap();
    assert!(ops::list_posts(&posta, other).await.unwrap().is_empty());

    let change = ops::update_series(
        &posta,
        serde_json::from_value::<UpdateSeriesArgs>(json!({
            "id": sid,
            "patch": { "repeat": { "kind": "weekly", "weekdays": [1, 3] } }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(matches!(
        change.series.repeat,
        posta_core::Repeat::Weekly { .. }
    ));

    // The edit replaced the upcoming occurrence with a new post.
    assert_eq!(change.replaced, 1);
    let occurrence = ops::list_posts(&posta, ListPostsArgs::default())
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.series_id.as_deref() == Some(sid.as_str()))
        .expect("the new occurrence");
    assert_ne!(occurrence.id, made.posts[0].id);

    // Duplicate the occurrence as a draft, then retag the copy.
    let copy = ops::copy_post(
        &posta,
        serde_json::from_value::<CopyPostArgs>(json!({
            "id": occurrence.id,
            "copy": { "kind": "duplicate" }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(copy[0].status, PostStatus::Draft);
    assert_eq!(copy[0].series_id, None);
    assert_eq!(
        copy[0].source_post_id.as_deref(),
        Some(occurrence.id.as_str())
    );
    let retagged = ops::set_post_tags(
        &posta,
        SetPostTagsArgs {
            id: copy[0].id.clone(),
            tags: vec!["News".into()],
        },
    )
    .await
    .unwrap();
    assert_eq!(retagged.tags, vec!["News".to_string()]);

    let stopped = ops::stop_series(&posta, IdArgs { id: sid.clone() })
        .await
        .unwrap();
    assert!(stopped.series.stopped_at.is_some());

    // Library.
    let tag = ops::save_tag(
        &posta,
        serde_json::from_value::<SaveTagArgs>(
            json!({ "tag": { "name": "Launch", "color": "#2563eb" } }),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(ops::list_tags(&posta)
        .await
        .unwrap()
        .iter()
        .any(|t| t.id == tag.id));
    ops::delete_tag(&posta, IdArgs { id: tag.id })
        .await
        .unwrap();

    let tpl = ops::save_template(
        &posta,
        serde_json::from_value::<SaveTemplateArgs>(
            json!({ "template": { "name": "Intro", "content": "Hello {name}" } }),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(ops::list_templates(&posta).await.unwrap().len(), 1);
    ops::delete_template(&posta, IdArgs { id: tpl.id })
        .await
        .unwrap();

    let sig = ops::save_signature(
        &posta,
        serde_json::from_value::<SaveSignatureArgs>(json!({
            "signature": { "name": "Short", "content": "-- Mark", "autoAdd": true }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(sig.auto_add);
    assert_eq!(ops::list_signatures(&posta).await.unwrap().len(), 1);
    ops::delete_signature(&posta, IdArgs { id: sig.id })
        .await
        .unwrap();

    let set = ops::save_set(
        &posta,
        serde_json::from_value::<SaveSetArgs>(json!({
            "set": { "name": "Launch day", "post": { "channelIds": [ch.id], "content": "We are live" } }
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        ops::list_sets(&posta).await.unwrap()[0].post.content,
        "We are live"
    );
    ops::delete_set(&posta, IdArgs { id: set.id })
        .await
        .unwrap();
    assert!(ops::list_sets(&posta).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn analytics_commands_answer_not_available_for_the_mock() {
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let fields = json!({ "name": "Stats" }).as_object().unwrap().clone();
    let ch = ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    let a = ops::channel_analytics(
        &posta,
        ChannelAnalyticsArgs {
            channel_id: ch.id.clone(),
            days: 7,
            refresh: false,
        },
    )
    .await
    .unwrap();
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(v["status"], json!("notAvailable"));
    assert_eq!(v["channelId"], json!(ch.id));
    assert!(v["reason"].as_str().unwrap().contains("statistics"));

    let post = posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hi".into(),
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    let p = ops::post_analytics(
        &posta,
        PostAnalyticsArgs {
            post_id: post.id,
            refresh: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(&p).unwrap()["status"],
        json!("notAvailable")
    );

    let err = ops::channel_analytics(
        &posta,
        ChannelAnalyticsArgs {
            channel_id: "nope".into(),
            days: 7,
            refresh: false,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "not_found");
}

/// The file picker offers exactly the core's list (every extension one the
/// core imports), the app keeps no list of its own, and no media folder is
/// readable through the asset protocol until the app allows the shown
/// workspace's folder at run time.
#[test]
fn the_picker_list_comes_from_the_core_and_no_media_is_exposed_statically() {
    let offered = posta_desktop_lib::commands::media_extensions(Default::default());
    assert_eq!(offered, posta_core::media::PICKER_EXTENSIONS);
    for ext in &offered {
        let as_stored = match *ext {
            "jpeg" => "jpg",
            "m4v" => "mp4",
            e => e,
        };
        assert!(
            posta_core::media::ALLOWED
                .iter()
                .any(|(_, e)| *e == as_stored),
            "the picker offers .{ext}, which the core refuses"
        );
    }
    let dir = env!("CARGO_MANIFEST_DIR");
    let api = std::fs::read_to_string(format!("{dir}/../src/lib/api.ts")).unwrap();
    assert!(
        !api.contains("MEDIA_EXTENSIONS"),
        "api.ts keeps its own list"
    );
    let conf: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/tauri.conf.json")).unwrap())
            .unwrap();
    assert_eq!(
        conf["app"]["security"]["assetProtocol"]["scope"],
        json!([]),
        "media folders are allowed at run time, for the shown workspace only"
    );
}

/// The Channels screen's Mastodon sign-in: the provider list says how
/// (scopes, redirect), and an address on this computer or a private
/// network is refused before anything is sent (the sign-in itself is
/// tested in posta-core, `tests/mastodon_sign_in.rs`).
#[tokio::test(flavor = "multi_thread")]
async fn mastodon_server_sign_in_is_described_and_checks_the_address() {
    use posta_desktop_lib::commands::BeginServerConnectArgs;
    let dir = tempfile::tempdir().unwrap();
    let posta = open(dir.path());
    let providers = ops::providers(&posta).await.unwrap();
    let m = providers.iter().find(|p| p.id == "mastodon").unwrap();
    let ssi = m.server_sign_in.as_ref().unwrap();
    assert!(ssi.scopes.contains(&"write:statuses".to_string()));
    assert_eq!(ssi.redirect_uri, "http://127.0.0.1:8724/mastodon/callback");
    let json = serde_json::to_value(m).unwrap();
    assert_eq!(json["serverSignIn"]["example"], "mastodon.social");
    for server in ["192.168.1.5", "localhost", "http://mastodon.social", ""] {
        let err = ops::begin_server_connect(
            &posta,
            BeginServerConnectArgs {
                provider: "mastodon".into(),
                server: server.into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "invalid", "{server}: {}", err.message);
    }
}
