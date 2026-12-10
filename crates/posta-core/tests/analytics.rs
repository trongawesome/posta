//! Analytics (additions 0.5): the core's answers (not available, missing
//! permission, rate limit, expired sign-in, period totals, the one-hour
//! cache) and each platform's requests and metrics, against scripted fakes
//! of the platforms on a local wiremock server. Nothing here talks to a real
//! platform.
//!
//! Expected requests and labels come from Postiz (`facebook.provider.ts`,
//! `instagram.provider.ts`, `instagram.standalone.provider.ts`,
//! `tiktok.provider.ts`), cited in `src/providers/*.rs`.

mod common;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{Duration, TimeZone, Utc};
use common::t0;
use posta_core::providers::facebook::{Facebook, Hosts};
use posta_core::providers::http::HttpClient;
use posta_core::providers::instagram::Instagram;
use posta_core::providers::instagram_facebook::InstagramFacebook;
use posta_core::providers::tiktok::TikTok;
use posta_core::providers::{
    AccountDetails, Connected, OutgoingPost, Provider, ProviderContext, ProviderError, Release,
    Secrets,
};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const BOUNCE: &str = "https://bounce.example/oauth/";
const IG: &str = "17841400000000077";

// ------------------------------------------------------------------- fake

/// Answers in order for requests whose `METHOD path?decoded-query` contains
/// the key; the last answer repeats. Anything else is a 404.
struct Route {
    key: String,
    answers: VecDeque<(u16, Value)>,
}

#[derive(Clone)]
struct Fake {
    server: Arc<MockServer>,
    routes: Arc<Mutex<Vec<Route>>>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    async fn start() -> Self {
        let server = Arc::new(MockServer::start().await);
        let routes: Arc<Mutex<Vec<Route>>> = Arc::default();
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let (r, l) = (routes.clone(), log.clone());
        Mock::given(wiremock::matchers::any())
            .respond_with(move |req: &Request| {
                let query: Vec<String> =
                    form_urlencoded::parse(req.url.query().unwrap_or_default().as_bytes())
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                let line = format!("{} {}?{}", req.method, req.url.path(), query.join("&"));
                l.lock().unwrap().push(line.clone());
                let mut routes = r.lock().unwrap();
                match routes.iter_mut().find(|rt| line.contains(&rt.key)) {
                    Some(rt) => {
                        let (status, body) = if rt.answers.len() > 1 {
                            rt.answers.pop_front().unwrap()
                        } else {
                            rt.answers[0].clone()
                        };
                        ResponseTemplate::new(status).set_body_json(body)
                    }
                    None => ResponseTemplate::new(404).set_body_json(json!({"error": line})),
                }
            })
            .mount(&server)
            .await;
        Self {
            server,
            routes,
            log,
        }
    }

    fn uri(&self) -> String {
        self.server.uri()
    }

    fn on(&self, key: &str, status: u16, body: Value) {
        self.on_seq(key, vec![(status, body)]);
    }

    fn on_seq(&self, key: &str, answers: Vec<(u16, Value)>) {
        self.routes.lock().unwrap().push(Route {
            key: key.into(),
            answers: answers.into(),
        });
    }

    fn requests(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn count(&self, key: &str) -> usize {
        self.requests().iter().filter(|l| l.contains(key)).count()
    }
}

fn http() -> HttpClient {
    HttpClient::new(Arc::new(RecordingSleeper::new()))
}

// ---------------------------------------------------------------- wrapper

/// A real provider whose channel is stored with fixed secrets (no sign-in
/// flow) and whose `publish` returns a fixed release id. Everything about
/// analytics and token renewal is the real provider's.
struct Seeded {
    inner: Arc<dyn Provider>,
    secrets: Secrets,
    release: Mutex<String>,
    /// `oauth()` is hidden until the channel exists (`add_channel` refuses
    /// sign-in providers), then shown so hints carry the choice's label.
    connected: AtomicBool,
}

#[async_trait]
impl Provider for Seeded {
    fn info(&self) -> ProviderInfo {
        self.inner.info()
    }
    fn oauth(&self) -> Option<posta_core::oauth::OAuthSpec> {
        if self.connected.load(Ordering::SeqCst) {
            self.inner.oauth()
        } else {
            None
        }
    }
    async fn connect(&self, _fields: &Fields) -> Result<Connected, ProviderError> {
        Ok(Connected {
            account: AccountDetails {
                external_id: "acct".into(),
                name: "Account".into(),
                username: None,
                avatar_url: None,
            },
            secrets: self.secrets.clone(),
        })
    }
    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        self.inner.refresh_with(ctx, secrets).await
    }
    async fn publish(
        &self,
        _secrets: &Secrets,
        _post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        Ok(Release {
            id: self.release.lock().unwrap().clone(),
            url: String::new(),
            meta: Value::Null,
        })
    }
    fn analytics(&self) -> Option<AnalyticsSupport> {
        self.inner.analytics()
    }
    fn analytics_missing(&self, channel: &Secrets, needed: &[String]) -> Vec<String> {
        self.inner.analytics_missing(channel, needed)
    }
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.inner
            .channel_analytics(ctx, secrets, days, offset)
            .await
    }
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.inner.post_analytics(ctx, secrets, release).await
    }
}

