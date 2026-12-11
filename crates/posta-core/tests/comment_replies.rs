//! Keyword replies to Instagram comments (Additions 0.23) against a local
//! stand-in for the Graph API. The real providers (`instagram` and
//! `instagram-facebook`) talk to it; a thin wrapper only lets a channel be
//! added from fields instead of a browser sign-in. Time is a mock clock.
//! Nothing here reaches Meta.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use common::t0;
use posta_core::providers::facebook::Hosts;
use posta_core::providers::http::HttpClient;
use posta_core::providers::instagram::{Instagram, comment_error};
use posta_core::providers::instagram_facebook::InstagramFacebook;
use posta_core::providers::{AccountDetails, Connected, ProviderContext, Secrets};
use posta_core::*;
use serde_json::{Value, json};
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
    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let id = fields["id"].as_str().unwrap().to_string();
        Ok(Connected {
            account: AccountDetails {
                external_id: id.clone(),
                name: "Shop".into(),
                username: Some("shop".into()),
                avatar_url: None,
            },
            secrets: fields["secrets"].as_object().unwrap().clone(),
        })
    }
    fn granted_scopes(&self, s: &Secrets) -> Option<Vec<String>> {
        self.0.granted_scopes(s)
    }
    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        self.0.refresh_with(ctx, s).await
    }
    fn comment_replies(&self) -> Option<CommentReplyCaps> {
        self.0.comment_replies()
    }
    async fn recent_comments(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        w: &CommentWindow,
    ) -> Result<Vec<RemoteMedia>, CommentError> {
        self.0.recent_comments(ctx, s, w).await
    }
    async fn reply_to_comment(
        &self,
        ctx: &ProviderContext,
        s: &Secrets,
        id: &str,
        text: &str,
    ) -> Result<String, CommentError> {
        self.0.reply_to_comment(ctx, s, id, text).await
    }
    fn relay_watch(
        &self,
        s: &Secrets,
    ) -> Option<std::result::Result<posta_core::providers::RelayWatch, String>> {
        self.0.relay_watch(s)
    }
}

// ----------------------------------------------------------- stand-in

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ok,
    /// HTTP 500: a reply may have been posted.
    ServerError,
    /// `(#4)` application request limit.
    RateLimited,
    /// `(#10)` no permission.
    NoPermission,
    /// `190` / `463`: the session expired.
    Expired,
    /// Answers after a pause (two programs at once).
    Slow,
}

#[derive(Debug, Clone)]
struct Rec {
    method: String,
    path: String,
    query: String,
    bearer: Option<String>,
}

struct St {
    media: Vec<Value>,
    list: Mode,
    reply: Mode,
    log: Vec<Rec>,
    replies: u32,
    refreshes: u32,
}

#[derive(Clone)]
struct Fake {
    server: Arc<MockServer>,
    st: Arc<Mutex<St>>,
}

struct Handler(Arc<Mutex<St>>);

fn meta_error(status: u16, code: i64, sub: Option<i64>, msg: &str) -> ResponseTemplate {
    let mut e = json!({ "message": msg, "type": "OAuthException", "code": code });
    if let Some(s) = sub {
        e["error_subcode"] = json!(s);
    }
    ResponseTemplate::new(status).set_body_json(json!({ "error": e }))
}

fn by_mode(mode: Mode) -> Option<ResponseTemplate> {
    match mode {
        Mode::Ok | Mode::Slow => None,
        Mode::ServerError => Some(ResponseTemplate::new(500).set_body_string("oops")),
        Mode::RateLimited => Some(meta_error(
            400,
            4,
            None,
            "(#4) Application request limit reached",
        )),
        Mode::NoPermission => Some(meta_error(
            403,
            10,
            None,
            "(#10) Application does not have permission for this action",
        )),
        Mode::Expired => Some(meta_error(400, 190, Some(463), "Session has expired")),
    }
}

impl Respond for Handler {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let path = req.url.path().to_string();
        let bearer = req
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        s.log.push(Rec {
            method: req.method.to_string(),
            path: path.clone(),
            query: req.url.query().unwrap_or_default().to_string(),
            bearer,
        });
        if path.ends_with("/refresh_access_token") {
            s.refreshes += 1;
            return ResponseTemplate::new(200)
                .set_body_json(json!({ "access_token": format!("fresh-{}", s.refreshes), "expires_in": 5_184_000 }));
        }
        if req.method.as_str() == "GET" && path.ends_with("/media") {
            if let Some(r) = by_mode(s.list) {
                return r;
            }
            return ResponseTemplate::new(200).set_body_json(json!({ "data": s.media.clone() }));
        }
        if req.method.as_str() == "POST" && path.ends_with("/replies") {
            if let Some(r) = by_mode(s.reply) {
                return r;
            }
            s.replies += 1;
            let t = ResponseTemplate::new(200)
                .set_body_json(json!({ "id": format!("r{}", s.replies) }));
            return if s.reply == Mode::Slow {
                t.set_delay(StdDuration::from_millis(300))
            } else {
                t
            };
        }
        ResponseTemplate::new(404).set_body_json(json!({ "error": { "message": "no route" } }))
    }
}

