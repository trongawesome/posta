//! Setting up, updating and removing the relay through Cloudflare's API
//! (`relay::cloudflare`), against a fake Cloudflare and a fake relay on
//! wiremock. Nothing here talks to the real Cloudflare.

mod common;

use std::sync::{Arc, Mutex};

use base64::Engine;
use chrono::Duration;
use common::platform::OEnv;
use common::relay::FakeRelay;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "cf-token-for-tests";

#[derive(Default)]
struct CfState {
    accounts: Vec<(String, String)>,
    subdomain: Option<String>,
    script: bool,
    /// (metadata, worker part content type, worker code)
    uploads: Vec<(Value, String, String)>,
    schedules: Vec<Value>,
    enabled: Vec<Value>,
    deletes: Vec<String>,
    /// The token was revoked: every call is refused.
    revoked: bool,
    /// "METHOD path authorization" of every request.
    requests: Vec<String>,
}

struct FakeCf {
    server: MockServer,
    state: Arc<Mutex<CfState>>,
}

fn ok(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(json!({"success": true, "errors": [], "result": result}))
}

fn fail(status: u16, code: i64, msg: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(
        json!({"success": false, "errors": [{"code": code, "message": msg}], "result": null}),
    )
}

/// The parts of a multipart body: (headers, body).
fn parts(req: &Request) -> Vec<(String, String)> {
    let ct = req.headers.get("content-type").unwrap().to_str().unwrap();
    let boundary = ct.split("boundary=").nth(1).unwrap().trim_matches('"');
    let body = String::from_utf8_lossy(&req.body).to_string();
    body.split(&format!("--{boundary}"))
        .filter_map(|p| {
            let (h, b) = p.split_once("\r\n\r\n")?;
            // Only the line break before the next boundary belongs to the
            // format; the part's own text may end with any line break.
            Some((
                h.to_string(),
                b.strip_suffix("\r\n").unwrap_or(b).to_string(),
            ))
        })
        .collect()
}

impl FakeCf {
    async fn start(relay: &FakeRelay) -> Self {
        let server = MockServer::start().await;
        let state = Arc::new(Mutex::new(CfState {
            accounts: vec![("acc1".into(), "My account".into())],
            ..Default::default()
        }));
        let (st, relay_key) = (state.clone(), relay.key.clone());
        Mock::given(wiremock::matchers::any())
            .respond_with(move |req: &Request| {
                let auth = req
                    .headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
                let path = req.url.path().to_string();
                let method = req.method.to_string();
                let mut s = st.lock().unwrap();
                s.requests.push(format!("{method} {path} {auth}"));
                if auth != format!("Bearer {TOKEN}") || s.revoked {
                    return fail(401, 1000, "Invalid API Token");
                }
                let script = "/accounts/acc1/workers/scripts/posta-relay";
                match (method.as_str(), path.as_str()) {
                    ("GET", "/user/tokens/verify") => ok(json!({"id": "t1", "status": "active"})),
                    ("GET", "/accounts") => ok(Value::Array(
                        s.accounts
                            .iter()
                            .map(|(id, name)| json!({"id": id, "name": name}))
                            .collect(),
                    )),
                    ("GET", "/accounts/acc1/workers/subdomain") => match &s.subdomain {
                        Some(sd) => ok(json!({"subdomain": sd})),
                        None => fail(
                            404,
                            10007,
                            "This account does not have a workers.dev subdomain",
                        ),
                    },
                    ("PUT", "/accounts/acc1/workers/subdomain") => {
                        let v: Value = serde_json::from_slice(&req.body).unwrap();
                        s.subdomain = v["subdomain"].as_str().map(String::from);
                        ok(v)
                    }
                    ("GET", p) if p == format!("{script}/settings") => {
                        if s.script {
                            ok(json!({"bindings": []}))
                        } else {
                            fail(404, 10007, "workers.api.error.script_not_found")
                        }
                    }
                    ("PUT", p) if p == script => {
                        let mut meta = Value::Null;
                        let (mut ct, mut code) = (String::new(), String::new());
                        for (h, b) in parts(req) {
                            if h.contains("name=\"metadata\"") {
                                meta = serde_json::from_str(&b).unwrap();
                            } else if h.contains("name=\"worker.js\"") {
                                ct = h
                                    .lines()
                                    .find_map(|l| {
                                        l.strip_prefix("Content-Type: ")
                                            .or(l.strip_prefix("content-type: "))
                                    })
                                    .unwrap_or_default()
                                    .to_string();
                                code = b;
                            }
                        }
                        // The relay now checks requests with the uploaded key.
                        for b in meta["bindings"].as_array().unwrap() {
                            if b["name"] == "POSTA_RELAY_AUTH_KEY" {
                                *relay_key.lock().unwrap() =
                                    base64::engine::general_purpose::STANDARD
                                        .decode(b["text"].as_str().unwrap())
                                        .unwrap();
                            }
                        }
                        s.uploads.push((meta, ct, code));
                        s.script = true;
                        ok(json!({"id": "posta-relay"}))
                    }
                    ("PUT", p) if p == format!("{script}/schedules") => {
                        s.schedules.push(serde_json::from_slice(&req.body).unwrap());
                        ok(json!({"schedules": []}))
                    }
                    ("POST", p) if p == format!("{script}/subdomain") => {
                        s.enabled.push(serde_json::from_slice(&req.body).unwrap());
                        ok(json!({"enabled": true}))
                    }
                    ("DELETE", p) if p == script => {
                        s.deletes
                            .push(req.url.query().unwrap_or_default().to_string());
                        s.script = false;
                        ok(Value::Null)
                    }
                    _ => fail(404, 7003, "No route for that URI"),
                }
            })
            .mount(&server)
            .await;
        Self { server, state }
    }