struct Env {
    posta: Posta,
    seeded: Arc<Seeded>,
    channel: Channel,
    _dir: tempfile::TempDir,
}

async fn env(inner: Arc<dyn Provider>, secrets: Value) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let seeded = Arc::new(Seeded {
        inner,
        secrets: secrets.as_object().unwrap().clone(),
        release: Mutex::new(String::new()),
        connected: AtomicBool::new(false),
    });
    let mut registry = ProviderRegistry::new();
    registry.register(seeded.clone());
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: Arc::new(MockClock::new(t0())),
            secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    let id = seeded.info().id;
    let channel = posta.add_channel(&id, Fields::new()).await.unwrap();
    seeded.connected.store(true, Ordering::SeqCst);
    Env {
        posta,
        seeded,
        channel,
        _dir: dir,
    }
}

impl Env {
    /// A post published with `release` as the platform's id.
    async fn published(&self, release: &str) -> Post {
        *self.seeded.release.lock().unwrap() = release.into();
        let post = self
            .posta
            .create_post(NewPost {
                channel_ids: vec![self.channel.id.clone()],
                content: "Hello".into(),
                mode: PostMode::Now,
                ..Default::default()
            })
            .await
            .unwrap()
            .remove(0);
        self.posta.tick().await.unwrap();
        let post = self.posta.get_post(&post.id).await.unwrap();
        assert_eq!(post.status, PostStatus::Published, "{post:?}");
        post
    }

    async fn channel(&self, days: u32) -> ChannelAnalytics {
        self.posta
            .channel_analytics(&self.channel.id, days, false)
            .await
            .unwrap()
    }

    async fn post(&self, id: &str) -> PostAnalytics {
        self.posta.post_analytics(id, false).await.unwrap()
    }

    async fn needs_reconnect(&self) -> bool {
        self.posta
            .get_channel(&self.channel.id)
            .await
            .unwrap()
            .needs_reconnect
    }
}

fn metric<'a>(m: &'a [AnalyticsMetric], label: &str) -> &'a AnalyticsMetric {
    m.iter().find(|x| x.label == label).unwrap_or_else(|| {
        panic!(
            "no {label} in {:?}",
            m.iter().map(|x| &x.label).collect::<Vec<_>>()
        )
    })
}

fn labels(m: &[AnalyticsMetric]) -> Vec<&str> {
    m.iter().map(|x| x.label.as_str()).collect()
}

fn ts(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> String {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, s)
        .unwrap()
        .timestamp()
        .to_string()
}

fn meta_error(code: i64, message: &str) -> Value {
    json!({"error": {"code": code, "message": message, "type": "OAuthException"}})
}

// ------------------------------------------------------------ the core

#[tokio::test]
async fn a_platform_without_analytics_is_not_available() {
    let e = common::env();
    let ch = e.channel("Mock").await;
    let a = e.posta.channel_analytics(&ch.id, 7, false).await.unwrap();
    assert_eq!(a.status, AnalyticsStatus::NotAvailable);
    assert!(a.reason.unwrap().contains("can't read statistics from"));
    assert!(a.metrics.is_empty());

    let post = e.schedule(&ch.id, "hi", t0() + Duration::hours(1)).await;
    let p = e.posta.post_analytics(&post.id, false).await.unwrap();
    assert_eq!(p.status, AnalyticsStatus::NotAvailable);
    assert!(p.reason.unwrap().contains("post statistics"));

    let info = e.posta.providers().await;
    assert!(info.iter().all(|p| p.analytics.is_none()));
}

#[tokio::test]
async fn the_registry_describes_what_each_platform_offers() {
    let reg = ProviderRegistry::with_defaults(http());
    let get = |id: &str| posta_core::providers::describe(reg.get(id).unwrap().as_ref());
    let fb = get("facebook").analytics.unwrap();
    assert_eq!(fb.days, [7, 30, 90]);
    assert!(fb.previous_period && fb.posts);
    assert_eq!(fb.permissions, ["read_insights"]);
    assert_eq!(fb.option.as_deref(), Some("analytics"));
    for (id, perms) in [
        ("instagram", vec!["instagram_business_manage_insights"]),
        ("instagram-facebook", vec!["instagram_manage_insights"]),
        ("tiktok", vec!["user.info.stats", "video.list"]),
    ] {
        let a = get(id).analytics.unwrap_or_else(|| panic!("{id}"));
        assert_eq!(a.days, [7, 30], "{id}");
        assert!(!a.previous_period, "{id}");
        assert_eq!(a.permissions, perms, "{id}");
        // The sign-in choice exists and asks for exactly these.
        let opt = get(id)
            .oauth
            .unwrap()
            .optional_scopes
            .into_iter()
            .find(|o| o.key == "analytics")
            .unwrap_or_else(|| panic!("{id}"));
        assert_eq!(opt.scopes, perms, "{id}");
    }
    for id in ["x", "linkedin", "bluesky", "mastodon", "threads"] {
        if let Some(p) = reg.get(id) {
            assert!(
                posta_core::providers::describe(p.as_ref())
                    .analytics
                    .is_none(),
                "{id}"
            );
        }
    }
}

