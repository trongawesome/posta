//! Plugs (additions 0.16) against stand-in platforms: like rules on X and
//! Bluesky, other accounts on X and LinkedIn. The real providers talk to a
//! local wiremock server; a thin wrapper only lets a channel be added from
//! fields instead of a browser sign-in. Time is a mock clock.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::Duration;
use common::t0;
use posta_core::providers::bluesky::Bluesky;
use posta_core::providers::http::HttpClient;
use posta_core::providers::linkedin::Linkedin;
use posta_core::providers::threads::Threads;
use posta_core::providers::x::X;
use posta_core::providers::{
    AccountDetails, Connected, OutgoingPost, PendingCheck, ProviderContext, PublishResult, Release,
    ReplyTo, Secrets,
};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

// ------------------------------------------------------------ wrapper

/// A real provider whose channels are added from fields: `id` and
/// `secrets` (the stored sign-in).
struct Seeded(Arc<dyn Provider>);

#[async_trait]
impl Provider for Seeded {
    fn info(&self) -> ProviderInfo {
        self.0.info()
    }
    fn editor(&self) -> posta_core::providers::Editor {
        self.0.editor()
    }
    fn text_length(&self, text: &str) -> usize {
        self.0.text_length(text)
    }
    fn max_length_for(
        &self,
        ctx: &posta_core::providers::ValidationContext,
        post: &OutgoingPost,
    ) -> usize {
        self.0.max_length_for(ctx, post)
    }
    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let id = fields["id"].as_str().unwrap().to_string();
        Ok(Connected {
            account: AccountDetails {
                external_id: id.clone(),
                name: format!("Account {id}"),
                username: Some(id),
                avatar_url: None,
            },
            secrets: fields["secrets"].as_object().unwrap().clone(),
        })
    }
    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        p: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        self.0.publish_with(ctx, s, p).await
    }
    async fn comment_with(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        p: &OutgoingPost,
        r: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        self.0.comment_with(ctx, s, p, r).await
    }
    async fn check_status(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        d: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        self.0.check_status(ctx, s, d).await
    }
    async fn finalize(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        d: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        self.0.finalize(ctx, s, d).await
    }
    fn analytics(&self) -> Option<AnalyticsSupport> {
        self.0.analytics()
    }
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        r: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.0.post_analytics(ctx, s, r).await
    }
    fn plugs(&self) -> PlugCaps {
        self.0.plugs()
    }
    async fn repost(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        r: &Release,
    ) -> Result<(), ProviderError> {
        self.0.repost(ctx, s, r).await
    }
}

// ----------------------------------------------------------- stand-in

#[derive(Clone)]
struct Answer {
    status: u16,
    body: Value,
    delay: Option<StdDuration>,
}

impl Answer {
    fn ok(body: Value) -> Self {
        Self {
            status: 200,
            body,
            delay: None,
        }
    }
    fn template(&self) -> ResponseTemplate {
        let mut t = ResponseTemplate::new(self.status).set_body_json(self.body.clone());
        if let Some(d) = self.delay {
            t = t.set_delay(d);
        }
        t
    }
}

#[derive(Clone)]
struct Dyn(Arc<Mutex<Answer>>);
impl Dyn {
    fn new(a: Answer) -> Self {
        Self(Arc::new(Mutex::new(a)))
    }
    fn set(&self, a: Answer) {
        *self.0.lock().unwrap() = a;
    }
}
impl Respond for Dyn {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.lock().unwrap().template()
    }
}

/// Numbered ids for created posts.
struct Created(std::sync::atomic::AtomicUsize);
impl Respond for Created {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        ResponseTemplate::new(201).set_body_json(json!({ "data": { "id": format!("{n}00") } }))
    }
}

fn likes(n: u64) -> Answer {
    Answer::ok(
        json!({ "data": { "id": "100", "public_metrics": { "like_count": n, "retweet_count": 0 } } }),
    )
}

struct XFake {
    server: MockServer,
    likes: Dyn,
    retweet: Dyn,
}

