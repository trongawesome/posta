//! End to end: the core compiles a plan, the real relay Worker
//! (`relay/worker.js`, under Node with fake storage) holds it and sends it
//! to a fake platform on wiremock at its time, renewing the sign-in it was
//! lent, and the results and renewed tokens come home. Skipped, with a
//! note, when Node 18 or later is not installed.

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use base64::Engine;
use chrono::Duration;
use common::platform::OEnv;
use posta_core::*;
use serde_json::json;

struct Worker {
    child: Child,
    url: String,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn node_ok() -> bool {
    let Ok(out) = Command::new("node").arg("--version").output() else {
        return false;
    };
    let v = String::from_utf8_lossy(&out.stdout);
    v.trim()
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok())
        .is_some_and(|m| m >= 18)
}

fn start(auth: &str, data: &str) -> Worker {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("relay/test/serve.mjs");
    let mut child = Command::new("node")
        .arg(script)
        .env("POSTA_RELAY_AUTH_KEY", auth)
        .env("POSTA_RELAY_DATA_KEY", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("node");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .expect("the Worker's port");
    Worker {
        child,
        url: format!("http://127.0.0.1:{port}"),
    }
}

async fn control(w: &Worker, path: &str, body: serde_json::Value) {
    let r = reqwest::Client::new()
        .post(format!("{}{path}", w.url))
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{path}: {}", r.status());
}

/// Moves both clocks (Posta's and the Worker's).
async fn set_time(e: &OEnv, w: &Worker, t: chrono::DateTime<chrono::Utc>) {
    e.clock.set(t);
    control(w, "/__time", json!({ "ms": t.timestamp_millis() })).await;
}

#[tokio::test]
async fn a_thread_goes_out_from_the_real_worker_and_its_results_come_home() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[3u8; 32]), b64(&[4u8; 32]));
    let w = start(&auth, &data);
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    set_time(&e, &w, common::t0()).await;

    let at = common::t0() + Duration::hours(1);
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "first".into(),
            thread: vec![ThreadItem {
                content: "second".into(),
                delay_minutes: Some(2),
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
        .unwrap();
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.handed, 1, "{r:?}");
    assert_eq!(
        e.posta
            .get_post(&posts[0].id)
            .await
            .unwrap()
            .relay_state
            .as_deref(),
        Some("held")
    );

    // The computer is off. A cron run before its time sends nothing.
    set_time(&e, &w, at - Duration::minutes(5)).await;
    control(&w, "/__run", json!({})).await;
    assert!(e.platform.posts().is_empty());
    // At its time: the first post (after renewing the sign-in, which runs
    // out at this hour); the reply waits its two minutes.
    set_time(&e, &w, at + Duration::seconds(30)).await;
    control(&w, "/__run", json!({})).await;
    assert_eq!(e.platform.posts().len(), 1);
    // Two cron runs at once later: the reply goes out once.
    set_time(&e, &w, at + Duration::minutes(3)).await;
    control(&w, "/__run", json!({})).await;
    control(&w, "/__run", json!({})).await;
    let sent = e.platform.posts();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].body["text"], "first");
    assert_eq!(sent[1].body["reply_to"], sent[0].id.as_str());
    assert_eq!(sent[1].body["idempotency_key"], posts[1].id.as_str());
    assert_eq!(sent[0].token, "access-2", "sent with the renewed token");

    // The computer is back: results and the renewed sign-in come home.
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.posts().len(), 2, "not sent again here");
    let r = e.posta.relay_sync().await.unwrap();
    assert_eq!(r.results, 2, "{r:?}");
    let first = e.posta.get_post(&posts[0].id).await.unwrap();
    assert_eq!(first.status, PostStatus::Published);
    assert_eq!(
        first.release_url.as_deref(),
        Some("https://mock.example/p1")
    );
    assert_eq!(first.send_from, SendFrom::Relay);
    assert_eq!(
        e.posta.get_post(&posts[1].id).await.unwrap().status,
        PostStatus::Published
    );
    let used: Vec<String> = e
        .platform
        .state
        .lock()
        .unwrap()
        .token_forms
        .iter()
        .filter_map(|f| f.get("refresh_token").cloned())
        .collect();
    assert_eq!(used, ["refresh-1"]);
    assert_eq!(e.secrets(&ch.id)["refreshToken"], "refresh-2");
    // The relay has nothing left: the next sync sends nothing again.
    e.posta.relay_sync().await.unwrap();
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.posts().len(), 2);
}

#[tokio::test]
async fn editing_takes_the_post_back_from_the_real_worker() {
    if !node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[5u8; 32]), b64(&[6u8; 32]));
    let w = start(&auth, &data);
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    set_time(&e, &w, common::t0()).await;
    let at = common::t0() + Duration::hours(2);
    let posts = e
        .posta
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
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    e.posta.relay_sync().await.unwrap();
    let edited = e
        .posta
        .update_post(
            &posts[0].id,
            PostPatch {
                content: Some("changed".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(edited.send_from, SendFrom::ThisComputer);
    // The old plan is gone from the relay: its time comes and nothing is
    // sent; the changed post is handed over again and goes out once.
    e.posta.relay_sync().await.unwrap();
    set_time(&e, &w, at + Duration::minutes(1)).await;
    control(&w, "/__run", json!({})).await;
    let sent = e.platform.posts();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0].body["text"], "changed");
    e.posta.relay_sync().await.unwrap();
    assert_eq!(
        e.posta.get_post(&posts[0].id).await.unwrap().status,
        PostStatus::Published
    );
}