// ------------------------------------------------------------- Facebook

fn fb(fake: &Fake) -> Arc<dyn Provider> {
    let u = fake.uri();
    Arc::new(Facebook::new(
        http(),
        Hosts {
            www: u.clone(),
            graph: u.clone(),
            graph_video: u,
        },
        BOUNCE,
    ))
}

fn fb_secrets(granted: &[&str]) -> Value {
    json!({"accessToken": "page-tok", "pageId": "page1", "grantedScopes": granted})
}

const FB_GRANTED: &[&str] = &[
    "pages_show_list",
    "pages_manage_posts",
    "pages_read_engagement",
    "read_insights",
];

fn fb_page(scale: f64) -> Value {
    let day = |d: u32| format!("2026-05-{d:02}T07:00:00+0000");
    json!({"data": [
        {"name": "page_total_media_view_unique", "period": "day", "values": [
            {"value": 10.0 * scale, "end_time": day(30)}, {"value": 20.0 * scale, "end_time": day(31)}]},
        {"name": "page_media_view", "period": "day", "values": [
            {"value": {"paid": 5.0 * scale, "organic": 10.0 * scale}, "end_time": day(30)},
            {"value": 30.0 * scale, "end_time": day(31)}]},
        {"name": "page_post_engagements", "period": "day", "values": [
            {"value": 3.0 * scale, "end_time": day(30)}, {"value": 4.0 * scale, "end_time": day(31)}]},
        {"name": "page_daily_follows", "period": "day", "values": [
            {"value": 1.0 * scale, "end_time": day(30)}, {"value": 2.0 * scale, "end_time": day(31)}]},
    ]})
}

#[tokio::test]
async fn facebook_page_insights_with_the_previous_period() {
    let fake = Fake::start().await;
    fake.on_seq(
        "GET /v27.0/page1/insights?",
        vec![(200, fb_page(1.0)), (200, fb_page(0.5))],
    );
    let e = env(fb(&fake), fb_secrets(FB_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert!(a.compares_previous);
    assert_eq!(
        labels(&a.metrics),
        [
            "Page Impressions",
            "Media views",
            "Posts Engagement",
            "Page followers"
        ]
    );
    let imp = metric(&a.metrics, "Page Impressions");
    assert_eq!(imp.aggregation, Aggregation::Average);
    assert_eq!(imp.data[0].date, "2026-05-30");
    assert_eq!(imp.total, Some(15.0));
    let prev = imp.previous.as_ref().unwrap();
    assert_eq!(prev.total, 7.5);
    assert_eq!(
        (prev.from.as_str(), prev.to.as_str()),
        ("2026-05-18", "2026-05-25")
    );
    // Paid and organic views add up (Postiz sumValue).
    let views = metric(&a.metrics, "Media views");
    assert_eq!(views.data[0].value, 15.0);
    assert_eq!(views.total, Some(45.0));
    assert_eq!(views.previous.as_ref().unwrap().total, 22.5);

    // Postiz facebook.provider.ts:1251-1265: the window ends today; the
    // previous one ends the day before it starts.
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    assert!(reqs[0].contains(
        "metric=page_total_media_view_unique,page_media_view,page_post_engagements,page_daily_follows"
    ));
    assert!(reqs[0].contains("period=day"));
    assert!(reqs[0].contains("access_token=page-tok"));
    assert!(reqs[0].contains(&format!("since={}", ts(2026, 5, 25, 12, 0, 0))));
    assert!(reqs[0].contains(&format!("until={}", ts(2026, 6, 1, 23, 59, 59))));
    assert!(reqs[1].contains(&format!("since={}", ts(2026, 5, 17, 12, 0, 0))));
    assert!(reqs[1].contains(&format!("until={}", ts(2026, 5, 24, 23, 59, 59))));

    // Kept for an hour unless refreshed.
    let again = e.channel(7).await;
    assert_eq!(again.metrics, a.metrics);
    assert_eq!(fake.requests().len(), 2);
    e.posta
        .channel_analytics(&e.channel.id, 7, true)
        .await
        .unwrap();
    assert_eq!(fake.requests().len(), 4);

    // A range Facebook doesn't offer is refused.
    let err = e
        .posta
        .channel_analytics(&e.channel.id, 14, false)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("7, 30, 90"), "{err}");
}

#[tokio::test]
async fn facebook_post_and_video_statistics() {
    let fake = Fake::start().await;
    fake.on(
        "GET /v27.0/page1_42/insights?",
        200,
        json!({"data": [
            {"name": "post_total_media_view_unique", "values": [{"value": 120}]},
            {"name": "post_reactions_by_type_total", "values": [{"value": {"like": 7, "love": 2, "anger": 1}}]},
            {"name": "post_clicks", "values": [{"value": 9}]},
            {"name": "post_clicks_by_type", "values": [{"value": {"link clicks": 6, "other clicks": 3}}]},
        ]}),
    );
    fake.on(
        "GET /v27.0/777/video_insights?",
        200,
        json!({"data": [
            {"name": "total_video_views", "values": [{"value": 300}]},
            {"name": "fb_reels_total_plays", "values": [{"value": 280}]},
            {"name": "post_video_social_actions", "values": [{"value": {"share": 4, "comment": 2}}]},
        ]}),
    );
    fake.on(
        "GET /v27.0/888/video_insights?",
        400,
        meta_error(
            100,
            "(#100) Tried accessing nonexisting field (video_insights)",
        ),
    );
    let e = env(fb(&fake), fb_secrets(FB_GRANTED)).await;

    let post = e.published("page1_42").await;
    let a = e.post(&post.id).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        ["Impressions", "Reactions", "Clicks", "Clicks by Type"]
    );
    assert_eq!(metric(&a.metrics, "Impressions").total, Some(120.0));
    let r = &metric(&a.metrics, "Reactions").breakdowns[0];
    assert_eq!(r.label, "Reaction");
    let parts: Vec<(&str, f64)> = r
        .values
        .iter()
        .map(|p| (p.label.as_str(), p.value))
        .collect();
    assert_eq!(
        parts,
        [
            ("Like", 7.0),
            ("Love", 2.0),
            ("Haha", 0.0),
            ("Wow", 0.0),
            ("Sad", 0.0),
            ("Angry", 1.0)
        ]
    );
    assert_eq!(metric(&a.metrics, "Reactions").total, Some(10.0));
    assert_eq!(
        metric(&a.metrics, "Clicks by Type").breakdowns[0].values[0].label,
        "Link clicks"
    );
    assert!(fake.requests()[0].contains(
        "metric=post_total_media_view_unique,post_reactions_by_type_total,post_clicks,post_clicks_by_type"
    ));

    let video = e.published("777").await;
    let v = e.post(&video.id).await;
    assert_eq!(labels(&v.metrics), ["Views", "Plays", "Engagement"]);
    assert_eq!(
        metric(&v.metrics, "Engagement").breakdowns[0].label,
        "Action"
    );

    // A node without video insights (a story) has none: not an error.
    let story = e.published("888").await;
    let s = e.post(&story.id).await;
    assert_eq!(s.status, AnalyticsStatus::Ok);
    assert!(s.metrics.is_empty());
}