impl XFake {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let likes_d = Dyn::new(likes(0));
        let retweet = Dyn::new(Answer::ok(
            json!({ "data": { "retweeted": true, "rest_id": "100" } }),
        ));
        Mock::given(method("POST"))
            .and(path("/2/tweets"))
            .respond_with(Created(Default::default()))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"^/2/tweets/\d+$"))
            .respond_with(likes_d.clone())
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path_regex(r"^/2/users/[^/]+/retweets$"))
            .respond_with(retweet.clone())
            .mount(&server)
            .await;
        Self {
            server,
            likes: likes_d,
            retweet,
        }
    }

    async fn count(&self, m: &str, re: &str) -> usize {
        self.calls(m, re).await.len()
    }

    async fn calls(&self, m: &str, re: &str) -> Vec<Request> {
        let re = regex::Regex::new(re).unwrap();
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.method.as_str() == m && re.is_match(r.url.path()))
            .collect()
    }

    async fn reads(&self) -> usize {
        self.count("GET", r"^/2/tweets/\d+$").await
    }
    async fn retweets(&self) -> Vec<Request> {
        self.calls("POST", r"/retweets$").await
    }
    async fn tweets(&self) -> Vec<Value> {
        self.calls("POST", r"^/2/tweets$")
            .await
            .iter()
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect()
    }
}

fn registry(server: &str) -> ProviderRegistry {
    let http = HttpClient::new(Arc::new(RecordingSleeper::new()));
    let mut r = ProviderRegistry::new();
    r.register(Arc::new(Seeded(Arc::new(X::new(
        http.clone(),
        server,
        server,
    )))));
    r.register(Arc::new(Seeded(Arc::new(
        Linkedin::new(http.clone()).with_urls(server, server),
    ))));
    r.register(Arc::new(Seeded(Arc::new(
        Threads::new(http.clone()).with_base(server),
    ))));
    r.register(Arc::new(Bluesky::new(http).with_appview(server)));
    r
}

fn open(dir: &std::path::Path, clock: &MockClock, server: &str) -> Posta {
    let p = Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry: registry(server),
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    p.set_automation_sleeper(Arc::new(RecordingSleeper::new()));
    p
}

struct Env {
    posta: Posta,
    x: XFake,
    clock: MockClock,
    dir: tempfile::TempDir,
}

impl Env {
    async fn new() -> Self {
        let x = XFake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let posta = open(dir.path(), &clock, &x.server.uri());
        Self {
            posta,
            x,
            clock,
            dir,
        }
    }

    fn reopen(&self) -> Posta {
        open(self.dir.path(), &self.clock, &self.x.server.uri())
    }

    async fn x_channel(&self, id: &str) -> Channel {
        let mut f = Fields::new();
        f.insert("id".into(), json!(id));
        f.insert(
            "secrets".into(),
            json!({ "accessToken": format!("tok-{id}"), "userId": id, "username": id }),
        );
        self.posta.add_channel("x", f).await.unwrap()
    }

    async fn linkedin_channel(&self, id: &str) -> Channel {
        let mut f = Fields::new();
        f.insert("id".into(), json!(id));
        f.insert(
            "secrets".into(),
            json!({ "accessToken": format!("tok-{id}"), "personId": id }),
        );
        self.posta.add_channel("linkedin", f).await.unwrap()
    }

    async fn publish(&self, ch: &str, text: &str, settings: Value) -> Post {
        let p = self
            .posta
            .create_post(NewPost {
                channel_ids: vec![ch.into()],
                content: text.into(),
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
            })
            .await
            .unwrap()
            .remove(0);
        self.posta.tick().await.unwrap();
        let p = self.posta.get_post(&p.id).await.unwrap();
        assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
        p
    }

    async fn rule(&self, ch: &str, plug: PlugKind, likes: u32, text: Option<&str>) -> PlugRule {
        self.posta
            .save_plug_rule(PlugRuleInput {
                channel_id: ch.into(),
                plug,
                likes,
                text: text.map(String::from),
                enabled: None,
            })
            .await
            .unwrap()
    }

    fn hours(&self, h: i64) {
        self.clock.advance(Duration::hours(h));
    }

    async fn run(&self) -> PlugRun {
        self.posta.run_plugs_once().await.unwrap()
    }

    async fn actions(&self, post: &str) -> Vec<PlugActivity> {
        self.posta.post_plugs(post).await.unwrap()
    }
}

// --------------------------------------------------------- like rules