    fn s(&self) -> std::sync::MutexGuard<'_, CfState> {
        self.state.lock().unwrap()
    }
}

struct Env {
    e: OEnv,
    cf: FakeCf,
    relay: FakeRelay,
}

async fn env() -> Env {
    let e = OEnv::new().await;
    let relay = FakeRelay::start().await;
    let cf = FakeCf::start(&relay).await;
    Env { e, cf, relay }
}

impl Env {
    async fn connect(&self, token: &str, account: Option<&str>) -> Result<relay::RelayStatus> {
        self.e
            .posta
            .relay_connect_with(
                &self.cf.server.uri(),
                token,
                account,
                Some(&self.relay.server.uri()),
            )
            .await
    }
}

#[tokio::test]
async fn setting_up_deploys_the_worker_and_tests_it() {
    let t = env().await;
    let st = t.connect(TOKEN, None).await.unwrap();
    assert!(st.set_up);
    assert_eq!(st.deployed_version, Some(relay::RELAY_VERSION));
    assert_eq!(st.account_name.as_deref(), Some("My account"));
    assert!(!st.update_available);
    // And it checks out later too (a second self-test).
    let check = t.e.posta.relay_check().await.unwrap();
    assert!(check.ok, "{:?}", check.problem);
    let s = t.cf.s();
    // The account had no workers.dev address: one was made.
    assert!(s.subdomain.as_deref().unwrap().starts_with("posta-"));
    let (meta, ct, code) = &s.uploads[0];
    assert_eq!(meta["main_module"], "worker.js");
    assert_eq!(ct, "application/javascript+module");
    assert_eq!(code, relay::WORKER_JS);
    assert_eq!(
        meta["migrations"]["new_sqlite_classes"],
        json!(["PostaRelay"])
    );
    let kinds: Vec<(String, String)> = meta["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["type"].as_str().unwrap().into(),
                b["name"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("durable_object_namespace".into(), "RELAY".into()),
            ("secret_text".into(), "POSTA_RELAY_AUTH_KEY".into()),
            ("secret_text".into(), "POSTA_RELAY_DATA_KEY".into()),
            ("plain_text".into(), "POSTA_RELAY_VERSION".into()),
        ]
    );
    assert_eq!(meta["bindings"][0]["class_name"], "PostaRelay");
    assert_eq!(s.schedules, [json!([{"cron": "* * * * *"}])]);
    assert_eq!(
        s.enabled,
        [json!({"enabled": true, "previews_enabled": false})]
    );
    assert!(
        s.requests
            .iter()
            .all(|r| r.ends_with(&format!("Bearer {TOKEN}")))
    );
    // The self-tests went through the relay: held, run, read, acknowledged.
    let r = t.relay.s();
    assert_eq!(r.holds.len(), 2);
    assert_eq!(r.holds[0]["plan"]["channelId"], "selftest");
    assert!(r.finished.is_empty(), "acknowledged");
    // The Cloudflare token never goes to the relay, and is kept only in the
    // secret store.
    assert!(r.raw.iter().all(|x| !x.contains(TOKEN)));
    for f in std::fs::read_dir(t.e.dir.path()).unwrap() {
        let f = f.unwrap();
        if f.file_type().unwrap().is_file() && f.file_name() != "secrets.json" {
            let bytes = std::fs::read(f.path()).unwrap();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(TOKEN),
                "{:?} holds the token",
                f.file_name()
            );
        }
    }
}