#[tokio::test]
async fn facebook_without_read_insights_asks_to_reconnect_with_the_choice() {
    let fake = Fake::start().await;
    let e = env(fb(&fake), fb_secrets(&FB_GRANTED[..3])).await;
    let a = e.channel(30).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission);
    let hint = a.permission.unwrap();
    assert_eq!(hint.option, "analytics");
    assert_eq!(hint.label, "Also read statistics (Analytics)");
    assert_eq!(hint.permissions, ["read_insights"]);
    let reason = a.reason.unwrap();
    assert!(reason.contains("read_insights"), "{reason}");
    assert!(reason.contains("reconnect the channel"), "{reason}");
    // Known from the sign-in: Facebook was not asked.
    assert!(fake.requests().is_empty());

    let post = e.published("page1_1").await;
    assert_eq!(
        e.post(&post.id).await.status,
        AnalyticsStatus::NeedsPermission
    );
}

#[tokio::test]
async fn facebook_refusing_the_permission_says_so() {
    let fake = Fake::start().await;
    fake.on(
        "/insights",
        400,
        meta_error(
            10,
            "(#10) Application does not have permission for this action",
        ),
    );
    // Nothing recorded at sign-in: Facebook decides.
    let e = env(
        fb(&fake),
        json!({"accessToken": "page-tok", "pageId": "page1"}),
    )
    .await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission);
    assert!(
        a.reason
            .unwrap()
            .contains("Application does not have permission")
    );
    assert_eq!(a.permission.unwrap().option, "analytics");
    assert!(!e.needs_reconnect().await);
}