#[tokio::test]
async fn reposts_once_the_likes_are_reached_and_never_again() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 10, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;

    // Nothing is read before the first check time (6 hours).
    e.run().await;
    e.hours(5);
    e.run().await;
    assert_eq!(e.x.reads().await, 0);

    e.x.likes.set(likes(12));
    e.hours(1);
    let run = e.run().await;
    assert_eq!((run.checked, run.sent), (1, 1));
    let rts = e.x.retweets().await;
    assert_eq!(rts.len(), 1);
    assert_eq!(rts[0].url.path(), "/2/users/u1/retweets");
    let body: Value = serde_json::from_slice(&rts[0].body).unwrap();
    assert_eq!(body, json!({ "tweet_id": "100" }));
    assert_eq!(
        rts[0]
            .headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer tok-u1"
    );
    let a = e.actions(&post.id).await;
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].state, PlugState::Done);
    assert_eq!(a[0].likes, Some(12));

    // Later checks: nothing more is read or sent.
    for _ in 0..4 {
        e.hours(6);
        e.run().await;
    }
    assert_eq!(e.x.reads().await, 1);
    assert_eq!(e.x.retweets().await.len(), 1);
}

#[tokio::test]
async fn below_the_likes_three_checks_then_it_ends() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 10, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.x.likes.set(likes(3));
    e.run().await;
    for _ in 0..6 {
        e.hours(6);
        e.run().await;
    }
    assert_eq!(e.x.reads().await, 3, "at most 3 checks per post");
    assert_eq!(e.x.retweets().await.len(), 0);
    let a = e.actions(&post.id).await;
    assert_eq!(a[0].state, PlugState::Ended);
    assert_eq!(a[0].checks, 3);
    assert!(a[0].message.as_deref().unwrap().contains("3 of 10 likes"));
}

#[tokio::test]
async fn repost_and_reply_rules_share_one_read() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 5, None).await;
    e.rule(
        &ch.id,
        PlugKind::Reply,
        5,
        Some("Thanks for the likes! <b>not markup</b>"),
    )
    .await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.x.likes.set(likes(5));
    e.run().await;
    e.hours(6);
    e.run().await;
    assert_eq!(e.x.reads().await, 1);
    assert_eq!(e.x.retweets().await.len(), 1);
    let tweets = e.x.tweets().await;
    assert_eq!(tweets.len(), 2, "the post and the reply");
    assert_eq!(tweets[1]["reply"]["in_reply_to_tweet_id"], "100");
    assert_eq!(tweets[1]["text"], "Thanks for the likes! <b>not markup</b>");
    let a = e.actions(&post.id).await;
    assert!(a.iter().all(|a| a.state == PlugState::Done), "{a:?}");
    let reply = a.iter().find(|a| a.plug == PlugKind::Reply).unwrap();
    assert_eq!(
        reply.result_url.as_deref(),
        Some("https://x.com/u1/status/200")
    );
}

#[tokio::test]
async fn posts_published_before_the_rule_are_not_watched() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.publish(&ch.id, "Old", json!({})).await;
    e.hours(1);
    e.rule(&ch.id, PlugKind::Repost, 1, None).await;
    e.x.likes.set(likes(50));
    for _ in 0..4 {
        e.hours(6);
        e.run().await;
    }
    assert_eq!(e.x.reads().await, 0);
}

#[tokio::test]
async fn at_most_once_across_a_restart_mid_send() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 1, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.x.likes.set(likes(3));
    e.x.retweet.set(Answer {
        delay: Some(StdDuration::from_secs(30)),
        ..Answer::ok(json!({ "data": { "retweeted": true } }))
    });
    e.run().await;
    e.hours(6);
    // Posta stops while X is answering the repost.
    let p = e.posta.clone();
    let task = tokio::spawn(async move { p.run_plugs_once().await });
    for _ in 0..100 {
        if !e.x.retweets().await.is_empty() {
            break;
        }
        tokio::time::sleep(StdDuration::from_millis(20)).await;
    }
    assert_eq!(e.x.retweets().await.len(), 1);
    task.abort();
    let _ = task.await;

    // Opened again: the claim was recorded, so nothing is sent again.
    e.x.retweet
        .set(Answer::ok(json!({ "data": { "retweeted": true } })));
    let again = e.reopen();
    again.run_plugs_once().await.unwrap();
    e.clock.advance(Duration::minutes(20));
    again.run_plugs_once().await.unwrap();
    let a = again.post_plugs(&post.id).await.unwrap();
    assert_eq!(a[0].state, PlugState::Sending);
    // Later it is shown as unknown, still never sent again.
    e.hours(12);
    again.run_plugs_once().await.unwrap();
    let a = again.post_plugs(&post.id).await.unwrap();
    assert_eq!(a[0].state, PlugState::Unknown);
    assert_eq!(e.x.retweets().await.len(), 1);
}

