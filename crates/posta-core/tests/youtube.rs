//! The `youtube` provider against a fake YouTube on a local wiremock server
//! (never Google), driven through `Posta` on simulated time.
//!
//! Expected requests come from Google's documentation (read 2026-12-22, see
//! docs/superpowers/specs/2026-12-22-youtube-design.md) and from Postiz's
//! `youtube.provider.ts`.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as D, Utc};
use common::platform::{png, query_of, redirect};
use common::t0;
use posta_core::providers::http::HttpClient;
use posta_core::providers::youtube::{Youtube, tags_len, tags_of};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.force-ssl";
const CHANNEL: &str = "UC123";

// ---------------------------------------------------------- the fake YouTube

#[derive(Default)]
struct St {
    access: String,
    generation: u32,
    /// The refresh token no longer works.
    revoked: bool,
    no_channel: bool,
    /// The API is not turned on in the Google project.
    api_off: bool,
}

struct Fake {
    server: MockServer,
    st: Arc<Mutex<St>>,
}

fn header(r: &Request, k: &str) -> String {
    let v = r.headers.get(k).and_then(|v| v.to_str().ok());
    v.unwrap_or_default().to_string()
}

fn google_error(status: u16, reason: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"error": {
        "code": status,
        "message": format!("The request failed: {reason}"),
        "errors": [{"domain": "youtube", "reason": reason, "message": reason}],
    }}))
}

/// `None` when the request carries the current access token.
fn refused(st: &St, r: &Request) -> Option<ResponseTemplate> {
    (header(r, "authorization") != format!("Bearer {}", st.access))
        .then(|| google_error(401, "authError"))
}

impl Fake {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let st = Arc::new(Mutex::new(St::default()));

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(move |r: &Request| {
                let f: HashMap<String, String> =
                    form_urlencoded::parse(&r.body).into_owned().collect();
                let mut s = s.lock().unwrap();
                let refresh = f["grant_type"] == "refresh_token";
                let good = if refresh {
                    !s.revoked && f["refresh_token"] == "refresh-1"
                } else {
                    f["code"] == "good-code" && !f["code_verifier"].is_empty()
                };
                if !good {
                    return ResponseTemplate::new(400).set_body_json(json!({
                        "error": "invalid_grant",
                        "error_description": "Token has been expired or revoked."
                    }));
                }
                s.generation += 1;
                s.access = format!("access-{}", s.generation);
                let mut v = json!({
                    "access_token": s.access, "expires_in": 3599,
                    "scope": SCOPE, "token_type": "Bearer"
                });
                // Google gives a refresh token at sign-in only.
                if !refresh {
                    v["refresh_token"] = json!("refresh-1");
                }
                ResponseTemplate::new(200).set_body_json(v)
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/youtube/v3/channels"))
            .respond_with(move |r: &Request| {
                let s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if s.api_off {
                    return google_error(403, "accessNotConfigured");
                }
                // Google leaves `items` out when there is none.
                if s.no_channel {
                    return ResponseTemplate::new(200)
                        .set_body_json(json!({"pageInfo": {"totalResults": 0}}));
                }
                ResponseTemplate::new(200).set_body_json(json!({"items": [{
                    "id": CHANNEL,
                    "snippet": {
                        "title": "Ada makes things", "customUrl": "@ada",
                        "thumbnails": {
                            "default": {"url": "https://yt.example/small.jpg"},
                            "medium": {"url": "https://yt.example/medium.jpg"}
                        }
                    }
                }]}))
            })
            .mount(&server)
            .await;
        Self { server, st }
    }

    fn provider(&self) -> Youtube {
        let uri = self.server.uri();
        Youtube::new(HttpClient::new(Arc::new(RecordingSleeper::new())))
            .api(&uri)
            .upload(&format!("{uri}/upload"))
            .oauth(&format!("{uri}/auth"), &format!("{uri}/token"))
    }

    async fn requests(&self, verb: &str, p: &str) -> Vec<Request> {
        let all = self.server.received_requests().await.unwrap();
        all.into_iter()
            .filter(|r| r.method.as_str() == verb && r.url.path() == p)
            .collect()
    }
}

// ------------------------------------------------------------------ the app

struct T {
    posta: Posta,
    fake: Fake,
    clock: MockClock,
    dir: tempfile::TempDir,
}

fn open(dir: &Path, clock: &MockClock, p: Youtube) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(p));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

fn settings() -> Value {
    json!({"title": "How I plan a week", "privacy": "public", "madeForKids": "no"})
}