#[tokio::test]
async fn facebook_empty_insights_are_an_empty_answer() {
    let fake = Fake::start().await;
    fake.on("/insights", 200, json!({"data": []}));
    let e = env(fb(&fake), fb_secrets(FB_GRANTED)).await;
    let a = e.channel(90).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());
    // Nothing to compare: no previous period request (Postiz 951-962).
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn facebook_rate_limit_is_try_later_without_waiting() {
    let fake = Fake::start().await;
    fake.on(
        "/insights",
        400,
        meta_error(4, "(#4) Application request limit reached"),
    );
    let e = env(fb(&fake), fb_secrets(FB_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::TryLater);
    assert!(a.reason.unwrap().contains("Try again in a few minutes"));
    assert_eq!(fake.requests().len(), 1);
    assert!(!e.needs_reconnect().await);
    // Not kept: the next call asks again.
    e.channel(7).await;
    assert_eq!(fake.requests().len(), 2);
}

#[tokio::test]
async fn facebook_expired_sign_in_marks_the_channel() {
    let fake = Fake::start().await;
    fake.on(
        "/insights",
        400,
        meta_error(190, "Error validating access token: Session has expired"),
    );
    let e = env(fb(&fake), fb_secrets(FB_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsReconnect);
    assert!(a.reason.unwrap().contains("Reconnect"));
    assert!(e.needs_reconnect().await);
}

#[tokio::test]
async fn post_statistics_need_a_published_root_post() {
    let fake = Fake::start().await;
    let e = env(fb(&fake), fb_secrets(FB_GRANTED)).await;
    let draft = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![e.channel.id.clone()],
            content: "Draft".into(),
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    let a = e.post(&draft.id).await;
    assert_eq!(a.status, AnalyticsStatus::NotAvailable);
    assert!(a.reason.unwrap().contains("once the post is published"));
    assert!(fake.requests().is_empty());
}

// --------------------------------------------- Instagram (both routes)

fn ig_account(fake: &Fake) {
    fake.on(
        // Asked first, in this order (instagram.provider.ts:1326-1328).
        "metric=follower_count,reach",
        200,
        json!({"data": [
            {"name": "follower_count", "values": [
                {"value": 2, "end_time": "2026-05-30T07:00:00+0000"},
                {"value": 3, "end_time": "2026-05-31T07:00:00+0000"}]},
            {"name": "reach", "values": [
                {"value": 100, "end_time": "2026-05-30T07:00:00+0000"},
                {"value": 50, "end_time": "2026-05-31T07:00:00+0000"}]},
        ]}),
    );
    fake.on(
        "metric=likes,views,comments,shares,saves,replies",
        200,
        json!({"data": [
            {"name": "likes", "total_value": {"value": 40}},
            {"name": "views", "total_value": {"value": 900}},
        ]}),
    );
    fake.on(
        "metric=accounts_engaged,reposts,total_interactions",
        400,
        meta_error(100, "(#100) metric not supported"),
    );
    fake.on(
        "breakdown=media_product_type",
        200,
        json!({"data": [
            {"name": "views", "total_value": {"value": 900, "breakdowns": [{"results": [
                {"dimension_values": ["REEL"], "value": 600},
                {"dimension_values": ["POST"], "value": 300}]}]}},
            {"name": "shares", "total_value": {"value": 5, "breakdowns": [{"results": [
                {"dimension_values": ["STORY"], "value": 5}]}]}},
        ]}),
    );
    fake.on(
        "breakdown=follow_type",
        200,
        json!({"data": [{"name": "reach", "total_value": {"breakdowns": [{"results": [
            {"dimension_values": ["FOLLOWER"], "value": 30},
            {"dimension_values": ["NON_FOLLOWER"], "value": 70}]}]}}]}),
    );
    fake.on(
        "breakdown=follower_type",
        400,
        meta_error(100, "unsupported"),
    );
}

fn check_ig_account(a: &ChannelAnalytics, fake: &Fake) {
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        ["Follower Count", "Reach", "Likes", "Views", "Shares"]
    );
    assert_eq!(
        metric(&a.metrics, "Reach").aggregation,
        Aggregation::Average
    );
    assert_eq!(metric(&a.metrics, "Reach").total, Some(75.0));
    assert_eq!(metric(&a.metrics, "Follower Count").total, Some(5.0));
    // Totals are a single point on the window's end day.
    assert_eq!(metric(&a.metrics, "Views").data.len(), 1);
    assert_eq!(metric(&a.metrics, "Views").data[0].date, "2026-06-01");
    let types = &metric(&a.metrics, "Views").breakdowns[0];
    assert_eq!(types.label, "Content type");
    let parts: Vec<(&str, f64)> = types
        .values
        .iter()
        .map(|p| (p.label.as_str(), p.value))
        .collect();
    assert_eq!(
        parts,
        [
            ("Posts", 300.0),
            ("Carousels", 0.0),
            ("Reels", 600.0),
            ("Stories", 0.0),
            ("Ads", 0.0)
        ]
    );
    // A split creates the card its plain request did not return.
    assert_eq!(metric(&a.metrics, "Shares").total, Some(5.0));
    assert_eq!(
        metric(&a.metrics, "Reach").breakdowns[0].values[1].label,
        "Non-followers"
    );
    assert!(a.metrics.iter().all(|m| m.previous.is_none()));
    // instagram.provider.ts:1316-1324: until is the start of today.
    let first = &fake.requests()[0];
    assert!(
        first.contains(&format!("until={}", ts(2026, 6, 1, 0, 0, 0))),
        "{first}"
    );
    assert!(
        first.contains(&format!("since={}", ts(2026, 5, 25, 12, 0, 0))),
        "{first}"
    );
    assert_eq!(fake.requests().len(), 6);
}

fn igf(fake: &Fake) -> Arc<dyn Provider> {
    let u = fake.uri();
    Arc::new(InstagramFacebook::new(
        http(),
        Hosts {
            www: u.clone(),
            graph: u.clone(),
            graph_video: u,
        },
        BOUNCE,
    ))
}

fn igf_secrets(perms: &[&str]) -> Value {
    json!({"accessToken": "page-tok", "userAccessToken": "user-tok", "userId": IG, "permissions": perms})
}

const IGF_GRANTED: &[&str] = &[
    "instagram_basic",
    "instagram_content_publish",
    "pages_show_list",
    "instagram_manage_insights",
];

#[tokio::test]
async fn instagram_facebook_account_insights() {
    let fake = Fake::start().await;
    ig_account(&fake);
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    let a = e.channel(7).await;
    check_ig_account(&a, &fake);
    // Postiz reads with the Page token.
    assert!(
        fake.requests()
            .iter()
            .all(|r| r.contains("access_token=page-tok"))
    );
    assert!(!a.compares_previous);
    let err = e
        .posta
        .channel_analytics(&e.channel.id, 90, false)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("7, 30"), "{err}");
}