#[tokio::test]
async fn a_bad_token_is_refused_with_a_clear_message() {
    let t = env().await;
    let e = t.connect("not-the-token", None).await.unwrap_err();
    assert!(e.to_string().contains("did not accept this token"), "{e}");
    assert!(t.cf.s().uploads.is_empty());
    assert!(!t.e.posta.relay_status().await.unwrap().set_up);
}

#[tokio::test]
async fn a_token_for_several_accounts_needs_a_choice() {
    let t = env().await;
    t.cf.s().accounts.push(("acc2".into(), "Work".into()));
    let e = t.connect(TOKEN, None).await.unwrap_err();
    assert!(e.to_string().contains("My account (acc1)"), "{e}");
    assert!(e.to_string().contains("Work (acc2)"), "{e}");
    t.connect(TOKEN, Some("acc1")).await.unwrap();
}

#[tokio::test]
async fn updating_keeps_the_keys_and_the_storage() {
    let t = env().await;
    t.connect(TOKEN, None).await.unwrap();
    t.e.posta.relay_update().await.unwrap();
    let s = t.cf.s();
    assert_eq!(s.uploads.len(), 2);
    assert!(
        s.uploads[1].0.get("migrations").is_none(),
        "the class exists already"
    );
    let secret = |i: usize| s.uploads[i].0["bindings"][1]["text"].clone();
    assert_eq!(secret(0), secret(1));
}

#[tokio::test]
async fn removing_takes_the_posts_back_then_deletes_it() {
    let t = env().await;
    let ch = t.e.connect().await;
    t.connect(TOKEN, None).await.unwrap();
    let posts =
        t.e.posta
            .create_post(NewPost {
                channel_ids: vec![ch.id.clone()],
                content: "first".into(),
                thread: vec![ThreadItem {
                    content: "second".into(),
                    ..Default::default()
                }],
                per_channel: [(
                    ch.id.clone(),
                    ChannelOverride {
                        content: None,
                        settings: Some(json!({"visibility": "public"})),
                    },
                )]
                .into(),
                publish_at: Some(common::t0() + Duration::hours(2)),
                mode: PostMode::Schedule,
                ..Default::default()
            })
            .await
            .unwrap();
    t.e.posta.relay_sync().await.unwrap();
    assert_eq!(
        t.e.posta.get_post(&posts[0].id).await.unwrap().send_from,
        SendFrom::Relay
    );
    // While it sends something, it stays.
    t.relay.s().started = true;
    let e = t.e.posta.relay_remove().await.unwrap_err();
    assert!(e.to_string().contains("being sent by your relay"), "{e}");
    assert!(t.cf.s().deletes.is_empty());
    t.relay.s().started = false;
    t.e.posta.relay_remove().await.unwrap();
    assert_eq!(t.cf.s().deletes, ["force=true"]);
    let p = t.e.posta.get_post(&posts[0].id).await.unwrap();
    assert_eq!((p.send_from, p.relay_state), (SendFrom::ThisComputer, None));
    // The sign-in the relay held came back.
    assert!(t.relay.s().lease_takes >= 1);
    let st = t.e.posta.relay_status().await.unwrap();
    assert!(!st.set_up);
    assert!(t.e.posta.relay_update().await.is_err());
    // This computer sends it now.
    t.e.clock.set(common::t0() + Duration::hours(2));
    t.e.posta.tick().await.unwrap();
    assert_eq!(t.e.platform.posts().len(), 1);
}

