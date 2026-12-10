//! Handing posts to the relay, taking them back and bringing results home
//! (`relay::sync`), against a fake relay on wiremock that checks every
//! request's signature and signs its answers. The rules are in
//! `docs/CONTRACT.md`, "Publish at most once, with two executors".

mod common;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use base64::Engine;
use chrono::Duration;
use common::platform::OEnv;
use posta_core::relay::client::{reply_signature, sign};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

#[derive(Default)]
struct RelayState {
    /// planId -> (plan, state: held | started | finished).
    plans: BTreeMap<String, (Value, String)>,
    holds: Vec<Value>,
    takes: Vec<String>,
    acks: Vec<Value>,
    lease_takes: u32,
    /// channel -> (gen, tokens, taken).
    leases: HashMap<String, (i64, Value, bool)>,
    /// Finished plans reported by /v1/results.
    finished: Vec<Value>,
    /// The next holds are stored but answered with no signature (the
    /// answer is lost).
    holds_unanswered: u32,
    /// The next holds are not stored and answered with no signature (the
    /// request is lost).
    holds_dropped: u32,
    /// Answers signed with another key.
    wrong_key: bool,
    /// Every take is answered `started`.
    started: bool,
    nonces: Vec<String>,
}

struct FakeRelay {
    server: MockServer,
    key: Vec<u8>,
    state: Arc<Mutex<RelayState>>,
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

impl FakeRelay {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let key = vec![7u8; 32];
        let state = Arc::new(Mutex::new(RelayState::default()));
        let (st, k) = (state.clone(), key.clone());
        Mock::given(wiremock::matchers::method("POST"))
            .respond_with(move |req: &Request| {
                let h = |n: &str| {
                    req.headers
                        .get(n)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_string()
                };
                let (time, nonce) = (h("x-posta-time"), h("x-posta-nonce"));
                let path = req.url.path().to_string();
                let want = sign(
                    &k,
                    "POST",
                    &path,
                    &req.body,
                    time.parse().unwrap_or(0),
                    &nonce,
                );
                let mut s = st.lock().unwrap();
                if want != h("x-posta-signature") || s.nonces.contains(&nonce) {
                    return ResponseTemplate::new(401);
                }
                s.nonces.push(nonce.clone());
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                let out = match path.as_str() {
                    "/v1/hold" => {
                        s.holds.push(body.clone());
                        if s.holds_dropped > 0 {
                            s.holds_dropped -= 1;
                            return ResponseTemplate::new(502);
                        }
                        let id = body["plan"]["planId"].as_str().unwrap().to_string();
                        let st_ = s.plans.get(&id).map(|p| p.1.clone());
                        if let Some(l) = body.get("lease").filter(|l| !l.is_null()) {
                            let ch = l["channelId"].as_str().unwrap().to_string();
                            let g = l["gen"].as_i64().unwrap();
                            if s.leases.get(&ch).is_none_or(|(old, _, _)| *old < g) {
                                s.leases.insert(ch, (g, l["tokens"].clone(), false));
                            }
                        }
                        match st_.as_deref() {
                            Some("held") | None => {
                                s.plans.insert(id, (body["plan"].clone(), "held".into()));
                            }
                            _ => {}
                        }
                        if s.holds_unanswered > 0 {
                            s.holds_unanswered -= 1;
                            return ResponseTemplate::new(502);
                        }
                        json!({"result": "held"})
                    }
                    "/v1/take" => {
                        let mut results = serde_json::Map::new();
                        for id in body["planIds"].as_array().unwrap() {
                            let id = id.as_str().unwrap().to_string();
                            s.takes.push(id.clone());
                            let answer = match s.plans.get(&id).map(|p| p.1.as_str()) {
                                _ if s.started => "started",
                                Some("held") => {
                                    s.plans.remove(&id);
                                    "returned"
                                }
                                Some(_) => "started",
                                None => "unknown_post",
                            };
                            results.insert(id, json!(answer));
                        }
                        json!({"results": results})
                    }
                    "/v1/results" => {
                        let states: serde_json::Map<String, Value> = s
                            .plans
                            .iter()
                            .map(|(k, v)| (k.clone(), json!(v.1)))
                            .collect();
                        let leases: Vec<Value> = s
                            .leases
                            .iter()
                            .filter(|(_, l)| !l.2)
                            .map(|(ch, l)| json!({"channelId": ch, "gen": l.0, "tokens": l.1}))
                            .collect();
                        json!({"plans": s.finished, "states": states, "leases": leases})
                    }
                    "/v1/ack" => {
                        s.acks.push(body.clone());
                        for id in body["planIds"].as_array().into_iter().flatten() {
                            let id = id.as_str().unwrap();
                            s.finished.retain(|p| p["planId"] != id);
                            s.plans.remove(id);
                        }
                        json!({"acknowledged": 0})
                    }
                    "/v1/lease/take" => {
                        s.lease_takes += 1;
                        let ch = body["channelId"].as_str().unwrap().to_string();
                        match s.leases.get_mut(&ch) {
                            Some(l) => {
                                l.2 = true;
                                json!({"result": "returned", "gen": l.0, "tokens": l.1})
                            }
                            None => json!({"result": "none"}),
                        }
                    }
                    _ => return ResponseTemplate::new(404),
                };
                let text = serde_json::to_vec(&out).unwrap();
                let signer = if s.wrong_key {
                    vec![9u8; 32]
                } else {
                    k.clone()
                };
                ResponseTemplate::new(200)
                    .insert_header(
                        "x-posta-reply",
                        reply_signature(&signer, &nonce, &text).as_str(),
                    )
                    .set_body_raw(text, "application/json")
            })
            .mount(&server)
            .await;
        Self { server, key, state }
    }

