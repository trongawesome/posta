//! Relay plan compilers (`Provider::relay_plan`) and Mastodon's
//! platform-held scheduling (addition 0.19).

mod common;

use std::sync::Arc;

use chrono::Duration;
use posta_core::providers::Provider;
use posta_core::providers::bluesky::Bluesky;
use posta_core::providers::http::HttpClient;
use posta_core::providers::mastodon::Mastodon;
use posta_core::providers::x::X;
use posta_core::relay::plan::*;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn post(id: &str, text: &str, delay: u32) -> RelayPost {
    RelayPost {
        post_id: id.into(),
        content: text.into(),
        media_count: 0,
        settings: json!({}),
        delay_minutes: delay,
    }
}

fn input(posts: Vec<RelayPost>, secrets: &providers::Secrets) -> RelayInput<'_> {
    RelayInput {
        posts,
        secrets,
        publish_at: common::t0() + Duration::hours(5),
        now: common::t0(),
    }
}

fn full(parts: RelayParts) -> Plan {
    Plan {
        v: PLAN_VERSION,
        plan_id: "p1".into(),
        channel_id: "c1".into(),
        publish_at: common::t0(),
        late_until: common::t0(),
        auth: parts.auth,
        segments: parts.segments,
        secrets: parts.secrets,
        media: vec![],
    }
}

fn secrets(v: Value) -> providers::Secrets {
    v.as_object().unwrap().clone()
}

#[test]
fn x_threads_chain_on_the_previous_id_under_a_lease() {
    let x = X::new(
        HttpClient::default(),
        "https://api.x.test",
        "https://x.test",
    );
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt", "username": "me",
        "app": {"client_id": "cid", "client_secret": "csec"}
    }));
    let parts = x
        .relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 3)], &s))
        .unwrap();
    let plan = full(parts);
    check(&plan).unwrap();
    // The refresh token is never in the plan: the lease carries it.
    let text = serde_json::to_string(&plan).unwrap();
    assert!(!text.contains("\"rt\"") && !text.contains("\"at\""));
    assert_eq!(plan.secrets.get("clientSecret").unwrap(), "csec");
    let Auth::Lease { refresh, .. } = &plan.auth else {
        panic!("X needs a lease")
    };
    assert_eq!(refresh.url, "https://api.x.test/2/oauth2/token");
    let first = &plan.segments[0].steps[0];
    assert_eq!(first.effect, StepEffect::Publish);
    let Body::Json { value } = &first.request.body else {
        panic!()
    };
    assert_eq!(value["text"], "one");
    let Body::Json { value } = &plan.segments[1].steps[0].request.body else {
        panic!()
    };
    assert_eq!(value["reply"]["in_reply_to_tweet_id"], "{{s0.id}}");
    assert_eq!(plan.segments[1].delay_minutes, 3);
    assert_eq!(
        plan.segments[0].release.url,
        "https://x.com/me/status/{{v.id}}"
    );
}

#[test]
fn media_and_mentions_stay_on_this_computer_with_a_reason() {
    let x = X::new(
        HttpClient::default(),
        "https://api.x.test",
        "https://x.test",
    );
    let s = secrets(json!({"app": {"client_id": "cid"}}));
    let mut p = post("a", "pic", 0);
    p.media_count = 1;
    let e = x.relay_plan(&input(vec![p], &s)).unwrap_err();
    assert_eq!(
        e,
        "your relay can't send X posts with pictures or video yet"
    );
    let b = Bluesky::new(HttpClient::default());
    let s = secrets(json!({"service": "https://bsky.test", "identifier": "me", "password": "pw"}));
    let e = b
        .relay_plan(&input(vec![post("a", "hi @friend.bsky.social", 0)], &s))
        .unwrap_err();
    assert!(e.contains("mention accounts"), "{e}");
}