impl Fake {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let st = Arc::new(Mutex::new(St {
            media: Vec::new(),
            list: Mode::Ok,
            reply: Mode::Ok,
            log: Vec::new(),
            replies: 0,
            refreshes: 0,
        }));
        Mock::given(wiremock::matchers::any())
            .respond_with(Handler(st.clone()))
            .mount(&server)
            .await;
        Self {
            server: Arc::new(server),
            st,
        }
    }
    fn uri(&self) -> String {
        self.server.uri()
    }
    fn s(&self) -> std::sync::MutexGuard<'_, St> {
        self.st.lock().unwrap()
    }
    /// Puts a post (at `at`) on the account, newest first.
    fn post(&self, id: &str, at: DateTime<Utc>) {
        self.s().media.insert(
            0,
            json!({
                "id": id,
                "permalink": format!("https://www.instagram.com/p/{id}/"),
                "timestamp": at.format("%Y-%m-%dT%H:%M:%S%z").to_string(),
                "comments": { "data": [] },
            }),
        );
    }
    /// A comment, newest first, on post `media`.
    fn comment(&self, media: &str, id: &str, who: &str, text: &str, at: DateTime<Utc>) {
        self.comment_with(
            media,
            json!({
                "id": id,
                "text": text,
                "username": who,
                "from": { "id": format!("igsid-{who}"), "username": who },
                "timestamp": at.format("%Y-%m-%dT%H:%M:%S%z").to_string(),
            }),
        );
    }
    fn comment_with(&self, media: &str, c: Value) {
        let mut s = self.s();
        let m = s.media.iter_mut().find(|m| m["id"] == media).unwrap();
        m["comments"]["data"].as_array_mut().unwrap().insert(0, c);
    }
    fn reads(&self) -> usize {
        self.s()
            .log
            .iter()
            .filter(|r| r.method == "GET" && r.path.ends_with("/media"))
            .count()
    }
    fn reply_posts(&self) -> Vec<Rec> {
        self.s()
            .log
            .iter()
            .filter(|r| r.method == "POST" && r.path.ends_with("/replies"))
            .cloned()
            .collect()
    }
}

fn registry(fake: &Fake) -> ProviderRegistry {
    let http = HttpClient::new(Arc::new(RecordingSleeper::new()));
    let mut r = ProviderRegistry::new();
    r.register(Arc::new(Seeded(Arc::new(
        Instagram::new(http.clone(), "https://posta.example/oauth/").with_base(&fake.uri()),
    ))));
    r.register(Arc::new(Seeded(Arc::new(InstagramFacebook::new(
        http,
        Hosts {
            www: fake.uri(),
            graph: fake.uri(),
            graph_video: fake.uri(),
        },
        "https://posta.example/oauth/",
    )))));
    r
}

fn open(dir: &std::path::Path, clock: &MockClock, fake: &Fake) -> Posta {
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry: registry(fake),
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

struct Env {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    dir: tempfile::TempDir,
}

const IG_USER: &str = "17841400000000001";

fn ig_secrets(scopes: Option<&[&str]>) -> Value {
    let mut s = json!({
        "accessToken": "token-1",
        "userId": IG_USER,
        "username": "shop",
    });
    if let Some(sc) = scopes {
        s["grantedScopes"] = json!(sc);
    }
    s
}

const WITH_COMMENTS: &[&str] = &[
    "instagram_business_basic",
    "instagram_business_content_publish",
    "instagram_business_manage_comments",
];

impl Env {
    async fn new() -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let posta = open(dir.path(), &clock, &fake);
        Self {
            posta,
            fake,
            clock,
            dir,
        }
    }
    fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }
    fn advance_min(&self, m: i64) {
        self.clock.advance(Duration::minutes(m));
    }
    async fn connect(&self, provider: &str, secrets: Value) -> Channel {
        let mut f = Fields::new();
        f.insert("id".into(), json!(IG_USER));
        f.insert("secrets".into(), secrets);
        self.posta.add_channel(provider, f).await.unwrap()
    }
    async fn instagram(&self) -> Channel {
        self.connect("instagram", ig_secrets(Some(WITH_COMMENTS)))
            .await
    }
    async fn rule(&self, ch: &Channel, keywords: &[&str], reply: &str) -> ReplyRule {
        self.posta
            .save_reply_rule(ReplyRuleInput {
                id: None,
                channel_id: ch.id.clone(),
                keywords: keywords.iter().map(|s| s.to_string()).collect(),
                reply: reply.into(),
                enabled: None,
            })
            .await
            .unwrap()
    }
    async fn run(&self) -> ReplyRun {
        self.posta.run_replies_once().await.unwrap()
    }
    /// Runs once, then lets the check interval pass.
    async fn run_and_wait(&self) -> ReplyRun {
        let r = self.run().await;
        self.advance_min(CHECK_EVERY);
        r
    }
    fn activity(&self, ch: &Channel) -> Vec<ReplyActivity> {
        self.posta
            .reply_activity(&ReplyQuery {
                channel_id: Some(ch.id.clone()),
                open_only: false,
                limit: Some(500),
            })
            .unwrap()
    }
}

const CHECK_EVERY: i64 = posta_core::comment_replies::CHECK_EVERY_MINUTES;