    fn s(&self) -> std::sync::MutexGuard<'_, RelayState> {
        self.state.lock().unwrap()
    }

    /// The relay "runs" a plan: every post published, as the Worker
    /// reports it.
    fn finish(&self, plan_id: &str, states: &[(&str, Value)]) {
        let mut s = self.s();
        let plan = s.plans[plan_id].0.clone();
        let segs: Vec<Value> = plan["segments"]
            .as_array()
            .unwrap()
            .iter()
            .zip(states)
            .map(|(seg, (state, extra))| {
                let mut v = json!({"postId": seg["postId"], "state": state, "at": "2026-06-01T13:00:00.000Z"});
                for (k, x) in extra.as_object().unwrap() {
                    v[k] = x.clone();
                }
                v
            })
            .collect();
        let overall = if states.iter().all(|s| s.0 == "published") {
            "done"
        } else {
            "unknown"
        };
        s.plans.get_mut(plan_id).unwrap().1 = "finished".into();
        s.finished
            .push(json!({"planId": plan_id, "state": overall, "segments": segs}));
    }
}

struct Env {
    e: OEnv,
    relay: FakeRelay,
    ch: Channel,
}

async fn env() -> Env {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let relay = FakeRelay::start().await;
    e.posta
        .relay_attach(&relay.server.uri(), &b64(&relay.key), &b64(&[1u8; 32]))
        .await
        .unwrap();
    Env { e, relay, ch }
}