#[tokio::test]
async fn instagram_facebook_reel_statistics() {
    let fake = Fake::start().await;
    fake.on(
        "GET /v27.0/1790001?fields=media_product_type",
        200,
        json!({"media_product_type": "REELS", "id": "1790001"}),
    );
    fake.on(
        "metric=views,reach,saved,likes,comments,shares",
        200,
        json!({"data": [
            {"name": "views", "values": [{"value": 1000}]},
            {"name": "reach", "values": [{"value": 800}]},
            {"name": "likes", "values": [{"value": 50}]},
        ]}),
    );
    fake.on(
        "metric=reposts,total_interactions,ig_reels_avg_watch_time",
        200,
        json!({"data": [
            {"name": "ig_reels_avg_watch_time", "values": [{"value": 4500}]},
            {"name": "ig_reels_video_view_total_time", "values": [{"value": 600000}]},
            {"name": "reels_skip_rate", "values": [{"value": 35.5}]},
        ]}),
    );
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    let post = e.published("1790001").await;
    let a = e.post(&post.id).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        [
            "Views",
            "Reach",
            "Likes",
            "Average Seconds Watched",
            "Minutes Watched",
            "Skip Rate"
        ]
    );
    assert_eq!(
        metric(&a.metrics, "Average Seconds Watched").total,
        Some(5.0)
    );
    assert_eq!(metric(&a.metrics, "Minutes Watched").total, Some(10.0));
    assert!(metric(&a.metrics, "Skip Rate").percent);
    // Reels have no action split.
    assert!(!fake.requests().iter().any(|r| r.contains("breakdown=")));
}

#[tokio::test]
async fn instagram_facebook_without_the_insights_permission() {
    let fake = Fake::start().await;
    let e = env(igf(&fake), igf_secrets(&IGF_GRANTED[..3])).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission);
    assert!(a.reason.unwrap().contains("instagram_manage_insights"));
    assert_eq!(
        a.permission.unwrap().permissions,
        ["instagram_manage_insights"]
    );
    assert!(fake.requests().is_empty());

    // Instagram refusing it is the same answer.
    fake.on(
        "/insights",
        403,
        meta_error(
            10,
            "(#10) Application does not have permission for this action",
        ),
    );
    let e = env(igf(&fake), json!({"accessToken": "page-tok", "userId": IG})).await;
    assert_eq!(e.channel(30).await.status, AnalyticsStatus::NeedsPermission);
}

#[tokio::test]
async fn instagram_facebook_empty_rate_limited_and_expired() {
    let fake = Fake::start().await;
    fake.on("/insights", 200, json!({"data": []}));
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());

    let fake = Fake::start().await;
    fake.on(
        "/insights",
        400,
        meta_error(
            80002,
            "There have been too many calls to this Instagram account",
        ),
    );
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);

    let fake = Fake::start().await;
    fake.on(
        "/insights",
        400,
        meta_error(
            190,
            "Error validating access token: The session has been invalidated",
        ),
    );
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::NeedsReconnect);
    assert!(e.needs_reconnect().await);
}

// ------------------------------------------------ Instagram Login

fn ig(fake: &Fake) -> Arc<dyn Provider> {
    Arc::new(Instagram::new(http(), BOUNCE).with_base(&fake.uri()))
}

fn ig_secrets(granted: &[&str]) -> Value {
    json!({"accessToken": "ig-tok", "userId": IG, "grantedScopes": granted})
}

const IG_GRANTED: &[&str] = &[
    "instagram_business_basic",
    "instagram_business_content_publish",
    "instagram_business_manage_insights",
];