// ------------------------------------------------------------- tests

/// Comments made before the rule, and everything the first check sees, are
/// never answered; a new comment with a keyword is, with the rule's reply,
/// publicly, on graph.instagram.com with the token as Bearer.
#[tokio::test]
async fn only_comments_made_after_the_rule_are_answered() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(2));
    e.fake
        .comment("m1", "c-old", "ann", "price?", e.now() - Duration::hours(1));
    e.advance_min(1);
    e.rule(&ch, &["price", "cost"], "Sent you the price list!")
        .await;
    // A comment from before the rule that the first check sees: seen only.
    e.fake.comment(
        "m1",
        "c-before",
        "bob",
        "PRICE please",
        e.now() - Duration::seconds(30),
    );
    let r = e.run_and_wait().await;
    assert_eq!((r.checked, r.seen, r.queued, r.sent), (1, 2, 0, 0));
    assert!(e.fake.reply_posts().is_empty());

    // After the first check: a new comment with a keyword, one without, and
    // one the platform dates before the rule (late in the list).
    e.fake
        .comment("m1", "c-new", "cat", "What does it COST?", e.now());
    e.fake.comment("m1", "c-other", "dan", "lovely", e.now());
    e.fake.comment(
        "m1",
        "c-backdated",
        "eve",
        "price",
        e.now() - Duration::hours(3),
    );
    let r = e.run_and_wait().await;
    assert_eq!((r.seen, r.queued, r.sent), (3, 1, 1));
    let posts = e.fake.reply_posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].path, "/v27.0/c-new/replies");
    assert_eq!(
        query_value(&posts[0].query, "message").as_deref(),
        Some("Sent you the price list!")
    );
    assert_eq!(posts[0].bearer.as_deref(), Some("Bearer token-1"));
    let a = e.activity(&ch);
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].state, ReplyState::Done);
    assert_eq!(a[0].author.as_deref(), Some("cat"));
    assert_eq!(a[0].comment_text.as_deref(), Some("What does it COST?"));
    assert_eq!(
        a[0].media_url.as_deref(),
        Some("https://www.instagram.com/p/m1/")
    );
    assert_eq!(a[0].reply_id.as_deref(), Some("r1"));

    // The read is one request: posts with nested comments.
    let read = e
        .fake
        .s()
        .log
        .iter()
        .find(|r| r.path.ends_with("/media"))
        .cloned()
        .unwrap();
    assert_eq!(read.path, format!("/v27.0/{IG_USER}/media"));
    let q = urlencoding_decode(&read.query);
    assert!(
        q.contains("comments.limit(50){id,text,timestamp,username,from,parent_id}"),
        "{q}"
    );
    assert!(q.contains("limit=10"), "{q}");
}

fn query_value(q: &str, key: &str) -> Option<String> {
    form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn urlencoding_decode(s: &str) -> String {
    form_urlencoded::parse(s.as_bytes())
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// One reply per comment, ever: across rules that both match, later runs
/// that list the comment again, a restart, and a second program on the
/// same data running at the same time.
#[tokio::test]
async fn one_reply_per_comment_across_rules_restarts_and_two_programs() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "first rule").await;
    e.rule(&ch, &["price", "shipping"], "second rule").await;
    e.run_and_wait().await;
    e.fake
        .comment("m1", "c1", "ann", "price and shipping?", e.now());
    e.fake.s().reply = Mode::Slow;
    // Two programs on the same data, at the same time.
    let other = open(e.dir.path(), &e.clock, &e.fake);
    let (a, b) = tokio::join!(e.posta.run_replies_once(), other.run_replies_once());
    assert_eq!(a.unwrap().sent + b.unwrap().sent, 1);
    assert_eq!(e.fake.reply_posts().len(), 1);
    assert_eq!(
        query_value(&e.fake.reply_posts()[0].query, "message").as_deref(),
        Some("first rule")
    );
    // Later runs, and a restart, list the comment again: nothing more.
    for _ in 0..3 {
        e.advance_min(CHECK_EVERY);
        e.run().await;
    }
    drop(other);
    let again = open(e.dir.path(), &e.clock, &e.fake);
    e.advance_min(CHECK_EVERY);
    again.run_replies_once().await.unwrap();
    assert_eq!(e.fake.reply_posts().len(), 1);
    assert_eq!(e.activity(&ch).len(), 1);
}

/// An unclear answer (a 5xx) is `unknown` and never sent again; a reply
/// left `sending` (Posta stopped) becomes `unknown` too.
#[tokio::test]
async fn an_unclear_answer_is_unknown_and_never_sent_again() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["link"], "Link in bio").await;
    e.run_and_wait().await;
    e.fake.comment("m1", "c1", "ann", "link?", e.now());
    e.fake.s().reply = Mode::ServerError;
    e.run_and_wait().await;
    let a = e.activity(&ch);
    assert_eq!(a[0].state, ReplyState::Unknown);
    assert!(
        a[0].message
            .as_deref()
            .unwrap()
            .contains("could not confirm"),
        "{:?}",
        a[0].message
    );
    e.fake.s().reply = Mode::Ok;
    for _ in 0..3 {
        e.run_and_wait().await;
    }
    assert_eq!(e.fake.reply_posts().len(), 1);
    assert_eq!(e.activity(&ch)[0].state, ReplyState::Unknown);
}