impl Env {
    /// A two-post thread at `at`.
    async fn thread(&self, at: chrono::DateTime<chrono::Utc>) -> Vec<Post> {
        self.e
            .posta
            .create_post(NewPost {
                channel_ids: vec![self.ch.id.clone()],
                content: "first".into(),
                thread: vec![ThreadItem {
                    content: "second".into(),
                    ..Default::default()
                }],
                per_channel: [(
                    self.ch.id.clone(),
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

    async fn post(&self, id: &str) -> Post {
        self.e.posta.get_post(id).await.unwrap()
    }

    fn plan_ids(&self) -> Vec<String> {
        self.relay.s().plans.keys().cloned().collect()
    }
}

fn hour() -> chrono::DateTime<chrono::Utc> {
    common::t0() + Duration::hours(1)
}

#[tokio::test]
async fn a_thread_is_handed_over_and_held() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    assert_eq!(posts[0].send_from, SendFrom::ThisComputer);
    let r = t.e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1);
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.send_from, SendFrom::Relay);
    assert_eq!(p.relay_state.as_deref(), Some("held"));
    assert_eq!(
        t.post(&posts[1].id).await.relay_state.as_deref(),
        Some("held")
    );
    let s = t.relay.s();
    assert_eq!(s.holds.len(), 1);
    let hold = &s.holds[0];
    assert_eq!(hold["plan"]["segments"].as_array().unwrap().len(), 2);
    // The lease carries the sign-in; the plan itself has no tokens.
    assert_eq!(hold["lease"]["gen"], 1);
    assert_eq!(hold["lease"]["tokens"]["refreshToken"], "refresh-1");
    assert!(!hold["plan"].to_string().contains("refresh-1"));
    assert!(!hold["plan"].to_string().contains("access-1"));
}

#[tokio::test]
async fn a_handed_post_is_never_sent_here_even_when_its_time_passes() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    t.e.clock.set(hour() + Duration::minutes(30));
    assert_eq!(t.e.posta.tick().await.unwrap(), 0);
    assert!(t.e.platform.posts().is_empty());
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.status, PostStatus::Scheduled);
    assert_eq!(p.send_from, SendFrom::Relay);
}

#[tokio::test]
async fn a_post_being_sent_here_is_never_handed_over() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.clock.set(hour());
    // This computer sends it (slowly: its sign-in is renewed first) while
    // the relay is synced.
    t.e.platform.state.lock().unwrap().refresh_delay_ms = 300;
    t.e.platform.expire_access();
    t.e.clock.set(hour() + Duration::minutes(1));
    let p = t.e.posta.clone();
    let sending = tokio::spawn(async move { p.tick().await });
    let r = t.e.posta.relay_sync().await.unwrap();
    sending.await.unwrap().unwrap();
    t.e.posta.tick().await.unwrap();
    assert_eq!(r.handed, 0);
    assert!(t.relay.s().holds.is_empty());
    let ps = t.e.platform.posts();
    assert_eq!(ps.len(), 2, "each post once: {ps:?}");
    assert_eq!(t.post(&posts[1].id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn a_post_due_within_minutes_stays_here_with_a_reason() {
    let t = env().await;
    let posts = t.thread(common::t0() + Duration::minutes(2)).await;
    t.e.posta.relay_sync().await.unwrap();
    assert!(t.relay.s().holds.is_empty());
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.send_from, SendFrom::ThisComputer);
    assert_eq!(
        p.relay_note.as_deref(),
        Some("it goes out too soon to hand it to your relay")
    );
}

#[tokio::test]
async fn an_unclear_hold_is_sent_again_and_held_once() {
    // The answer is lost: the relay's list confirms it, nothing is sent
    // again.
    let t = env().await;
    t.relay.s().holds_unanswered = 1;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    assert_eq!(
        t.post(&posts[0].id).await.relay_state.as_deref(),
        Some("handing")
    );
    t.e.posta.relay_sync().await.unwrap();
    assert_eq!(
        t.post(&posts[0].id).await.relay_state.as_deref(),
        Some("held")
    );
    assert_eq!(t.relay.s().holds.len(), 1);

    // The request is lost: the same plan is sent again, and held once.
    let t = env().await;
    t.relay.s().holds_dropped = 1;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.send_from, SendFrom::Relay, "it may be at the relay");
    assert_eq!(p.relay_state.as_deref(), Some("handing"));
    // Its time passes before the relay answers: still not sent here.
    t.e.clock.set(hour() + Duration::minutes(1));
    t.e.posta.tick().await.unwrap();
    assert!(t.e.platform.posts().is_empty());
    t.e.posta.relay_sync().await.unwrap();
    {
        let s = t.relay.s();
        assert_eq!(s.holds.len(), 2);
        assert_eq!(s.holds[0]["plan"]["planId"], s.holds[1]["plan"]["planId"]);
        assert_eq!(s.plans.len(), 1);
    }
    assert_eq!(
        t.post(&posts[0].id).await.relay_state.as_deref(),
        Some("held")
    );
}