#[tokio::test]
async fn two_processes_send_once_and_read_once() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 1, None).await;
    e.publish(&ch.id, "Hello", json!({})).await;
    e.x.likes.set(likes(3));
    e.x.retweet.set(Answer {
        delay: Some(StdDuration::from_millis(300)),
        ..Answer::ok(json!({ "data": { "retweeted": true } }))
    });
    e.run().await;
    e.hours(6);
    let other = e.reopen();
    let (a, b) = tokio::join!(e.posta.run_plugs_once(), other.run_plugs_once());
    a.unwrap();
    b.unwrap();
    for _ in 0..3 {
        e.hours(6);
        let (a, b) = tokio::join!(e.posta.run_plugs_once(), other.run_plugs_once());
        a.unwrap();
        b.unwrap();
    }
    assert_eq!(e.x.retweets().await.len(), 1);
    assert_eq!(e.x.reads().await, 1);
}

#[tokio::test]
async fn a_run_reads_at_most_ten_posts() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 1000, None).await;
    for i in 0..12 {
        e.publish(&ch.id, &format!("Post {i}"), json!({})).await;
    }
    e.run().await;
    e.hours(6);
    assert_eq!(e.run().await.checked, 10);
    assert_eq!(e.run().await.checked, 2);
    assert_eq!(e.run().await.checked, 0);
}

#[tokio::test]
async fn a_deleted_post_is_not_checked() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 1, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.run().await;
    e.posta.delete_post(&post.id).await.unwrap();
    e.x.likes.set(likes(9));
    e.hours(6);
    e.run().await;
    assert_eq!(e.x.reads().await, 0);
    let a = e
        .posta
        .plug_activity(&PlugQuery {
            post_id: Some(post.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(a[0].state, PlugState::Cancelled);
    assert_eq!(a[0].message.as_deref(), Some("The post was deleted"));
}

#[tokio::test]
async fn a_refused_repost_fails_with_the_platform_message() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 1, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.x.likes.set(likes(3));
    e.x.retweet.set(Answer {
        status: 403,
        body: json!({ "detail": "You are not allowed to repost this post", "status": 403 }),
        delay: None,
    });
    e.run().await;
    e.hours(6);
    e.run().await;
    let a = e.actions(&post.id).await;
    assert_eq!(a[0].state, PlugState::Failed, "{a:?}");
    assert!(a[0].message.as_deref().unwrap().contains("not allowed"));
    e.hours(6);
    e.run().await;
    assert_eq!(e.x.retweets().await.len(), 1);
}

#[tokio::test]
async fn a_rate_limited_read_waits_an_hour_and_does_not_count() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 5, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.x.likes.set(Answer {
        status: 429,
        body: json!({ "title": "Too Many Requests" }),
        delay: None,
    });
    e.run().await;
    e.hours(6);
    e.run().await;
    let a = e.actions(&post.id).await;
    assert_eq!(a[0].state, PlugState::Watching);
    assert_eq!(a[0].checks, 0);
    assert_eq!(a[0].next_at, Some(t0() + Duration::hours(7)));
    e.x.likes.set(likes(6));
    e.run().await;
    assert_eq!(e.x.retweets().await.len(), 0, "not before the hour");
    e.hours(1);
    e.run().await;
    assert_eq!(e.x.retweets().await.len(), 1);
    assert_eq!(e.x.reads().await, 2);
}