/// The account's own comments and replies to comments are never answered.
#[tokio::test]
async fn own_comments_and_replies_are_never_answered() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "DM sent").await;
    e.run_and_wait().await;
    // By the account itself (its id, or its user name in any case).
    e.fake.comment_with(
        "m1",
        json!({
            "id": "own1", "text": "price is 10", "username": "shop",
            "from": { "id": IG_USER, "username": "shop" },
            "timestamp": e.now().format("%Y-%m-%dT%H:%M:%S%z").to_string(),
        }),
    );
    e.fake.comment("m1", "own2", "SHOP", "price below", e.now());
    // A reply to another comment.
    e.fake.comment_with(
        "m1",
        json!({
            "id": "rep1", "text": "price?", "username": "ann", "parent_id": "c0",
            "timestamp": e.now().format("%Y-%m-%dT%H:%M:%S%z").to_string(),
        }),
    );
    let r = e.run_and_wait().await;
    assert_eq!((r.seen, r.queued), (3, 0));
    assert!(e.fake.reply_posts().is_empty());
    assert!(e.activity(&ch).is_empty());
}

/// At most 10 replies a run, 20 an hour and 100 a day per channel; the
/// rest wait and go out later.
#[tokio::test]
async fn caps_keep_the_rest_waiting() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    for m in ["m1", "m2", "m3"] {
        e.fake.post(m, e.now() - Duration::days(1));
    }
    e.rule(&ch, &["hi"], "Hello!").await;
    e.run_and_wait().await;
    for i in 0..110 {
        let m = ["m1", "m2", "m3"][i / 50];
        e.fake
            .comment(m, &format!("c{i}"), &format!("u{i}"), "hi there", e.now());
    }
    let r = e.run_and_wait().await;
    assert_eq!((r.queued, r.sent), (110, 10));
    let r = e.run_and_wait().await;
    assert_eq!(r.sent, 10);
    // The hour's 20 are used.
    let r = e.run_and_wait().await;
    assert_eq!(r.sent, 0);
    let waiting: Vec<ReplyActivity> = e
        .activity(&ch)
        .into_iter()
        .filter(|a| a.state == ReplyState::Waiting)
        .collect();
    assert_eq!(waiting.len(), 90);
    assert!(
        waiting[0]
            .message
            .as_deref()
            .unwrap()
            .contains("20 replies an hour")
    );
    // Hour by hour up to the day's 100.
    let mut total = 20;
    for _ in 0..8 {
        e.advance_min(60);
        for _ in 0..3 {
            total += e.run_and_wait().await.sent;
        }
    }
    assert_eq!(total, 100);
    assert_eq!(e.fake.reply_posts().len(), 100);
    let waiting: Vec<ReplyActivity> = e
        .activity(&ch)
        .into_iter()
        .filter(|a| a.state == ReplyState::Waiting)
        .collect();
    assert_eq!(waiting.len(), 10);
    assert!(
        waiting[0]
            .message
            .as_deref()
            .unwrap()
            .contains("100 replies a day"),
        "{:?}",
        waiting[0].message
    );
}

/// A sign-in known to lack the comments permission is never read; the
/// status says so. Reconnecting with it starts the checks.
#[tokio::test]
async fn missing_permission_stops_without_asking_until_reconnected() {
    let e = Env::new().await;
    let ch = e
        .connect(
            "instagram",
            ig_secrets(Some(&[
                "instagram_business_basic",
                "instagram_business_content_publish",
            ])),
        )
        .await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "x").await;
    for _ in 0..3 {
        e.run_and_wait().await;
    }
    assert_eq!(e.fake.reads(), 0);
    let s = e.posta.reply_status(&ch.id).await.unwrap();
    assert_eq!(s.state, "stopped");
    assert!(s.needs_permission);
    assert_eq!(
        s.permission.as_ref().unwrap().permissions,
        ["instagram_business_manage_comments"]
    );
    assert_eq!(
        s.message_coded.as_ref().unwrap().code,
        "replies_need_permission"
    );
    // Reconnected with the permission.
    e.instagram().await;
    e.run_and_wait().await;
    assert_eq!(e.fake.reads(), 1);
    assert_eq!(
        e.posta.reply_status(&ch.id).await.unwrap().state,
        "watching"
    );
}

/// The platform refusing for lack of permission stops the checks until the
/// sign-in changes: no tight loop.
#[tokio::test]
async fn a_permission_refusal_stops_until_the_sign_in_changes() {
    let e = Env::new().await;
    // Nothing recorded about permissions: the platform decides.
    let ch = e.connect("instagram", ig_secrets(None)).await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "x").await;
    e.fake.s().list = Mode::NoPermission;
    for _ in 0..5 {
        e.run_and_wait().await;
    }
    assert_eq!(e.fake.reads(), 1);
    let s = e.posta.reply_status(&ch.id).await.unwrap();
    assert_eq!((s.state.as_str(), s.needs_permission), ("stopped", true));
    assert_eq!(
        s.message_coded.as_ref().unwrap().code,
        "replies_permission_refused"
    );
    // A new sign-in (reconnect) is tried once more.
    e.fake.s().list = Mode::Ok;
    let mut new = ig_secrets(None);
    new["accessToken"] = json!("token-2");
    e.connect("instagram", new).await;
    e.run_and_wait().await;
    assert_eq!(e.fake.reads(), 2);
    assert_eq!(
        e.posta.reply_status(&ch.id).await.unwrap().state,
        "watching"
    );
}