/// A two-post thread on `ch` at `at`.
async fn thread(t: &Env, ch: &Channel, at: chrono::DateTime<chrono::Utc>) -> Vec<Post> {
    t.e.posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: format!("first {at}"),
            thread: vec![ThreadItem {
                content: "second".into(),
                ..Default::default()
            }],
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"visibility": "public"})),
                },
            )]
            .into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
}

/// The relay's address where nothing answers any more (the Worker was
/// deleted in Cloudflare's dashboard), same keys.
async fn relay_gone(t: &Env) {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let k = base64::engine::general_purpose::STANDARD.encode(t.relay.key());
    let d = base64::engine::general_purpose::STANDARD.encode([1u8; 32]);
    t.e.posta.relay_attach(&url, &k, &d).await.unwrap();
}

#[tokio::test]
async fn forgetting_a_reachable_relay_removes_it_the_normal_way() {
    let t = env().await;
    let ch = t.e.connect().await;
    t.connect(TOKEN, None).await.unwrap();
    let posts = thread(&t, &ch, common::t0() + Duration::minutes(30)).await;
    t.e.posta.relay_sync().await.unwrap();
    let f = t.e.posta.relay_forget().await.unwrap();
    assert!(f.removed && f.worker_deleted, "{f:?}");
    assert_eq!((f.needs_review, f.scheduled), (0, 0), "nothing forced");
    // Taken back with the relay's answer: still scheduled, even within the hour.
    let p = t.e.posta.get_post(&posts[0].id).await.unwrap();
    assert_eq!(
        (p.status, p.send_from, p.relay_state),
        (PostStatus::Scheduled, SendFrom::ThisComputer, None)
    );
    assert!(t.relay.s().lease_takes >= 1);
}