#[tokio::test]
async fn bluesky_reposts_with_a_repost_record() {
    let e = Env::new().await;
    let s = &e.x.server;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.server.createSession"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "accessJwt": "jwt", "refreshJwt": "r", "handle": "me.bsky.social", "did": "did:plc:abc"
        })))
        .mount(s)
        .await;
    Mock::given(method("GET"))
        .and(path("/xrpc/app.bsky.actor.getProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "displayName": "Me" })))
        .mount(s)
        .await;
    Mock::given(method("POST"))
        .and(path("/xrpc/com.atproto.repo.createRecord"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "uri": "at://did:plc:abc/app.bsky.feed.post/k1", "cid": "cid1"
        })))
        .mount(s)
        .await;
    Mock::given(method("GET"))
        .and(path("/xrpc/app.bsky.feed.getPosts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "posts": [{ "uri": "at://did:plc:abc/app.bsky.feed.post/k1", "likeCount": 40 }]
        })))
        .mount(s)
        .await;
    let mut f = Fields::new();
    f.insert("service".into(), json!(s.uri()));
    f.insert("identifier".into(), json!("me.bsky.social"));
    f.insert("password".into(), json!("app-pass"));
    let ch = e.posta.add_channel("bluesky", f).await.unwrap();
    e.rule(&ch.id, PlugKind::Repost, 25, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.run().await;
    e.hours(6);
    e.run().await;
    let records: Vec<Value> =
        e.x.calls("POST", "createRecord$")
            .await
            .iter()
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["collection"], "app.bsky.feed.repost");
    assert_eq!(records[1]["record"]["$type"], "app.bsky.feed.repost");
    assert_eq!(
        records[1]["record"]["subject"],
        json!({ "uri": "at://did:plc:abc/app.bsky.feed.post/k1", "cid": "cid1" })
    );
    assert_eq!(e.actions(&post.id).await[0].state, PlugState::Done);
}

#[tokio::test]
async fn rules_are_checked_when_saved() {
    let e = Env::new().await;
    let li = e.linkedin_channel("p1").await;
    let x = e.x_channel("u1").await;
    let err = e
        .posta
        .save_plug_rule(PlugRuleInput {
            channel_id: li.id.clone(),
            plug: PlugKind::Repost,
            likes: 3,
            text: None,
            enabled: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    let err = e
        .posta
        .save_plug_rule(PlugRuleInput {
            channel_id: x.id.clone(),
            plug: PlugKind::Reply,
            likes: 3,
            text: Some("  ".into()),
            enabled: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    let err = e
        .posta
        .save_plug_rule(PlugRuleInput {
            channel_id: x.id.clone(),
            plug: PlugKind::Reply,
            likes: 3,
            text: Some("a".repeat(300)),
            enabled: None,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("280"), "{err}");
    // One rule per channel and action: saving again changes it.
    let a = e.rule(&x.id, PlugKind::Repost, 3, None).await;
    let b = e.rule(&x.id, PlugKind::Repost, 7, None).await;
    assert_eq!(a.id, b.id);
    assert_eq!(e.posta.plug_rules(Some(&x.id)).unwrap().len(), 1);
    assert_eq!(e.posta.plug_rules(None).unwrap()[0].likes, 7);
    let support = e.posta.plug_support();
    let xs = support.iter().find(|s| s.provider == "x").unwrap();
    assert!(xs.caps.like_repost && xs.caps.others_repost && !xs.caps.others_comment);
    assert!(xs.caps.read_cost.is_some());
}

#[tokio::test]
async fn turning_a_rule_off_cancels_its_checks() {
    let e = Env::new().await;
    let ch = e.x_channel("u1").await;
    e.rule(&ch.id, PlugKind::Repost, 1, None).await;
    let post = e.publish(&ch.id, "Hello", json!({})).await;
    e.run().await;
    e.posta
        .save_plug_rule(PlugRuleInput {
            channel_id: ch.id.clone(),
            plug: PlugKind::Repost,
            likes: 1,
            text: None,
            enabled: Some(false),
        })
        .await
        .unwrap();
    e.hours(6);
    e.run().await;
    assert_eq!(e.x.reads().await, 0);
    assert_eq!(e.actions(&post.id).await[0].state, PlugState::Cancelled);
}

// ------------------------------------------------------ other accounts

#[tokio::test]
async fn another_x_account_reposts_after_the_delay() {
    let e = Env::new().await;
    let main = e.x_channel("u1").await;
    let other = e.x_channel("u2").await;
    let post = e
        .publish(
            &main.id,
            "Hello",
            json!({ "plugs": [{ "plug": "repost", "channelIds": [other.id], "delayMinutes": 60 }] }),
        )
        .await;
    let a = e.actions(&post.id).await;
    assert_eq!(a[0].state, PlugState::Waiting);
    e.run().await;
    e.clock.advance(Duration::minutes(59));
    e.run().await;
    assert!(e.x.retweets().await.is_empty());
    e.clock.advance(Duration::minutes(1));
    e.run().await;
    let rts = e.x.retweets().await;
    assert_eq!(rts.len(), 1);
    assert_eq!(rts[0].url.path(), "/2/users/u2/retweets");
    assert_eq!(
        rts[0]
            .headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer tok-u2"
    );
    e.hours(48);
    e.run().await;
    assert_eq!(e.x.retweets().await.len(), 1);
    let a = e.actions(&post.id).await;
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].state, PlugState::Done);
}

#[tokio::test]
async fn other_linkedin_accounts_comment_and_reshare() {
    let e = Env::new().await;
    let s = &e.x.server;
    Mock::given(method("POST"))
        .and(path("/rest/posts"))
        .respond_with(ResponseTemplate::new(201).insert_header("x-restli-id", "urn:li:share:1"))
        .mount(s)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/rest/socialActions/.+/comments$"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "commentUrn": "urn:li:comment:(urn:li:share:1,9)", "object": "urn:li:share:1"
        })))
        .mount(s)
        .await;
    let main = e.linkedin_channel("p1").await;
    let b = e.linkedin_channel("p2").await;
    let c = e.linkedin_channel("p3").await;
    let post = e
        .publish(
            &main.id,
            "Launch day",
            json!({ "plugs": [
                { "plug": "comment", "channelIds": [b.id], "delayMinutes": 0, "text": "Congrats!" },
                { "plug": "repost", "channelIds": [c.id], "delayMinutes": 120 }
            ] }),
        )
        .await;
    e.run().await;
    let comments = e.x.calls("POST", "/comments$").await;
    assert_eq!(comments.len(), 1);
    let body: Value = serde_json::from_slice(&comments[0].body).unwrap();
    assert_eq!(body["actor"], "urn:li:person:p2");
    assert_eq!(body["object"], "urn:li:share:1");
    assert_eq!(body["message"]["text"], "Congrats!");
    e.hours(2);
    e.run().await;
    let posts = e.x.calls("POST", "^/rest/posts$").await;
    assert_eq!(posts.len(), 2);
    let reshare: Value = serde_json::from_slice(&posts[1].body).unwrap();
    assert_eq!(reshare["author"], "urn:li:person:p3");
    assert_eq!(reshare["commentary"], "");
    assert_eq!(reshare["reshareContext"]["parent"], "urn:li:share:1");
    assert_eq!(reshare["lifecycleState"], "PUBLISHED");
    assert_eq!(
        posts[1]
            .headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer tok-p3"
    );
    let a = e.actions(&post.id).await;
    assert_eq!(a.len(), 2);
    assert!(a.iter().all(|a| a.state == PlugState::Done), "{a:?}");
}