/// "Slow down" pauses the channel for an hour, for reads and for replies;
/// a reply refused that way waits and goes out after the pause.
#[tokio::test]
async fn a_rate_limit_pauses_the_channel_for_an_hour() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "Price list sent").await;
    e.run_and_wait().await;
    e.fake.comment("m1", "c1", "ann", "price", e.now());
    e.fake.s().reply = Mode::RateLimited;
    e.run_and_wait().await;
    assert_eq!(
        e.fake
            .s()
            .log
            .iter()
            .filter(|r| r.path.ends_with("/replies"))
            .count(),
        1
    );
    let s = e.posta.reply_status(&ch.id).await.unwrap();
    assert_eq!(s.state, "paused");
    assert_eq!(
        s.message_coded.as_ref().unwrap().code,
        "replies_rate_limited"
    );
    let a = &e.activity(&ch)[0];
    assert_eq!(a.state, ReplyState::Waiting);
    assert_eq!(a.attempts, 0);
    let reads = e.fake.reads();
    // Nothing is asked during the pause.
    for _ in 0..10 {
        e.run_and_wait().await;
    }
    assert_eq!(e.fake.reads(), reads);
    assert_eq!(
        e.fake
            .s()
            .log
            .iter()
            .filter(|r| r.path.ends_with("/replies"))
            .count(),
        1
    );
    // After it, the reply goes out once.
    e.fake.s().reply = Mode::Ok;
    e.advance_min(15);
    e.run_and_wait().await;
    assert_eq!(e.fake.reply_posts().len(), 2);
    assert_eq!(e.activity(&ch)[0].state, ReplyState::Done);

    // A rate-limited read pauses too.
    e.fake.s().list = Mode::RateLimited;
    e.run_and_wait().await;
    let reads = e.fake.reads();
    for _ in 0..10 {
        e.run_and_wait().await;
    }
    assert_eq!(e.fake.reads(), reads);
    assert_eq!(e.posta.reply_status(&ch.id).await.unwrap().state, "paused");
}

/// An expired Instagram sign-in is renewed once and the read made again;
/// an expired Facebook-login sign-in can't be renewed, so the channel asks
/// to be reconnected and is not read again until then.
#[tokio::test]
async fn an_expired_sign_in_is_renewed_or_asks_to_reconnect() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "x").await;
    e.fake.s().list = Mode::Expired;
    e.run_and_wait().await;
    assert_eq!(e.fake.s().refreshes, 1);
    assert_eq!(e.fake.reads(), 2);

    let f = Env::new().await;
    let ch = f
        .connect(
            "instagram-facebook",
            json!({
                "accessToken": "page-token",
                "userAccessToken": "user-token",
                "userId": IG_USER,
                "username": "shop",
                "permissions": ["instagram_basic", "instagram_content_publish", "pages_show_list", "pages_read_engagement", "instagram_manage_comments"],
            }),
        )
        .await;
    f.fake.post("m1", f.now() - Duration::days(1));
    f.rule(&ch, &["price"], "x").await;
    f.fake.s().list = Mode::Expired;
    f.run_and_wait().await;
    for _ in 0..5 {
        f.run_and_wait().await;
    }
    assert_eq!(f.fake.reads(), 1);
    assert!(f.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    let s = f.posta.reply_status(&ch.id).await.unwrap();
    assert_eq!(s.state, "stopped");
    assert!(s.needs_reconnect);
}

/// Instagram through Facebook: graph.facebook.com with the Page token in
/// the query, the reply as the owner tested it live.
#[tokio::test]
async fn through_facebook_reads_and_replies_with_the_page_token() {
    let e = Env::new().await;
    let ch = e
        .connect(
            "instagram-facebook",
            json!({
                "accessToken": "page-token",
                "userAccessToken": "user-token",
                "userId": IG_USER,
                "username": "shop",
                "permissions": ["instagram_basic", "instagram_content_publish", "pages_show_list", "pages_read_engagement", "instagram_manage_comments"],
            }),
        )
        .await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["hello"], "Hi there").await;
    e.run_and_wait().await;
    e.fake.comment("m1", "c9", "ann", "Hello!", e.now());
    e.run_and_wait().await;
    let log = e.fake.s().log.clone();
    let read = log.iter().find(|r| r.path.ends_with("/media")).unwrap();
    assert_eq!(read.path, format!("/v27.0/{IG_USER}/media"));
    assert!(
        read.query.contains("access_token=page-token"),
        "{}",
        read.query
    );
    let post = e.fake.reply_posts().pop().unwrap();
    assert_eq!(post.path, "/v27.0/c9/replies");
    assert!(post.query.contains("access_token=page-token"));
    assert_eq!(
        query_value(&post.query, "message").as_deref(),
        Some("Hi there")
    );
    assert_eq!(e.activity(&ch)[0].state, ReplyState::Done);
}