#[tokio::test]
async fn a_reply_with_a_wrong_signature_is_no_answer() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let plan = t.plan_ids().remove(0);
    t.relay.finish(
        &plan,
        &[
            (
                "published",
                json!({"release": {"id": "r1", "url": "u1", "meta": null}}),
            ),
            (
                "published",
                json!({"release": {"id": "r2", "url": "u2", "meta": null}}),
            ),
        ],
    );
    t.relay.s().wrong_key = true;
    // Results someone else signed are not believed.
    let r = t.e.posta.relay_sync().await.unwrap();
    assert!(r.problem.unwrap().contains("not signed"));
    let p = t.post(&posts[0].id).await;
    assert_eq!(
        (p.status, p.relay_state.as_deref()),
        (PostStatus::Scheduled, Some("held"))
    );
    // An edit needs the relay's (signed) answer.
    let e =
        t.e.posta
            .update_post(
                &posts[0].id,
                PostPatch {
                    content: Some("changed".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
    assert!(e.to_string().contains("couldn't reach it"), "{e}");
    assert_eq!(t.post(&posts[0].id).await.content, "first");
}

#[tokio::test]
async fn editing_a_relayed_post_takes_it_back_first() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let first = t.plan_ids();
    let p =
        t.e.posta
            .update_post(
                &posts[0].id,
                PostPatch {
                    content: Some("changed".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    assert_eq!(p.content, "changed");
    assert_eq!(p.send_from, SendFrom::ThisComputer);
    assert_eq!(p.relay_state, None);
    assert_eq!(t.relay.s().takes, first);
    assert!(t.plan_ids().is_empty());
    // The changed post goes to the relay again, as a new plan.
    t.e.posta.relay_sync().await.unwrap();
    let now = t.plan_ids();
    assert_eq!(now.len(), 1);
    assert_ne!(now, first);
    let s = t.relay.s();
    assert_eq!(
        s.holds.last().unwrap()["plan"]["segments"][0]["steps"][0]["request"]["body"]["value"]["text"],
        "changed"
    );
}

#[tokio::test]
async fn an_edit_is_refused_when_the_relay_started_it() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    t.relay.s().started = true;
    let e =
        t.e.posta
            .update_post(
                &posts[1].id,
                PostPatch {
                    content: Some("x".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
    assert!(e.to_string().contains("started sending"), "{e}");
    let e = t.e.posta.delete_post(&posts[0].id).await.unwrap_err();
    assert!(e.to_string().contains("started sending"), "{e}");
    let p = t.post(&posts[0].id).await;
    assert_eq!(
        (p.send_from, p.relay_state.as_deref()),
        (SendFrom::Relay, Some("held"))
    );
}

#[tokio::test]
async fn an_edit_is_refused_when_the_relay_is_unreachable() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    // The relay is gone from the network (nothing listens there).
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    t.e.posta
        .relay_attach(&url, &b64(&t.relay.key), &b64(&[1u8; 32]))
        .await
        .unwrap();
    for r in [
        t.e.posta
            .update_post(
                &posts[0].id,
                PostPatch {
                    content: Some("x".into()),
                    ..Default::default()
                },
            )
            .await
            .map(|_| ()),
        t.e.posta.delete_post(&posts[0].id).await,
        t.e.posta.remove_channel(&t.ch.id).await.map(|_| ()),
    ] {
        let e = r.unwrap_err();
        assert!(e.to_string().contains("couldn't reach it"), "{e}");
    }
    let p = t.post(&posts[0].id).await;
    assert_eq!(
        (p.content.as_str(), p.relay_state.as_deref()),
        ("first", Some("held"))
    );
}

#[tokio::test]
async fn results_come_back_after_the_computer_was_off() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let plan = t.plan_ids().remove(0);
    // The computer is off; the relay sends the thread.
    t.relay.finish(
        &plan,
        &[
            (
                "published",
                json!({"release": {"id": "r1", "url": "https://mock.example/r1", "meta": null}}),
            ),
            (
                "published",
                json!({"release": {"id": "r2", "url": "https://mock.example/r2", "meta": null}}),
            ),
        ],
    );
    t.e.clock.set(hour() + Duration::hours(3));
    t.e.posta.tick().await.unwrap();
    assert!(t.e.platform.posts().is_empty());
    let r = t.e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 2);
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert_eq!(p.release_url.as_deref(), Some("https://mock.example/r1"));
    assert_eq!(p.send_from, SendFrom::Relay);
    assert_eq!(t.post(&posts[1].id).await.status, PostStatus::Published);
    assert_eq!(t.relay.s().acks[0]["planIds"], json!([plan]));
    // Applying the same results again changes nothing.
    t.e.posta.relay_sync().await.unwrap();
    t.e.posta.tick().await.unwrap();
    assert!(t.e.platform.posts().is_empty());
}

#[tokio::test]
async fn an_unknown_result_needs_review() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let plan = t.plan_ids().remove(0);
    t.relay.finish(
        &plan,
        &[
            (
                "unknown",
                json!({"error": {"kind": "unknown", "detail": "HTTP 502: bad gateway"}}),
            ),
            ("not_sent", json!({})),
        ],
    );
    t.e.posta.relay_sync().await.unwrap();
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.status, PostStatus::NeedsReview);
    assert!(
        p.error.as_deref().unwrap().contains("HTTP 502"),
        "{:?}",
        p.error
    );
    let reply = t.post(&posts[1].id).await;
    assert_eq!(reply.status, PostStatus::Failed);
    t.e.clock.set(hour() + Duration::hours(1));
    t.e.posta.tick().await.unwrap();
    assert!(t.e.platform.posts().is_empty(), "never sent again here");
}

#[tokio::test]
async fn a_late_result_comes_back_to_this_computer() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let plan = t.plan_ids().remove(0);
    t.relay
        .finish(&plan, &[("late", json!({})), ("late", json!({}))]);
    t.e.clock.set(hour() + Duration::hours(1));
    t.e.posta.relay_sync().await.unwrap();
    let p = t.post(&posts[0].id).await;
    assert_eq!(p.status, PostStatus::Scheduled);
    assert_eq!(p.send_from, SendFrom::ThisComputer);
    assert_eq!(p.relay_state, None);
    assert!(p.relay_note.unwrap().contains("back on this computer"));
}