#[test]
fn bluesky_plans_create_once_under_the_fixed_key() {
    let b = Bluesky::new(HttpClient::default());
    let s = secrets(
        json!({"service": "https://bsky.test", "identifier": "me", "password": "pw", "did": "did:x"}),
    );
    let plan = full(
        b.relay_plan(&input(
            vec![
                post("a", "see https://example.com #tag", 0),
                post("b", "reply", 0),
            ],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    let rkey = posta_core::providers::bluesky::record_key("app.bsky.feed.post", "a");
    let steps = &plan.segments[0].steps;
    assert_eq!(
        steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["session", "existing", "create"]
    );
    assert!(steps[1].optional && steps[1].done_if.is_some());
    assert_eq!(steps[2].effect, StepEffect::PublishDedup);
    let Body::Json { value } = &steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["rkey"], rkey);
    assert_eq!(value["record"]["createdAt"], "{{now}}");
    assert!(value["record"]["facets"].as_array().unwrap().len() >= 2);
    let Body::Json { value } = &plan.segments[1].steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["record"]["reply"]["root"]["uri"], "{{s0.uri}}");
    assert_eq!(value["record"]["reply"]["parent"]["cid"], "{{s0.cid}}");
    assert_eq!(plan.secrets.len(), 2, "identifier and app password only");
}

#[test]
fn mastodon_single_posts_are_held_by_mastodon_and_threads_are_relayed() {
    let m = Mastodon::new(HttpClient::default());
    let s = secrets(json!({"instanceUrl": "https://m.test", "accessToken": "tok"}));
    let e = m
        .relay_plan(&input(vec![post("a", "one", 0)], &s))
        .unwrap_err();
    assert_eq!(e, "Mastodon holds this post itself until its time");
    let plan = full(
        m.relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 0)], &s))
            .unwrap(),
    );
    check(&plan).unwrap();
    let st = &plan.segments[1].steps[0];
    assert!(
        st.request
            .headers
            .contains(&("Idempotency-Key".into(), "{{postId}}".into()))
    );
    let Body::Json { value } = &st.request.body else {
        panic!()
    };
    assert_eq!(value["in_reply_to_id"], "{{s0.id}}");
}

#[test]
fn a_plan_naming_a_missing_secret_or_a_later_post_is_refused() {
    let m = Mastodon::new(HttpClient::default());
    let s = secrets(json!({"instanceUrl": "https://m.test", "accessToken": "tok"}));
    let mut plan = full(
        m.relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 0)], &s))
            .unwrap(),
    );
    plan.secrets.clear();
    assert!(check(&plan).is_err());
    let mut plan = full(
        m.relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 0)], &s))
            .unwrap(),
    );
    plan.segments[0].release.id = "{{s1.id}}".into();
    assert!(check(&plan).unwrap_err().contains("later post"));
}

#[tokio::test]
async fn mastodon_holds_a_single_scheduled_post_with_scheduled_at() {
    let srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/accounts/verify_credentials"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "42", "username": "me", "acct": "me", "display_name": "Me"
        })))
        .mount(&srv)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/statuses"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "sched-1", "scheduled_at": "2030-01-01T00:00:00.000Z", "params": {}
        })))
        .expect(1)
        .mount(&srv)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(MockClock::new(common::t0()));
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(
        Mastodon::new(HttpClient::default()).allow_local_servers_for_tests(),
    ));
    let p = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: clock.clone(),
            secrets: Box::new(MemorySecretStore::default()),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    let mut f = Fields::new();
    f.insert("instanceUrl".into(), json!(srv.uri()));
    f.insert("accessToken".into(), json!("tok"));
    let ch = p.add_channel("mastodon", f).await.unwrap();
    let at = common::t0() + Duration::hours(2);
    let posts = p
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "later".into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(posts[0].send_from, SendFrom::Platform);
    p.tick().await.unwrap();
    let reqs = srv.received_requests().await.unwrap();
    let sent: Value = reqs
        .iter()
        .find(|r| r.url.path() == "/api/v1/statuses")
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(
        sent["scheduled_at"],
        at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    let got = p.get_post(&posts[0].id).await.unwrap();
    assert_eq!(got.status, PostStatus::Scheduled);
    clock.set(at + Duration::minutes(1));
    p.tick().await.unwrap();
    let got = p.get_post(&posts[0].id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published);
}