/// Turning a rule off cancels its replies not sent; turning it back on
/// answers only comments made from then on. A channel whose rules were
/// all off starts again with a check that answers nothing.
#[tokio::test]
async fn turning_a_rule_off_and_on() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    let rule = e.rule(&ch, &["price"], "x").await;
    e.run_and_wait().await;
    // Hold replies (an hour's pause), queue one, then turn the rule off.
    e.fake.comment("m1", "c1", "ann", "price", e.now());
    e.fake.s().reply = Mode::RateLimited;
    e.run_and_wait().await;
    let mut input = ReplyRuleInput {
        id: Some(rule.id.clone()),
        channel_id: ch.id.clone(),
        keywords: vec!["price".into()],
        reply: "x".into(),
        enabled: Some(false),
    };
    e.posta.save_reply_rule(input.clone()).await.unwrap();
    assert_eq!(e.activity(&ch)[0].state, ReplyState::Cancelled);
    // While off, comments come; nothing is read.
    let reads = e.fake.reads();
    e.advance_min(90);
    e.fake.s().reply = Mode::Ok;
    e.fake.comment("m1", "c2", "bob", "price", e.now());
    e.run_and_wait().await;
    assert_eq!(e.fake.reads(), reads);
    // Back on: c2 (made while off) is never answered; a new one is.
    input.enabled = Some(true);
    let on = e.posta.save_reply_rule(input).await.unwrap();
    assert!(on.since > rule.since);
    e.run_and_wait().await;
    e.fake.comment("m1", "c3", "cat", "price", e.now());
    e.run_and_wait().await;
    // The one refused while paused (c1), then c3 only.
    let posts: Vec<String> = e.fake.reply_posts().into_iter().map(|r| r.path).collect();
    assert_eq!(posts, ["/v27.0/c1/replies", "/v27.0/c3/replies"]);
    assert_eq!(e.fake.s().replies, 1);
    // Removing the rule stops the checks.
    e.posta.remove_reply_rule(&rule.id).await.unwrap();
    let reads = e.fake.reads();
    e.run_and_wait().await;
    assert_eq!(e.fake.reads(), reads);
    assert_eq!(e.posta.reply_status(&ch.id).await.unwrap().state, "off");
}