#[tokio::test]
async fn forgetting_a_relay_that_is_gone_takes_everything_back_without_it() {
    let t = env().await;
    let ch = t.e.connect().await;
    t.connect(TOKEN, None).await.unwrap();
    // Within the hour, more than an hour away.
    let soon = thread(&t, &ch, common::t0() + Duration::minutes(50)).await;
    let later = thread(&t, &ch, common::t0() + Duration::minutes(70)).await;
    assert_eq!(t.e.posta.relay_sync().await.unwrap().handed, 2);
    relay_gone(&t).await;
    // Without the relay nothing can be taken back.
    let e = t.e.posta.relay_remove().await.unwrap_err();
    assert!(e.to_string().contains("couldn't reach it"), "{e}");
    assert!(t.e.posta.delete_post(&later[0].id).await.is_err());
    assert!(t.cf.s().deletes.is_empty());

    let f = t.e.posta.relay_forget().await.unwrap();
    assert!(!f.removed, "{f:?}");
    assert!(f.problem.as_deref().unwrap().contains("couldn't reach it"));
    // Cloudflare still lets Posta delete the Worker: it sends nothing more.
    assert!(f.worker_deleted);
    assert_eq!(t.cf.s().deletes, ["force=true"]);
    assert_eq!((f.needs_review, f.scheduled), (2, 2), "{f:?}");
    for p in &soon {
        let p = t.e.posta.get_post(&p.id).await.unwrap();
        assert_eq!(p.status, PostStatus::NeedsReview);
        assert_eq!((p.send_from, p.relay_state), (SendFrom::ThisComputer, None));
        assert!(p.error.unwrap().contains("was forgotten"));
    }
    for p in &later {
        let p = t.e.posta.get_post(&p.id).await.unwrap();
        assert_eq!(p.status, PostStatus::Scheduled);
        assert_eq!((p.send_from, p.relay_state), (SendFrom::ThisComputer, None));
        assert!(p.relay_note.unwrap().contains("may send it too"));
    }
    // The sign-in is renewed here again; the relay is gone from Posta.
    let st = t.e.posta.relay_status().await.unwrap();
    assert!(!st.set_up);
    assert_eq!(st.posts_held, 0);
    // The later thread can be changed now; the one under review is never
    // sent by itself.
    t.e.posta
        .update_post(
            &later[0].id,
            PostPatch {
                content: Some("changed".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    t.e.clock.set(common::t0() + Duration::minutes(71));
    t.e.posta.tick().await.unwrap();
    let sent: Vec<String> =
        t.e.platform
            .posts()
            .iter()
            .map(|p| p.body["text"].as_str().unwrap_or_default().to_string())
            .collect();
    assert_eq!(
        sent.first().map(String::as_str),
        Some("changed"),
        "{sent:?}"
    );
    assert!(!sent.iter().any(|x| x.starts_with("first")), "{sent:?}");
    assert_eq!(
        t.e.posta.get_post(&soon[0].id).await.unwrap().status,
        PostStatus::NeedsReview
    );
}

#[tokio::test]
async fn forgetting_when_the_relay_is_sending_and_cloudflare_refuses() {
    let t = env().await;
    let ch = t.e.connect().await;
    t.connect(TOKEN, None).await.unwrap();
    let late = thread(&t, &ch, common::t0() + Duration::hours(3)).await;
    t.e.posta.relay_sync().await.unwrap();
    // The relay says it started; the person insists.
    t.relay.s().started = true;
    t.e.posta.relay_remove().await.unwrap_err();
    // The Cloudflare token was revoked meanwhile.
    t.cf.s().revoked = true;
    let f = t.e.posta.relay_forget().await.unwrap();
    assert!(!f.removed && !f.worker_deleted, "{f:?}");
    assert!(
        f.problem.as_deref().unwrap().contains("being sent"),
        "{f:?}"
    );
    // Its time is hours away, but forgetting never confirms it: scheduled
    // here, with the note that the relay may send it too.
    assert_eq!((f.needs_review, f.scheduled), (0, 2), "{f:?}");
    let p = t.e.posta.get_post(&late[0].id).await.unwrap();
    assert_eq!(
        (p.status, p.send_from),
        (PostStatus::Scheduled, SendFrom::ThisComputer)
    );
    assert!(!t.e.posta.relay_status().await.unwrap().set_up);
    // Nothing is sent to the relay after that.
    let takes = t.relay.s().lease_takes;
    t.e.posta.relay_sync().await.unwrap();
    assert_eq!(t.relay.s().lease_takes, takes);
}

#[test]
fn the_token_link_asks_for_exactly_these_permissions() {
    let url = relay::token_url();
    assert!(url.starts_with("https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys="));
    let q = url.split_once('?').unwrap().1;
    let groups = q
        .split('&')
        .find_map(|kv| kv.strip_prefix("permissionGroupKeys="))
        .unwrap();
    let groups: Value = serde_json::from_str(
        &percent_encoding::percent_decode_str(groups)
            .decode_utf8()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        groups,
        json!([{"key": "workers_scripts", "type": "edit"}, {"key": "account_settings", "type": "read"}])
    );
    let g = relay::setup_guide();
    assert_eq!(g.token_url, url);
    assert_eq!(g.permissions.len(), 2);
}