#[tokio::test]
async fn deleting_the_post_cancels_waiting_actions() {
    let e = Env::new().await;
    let main = e.x_channel("u1").await;
    let other = e.x_channel("u2").await;
    let post = e
        .publish(
            &main.id,
            "Hello",
            json!({ "plugs": [{ "plug": "repost", "channelIds": [other.id], "delayMinutes": 60 }] }),
        )
        .await;
    e.run().await;
    e.posta.delete_post(&post.id).await.unwrap();
    e.hours(2);
    e.run().await;
    assert!(e.x.retweets().await.is_empty());
    let a = e
        .posta
        .plug_activity(&PlugQuery {
            channel_id: Some(other.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(a[0].state, PlugState::Cancelled);
}

#[tokio::test]
async fn a_failed_post_gets_no_actions() {
    let e = Env::new().await;
    let main = e.x_channel("u1").await;
    let other = e.x_channel("u2").await;
    // X refuses the post itself.
    e.x.server.reset().await;
    Mock::given(method("POST"))
        .and(path("/2/tweets"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "detail": "You are not permitted to perform this action."
        })))
        .mount(&e.x.server)
        .await;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![main.id.clone()],
            content: "Hello".into(),
            per_channel: [(
                main.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({ "plugs": [{ "plug": "repost", "channelIds": [other.id], "delayMinutes": 0 }] })),
                },
            )]
            .into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    e.posta.tick().await.unwrap();
    e.run().await;
    let a = e.actions(&p.id).await;
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].state, PlugState::Cancelled);
    assert_eq!(a[0].id, "", "nothing stored");
}