/// Rules are checked; other platforms are refused; the first matching rule
/// in list order answers.
#[tokio::test]
async fn rules_are_checked_and_kept_in_order() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    let err = e
        .posta
        .save_reply_rule(ReplyRuleInput {
            id: None,
            channel_id: ch.id.clone(),
            keywords: vec![" ".into()],
            reply: "x".into(),
            enabled: None,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("keyword"), "{err}");
    let err = e
        .posta
        .save_reply_rule(ReplyRuleInput {
            id: None,
            channel_id: ch.id.clone(),
            keywords: vec!["a".into()],
            reply: "y".repeat(301),
            enabled: None,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("300"), "{err}");
    let a = e.rule(&ch, &["sale"], "A").await;
    let b = e.rule(&ch, &["sale", "price"], "B").await;
    assert_eq!((a.position, b.position), (0, 1));
    let rules = e.posta.reply_rules(Some(&ch.id)).unwrap();
    assert_eq!(
        rules.iter().map(|r| r.reply.as_str()).collect::<Vec<_>>(),
        ["A", "B"]
    );
    let support = e.posta.reply_support();
    let ids: Vec<&str> = support
        .platforms
        .iter()
        .map(|p| p.provider.as_str())
        .collect();
    assert_eq!(ids, ["instagram", "instagram-facebook"]);
    assert_eq!(support.limits.per_hour, 20);
}

/// Meta's error answers, in Posta's terms.
#[test]
fn meta_errors_are_read() {
    let b = |code: i64, sub: Option<i64>| {
        let mut e = json!({ "message": "m", "code": code });
        if let Some(s) = sub {
            e["error_subcode"] = json!(s);
        }
        json!({ "error": e }).to_string()
    };
    assert!(matches!(
        comment_error(400, &b(4, None), true),
        CommentError::RateLimited(_)
    ));
    assert!(matches!(
        comment_error(400, &b(17, None), false),
        CommentError::RateLimited(_)
    ));
    assert!(matches!(
        comment_error(400, &b(80002, None), true),
        CommentError::RateLimited(_)
    ));
    assert!(matches!(
        comment_error(429, "{}", true),
        CommentError::RateLimited(_)
    ));
    assert!(matches!(
        comment_error(403, &b(10, None), true),
        CommentError::Permission(_)
    ));
    assert!(matches!(
        comment_error(400, &b(200, None), false),
        CommentError::Permission(_)
    ));
    assert_eq!(
        comment_error(400, &b(190, Some(463)), true),
        CommentError::SignIn
    );
    assert!(matches!(
        comment_error(400, &b(190, None), true),
        CommentError::Disconnected(_)
    ));
    assert!(matches!(
        comment_error(400, &b(368, None), true),
        CommentError::Blocked(_)
    ));
    assert!(matches!(
        comment_error(400, &b(4, Some(2207051)), true),
        CommentError::Blocked(_)
    ));
    assert!(matches!(
        comment_error(400, &b(100, Some(33)), true),
        CommentError::Gone(_)
    ));
    assert!(matches!(
        comment_error(500, "oops", true),
        CommentError::Unknown(_)
    ));
    assert!(matches!(
        comment_error(500, "oops", false),
        CommentError::Retry(_)
    ));
    assert!(matches!(
        comment_error(
            400,
            r#"{"error":{"message":"An unknown error occurred","code":1}}"#,
            true
        ),
        CommentError::Unknown(_)
    ));
    assert!(matches!(
        comment_error(400, &b(100, None), true),
        CommentError::Refused(_)
    ));
}

// ------------------------------------------------ at the relay (0.24)

/// Moves Posta's clock and the Worker's together.
async fn both_at(e: &Env, w: &common::worker::Worker, t: DateTime<Utc>) {
    e.clock.set(t);
    common::worker::worker_time(w, t).await;
}

/// The real relay Worker (under Node) answers while this computer is off,
/// with the same rules and limits, and hands the channel back: a comment
/// that arrives between the last check on one side and the hand-over is
/// answered once, by the side that answers next; results come home as
/// activity; nothing is answered twice in either direction.
#[tokio::test]
async fn the_relay_answers_while_the_computer_is_off_and_gives_the_channel_back() {
    if !common::worker::node_ok() {
        eprintln!("note: Node 18 or later is not installed; the relay end-to-end test is skipped");
        return;
    }
    use base64::Engine;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (auth, data) = (b64(&[7u8; 32]), b64(&[8u8; 32]));
    let w = common::worker::start(&auth, &data);
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    e.rule(&ch, &["price"], "Sent you the price!").await;
    e.run_and_wait().await; // primed here
    e.posta.relay_attach(&w.url, &auth, &data).await.unwrap();
    both_at(&e, &w, e.now()).await;

    // An older relay: the switch says to update it first.
    e.posta.relay_set_deployed_version(4).unwrap();
    let err = e.posta.set_reply_relay(&ch.id, true).await.unwrap_err();
    assert!(err.to_string().contains("Update relay"), "{err}");
    e.posta
        .relay_set_deployed_version(relay::RELAY_VERSION)
        .unwrap();

    // A comment after this computer's last check, before the hand-over.
    e.fake.comment("m1", "c-between", "ann", "price?", e.now());
    let r = e.posta.set_reply_relay(&ch.id, true).await.unwrap();
    assert_eq!(r.answerer, "relay", "{r:?}");
    assert!(r.wanted);
    // This computer no longer reads or answers this channel.
    let reads = e.fake.reads();
    e.advance_min(CHECK_EVERY);
    e.run().await;
    assert_eq!(e.fake.reads(), reads);
    assert!(e.fake.reply_posts().is_empty());

    // The computer is off: the relay's cron answers, once, with the same
    // token and request.
    both_at(&e, &w, e.now() + Duration::minutes(1)).await;
    common::worker::control(&w, "/__run", json!({})).await;
    common::worker::control(&w, "/__run", json!({})).await;
    let posts = e.fake.reply_posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].path, "/v27.0/c-between/replies");
    assert_eq!(posts[0].bearer.as_deref(), Some("Bearer token-1"));
    assert_eq!(
        query_value(&posts[0].query, "message").as_deref(),
        Some("Sent you the price!")
    );
    // Five minutes later, another comment.
    e.fake.comment("m1", "c-off", "bob", "the PRICE", e.now());
    both_at(&e, &w, e.now() + Duration::minutes(CHECK_EVERY)).await;
    common::worker::control(&w, "/__run", json!({})).await;
    assert_eq!(e.fake.reply_posts().len(), 2);

    // The computer is back: results come home as activity, by the relay.
    e.posta.relay_sync().await.unwrap();
    let a = e.activity(&ch);
    let done: Vec<(&str, &str)> = a
        .iter()
        .map(|x| (x.comment_id.as_str(), x.via.as_deref().unwrap_or("")))
        .collect();
    assert!(done.contains(&("c-between", "relay")), "{done:?}");
    assert!(done.contains(&("c-off", "relay")), "{done:?}");
    assert!(a.iter().all(|x| x.state == ReplyState::Done), "{a:?}");
    // A second sync changes nothing.
    e.posta.relay_sync().await.unwrap();
    assert_eq!(e.activity(&ch).len(), 2);
    let st = e.posta.reply_status(&ch.id).await.unwrap();
    assert_eq!(st.relay.as_ref().unwrap().answerer, "relay");

    // A comment the relay has not checked yet, then the switch goes off:
    // this computer answers it (once), and never the ones the relay did.
    e.fake.comment("m1", "c-back", "cat", "price", e.now());
    let r = e.posta.set_reply_relay(&ch.id, false).await.unwrap();
    assert_eq!(r.answerer, "desktop", "{r:?}");
    assert!(!r.wanted);
    e.advance_min(CHECK_EVERY);
    e.run().await;
    e.advance_min(CHECK_EVERY);
    e.run().await;
    let paths: Vec<String> = e
        .fake
        .reply_posts()
        .iter()
        .map(|p| p.path.clone())
        .collect();
    assert_eq!(
        paths,
        [
            "/v27.0/c-between/replies",
            "/v27.0/c-off/replies",
            "/v27.0/c-back/replies"
        ]
    );
    // The relay holds nothing for it any more: its runs read nothing.
    let reads = e.fake.reads();
    both_at(&e, &w, e.now() + Duration::minutes(CHECK_EVERY)).await;
    common::worker::control(&w, "/__run", json!({})).await;
    assert_eq!(e.fake.reads(), reads);
    let check = e.posta.relay_check().await.unwrap();
    let ping = check.status.relay.unwrap_or_default();
    assert_eq!(ping["watching"], 0, "{ping}");
}