#[tokio::test]
async fn instagram_login_account_insights() {
    let fake = Fake::start().await;
    ig_account(&fake);
    let e = env(ig(&fake), ig_secrets(IG_GRANTED)).await;
    let a = e.channel(30).await;
    // Same mapping; the window is 30 days.
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert_eq!(labels(&a.metrics)[0], "Follower Count");
    let first = &fake.requests()[0];
    assert!(
        first.contains(&format!("since={}", ts(2026, 5, 2, 12, 0, 0))),
        "{first}"
    );
    // Bearer token, not in the query.
    assert!(!first.contains("access_token"));
}

#[tokio::test]
async fn instagram_login_feed_post_with_profile_activity() {
    let fake = Fake::start().await;
    fake.on(
        "?fields=media_product_type",
        200,
        json!({"media_product_type": "FEED"}),
    );
    fake.on(
        "metric=views,reach,saved,likes,comments,shares",
        200,
        json!({"data": [{"name": "saved", "values": [{"value": 6}]}]}),
    );
    fake.on(
        "metric=reposts,total_interactions,follows,profile_visits",
        200,
        json!({"data": [{"name": "profile_visits", "total_value": {"value": 12}}]}),
    );
    fake.on(
        "breakdown=action_type",
        200,
        json!({"data": [{"name": "profile_activity", "total_value": {"value": 4, "breakdowns": [{"results": [
            {"dimension_values": ["BIO_LINK_CLICKED"], "value": 3},
            {"dimension_values": ["EMAIL"], "value": 1}]}]}}]}),
    );
    let e = env(ig(&fake), ig_secrets(IG_GRANTED)).await;
    let post = e.published("1790002").await;
    let a = e.post(&post.id).await;
    assert_eq!(
        labels(&a.metrics),
        ["Saves", "Profile Visits", "Profile Activity"]
    );
    let b = &metric(&a.metrics, "Profile Activity").breakdowns[0];
    assert_eq!(b.label, "Action");
    assert_eq!(b.values[0].label, "Bio link");
    assert_eq!(b.values[0].value, 3.0);
}