#[tokio::test]
async fn the_refresh_token_is_used_by_one_side_only() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    assert_eq!(t.relay.s().leases[&t.ch.id].0, 1);
    // The relay renews the sign-in with the lease's refresh token (the
    // platform rotates it).
    let v: Value = reqwest::Client::new()
        .post(format!("{}/oauth/token", t.e.platform.uri()))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("grant_type=refresh_token&refresh_token=refresh-1&client_id=cid")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["refresh_token"], "refresh-2");
    t.relay.s().leases.get_mut(&t.ch.id).unwrap().1 = json!({
        "accessToken": v["access_token"], "refreshToken": "refresh-2", "expiresAt": common::t0().timestamp() + 3600
    });
    // This computer needs to renew it too (a post sent from here, an hour
    // and more later): the lease comes back first, with the relay's tokens.
    t.e.clock.set(common::t0() + Duration::minutes(58));
    let now =
        t.e.posta
            .create_post(NewPost {
                channel_ids: vec![t.ch.id.clone()],
                content: "now".into(),
                per_channel: [(
                    t.ch.id.clone(),
                    ChannelOverride {
                        content: None,
                        settings: Some(json!({"visibility": "public"})),
                    },
                )]
                .into(),
                mode: PostMode::Now,
                ..Default::default()
            })
            .await
            .unwrap();
    t.e.posta.tick().await.unwrap();
    assert_eq!(t.post(&now[0].id).await.status, PostStatus::Published);
    let used: Vec<String> =
        t.e.platform
            .state
            .lock()
            .unwrap()
            .token_forms
            .iter()
            .filter_map(|f| f.get("refresh_token").cloned())
            .collect();
    // The relay's renewed tokens were enough: nothing renewed here.
    assert_eq!(used, ["refresh-1"]);
    assert_eq!(t.e.secrets(&t.ch.id)["refreshToken"], "refresh-2");
    // The relayed thread came back first (the relay would have used the
    // lease), and the relay forgets the lease once it is saved here.
    assert_eq!(t.relay.s().takes.len(), 1);
    assert_eq!(t.post(&posts[0].id).await.send_from, SendFrom::ThisComputer);
    assert!(
        t.relay
            .s()
            .acks
            .iter()
            .any(|a| a["takenLeases"][0]["gen"] == 1)
    );
    // Later this computer renews with the token the relay gave back.
    t.e.clock.set(common::t0() + Duration::hours(3));
    let later =
        t.e.posta
            .create_post(NewPost {
                channel_ids: vec![t.ch.id.clone()],
                content: "later".into(),
                per_channel: [(
                    t.ch.id.clone(),
                    ChannelOverride {
                        content: None,
                        settings: Some(json!({"visibility": "public"})),
                    },
                )]
                .into(),
                mode: PostMode::Now,
                ..Default::default()
            })
            .await
            .unwrap();
    t.e.posta.tick().await.unwrap();
    assert_eq!(t.post(&later[0].id).await.status, PostStatus::Published);
    let used: Vec<String> =
        t.e.platform
            .state
            .lock()
            .unwrap()
            .token_forms
            .iter()
            .filter_map(|f| f.get("refresh_token").cloned())
            .collect();
    assert_eq!(
        used,
        ["refresh-1", "refresh-2"],
        "each refresh token used once, by one side"
    );
    // A new thread goes out with a new lease carrying the newest tokens.
    t.thread(common::t0() + Duration::hours(6)).await;
    t.e.posta.relay_sync().await.unwrap();
    let s = t.relay.s();
    let hold = s.holds.last().unwrap();
    assert_eq!(hold["lease"]["gen"], 2);
    assert_eq!(hold["lease"]["tokens"]["refreshToken"], "refresh-3");
}

