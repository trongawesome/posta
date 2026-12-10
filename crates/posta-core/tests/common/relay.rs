//! A fake relay on wiremock: checks every request's signature (and that
//! no nonce comes twice), signs its answers, and keeps the plans it holds,
//! the way `relay/worker.ts` answers.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use base64::Engine;
use posta_core::relay::client::{reply_signature, sign};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

#[derive(Default)]
pub struct RelayState {
    /// planId -> (plan, state: held | started | finished).
    pub plans: BTreeMap<String, (Value, String)>,
    pub holds: Vec<Value>,
    pub takes: Vec<String>,
    pub acks: Vec<Value>,
    pub lease_takes: u32,
    /// channel -> (gen, tokens, taken).
    pub leases: HashMap<String, (i64, Value, bool)>,
    /// Finished plans reported by /v1/results.
    pub finished: Vec<Value>,
    /// The next holds are stored but answered with no signature (the
    /// answer is lost).
    pub holds_unanswered: u32,
    /// The next holds are not stored and answered with no signature (the
    /// request is lost).
    pub holds_dropped: u32,
    /// Answers signed with another key.
    pub wrong_key: bool,
    /// Every take is answered `started`.
    pub started: bool,
    pub nonces: Vec<String>,
    /// Every request as received: path, headers and body as text.
    pub raw: Vec<String>,
}

pub struct FakeRelay {
    pub server: MockServer,
    /// The key it checks and signs with (Cloudflare's fake sets it from
    /// the uploaded Worker's secret).
    pub key: Arc<Mutex<Vec<u8>>>,
    pub state: Arc<Mutex<RelayState>>,
}

pub fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

impl FakeRelay {
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let key = Arc::new(Mutex::new(vec![7u8; 32]));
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
                let k = k.lock().unwrap().clone();
                let want = sign(
                    &k,
                    "POST",
                    &path,
                    &req.body,
                    time.parse().unwrap_or(0),
                    &nonce,
                );
                let mut s = st.lock().unwrap();
                s.raw.push(format!(
                    "{path} {:?} {}",
                    req.headers,
                    String::from_utf8_lossy(&req.body)
                ));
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
                    "/v1/ping" => json!({"version": 1, "held": s.plans.len()}),
                    "/v1/run" => {
                        // Runs what it holds: every post published.
                        let held: Vec<String> = s
                            .plans
                            .iter()
                            .filter(|p| p.1.1 == "held")
                            .map(|p| p.0.clone())
                            .collect();
                        for id in held {
                            let plan = s.plans[&id].0.clone();
                            let segs: Vec<Value> = plan["segments"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|seg| {
                                    json!({"postId": seg["postId"], "state": "published",
                                    "release": {"id": "r", "url": "", "meta": null}})
                                })
                                .collect();
                            s.plans.get_mut(&id).unwrap().1 = "finished".into();
                            s.finished
                                .push(json!({"planId": id, "state": "done", "segments": segs}));
                        }
                        json!({"ok": true})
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

    pub fn key(&self) -> Vec<u8> {
        self.key.lock().unwrap().clone()
    }

    pub fn s(&self) -> std::sync::MutexGuard<'_, RelayState> {
        self.state.lock().unwrap()
    }

    /// The relay "runs" a plan: every post published, as the Worker
    /// reports it.
    pub fn finish(&self, plan_id: &str, states: &[(&str, Value)]) {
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