fn with(changes: Value) -> Value {
    let mut s = settings();
    for (k, v) in changes.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

/// A file that is recognised as an MP4, `size` bytes long, no two pieces alike.
fn mp4(dir: &Path, name: &str, size: usize) -> PathBuf {
    let mut b = vec![0, 0, 0, 24];
    b.extend(b"ftypisom\0\0\x02\0isomiso2");
    b.extend((b.len()..size).map(|i| (i % 251) as u8 ^ (i >> 16) as u8));
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

impl T {
    async fn new() -> Self {
        let fake = Fake::start().await;
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(t0());
        let posta = open(dir.path(), &clock, fake.provider());
        Self {
            posta,
            fake,
            clock,
            dir,
        }
    }

    /// Signs in as a person would; the query of Google's page, and the result.
    async fn try_connect(&self) -> (HashMap<String, String>, Result<ConnectOutcome>) {
        let mut f = Fields::new();
        f.insert("client_id".into(), json!("cid"));
        f.insert("client_secret".into(), json!("cs"));
        let start = self.posta.begin_connect("youtube", f).await.unwrap();
        let p = self.posta.clone();
        let sid = start.session_id.clone();
        let waiting = tokio::spawn(async move { p.finish_connect(&sid).await });
        let q = query_of(&start.auth_url);
        redirect(&q, &[("code", "good-code"), ("state", &q["state"])]).await;
        (q, waiting.await.unwrap())
    }

    async fn connect(&self) -> Channel {
        match self.try_connect().await.1.unwrap() {
            ConnectOutcome::Connected { channel, .. } => channel,
            other => panic!("{other:?}"),
        }
    }

    fn secrets(&self, channel: &str) -> serde_json::Map<String, Value> {
        let b = std::fs::read(self.dir.path().join("secrets.json")).unwrap();
        let all: HashMap<String, serde_json::Map<String, Value>> =
            serde_json::from_slice(&b).unwrap();
        all[channel].clone()
    }

    async fn media(&self, p: PathBuf) -> String {
        self.posta.import_media(p).await.unwrap().id
    }

    async fn video(&self, size: usize) -> String {
        self.media(mp4(self.dir.path(), &format!("v{size}.mp4"), size))
            .await
    }

    fn new_post(&self, ch: &str, media: Vec<String>, settings: Value) -> NewPost {
        NewPost {
            channel_ids: vec![ch.into()],
            content: "What I do on Sundays".into(),
            media,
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
        }
    }

    async fn schedule(
        &self,
        ch: &str,
        media: &str,
        settings: Value,
        at: DateTime<Utc>,
    ) -> Result<Post> {
        let mut n = self.new_post(ch, vec![media.into()], settings);
        n.mode = PostMode::Schedule;
        n.publish_at = Some(at);
        Ok(self.posta.create_post(n).await?.remove(0))
    }

    /// One value of the database, as text; empty for null.
    fn cell(&self, sql: &str) -> String {
        let c = posta_core::db::open(&self.dir.path().join("posta.db")).unwrap();
        let v = c.query_row(sql, [], |r| r.get::<_, Option<String>>(0));
        v.unwrap().unwrap_or_default()
    }

    async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }
}

// --------------------------------------------------------------- the sign-in

#[tokio::test]
async fn sign_in_asks_for_one_scope_offline_with_pkce() {
    let t = T::new().await;
    let (q, r) = t.try_connect().await;
    let ConnectOutcome::Connected { channel, .. } = r.unwrap() else {
        panic!("one channel is connected at once");
    };
    assert_eq!(q["scope"], SCOPE);
    assert_eq!(q["access_type"], "offline");
    assert_eq!(q["prompt"], "consent");
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(q["redirect_uri"].starts_with("http://127.0.0.1:"), "{q:?}");
    assert_eq!(channel.name, "Ada makes things");
    assert_eq!(t.cell("SELECT external_id FROM channels"), CHANNEL);
    assert_eq!(channel.username.as_deref(), Some("@ada"));
    let asked = &t.fake.requests("GET", "/youtube/v3/channels").await[0];
    let q: HashMap<_, _> = asked.url.query_pairs().into_owned().collect();
    assert_eq!((&*q["part"], &*q["mine"]), ("snippet", "true"));
}

#[tokio::test]
async fn sign_in_without_a_channel_says_to_create_one() {
    let t = T::new().await;
    t.fake.st.lock().unwrap().no_channel = true;
    let e = t.try_connect().await.1.unwrap_err().to_string();
    assert!(e.contains("Create a channel"), "{e}");
    assert!(t.posta.channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn api_turned_off_says_where_to_turn_it_on() {
    let t = T::new().await;
    t.fake.st.lock().unwrap().api_off = true;
    let e = t.try_connect().await.1.unwrap_err().to_string();
    assert!(e.contains("YouTube Data API v3 is turned off"), "{e}");
}

#[tokio::test]
async fn refresh_keeps_the_refresh_token() {
    let t = T::new().await;
    let ch = t.connect().await;
    assert_eq!(t.secrets(&ch.id)["accessToken"], "access-1");
    t.clock.advance(D::hours(2));
    let v = t.video(1000).await;
    let p = t.new_post(&ch.id, vec![v], settings());
    t.posta.create_post(p).await.unwrap();
    t.posta.tick().await.unwrap();
    let s = t.secrets(&ch.id);
    assert_eq!(s["accessToken"], "access-2");
    assert_eq!(s["refreshToken"], "refresh-1");
}

#[tokio::test]
async fn revoked_sign_in_mentions_testing() {
    let t = T::new().await;
    let ch = t.connect().await;
    t.fake.st.lock().unwrap().revoked = true;
    t.clock.advance(D::days(8));
    let v = t.video(1000).await;
    let p = t.new_post(&ch.id, vec![v], settings());
    let p = t.posta.create_post(p).await.unwrap().remove(0);
    t.posta.tick().await.unwrap();
    let p = t.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Failed);
    let e = p.error.unwrap();
    assert!(e.contains("\"Testing\""), "{e}");
    assert!(t.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

// -------------------------------------------------------------- the settings

#[tokio::test]
async fn settings_are_checked() {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    let v2 = t.video(2000).await;
    let pic = t.media(png(t.dir.path())).await;
    let one = || vec![v.clone()];
    let tag = "a".repeat(501);
    let long = "t".repeat(101);
    let cases: Vec<(&str, Vec<String>, Value, &str)> = vec![
        ("no title", one(), with(json!({"title": ""})), "Title"),
        ("long title", one(), with(json!({"title": long})), "100"),
        (
            "< in title",
            one(),
            with(json!({"title": "a < b"})),
            "title",
        ),
        ("no kids", one(), with(json!({"madeForKids": null})), "kids"),
        ("tags", one(), with(json!({"tags": tag})), "500"),
        ("two videos", vec![v.clone(), v2], settings(), "one MP4"),
        ("a picture", vec![pic], settings(), "one MP4"),
        ("nothing", vec![], settings(), "one MP4"),
    ];
    for (what, media, settings, says) in cases {
        let e = t.posta.create_post(t.new_post(&ch.id, media, settings));
        let e = e.await.expect_err(what).to_string();
        assert!(e.contains(says), "{what}: {e}");
    }
    let mut n = t.new_post(&ch.id, one(), settings());
    n.content = "1 > 0".into();
    let e = t.posta.create_post(n).await.unwrap_err().to_string();
    assert!(e.contains("description"), "{e}");
    let mut n = t.new_post(&ch.id, one(), settings());
    n.content = "d".repeat(5001);
    let e = t.posta.create_post(n).await.unwrap_err().to_string();
    assert!(e.contains("5000"), "{e}");
}

#[test]
fn tags_len_counts_like_google() {
    let tags = |s: &str| tags_of(&json!({ "tags": s }));
    assert_eq!(tags(" a b, cd ,, "), ["a b", "cd"]);
    // "a b" is 3, and 2 more for its space; 1 between tags; "cd" is 2.
    assert_eq!(tags_len(&tags("a b,cd")), 3 + 2 + 1 + 2);
    assert_eq!(tags_len(&tags("")), 0);
}

#[tokio::test]
async fn empty_text_is_allowed() {
    let t = T::new().await;
    let ch = t.connect().await;
    let mut n = t.new_post(&ch.id, vec![t.video(1000).await], settings());
    n.content = String::new();
    t.posta.create_post(n).await.unwrap();
}

#[tokio::test]
async fn who_sends_it() {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    let public = settings();
    let unlisted = with(json!({"privacy": "unlisted"}));
    let private = with(json!({"privacy": "private"}));
    use SendFrom::{Platform, ThisComputer};
    for (s, ahead, from) in [
        (&public, D::minutes(15), Platform),
        (&public, D::minutes(14), ThisComputer),
        (&unlisted, D::days(1), ThisComputer),
        (&private, D::days(1), ThisComputer),
        (&public, D::days(366), Platform),
    ] {
        let p = t.schedule(&ch.id, &v, s.clone(), t0() + ahead).await;
        let p = p.unwrap();
        assert_eq!(p.send_from, from, "{s} {ahead}");
        let q = format!("SELECT handoff_at FROM posts WHERE id = '{}'", p.id);
        let later = t.cell(&q).parse::<DateTime<Utc>>().is_ok_and(|h| h > t0());
        assert_eq!(later, ahead == D::days(366), "{s} {ahead}");
    }
}

#[tokio::test]
async fn repeating_post_is_refused() {
    let t = T::new().await;
    let ch = t.connect().await;
    let mut n = t.new_post(&ch.id, vec![t.video(1000).await], settings());
    n.mode = PostMode::Schedule;
    n.publish_at = Some(t0() + D::days(1));
    let rule: Repeat = serde_json::from_value(json!({"kind": "days", "every": 7})).unwrap();
    let e = t.posta.create_series(n, rule, vec![]).await.unwrap_err();
    assert!(e.to_string().contains("YouTube"), "{e}");
    assert!(e.to_string().contains("repeat"), "{e}");
    let info = t
        .posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == "youtube");
    assert!(!info.unwrap().repeats);
}