#[tokio::test]
async fn a_lease_with_nothing_left_to_send_comes_back() {
    let t = env().await;
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    let plan = t.plan_ids().remove(0);
    t.relay.finish(
        &plan,
        &[
            (
                "published",
                json!({"release": {"id": "r1", "url": "u1", "meta": null}}),
            ),
            (
                "published",
                json!({"release": {"id": "r2", "url": "u2", "meta": null}}),
            ),
        ],
    );
    t.e.posta.relay_sync().await.unwrap();
    assert_eq!(t.post(&posts[0].id).await.status, PostStatus::Published);
    assert_eq!(t.relay.s().lease_takes, 1);
}

#[tokio::test]
async fn nothing_happens_without_a_relay_or_with_auto_off() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    assert_eq!(
        e.posta.relay_sync().await.unwrap(),
        posta_core::relay::SyncReport::default()
    );
    let relay = FakeRelay::start().await;
    e.posta
        .relay_attach(&relay.server.uri(), &b64(&relay.key), &b64(&[1u8; 32]))
        .await
        .unwrap();
    e.posta.set_relay_auto(false).await.unwrap();
    let t = Env { e, relay, ch };
    let posts = t.thread(hour()).await;
    t.e.posta.relay_sync().await.unwrap();
    assert!(t.relay.s().holds.is_empty());
    let (from, why) = t.e.posta.relay_route(&posts[0].id).await.unwrap();
    assert_eq!(from, SendFrom::ThisComputer);
    assert!(why.unwrap().contains("turned off"));
}