#[tokio::test]
async fn a_cancelled_action_is_not_sent_and_too_late_ones_are_dropped() {
    let e = Env::new().await;
    let main = e.x_channel("u1").await;
    let b = e.x_channel("u2").await;
    let c = e.x_channel("u3").await;
    let post = e
        .publish(
            &main.id,
            "Hello",
            json!({ "plugs": [{ "plug": "repost", "channelIds": [b.id, c.id], "delayMinutes": 60 }] }),
        )
        .await;
    e.run().await;
    let a = e.actions(&post.id).await;
    let first = a.iter().find(|a| a.channel_id == b.id).unwrap();
    e.posta.cancel_plug(&first.id).unwrap();
    // Posta was closed for two days: too late for the other one.
    e.hours(49);
    e.run().await;
    assert!(e.x.retweets().await.is_empty());
    let a = e.actions(&post.id).await;
    assert!(a.iter().all(|a| a.state == PlugState::Cancelled), "{a:?}");
    assert!(e.posta.cancel_plug(&first.id).is_err());
}

#[tokio::test]
async fn post_choices_are_checked() {
    let e = Env::new().await;
    let x = e.x_channel("u1").await;
    let other = e.x_channel("u2").await;
    let bad = NewPost {
        channel_ids: vec![x.id.clone()],
        content: "Hello".into(),
        per_channel: [(
            x.id.clone(),
            ChannelOverride {
                content: None,
                settings: Some(json!({ "plugs": [{ "plug": "comment", "channelIds": [other.id], "text": "Hi" }] })),
            },
        )]
        .into(),
        mode: PostMode::Now,
        ..Default::default()
    };
    let err = e.posta.validate_post(&bad).await.unwrap_err();
    assert!(err.to_string().contains("can't comment"), "{err}");
    // A comment on a platform with other-account comments needs text.
    let li = e.linkedin_channel("p1").await;
    let li2 = e.linkedin_channel("p2").await;
    let bad = NewPost {
        channel_ids: vec![li.id.clone()],
        content: "Hello".into(),
        per_channel: [(
            li.id.clone(),
            ChannelOverride {
                content: None,
                settings: Some(json!({ "plugs": [{ "plug": "comment", "channelIds": [li2.id] }] })),
            },
        )]
        .into(),
        mode: PostMode::Now,
        ..Default::default()
    };
    assert!(e.posta.validate_post(&bad).await.is_err());
}

/// Numbered ids with a prefix.
struct Ids(&'static str, std::sync::atomic::AtomicUsize);
impl Respond for Ids {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        ResponseTemplate::new(200).set_body_json(json!({ "id": format!("{}{n}", self.0) }))
    }
}

#[tokio::test]
async fn threads_replies_through_its_container_steps() {
    let e = Env::new().await;
    let s = &e.x.server;
    Mock::given(method("POST"))
        .and(path("/v1.0/me1/threads"))
        .respond_with(Ids("c", Default::default()))
        .mount(s)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/v1.0/c\d+$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "FINISHED" })))
        .mount(s)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1.0/me1/threads_publish"))
        .respond_with(Ids("m", Default::default()))
        .mount(s)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/v1.0/m\d+$"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "permalink": "https://threads.com/@me/post/abc" })),
        )
        .mount(s)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/m1/insights"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{ "name": "likes", "values": [{ "value": 9 }] }]
        })))
        .mount(s)
        .await;
    let mut f = Fields::new();
    f.insert("id".into(), json!("me1"));
    f.insert(
        "secrets".into(),
        json!({ "accessToken": "tok-t", "userId": "me1" }),
    );
    let ch = e.posta.add_channel("threads", f).await.unwrap();
    e.rule(&ch.id, PlugKind::Reply, 5, Some("Glad you like it"))
        .await;
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "Hello".into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    for _ in 0..5 {
        e.posta.tick().await.unwrap();
        e.clock.advance(Duration::seconds(10));
    }
    let post = e.posta.get_post(&p.id).await.unwrap();
    assert_eq!(post.status, PostStatus::Published, "{:?}", post.error);
    e.run().await;
    e.hours(6);
    e.run().await;
    let containers = e.x.calls("POST", "^/v1.0/me1/threads$").await;
    assert_eq!(containers.len(), 2);
    let form = String::from_utf8_lossy(&containers[1].body).to_string();
    assert!(form.contains("reply_to_id=m1"), "{form}");
    assert!(form.contains("Glad"), "{form}");
    assert_eq!(e.x.calls("POST", "threads_publish$").await.len(), 2);
    let a = e.actions(&p.id).await;
    assert_eq!(a[0].state, PlugState::Done, "{a:?}");
    assert_eq!(
        a[0].result_url.as_deref(),
        Some("https://threads.com/@me/post/abc")
    );
}