#[tokio::test]
async fn instagram_login_permission_empty_and_rate_limit() {
    let fake = Fake::start().await;
    let e = env(ig(&fake), ig_secrets(&IG_GRANTED[..2])).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission);
    assert!(
        a.reason
            .unwrap()
            .contains("instagram_business_manage_insights")
    );
    assert!(fake.requests().is_empty());

    let fake = Fake::start().await;
    fake.on("/insights", 200, json!({"data": []}));
    let e = env(ig(&fake), ig_secrets(IG_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());

    let fake = Fake::start().await;
    fake.on(
        "/insights",
        429,
        json!({"error": {"message": "Too many requests"}}),
    );
    let e = env(ig(&fake), ig_secrets(IG_GRANTED)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn instagram_login_expired_token_is_renewed_once() {
    let fake = Fake::start().await;
    fake.on_seq(
        "metric=follower_count,reach",
        vec![
            (
                400,
                meta_error(190, "Error validating access token: Session has expired"),
            ),
            (200, json!({"data": []})),
        ],
    );
    fake.on("/insights", 200, json!({"data": []}));
    fake.on(
        "/refresh_access_token",
        200,
        json!({"access_token": "ig-tok-2", "token_type": "bearer", "expires_in": 5184000}),
    );
    let e = env(ig(&fake), ig_secrets(IG_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(fake.count("/refresh_access_token"), 1);
    assert!(!e.needs_reconnect().await);

    // A sign-in past its 60 days can't be renewed: reconnect.
    let fake = Fake::start().await;
    fake.on(
        "/insights",
        400,
        meta_error(190, "Error validating access token: Session has expired"),
    );
    let mut s = ig_secrets(IG_GRANTED);
    s["tokenExpiresAt"] = json!((t0() - Duration::days(1)).timestamp());
    let e = env(ig(&fake), s).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsReconnect);
    assert!(e.needs_reconnect().await);
}

// ---------------------------------------------------------------- TikTok

fn tt(fake: &Fake) -> Arc<dyn Provider> {
    Arc::new(TikTok::with_base(http(), &fake.uri(), &fake.uri()))
}

fn tt_secrets(granted: &[&str]) -> Value {
    json!({
        "accessToken": "tt-tok", "refreshToken": "tt-refresh",
        "app": {"client_id": "ck", "client_secret": "cs"},
        "openId": "open-1", "grantedScopes": granted,
    })
}

const TT_GRANTED: &[&str] = &[
    "user.info.basic",
    "video.publish",
    "video.upload",
    "user.info.stats",
    "video.list",
];

fn tt_ok(data: Value) -> Value {
    json!({"data": data, "error": {"code": "ok", "message": "", "log_id": "1"}})
}

#[tokio::test]
async fn tiktok_account_counts_and_recent_videos() {
    let fake = Fake::start().await;
    fake.on(
        "GET /v2/user/info/?fields=follower_count,following_count,likes_count,video_count",
        200,
        tt_ok(json!({"user": {"follower_count": 1200, "following_count": 30, "likes_count": 9000, "video_count": 41}})),
    );
    fake.on(
        "POST /v2/video/list/?fields=id",
        200,
        tt_ok(json!({"videos": [{"id": "7001"}, {"id": "7002"}], "has_more": false})),
    );
    fake.on(
        "POST /v2/video/query/?fields=id,like_count,comment_count,share_count,view_count",
        200,
        tt_ok(json!({"videos": [
            {"id": "7001", "view_count": 100, "like_count": 10, "comment_count": 2, "share_count": 1},
            {"id": "7002", "view_count": 50, "like_count": 5, "comment_count": 0, "share_count": 0},
        ]})),
    );
    let e = env(tt(&fake), tt_secrets(TT_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        [
            "Followers",
            "Following",
            "Total Likes",
            "Videos",
            "Views",
            "Recent Likes",
            "Recent Comments",
            "Recent Shares"
        ]
    );
    assert!(
        a.metrics
            .iter()
            .all(|m| m.aggregation == Aggregation::Latest)
    );
    assert_eq!(metric(&a.metrics, "Followers").total, Some(1200.0));
    assert_eq!(metric(&a.metrics, "Views").total, Some(150.0));
    assert_eq!(metric(&a.metrics, "Recent Likes").total, Some(15.0));
    assert!(fake.requests().iter().all(|r| !r.contains("access_token")));
}

#[tokio::test]
async fn tiktok_video_statistics_and_drafts() {
    let fake = Fake::start().await;
    fake.on(
        "POST /v2/video/query/",
        200,
        tt_ok(json!({"videos": [{"id": "7001", "view_count": 100, "like_count": 10, "comment_count": 2, "share_count": 1}]})),
    );
    let e = env(tt(&fake), tt_secrets(TT_GRANTED)).await;
    let post = e.published("7001").await;
    let a = e.post(&post.id).await;
    assert_eq!(labels(&a.metrics), ["Views", "Likes", "Comments", "Shares"]);
    assert_eq!(metric(&a.metrics, "Views").total, Some(100.0));

    // An inbox draft or a private post keeps its publish id: no statistics,
    // and TikTok is not asked.
    let draft = e.published("v_inbox_file~v2.123").await;
    let d = e.post(&draft.id).await;
    assert_eq!(d.status, AnalyticsStatus::NotAvailable);
    assert!(d.reason.unwrap().contains("no public post id"));
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn tiktok_without_the_statistics_scopes() {
    let fake = Fake::start().await;
    let e = env(tt(&fake), tt_secrets(&TT_GRANTED[..3])).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission);
    let reason = a.reason.unwrap();
    assert!(
        reason.contains("user.info.stats and video.list"),
        "{reason}"
    );
    assert!(fake.requests().is_empty());

    // TikTok's own refusal (scope_not_authorized), when nothing was recorded.
    let fake = Fake::start().await;
    fake.on(
        "/v2/user/info/",
        401,
        json!({"data": {}, "error": {"code": "scope_not_authorized", "message": "The user did not authorize the scope required for completing this request."}}),
    );
    let mut s = tt_secrets(&[]);
    s.as_object_mut().unwrap().remove("grantedScopes");
    let e = env(tt(&fake), s).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission, "{a:?}");
    assert!(!e.needs_reconnect().await);
}

#[tokio::test]
async fn tiktok_empty_rate_limited_and_expired() {
    let fake = Fake::start().await;
    fake.on("/v2/user/info/", 200, tt_ok(json!({"user": {}})));
    fake.on("/v2/video/list/", 200, tt_ok(json!({"videos": []})));
    let e = env(tt(&fake), tt_secrets(TT_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());
    assert_eq!(fake.count("/v2/video/query/"), 0);

    let fake = Fake::start().await;
    fake.on(
        "/v2/user/info/",
        429,
        json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
    );
    let e = env(tt(&fake), tt_secrets(TT_GRANTED)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);

    // access_token_invalid: renewed once with the refresh token, then read.
    let fake = Fake::start().await;
    fake.on_seq(
        "/v2/user/info/",
        vec![
            (
                401,
                json!({"error": {"code": "access_token_invalid", "message": "The access token is invalid or not found in the request."}}),
            ),
            (200, tt_ok(json!({"user": {"follower_count": 5}}))),
        ],
    );
    fake.on("/v2/video/list/", 200, tt_ok(json!({"videos": []})));
    fake.on(
        "/v2/oauth/token/",
        200,
        json!({"access_token": "tt-tok-2", "refresh_token": "tt-refresh-2", "expires_in": 86400,
               "refresh_expires_in": 31536000, "open_id": "open-1", "scope": TT_GRANTED.join(","),
               "token_type": "Bearer"}),
    );
    let e = env(tt(&fake), tt_secrets(TT_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?} {:?}", fake.requests());
    assert_eq!(metric(&a.metrics, "Followers").total, Some(5.0));
    assert_eq!(fake.count("/v2/oauth/token/"), 1);
}
