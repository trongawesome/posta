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
    fn analytics_unavailable(&self) -> Option<String> {
        self.inner.analytics_unavailable()
    }
    async fn granted_now(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Option<Vec<String>>, ProviderError> {
        self.inner.granted_now(ctx, secrets).await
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
    // Additions 0.14.
    let th = get("threads").analytics.unwrap();
    assert_eq!(th.days, [7, 30]);
    assert!(th.previous_period && th.posts);
    assert_eq!(th.permissions, ["threads_manage_insights"]);
    let opt = get("threads")
        .oauth
        .unwrap()
        .optional_scopes
        .into_iter()
        .find(|o| o.key == "analytics")
        .unwrap();
    assert_eq!(opt.scopes, ["threads_manage_insights"]);
    // The default sign-in does not ask for it.
    assert!(
        !reg.get("threads")
            .unwrap()
            .oauth()
            .unwrap()
            .scopes
            .contains(&"threads_manage_insights".to_string())
    );
    let x = get("x").analytics.unwrap();
    assert_eq!(x.days, [7, 30, 90]);
    assert!(!x.previous_period && x.posts);
    assert!(x.permissions.is_empty() && x.option.is_none());
    for id in ["bluesky", "mastodon"] {
        let a = get(id).analytics.unwrap_or_else(|| panic!("{id}"));
        assert_eq!(a.days, [7, 30], "{id}");
        assert!(!a.previous_period && a.posts, "{id}");
        assert!(a.permissions.is_empty() && a.option.is_none(), "{id}");
    }
    assert!(get("linkedin").analytics.is_none());
    assert!(
        reg.get("linkedin")
            .unwrap()
            .analytics_unavailable()
            .unwrap()
            .contains("Community Management API")
    );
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
async fn facebook_check_again_asks_facebook_for_the_permissions() {
    let fake = Fake::start().await;
    let mut secrets = fb_secrets(&FB_GRANTED[..3]);
    secrets["userAccessToken"] = json!("user-tok");
    let e = env(fb(&fake), secrets).await;
    // Still not granted: the answer stands, and Facebook was asked.
    fake.on(
        "/me/permissions",
        200,
        json!({"data": [{"permission": "pages_show_list", "status": "granted"},
                        {"permission": "read_insights", "status": "declined"}]}),
    );
    let a = e
        .posta
        .channel_analytics(&e.channel.id, 30, true)
        .await
        .unwrap();
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission);
    assert_eq!(fake.requests().len(), 1);

    // Granted since (another sign-in to the same app): statistics are read,
    // and the new list is kept.
    let fake = Fake::start().await;
    let mut secrets = fb_secrets(&FB_GRANTED[..3]);
    secrets["userAccessToken"] = json!("user-tok");
    let e = env(fb(&fake), secrets).await;
    fake.on(
        "/me/permissions",
        200,
        json!({"data": FB_GRANTED.iter().map(|p| json!({"permission": p, "status": "granted"})).collect::<Vec<_>>()}),
    );
    fake.on("/insights", 200, json!({"data": []}));
    let a = e
        .posta
        .channel_analytics(&e.channel.id, 7, true)
        .await
        .unwrap();
    assert_eq!(a.status, AnalyticsStatus::Ok, "{:?}", a.reason);
    // Kept: an ordinary read no longer asks for the permissions.
    let before = fake.requests().len();
    assert_eq!(e.channel(30).await.status, AnalyticsStatus::Ok);
    assert!(
        !fake.requests()[before..]
            .iter()
            .any(|r| r.contains("/me/permissions"))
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

/// Meta's "Object with ID ... does not exist, cannot be loaded due to
/// missing permissions" (code 100, subcode 33) names permissions without one
/// missing: the account (or post) is out of the sign-in's reach.
#[tokio::test]
async fn instagram_facebook_unreachable_account_is_not_a_permission() {
    let gone = json!({"error": {"code": 100, "error_subcode": 33, "type": "GraphMethodException",
        "message": "Unsupported get request. Object with ID '17841401281463454' does not exist, cannot be loaded due to missing permissions, or does not support this operation. Please read the Graph API documentation at https://developers.facebook.com/docs/graph-api"}});
    let fake = Fake::start().await;
    fake.on("/insights", 400, gone.clone());
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsReconnect);
    assert!(a.permission.is_none());
    let reason = a.reason.unwrap();
    assert!(reason.contains("can't reach this account"), "{reason}");
    assert!(reason.contains("Object with ID"), "{reason}");
    // A statistics read doesn't mark the channel; posting finds out itself.
    assert!(!e.needs_reconnect().await);

    let fake = Fake::start().await;
    let e = env(igf(&fake), igf_secrets(IGF_GRANTED)).await;
    let post = e.published("media1").await;
    fake.on("/media1", 400, gone);
    let p = e.post(&post.id).await;
    assert_eq!(p.status, AnalyticsStatus::NotAvailable);
    assert!(p.reason.unwrap().contains("can't find this post"));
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

// ------------------------------------------------------------------- X
//
// Additions 0.14. Requests and labels from Postiz `x.provider.ts`
// (`loadAllTweets`, `analytics`, `postAnalytics`, 1515-1740).

fn x(fake: &Fake) -> Arc<dyn Provider> {
    Arc::new(posta_core::providers::x::X::new(
        http(),
        &fake.uri(),
        &fake.uri(),
    ))
}

fn x_secrets() -> Value {
    json!({
        "accessToken": "x-tok", "refreshToken": "x-refresh",
        "app": {"client_id": "xc"}, "userId": "42", "username": "maya",
    })
}

fn tweet(id: &str, imp: u64, likes: u64) -> Value {
    json!({"id": id, "text": "hi", "public_metrics": {
        "impression_count": imp, "like_count": likes, "retweet_count": 1,
        "reply_count": 2, "quote_count": 0, "bookmark_count": 1}})
}

#[tokio::test]
async fn x_period_totals_over_every_page() {
    let fake = Fake::start().await;
    // The second page is asked for with the first page's token.
    fake.on(
        "pagination_token=p2",
        200,
        json!({"data": [tweet("3", 50, 5), tweet("2", 999, 999)], "meta": {"result_count": 2}}),
    );
    fake.on(
        "GET /2/users/42/tweets?",
        200,
        json!({"data": [tweet("1", 100, 10), tweet("2", 200, 20)], "meta": {"result_count": 2, "next_token": "p2"}}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let a = e.channel(30).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert!(!a.compares_previous);
    assert_eq!(
        labels(&a.metrics),
        [
            "Impressions",
            "Likes",
            "Reposts",
            "Replies",
            "Quotes",
            "Bookmarks"
        ]
    );
    // Post 2 is counted once.
    assert_eq!(metric(&a.metrics, "Impressions").total, Some(350.0));
    assert_eq!(metric(&a.metrics, "Likes").total, Some(35.0));
    assert_eq!(metric(&a.metrics, "Replies").total, Some(6.0));
    assert!(
        a.metrics
            .iter()
            .all(|m| m.aggregation == Aggregation::Sum && m.data.len() == 1)
    );
    let first = &fake.requests()[0];
    assert!(first.contains("tweet.fields=public_metrics"), "{first}");
    assert!(first.contains("exclude=replies,retweets"), "{first}");
    assert!(first.contains("max_results=100"), "{first}");
    assert!(first.contains("start_time=2026-05-02T12:00:00Z"), "{first}");
    assert!(!first.contains("end_time"), "{first}");
    assert_eq!(fake.count("/2/users/42/tweets"), 2);
    // 90 days is offered (Postiz analyticsDays); 14 is not.
    assert_eq!(e.channel(90).await.status, AnalyticsStatus::Ok);
    assert!(
        e.posta
            .channel_analytics(&e.channel.id, 14, false)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn x_post_statistics() {
    let fake = Fake::start().await;
    fake.on(
        "GET /2/tweets/1900?tweet.fields=public_metrics,created_at",
        200,
        json!({"data": tweet("1900", 1234, 56)}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let post = e.published("1900").await;
    let a = e.post(&post.id).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        [
            "Impressions",
            "Likes",
            "Reposts",
            "Replies",
            "Quotes",
            "Bookmarks"
        ]
    );
    assert_eq!(metric(&a.metrics, "Impressions").total, Some(1234.0));
    assert!(fake.requests().iter().all(|r| !r.contains("access_token")));
}

#[tokio::test]
async fn x_without_read_access_or_reads_used_up() {
    // X has no statistics permission to ask for: the refusal is the
    // developer app's access level.
    let fake = Fake::start().await;
    fake.on(
        "/2/users/42/tweets",
        403,
        json!({"title": "Client Forbidden", "detail": "This request must be made using an approved developer account that is enrolled in the requested endpoint.", "reason": "client-not-enrolled", "type": "https://api.twitter.com/2/problems/client-forbidden"}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NotAvailable, "{a:?}");
    let reason = a.reason.unwrap();
    assert!(
        reason.contains("X API access that includes reads"),
        "{reason}"
    );
    assert!(a.permission.is_none());
    assert!(!e.needs_reconnect().await);

    let fake = Fake::start().await;
    fake.on(
        "/2/tweets/",
        429,
        json!({"title": "UsageCapExceeded", "detail": "Usage cap exceeded: Monthly product cap", "type": "https://api.twitter.com/2/problems/usage-capped"}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let post = e.published("1900").await;
    let p = e.post(&post.id).await;
    assert_eq!(p.status, AnalyticsStatus::TryLater, "{p:?}");
    assert!(p.reason.unwrap().contains("used up its reads"));
}

#[tokio::test]
async fn x_empty_rate_limited_and_expired() {
    let fake = Fake::start().await;
    fake.on(
        "/2/users/42/tweets",
        200,
        json!({"meta": {"result_count": 0}}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());

    let fake = Fake::start().await;
    fake.on(
        "/2/users/42/tweets",
        429,
        json!({"title": "Too Many Requests", "detail": "Too Many Requests", "type": "about:blank", "status": 429}),
    );
    let e = env(x(&fake), x_secrets()).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);

    // An expired token is renewed once with the refresh token, then read.
    let fake = Fake::start().await;
    fake.on_seq(
        "/2/users/42/tweets",
        vec![
            (
                401,
                json!({"title": "Unauthorized", "type": "about:blank", "status": 401, "detail": "Unauthorized"}),
            ),
            (
                200,
                json!({"data": [tweet("1", 7, 1)], "meta": {"result_count": 1}}),
            ),
        ],
    );
    fake.on(
        "/2/oauth2/token",
        200,
        json!({"access_token": "x-tok-2", "refresh_token": "x-refresh-2", "expires_in": 7200, "token_type": "bearer"}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?} {:?}", fake.requests());
    assert_eq!(metric(&a.metrics, "Impressions").total, Some(7.0));
    assert_eq!(fake.count("/2/oauth2/token"), 1);

    // Refused again after the renewal: reconnect.
    let fake = Fake::start().await;
    fake.on(
        "/2/users/42/tweets",
        401,
        json!({"title": "Unauthorized", "status": 401}),
    );
    fake.on(
        "/2/oauth2/token",
        400,
        json!({"error": "invalid_grant", "error_description": "Value passed for the token was invalid."}),
    );
    let e = env(x(&fake), x_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsReconnect, "{a:?}");
    assert!(e.needs_reconnect().await);
}

// -------------------------------------------------------------- LinkedIn

#[tokio::test]
async fn linkedin_says_why_there_are_no_statistics() {
    let fake = Fake::start().await;
    let li =
        posta_core::providers::linkedin::Linkedin::new(http()).with_urls(&fake.uri(), &fake.uri());
    let e = env(
        Arc::new(li),
        json!({"accessToken": "li-tok", "personId": "p1", "app": {"client_id": "a", "client_secret": "b"}}),
    )
    .await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NotAvailable);
    let reason = a.reason.unwrap();
    assert!(reason.contains("Community Management API"), "{reason}");
    assert!(!reason.contains("planned"), "{reason}");
    let post = e.published("urn:li:share:1").await;
    let p = e.post(&post.id).await;
    assert_eq!(p.status, AnalyticsStatus::NotAvailable);
    assert!(p.reason.unwrap().contains("Community Management API"));
    assert!(fake.requests().is_empty());
}

// --------------------------------------------------------------- Threads
//
// Postiz `threads.provider.ts` `analytics` (779-810) and `postAnalytics`
// (882-945).

fn th(fake: &Fake) -> Arc<dyn Provider> {
    Arc::new(posta_core::providers::threads::Threads::new(http()).with_base(&fake.uri()))
}

fn th_secrets() -> Value {
    json!({"accessToken": "th-tok", "userId": "777", "username": "maya",
           "app": {"client_id": "a", "client_secret": "b"}})
}

fn th_insights(scale: f64) -> Value {
    json!({"data": [
        {"name": "views", "period": "day", "values": [
            {"value": (10.0 * scale) as u64, "end_time": "2026-05-30T07:00:00+0000"},
            {"value": (20.0 * scale) as u64, "end_time": "2026-05-31T07:00:00+0000"},
        ]},
        {"name": "likes", "period": "day", "total_value": {"value": (5.0 * scale) as u64}},
        {"name": "replies", "period": "day", "total_value": {"value": 2}},
        {"name": "reposts", "period": "day", "total_value": {"value": 1}},
        {"name": "quotes", "period": "day", "total_value": {"value": 0}},
    ]})
}

#[tokio::test]
async fn threads_profile_insights_with_the_previous_period() {
    let fake = Fake::start().await;
    // The earlier window (offset 7) ends 8 days back, as in Postiz.
    let prev_until = ts(2026, 5, 24, 23, 59, 59);
    fake.on(&format!("until={prev_until}"), 200, th_insights(0.5));
    fake.on("GET /v1.0/777/threads_insights?", 200, th_insights(1.0));
    let e = env(th(&fake), th_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert!(a.compares_previous);
    assert_eq!(
        labels(&a.metrics),
        ["Views", "Likes", "Replies", "Reposts", "Quotes"]
    );
    let views = metric(&a.metrics, "Views");
    assert_eq!(views.data.len(), 2);
    assert_eq!(views.data[0].date, "2026-05-30");
    assert_eq!(views.total, Some(30.0));
    assert_eq!(views.previous.as_ref().unwrap().total, 15.0);
    let likes = metric(&a.metrics, "Likes");
    assert_eq!(likes.data[0].date, "2026-06-01");
    assert_eq!(likes.total, Some(5.0));
    assert_eq!(likes.previous.as_ref().unwrap().total, 2.0);
    let first = &fake.requests()[0];
    assert!(
        first.contains("metric=views,likes,replies,reposts,quotes"),
        "{first}"
    );
    assert!(first.contains("period=day"), "{first}");
    assert!(
        first.contains(&format!("since={}", ts(2026, 5, 25, 12, 0, 0))),
        "{first}"
    );
    assert!(
        first.contains(&format!("until={}", ts(2026, 6, 1, 23, 59, 59))),
        "{first}"
    );
    assert!(first.contains("access_token=th-tok"), "{first}");
}

#[tokio::test]
async fn threads_post_insights() {
    let fake = Fake::start().await;
    fake.on(
        "GET /v1.0/18000/insights?metric=views,likes,replies,reposts,quotes",
        200,
        json!({"data": [
            {"name": "views", "period": "lifetime", "values": [{"value": 321}]},
            {"name": "likes", "period": "lifetime", "values": [{"value": 12}]},
            {"name": "replies", "period": "lifetime", "total_value": {"value": 3}},
            {"name": "reposts", "period": "lifetime", "values": [{"value": 1}]},
            {"name": "quotes", "period": "lifetime", "values": [{"value": 0}]},
        ]}),
    );
    let e = env(th(&fake), th_secrets()).await;
    let post = e.published("18000").await;
    let a = e.post(&post.id).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        ["Views", "Likes", "Replies", "Reposts", "Quotes"]
    );
    assert_eq!(metric(&a.metrics, "Views").total, Some(321.0));
    assert_eq!(metric(&a.metrics, "Replies").total, Some(3.0));
}

#[tokio::test]
async fn threads_without_threads_manage_insights() {
    let fake = Fake::start().await;
    fake.on(
        "/threads_insights",
        403,
        meta_error(
            10,
            "(#10) Application does not have permission for this action",
        ),
    );
    let e = env(th(&fake), th_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission, "{a:?}");
    let reason = a.reason.unwrap();
    assert!(reason.contains("threads_manage_insights"), "{reason}");
    assert!(
        reason.contains("Also read statistics (Analytics)"),
        "{reason}"
    );
    let hint = a.permission.unwrap();
    assert_eq!(hint.option, "analytics");
    assert_eq!(hint.permissions, ["threads_manage_insights"]);
    assert!(!e.needs_reconnect().await);
}

#[tokio::test]
async fn threads_empty_rate_limited_and_expired() {
    let fake = Fake::start().await;
    fake.on("/threads_insights", 200, json!({"data": []}));
    let e = env(th(&fake), th_secrets()).await;
    let a = e.channel(30).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());
    // Nothing to compare: the earlier window is not asked for.
    assert_eq!(fake.requests().len(), 1);

    let fake = Fake::start().await;
    fake.on(
        "/threads_insights",
        400,
        meta_error(4, "Application request limit reached"),
    );
    let e = env(th(&fake), th_secrets()).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);

    // An expired token is renewed once (th_refresh_token), then read.
    let fake = Fake::start().await;
    fake.on_seq(
        "/threads_insights",
        vec![
            (
                400,
                meta_error(190, "Error validating access token: Session has expired"),
            ),
            (200, th_insights(1.0)),
        ],
    );
    fake.on(
        "/refresh_access_token",
        200,
        json!({"access_token": "th-tok-2", "token_type": "bearer", "expires_in": 5_184_000}),
    );
    let e = env(th(&fake), th_secrets()).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?} {:?}", fake.requests());
    assert_eq!(fake.count("/refresh_access_token"), 1);
    assert!(
        fake.requests()
            .iter()
            .any(|r| r.contains("threads_insights") && r.contains("access_token=th-tok-2"))
    );

    // Renewal refused: reconnect.
    let fake = Fake::start().await;
    fake.on(
        "/threads_insights",
        400,
        meta_error(190, "Error validating access token: Session has expired"),
    );
    fake.on(
        "/refresh_access_token",
        400,
        meta_error(190, "Error validating access token"),
    );
    let e = env(th(&fake), th_secrets()).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::NeedsReconnect);
    assert!(e.needs_reconnect().await);
}

// --------------------------------------------------------------- Bluesky
//
// Postiz `bluesky.provider.ts` `postAnalytics` (853-930), from the public
// AppView; the profile counts from `app.bsky.actor.getProfile`.

const DID: &str = "did:plc:abc123";

fn bsky(fake: &Fake) -> Arc<dyn Provider> {
    Arc::new(posta_core::providers::bluesky::Bluesky::new(http()).with_appview(&fake.uri()))
}

fn bsky_secrets(fake: &Fake) -> Value {
    json!({"service": fake.uri(), "identifier": "maya.bsky.social", "password": "app-pass", "did": DID})
}

#[tokio::test]
async fn bluesky_profile_counts_without_signing_in() {
    let fake = Fake::start().await;
    fake.on(
        "GET /xrpc/app.bsky.actor.getProfile?actor=did:plc:abc123",
        200,
        json!({"did": DID, "handle": "maya.bsky.social", "followersCount": 1520, "followsCount": 310, "postsCount": 842}),
    );
    let e = env(bsky(&fake), bsky_secrets(&fake)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(labels(&a.metrics), ["Followers", "Following", "Posts"]);
    assert!(
        a.metrics
            .iter()
            .all(|m| m.aggregation == Aggregation::Latest)
    );
    assert_eq!(metric(&a.metrics, "Followers").total, Some(1520.0));
    // No sign-in, no token: the public AppView needs none.
    assert_eq!(fake.count("createSession"), 0);
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn bluesky_post_counts() {
    let fake = Fake::start().await;
    let uri = "at://did:plc:abc123/app.bsky.feed.post/3kxyz";
    fake.on(
        &format!("GET /xrpc/app.bsky.feed.getPosts?uris={uri}"),
        200,
        json!({"posts": [{"uri": uri, "cid": "c", "likeCount": 40, "repostCount": 4, "replyCount": 3, "quoteCount": 1, "bookmarkCount": 2}]}),
    );
    let e = env(bsky(&fake), bsky_secrets(&fake)).await;
    let post = e.published(uri).await;
    let a = e.post(&post.id).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(
        labels(&a.metrics),
        ["Likes", "Reposts", "Replies", "Quotes", "Bookmarks"]
    );
    assert_eq!(metric(&a.metrics, "Likes").total, Some(40.0));
    assert_eq!(fake.count("createSession"), 0);
}

#[tokio::test]
async fn bluesky_needs_no_permission_and_handles_empty_limits_and_gone_accounts() {
    // No permission exists to ask for: the answer never names one.
    let fake = Fake::start().await;
    fake.on("getPosts", 200, json!({"posts": []}));
    fake.on(
        "getProfile",
        200,
        json!({"did": DID, "handle": "maya.bsky.social"}),
    );
    let e = env(bsky(&fake), bsky_secrets(&fake)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty() && a.permission.is_none());
    let post = e
        .published("at://did:plc:abc123/app.bsky.feed.post/gone")
        .await;
    let p = e.post(&post.id).await;
    assert_eq!(p.status, AnalyticsStatus::Ok);
    assert!(p.metrics.is_empty());

    let fake = Fake::start().await;
    fake.on(
        "getProfile",
        429,
        json!({"error": "RateLimitExceeded", "message": "Rate Limit Exceeded"}),
    );
    let e = env(bsky(&fake), bsky_secrets(&fake)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);

    // There is no sign-in to expire; a deactivated account, or a channel
    // stored without its DID, needs reconnecting.
    let fake = Fake::start().await;
    fake.on(
        "getProfile",
        400,
        json!({"error": "AccountDeactivated", "message": "Account is deactivated"}),
    );
    let e = env(bsky(&fake), bsky_secrets(&fake)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::NeedsReconnect);
    assert!(e.needs_reconnect().await);

    let fake = Fake::start().await;
    let mut s = bsky_secrets(&fake);
    s.as_object_mut().unwrap().remove("did");
    let e = env(bsky(&fake), s).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::NeedsReconnect);
    assert!(fake.requests().is_empty());
}

// -------------------------------------------------------------- Mastodon
//
// Postiz `mastodon.provider.ts` `dynamicPostAnalytics` (622-683); the
// account counts from `verify_credentials`.

fn masto() -> Arc<dyn Provider> {
    Arc::new(posta_core::providers::mastodon::Mastodon::new(http()))
}

fn masto_secrets(fake: &Fake) -> Value {
    json!({"instanceUrl": fake.uri(), "accessToken": "m-tok"})
}

#[tokio::test]
async fn mastodon_account_and_post_counts() {
    let fake = Fake::start().await;
    fake.on(
        "GET /api/v1/accounts/verify_credentials",
        200,
        json!({"id": "1", "username": "maya", "followers_count": 480, "following_count": 120, "statuses_count": 960}),
    );
    fake.on(
        "GET /api/v1/statuses/1100",
        200,
        json!({"id": "1100", "favourites_count": 22, "reblogs_count": 6, "replies_count": 3, "quotes_count": 1}),
    );
    let e = env(masto(), masto_secrets(&fake)).await;
    let a = e.channel(30).await;
    assert_eq!(a.status, AnalyticsStatus::Ok, "{a:?}");
    assert_eq!(labels(&a.metrics), ["Followers", "Following", "Posts"]);
    assert!(
        a.metrics
            .iter()
            .all(|m| m.aggregation == Aggregation::Latest)
    );
    assert_eq!(metric(&a.metrics, "Posts").total, Some(960.0));

    let post = e.published("1100").await;
    let p = e.post(&post.id).await;
    assert_eq!(p.status, AnalyticsStatus::Ok, "{p:?}");
    assert_eq!(
        labels(&p.metrics),
        ["Favorites", "Boosts", "Replies", "Quotes"]
    );
    assert_eq!(metric(&p.metrics, "Favorites").total, Some(22.0));
}

#[tokio::test]
async fn mastodon_token_without_read_access() {
    let fake = Fake::start().await;
    fake.on(
        "/api/v1/accounts/verify_credentials",
        403,
        json!({"error": "This action is outside the authorized scopes"}),
    );
    let e = env(masto(), masto_secrets(&fake)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsPermission, "{a:?}");
    let reason = a.reason.unwrap();
    assert!(reason.contains("access token"), "{reason}");
    assert!(reason.contains("outside the authorized scopes"), "{reason}");
    assert!(!reason.contains("Add it"), "{reason}");
    assert!(a.permission.is_none());
    assert!(!e.needs_reconnect().await);
}

#[tokio::test]
async fn mastodon_empty_rate_limited_and_revoked() {
    let fake = Fake::start().await;
    fake.on(
        "/api/v1/accounts/verify_credentials",
        200,
        json!({"id": "1"}),
    );
    let e = env(masto(), masto_secrets(&fake)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::Ok);
    assert!(a.metrics.is_empty());

    let fake = Fake::start().await;
    fake.on(
        "/api/v1/accounts/verify_credentials",
        429,
        json!({"error": "Too many requests"}),
    );
    let e = env(masto(), masto_secrets(&fake)).await;
    assert_eq!(e.channel(7).await.status, AnalyticsStatus::TryLater);
    assert_eq!(fake.requests().len(), 1);

    // A pasted token can't be renewed: a refused one means reconnecting.
    let fake = Fake::start().await;
    fake.on(
        "/api/v1/accounts/verify_credentials",
        401,
        json!({"error": "The access token is invalid"}),
    );
    let e = env(masto(), masto_secrets(&fake)).await;
    let a = e.channel(7).await;
    assert_eq!(a.status, AnalyticsStatus::NeedsReconnect, "{a:?}");
    assert!(e.needs_reconnect().await);
}