/// While a hand-over is unconfirmed (the relay can't be reached), neither
/// side answers; the rules can't change while it is unsettled; the channel
/// can't be turned off until the relay gives it back.
#[tokio::test]
async fn an_unconfirmed_hand_over_answers_nowhere_and_changes_wait_for_the_relay() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    let rule = e.rule(&ch, &["price"], "Sent you the price!").await;
    e.run_and_wait().await;
    // A relay address where nothing answers.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    use base64::Engine;
    let k = base64::engine::general_purpose::STANDARD.encode([1u8; 32]);
    e.posta.relay_attach(&url, &k, &k).await.unwrap();
    e.posta
        .relay_set_deployed_version(relay::RELAY_VERSION)
        .unwrap();
    let r = e.posta.set_reply_relay(&ch.id, true).await.unwrap();
    assert_eq!(r.answerer, "handing", "{r:?}");
    e.fake.comment("m1", "c1", "ann", "price", e.now());
    let reads = e.fake.reads();
    for _ in 0..3 {
        e.advance_min(CHECK_EVERY);
        e.run().await;
    }
    assert_eq!(e.fake.reads(), reads, "not checked here");
    assert!(e.fake.reply_posts().is_empty());
    // A rule change waits for the hand-over to be settled.
    let err = e
        .posta
        .save_reply_rule(ReplyRuleInput {
            id: Some(rule.id.clone()),
            channel_id: ch.id.clone(),
            keywords: vec!["cost".into()],
            reply: "x".into(),
            enabled: Some(true),
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("try again"), "{err}");
    assert_eq!(
        e.posta.get_reply_rule(&rule.id).unwrap().keywords,
        ["price"]
    );
    // Turning the channel off needs the relay to give it back first.
    assert!(e.posta.set_channel_disabled(&ch.id, true).await.is_err());
}

/// "Forget this relay" while a channel's replies are at a relay that can't
/// be reached: this computer answers again, without the relay confirming,
/// primed again (comments made meanwhile, which the relay may have
/// answered, are never answered here); new comments are answered once; the
/// rules can change and the channel can be turned off again.
#[tokio::test]
async fn forgetting_the_relay_gives_the_channel_back_primed_again() {
    let e = Env::new().await;
    let ch = e.instagram().await;
    e.fake.post("m1", e.now() - Duration::days(1));
    let rule = e.rule(&ch, &["price"], "Sent you the price!").await;
    e.run_and_wait().await;
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    use base64::Engine;
    let k = base64::engine::general_purpose::STANDARD.encode([1u8; 32]);
    e.posta.relay_attach(&url, &k, &k).await.unwrap();
    e.posta
        .relay_set_deployed_version(relay::RELAY_VERSION)
        .unwrap();
    let r = e.posta.set_reply_relay(&ch.id, true).await.unwrap();
    assert_eq!(r.answerer, "handing", "{r:?}");
    // Made while the relay may have been answering.
    e.fake.comment("m1", "c-meanwhile", "ann", "price", e.now());

    let f = e.posta.relay_forget().await.unwrap();
    assert!(!f.removed);
    assert_eq!(f.reply_channels, 1, "{f:?}");
    let r = e.posta.reply_relay(&ch.id).await.unwrap();
    assert_eq!((r.answerer.as_str(), r.wanted), ("desktop", false));
    assert!(!e.posta.relay_status().await.unwrap().set_up);

    // The first check here marks what exists seen and answers none of it.
    e.advance_min(CHECK_EVERY);
    e.run().await;
    assert!(e.fake.reply_posts().is_empty());
    // A new comment is answered, once.
    e.fake.comment("m1", "c-new", "bob", "price?", e.now());
    for _ in 0..2 {
        e.advance_min(CHECK_EVERY);
        e.run().await;
    }
    let paths: Vec<String> = e
        .fake
        .reply_posts()
        .iter()
        .map(|p| p.path.clone())
        .collect();
    assert_eq!(paths, ["/v27.0/c-new/replies"]);
    // Rules change here again; the channel can be turned off.
    e.posta
        .save_reply_rule(ReplyRuleInput {
            id: Some(rule.id.clone()),
            channel_id: ch.id.clone(),
            keywords: vec!["cost".into()],
            reply: "x".into(),
            enabled: Some(true),
        })
        .await
        .unwrap();
    e.posta.set_channel_disabled(&ch.id, true).await.unwrap();
}
