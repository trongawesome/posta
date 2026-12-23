//! The `youtube` provider against a fake YouTube on a local wiremock server
//! (never Google), driven through `Posta` on simulated time.
//!
//! Expected requests come from Google's documentation (read 2026-12-22, see
//! docs/superpowers/specs/2026-12-22-youtube-design.md) and from Postiz's
//! `youtube.provider.ts`.

mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as D, Utc};
use common::platform::{png, query_of, redirect};
use common::t0;
use posta_core::providers::http::HttpClient;
use posta_core::providers::youtube::{Youtube, tags_len, tags_of};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.force-ssl";
const CHANNEL: &str = "UC123";
/// The size of the pieces, and a video of three.
const PIECE: usize = 8_388_608;
const THREE: usize = 20_000_000;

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
    sessions: Vec<Session>,
    /// Pieces that were stored.
    pieces: usize,
    /// Once this many pieces are stored, the rest are answered 503.
    broken_after: Option<usize>,
    /// The piece that completes a video is stored, and then the connection
    /// drops before the answer.
    lose_last_answer: bool,
    /// Every piece takes this long (real time).
    slow: Option<std::time::Duration>,
    /// Opening an upload is refused with this status and reason.
    refuse_upload: Option<(u16, &'static str)>,
    videos: BTreeMap<String, Value>,
    /// YouTube's clock: a held video is public once its time has come.
    clock: Option<MockClock>,
    /// The changes that were made: the body of each.
    changes: Vec<Value>,
    /// The next change is answered 503, after it was made or without.
    unclear_change: Option<bool>,
    /// The next deletion is made, and answered 503.
    unclear_delete: bool,
    /// Videos can't be read (503) once a change was asked for.
    unreadable: bool,
    /// Reading a video is refused with this status and reason.
    refuse_read: Option<(u16, &'static str)>,
    /// `status` of a new video, over the usual one.
    lands_as: Value,
    /// The thumbnails that were set: video and size in bytes.
    thumbnails: Vec<(String, usize)>,
    refuse_thumbnail: Option<(u16, &'static str)>,
}

#[derive(Default)]
struct Session {
    details: Value,
    size: usize,
    received: Vec<u8>,
    /// Where each stored piece began and how long it was.
    pieces: Vec<(usize, usize)>,
    video: Option<String>,
    expired: bool,
}

impl St {
    /// Stores a piece; the video it completes, if it does.
    fn store(&mut self, n: usize, r: &Request) -> Option<String> {
        let range = header(r, "content-range");
        let (first, rest) = range[6..].split_once('-').unwrap();
        let (last, size) = rest.split_once('/').unwrap();
        let [first, last, size]: [usize; 3] = [first, last, size].map(|n| n.parse().unwrap());
        let s = &mut self.sessions[n];
        assert_eq!(size, s.size);
        assert_eq!(first, s.received.len(), "a byte is sent twice or left out");
        assert_eq!(last + 1 - first, r.body.len());
        assert!(last + 1 == size || r.body.len().is_multiple_of(262_144));
        s.received.extend(&r.body);
        s.pieces.push((first, r.body.len()));
        self.pieces += 1;
        if last + 1 < size {
            return None;
        }
        let id = format!("vid{}", self.videos.len() + 1);
        s.video = Some(id.clone());
        let mut v = s.details.clone();
        v["id"] = json!(id);
        v["status"]["uploadStatus"] = json!("processed");
        for (k, x) in self.lands_as.as_object().into_iter().flatten() {
            v["status"][k] = x.clone();
        }
        self.videos.insert(id.clone(), v);
        Some(id)
    }
}

impl St {
    /// A video as YouTube tells it: only the parts asked for, never the AI
    /// label.
    fn read_video(&mut self, id: &str, part: &str) -> Option<Value> {
        let now = self.clock.as_ref().map(|c| c.now());
        let v = self.videos.get_mut(id)?;
        let at = v["status"]["publishAt"].as_str();
        let at = at.and_then(|t| t.parse::<DateTime<Utc>>().ok());
        if at.is_some() && at <= now {
            v["status"]["privacyStatus"] = json!("public");
            v["status"].as_object_mut().unwrap().remove("publishAt");
            v["snippet"]["publishedAt"] = json!(at);
        }
        let mut out = json!({ "id": id });
        for p in part.split(',') {
            out[p] = v[p].clone();
        }
        if let Some(s) = out["status"].as_object_mut() {
            s.remove("containsSyntheticMedia");
        }
        Some(out)
    }

    /// As Google does: what the change leaves out is cleared.
    fn change_video(&mut self, b: &Value) -> ResponseTemplate {
        self.changes.push(b.clone());
        let unclear = self.unclear_change.take();
        if unclear != Some(false) {
            assert!(b["snippet"]["title"].is_string() && b["snippet"]["categoryId"].is_string());
            let v = self.videos.get_mut(b["id"].as_str().unwrap()).unwrap();
            let state = v["status"]["uploadStatus"].clone();
            v["snippet"] = b["snippet"].clone();
            v["status"] = b["status"].clone();
            v["status"]["uploadStatus"] = state;
        }
        match unclear {
            Some(_) => ResponseTemplate::new(503),
            None => ResponseTemplate::new(200).set_body_json(b),
        }
    }
}

fn session_no(r: &Request) -> usize {
    r.url.path().rsplit('/').next().unwrap().parse().unwrap()
}

fn query(r: &Request, k: &str) -> String {
    let q = r.url.query_pairs().find(|(a, _)| a == k);
    q.map(|(_, v)| v.into_owned()).unwrap_or_default()
}

/// What a session answers: the video, or how much of it has arrived.
fn session_answer(s: &Session) -> ResponseTemplate {
    match (&s.video, s.received.len()) {
        (Some(id), _) => ResponseTemplate::new(200).set_body_json(json!({ "id": id })),
        (None, 0) => ResponseTemplate::new(308),
        (None, n) => {
            ResponseTemplate::new(308).insert_header("Range", format!("bytes=0-{}", n - 1))
        }
    }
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

        let s = st.clone();
        let uri = server.uri();
        Mock::given(method("POST"))
            .and(path("/upload/youtube/v3/videos"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if let Some((status, reason)) = s.refuse_upload {
                    return google_error(status, reason);
                }
                assert_eq!(query(r, "uploadType"), "resumable");
                assert_eq!(query(r, "part"), "snippet,status");
                assert_eq!(header(r, "x-upload-content-type"), "video/mp4");
                s.sessions.push(Session {
                    details: serde_json::from_slice(&r.body).unwrap(),
                    size: header(r, "x-upload-content-length").parse().unwrap(),
                    ..Default::default()
                });
                let n = s.sessions.len() - 1;
                ResponseTemplate::new(200).insert_header("Location", format!("{uri}/session/{n}"))
            })
            .mount(&server)
            .await;

        // The last piece lands, and the connection drops before the answer.
        let s = st.clone();
        Mock::given(path_regex(r"^/session/\d+$"))
            .and(move |r: &Request| {
                let mut s = s.lock().unwrap();
                let n = session_no(r);
                let whole = s.sessions[n].received.len() + r.body.len() == s.sessions[n].size;
                let lose = s.lose_last_answer && whole && !r.body.is_empty();
                if lose {
                    s.lose_last_answer = false;
                    s.store(n, r);
                }
                lose
            })
            .respond_with_err(|_: &Request| std::io::Error::other("connection reset"))
            .with_priority(1)
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("PUT"))
            .and(path_regex(r"^/session/\d+$"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                let n = session_no(r);
                if s.sessions[n].expired {
                    return ResponseTemplate::new(404);
                }
                if header(r, "content-range") == format!("bytes */{}", s.sessions[n].size) {
                    assert_eq!(header(r, "content-length"), "0");
                    return session_answer(&s.sessions[n]);
                }
                if s.broken_after.is_some_and(|n| s.pieces >= n) {
                    return ResponseTemplate::new(503);
                }
                s.store(n, r);
                let answer = session_answer(&s.sessions[n]);
                match s.slow {
                    Some(d) => answer.set_delay(d),
                    None => answer,
                }
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(path("/youtube/v3/videos"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                match r.method.as_str() {
                    "GET" => {
                        if let Some((status, reason)) = s.refuse_read {
                            return google_error(status, reason);
                        }
                        if s.unreadable && !s.changes.is_empty() {
                            return ResponseTemplate::new(503);
                        }
                        let v = s.read_video(&query(r, "id"), &query(r, "part"));
                        ResponseTemplate::new(200)
                            .set_body_json(json!({"items": v.into_iter().collect::<Vec<_>>()}))
                    }
                    "PUT" => {
                        assert_eq!(query(r, "part"), "snippet,status");
                        let b: Value = serde_json::from_slice(&r.body).unwrap();
                        s.change_video(&b)
                    }
                    "DELETE" if s.unclear_delete => {
                        s.videos.remove(&query(r, "id"));
                        if s.unreadable {
                            s.refuse_read = Some((503, "backendError"));
                        }
                        ResponseTemplate::new(503)
                    }
                    "DELETE" => match s.videos.remove(&query(r, "id")) {
                        Some(_) => ResponseTemplate::new(204),
                        None => google_error(404, "videoNotFound"),
                    },
                    other => panic!("{other}"),
                }
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/upload/youtube/v3/thumbnails/set"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some((status, reason)) = s.refuse_thumbnail {
                    return google_error(status, reason);
                }
                assert_eq!(header(r, "content-type"), "image/png");
                s.thumbnails.push((query(r, "videoId"), r.body.len()));
                ResponseTemplate::new(200).set_body_json(json!({"items": []}))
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
        fake.st.lock().unwrap().clock = Some(clock.clone());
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

    fn yt(&self) -> std::sync::MutexGuard<'_, St> {
        self.fake.st.lock().unwrap()
    }

    /// Reads two things of the server under one lock.
    fn counts(&self, f: impl Fn(&St) -> (usize, usize)) -> (usize, usize) {
        f(&self.yt())
    }

    /// Sends a video of `size` bytes now, until it is settled.
    async fn send(&self, size: usize, settings: Value) -> Post {
        let ch = self.connect().await;
        let n = self.new_post(&ch.id, vec![self.video(size).await], settings);
        let p = self.posta.create_post(n).await.unwrap().remove(0);
        self.settle(&p.id).await
    }

    /// Runs the scheduler, a turn every 10 seconds for up to 2 minutes,
    /// until the post is no longer being sent.
    async fn settle(&self, id: &str) -> Post {
        for _ in 0..12 {
            self.posta.tick().await.unwrap();
            if self.post(id).await.status != PostStatus::Publishing {
                break;
            }
            self.clock.advance(D::seconds(10));
        }
        self.post(id).await
    }

    /// Closes the app and opens it again.
    fn restart(&mut self) {
        self.posta = open(self.dir.path(), &self.clock, self.fake.provider());
    }

    /// A post sent now whose upload is stuck after its first piece, and the
    /// video's file.
    async fn stuck(&self) -> (Post, PathBuf) {
        self.yt().broken_after = Some(1);
        let ch = self.connect().await;
        let v = self.video(THREE).await;
        let file = self.posta.get_media(&v).await.unwrap().path;
        let n = self.new_post(&ch.id, vec![v], settings());
        let p = self.posta.create_post(n).await.unwrap().remove(0);
        for _ in 0..4 {
            self.posta.tick().await.unwrap();
            self.clock.advance(D::seconds(10));
        }
        assert_eq!(self.yt().pieces, 1);
        let p = self.post(&p.id).await;
        assert_eq!(p.status, PostStatus::Publishing, "{:?}", p.error);
        self.yt().broken_after = None;
        (p, file.into())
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
        (&unlisted, D::minutes(15), Platform),
        (&private, D::minutes(15), Platform),
        (&unlisted, D::minutes(14), ThisComputer),
        (&private, D::minutes(14), ThisComputer),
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
    let info = info.unwrap();
    assert!(!info.repeats);
    assert!(info.manages_held);
    // YouTube has an edit call, so the reason must not say that it doesn't.
    let live = &info.live_edit;
    assert!(!live.available);
    assert_eq!(
        live.reason.as_deref(),
        Some("Posta can't change a video after it is published; change it in YouTube Studio")
    );
}

// ---------------------------------------------------------------- the upload

#[tokio::test]
async fn uploads_in_pieces() {
    let t = T::new().await;
    let p = t.send(THREE, settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(
        p.release_url.as_deref(),
        Some("https://www.youtube.com/watch?v=vid1")
    );
    let yt = t.yt();
    let s = &yt.sessions[0];
    assert_eq!(
        s.pieces,
        [(0, PIECE), (PIECE, PIECE), (2 * PIECE, THREE - 2 * PIECE)]
    );
    let file = std::fs::read(t.dir.path().join(format!("v{THREE}.mp4"))).unwrap();
    assert!(s.received == file, "the bytes are the file's");
    assert_eq!(
        s.details["snippet"],
        json!({
            "title": "How I plan a week", "description": "What I do on Sundays",
            "tags": [], "categoryId": "22"
        })
    );
}

#[tokio::test]
async fn held_upload_carries_the_time() {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    let s = with(json!({"madeForKids": "yes", "ai": true, "tags": "a b, cd"}));
    let at = t0() + D::minutes(20);
    let p = t.schedule(&ch.id, &v, s, at).await.unwrap();
    let p = t.settle(&p.id).await;
    // On YouTube, not out yet.
    assert_eq!(p.status, PostStatus::Scheduled, "{:?}", p.error);
    assert_eq!(t.cell("SELECT CAST(handed_off AS TEXT) FROM posts"), "1");
    let yt = t.yt();
    let sent = &yt.sessions[0].details;
    let mut status = sent["status"].clone();
    let when = status["publishAt"].take();
    assert_eq!(when.as_str().unwrap().parse::<DateTime<Utc>>().unwrap(), at);
    assert_eq!(
        status,
        json!({
            "privacyStatus": "private", "publishAt": null,
            "selfDeclaredMadeForKids": true, "containsSyntheticMedia": true
        })
    );
    assert_eq!(sent["snippet"]["tags"], json!(["a b", "cd"]));
}

#[tokio::test]
async fn each_visibility_is_sent_now() {
    for privacy in ["public", "unlisted", "private"] {
        let t = T::new().await;
        let p = t.send(1000, with(json!({ "privacy": privacy }))).await;
        assert_eq!(p.status, PostStatus::Published, "{privacy} {:?}", p.error);
        assert_eq!(
            t.yt().sessions[0].details["status"],
            json!({
                "privacyStatus": privacy, "selfDeclaredMadeForKids": false,
                "containsSyntheticMedia": false
            })
        );
    }
}

#[tokio::test]
async fn restart_continues_where_it_stopped() {
    let mut t = T::new().await;
    let (p, _) = t.stuck().await;
    t.restart();
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    // `store` refuses a byte that comes twice.
    assert_eq!(t.counts(|y| (y.sessions.len(), y.pieces)), (1, 3));
}

#[tokio::test]
async fn unclear_last_piece_that_landed_is_found() {
    let t = T::new().await;
    t.yt().lose_last_answer = true;
    let p = t.send(THREE, settings()).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert!(!t.yt().lose_last_answer, "the answer was lost");
    assert_eq!(t.counts(|y| (y.videos.len(), y.sessions.len())), (1, 1));
}

#[tokio::test]
async fn expired_session_before_the_last_piece_restarts() {
    let t = T::new().await;
    let (p, _) = t.stuck().await;
    t.yt().sessions[0].expired = true;
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(t.counts(|y| (y.sessions.len(), y.videos.len())), (2, 1));
}

#[tokio::test]
async fn expired_session_after_the_last_piece_needs_review() {
    let t = T::new().await;
    t.yt().broken_after = Some(2);
    let ch = t.connect().await;
    let n = t.new_post(&ch.id, vec![t.video(THREE).await], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    let stuck = t.settle(&p.id).await;
    assert_eq!(stuck.status, PostStatus::Publishing, "{:?}", stuck.error);
    t.yt().sessions[0].expired = true;
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::NeedsReview, "{:?}", p.error);
    assert_eq!(t.yt().sessions.len(), 1, "it is not uploaded again");
}

#[tokio::test]
async fn changed_file_fails() {
    use std::io::Write;
    let t = T::new().await;
    let (p, file) = t.stuck().await;
    let mut f = std::fs::File::options().append(true).open(&file).unwrap();
    f.write_all(b"more").unwrap();
    drop(f);
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Failed);
    let name = file.file_name().unwrap().to_str().unwrap();
    let e = p.error.unwrap();
    assert!(e.contains(name) && e.contains("changed"), "{e}");
    assert_eq!(t.yt().pieces, 1);
}

#[tokio::test]
async fn deleted_file_fails() {
    let t = T::new().await;
    let (p, file) = t.stuck().await;
    std::fs::remove_file(&file).unwrap();
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Failed);
    let name = file.file_name().unwrap().to_str().unwrap();
    let e = p.error.unwrap();
    assert!(e.contains(name), "{e}");
    assert_eq!(t.yt().pieces, 1);
}

#[tokio::test]
async fn rejected_video_fails_with_the_reason() {
    for (key, status, reason, says) in [
        ("rejectionReason", "rejected", "duplicate", "already"),
        ("rejectionReason", "rejected", "length", "15 minutes"),
        ("rejectionReason", "rejected", "copyright", "copyright"),
        ("failureReason", "failed", "codec", "can't read"),
        (
            "rejectionReason",
            "rejected",
            "somethingNew",
            "somethingNew",
        ),
    ] {
        let t = T::new().await;
        t.yt().lands_as = json!({"uploadStatus": status, key: reason});
        let p = t.send(1000, settings()).await;
        assert_eq!(p.status, PostStatus::Failed, "{reason}");
        let e = p.error.unwrap();
        assert!(e.contains(says), "{reason}: {e}");
    }
}

#[tokio::test]
async fn slow_processing_is_accepted_after_10_minutes() {
    let t = T::new().await;
    t.yt().lands_as = json!({"uploadStatus": "uploaded"});
    let p = t.send(1000, settings()).await;
    assert_eq!(p.status, PostStatus::Publishing, "{:?}", p.error);
    t.clock.advance(D::minutes(9));
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
}

/// A PNG chosen as the video's cover.
async fn covered(t: &T, video: &str) {
    let thumbnail_id = Some(Some(t.media(png(t.dir.path())).await));
    let d = MediaDetailsInput {
        thumbnail_id,
        ..Default::default()
    };
    t.posta.set_media_details(video, d).await.unwrap();
}

#[tokio::test]
async fn cover_becomes_the_thumbnail() {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    covered(&t, &v).await;
    let n = t.new_post(&ch.id, vec![v], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(p.note, None);
    let size = std::fs::metadata(t.dir.path().join("pic.png"))
        .unwrap()
        .len();
    assert_eq!(t.yt().thumbnails, [("vid1".to_string(), size as usize)]);
}

#[tokio::test]
async fn refused_thumbnail_is_a_note() {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    covered(&t, &v).await;
    t.yt().refuse_thumbnail = Some((403, "forbidden"));
    let n = t.new_post(&ch.id, vec![v], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let note = p.note.unwrap();
    assert!(note.contains("YouTube Studio"), "{note}");
    assert!(p.note_coded.is_some());
}

/// Posta was closed while YouTube processed the video, until after its time:
/// the video is there, so nothing is asked and nothing is uploaded again.
#[tokio::test]
async fn late_start_after_landing_still_finishes() {
    let mut t = T::new().await;
    t.yt().lands_as = json!({"uploadStatus": "uploaded"});
    let ch = t.connect().await;
    let v = t.video(1000).await;
    covered(&t, &v).await;
    let at = t0() + D::minutes(20);
    let p = t.schedule(&ch.id, &v, settings(), at).await.unwrap();
    for _ in 0..5 {
        t.posta.tick().await.unwrap();
        t.clock.advance(D::seconds(10));
    }
    assert_eq!(t.yt().videos.len(), 1);
    assert_eq!(t.post(&p.id).await.status, PostStatus::Publishing);
    t.clock.advance(D::days(1));
    t.restart();
    let p = t.settle(&p.id).await;
    // Finished as a held post; the next turn asks what became of it.
    assert_eq!(p.status, PostStatus::Scheduled, "{:?}", p.error);
    let p = t.settle(&p.id).await;
    assert!(t.posta.late_posts().await.unwrap().is_empty());
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    assert_eq!(t.yt().thumbnails.len(), 1);
    assert_eq!(t.yt().sessions.len(), 1);
}

#[tokio::test]
async fn daily_limit_names_midnight_pacific() {
    let t = T::new().await;
    t.yt().refuse_upload = Some((403, "quotaExceeded"));
    let p = t.send(1000, settings()).await;
    assert_eq!(p.status, PostStatus::Failed);
    let e = p.error.unwrap();
    assert!(e.contains("midnight Pacific"), "{e}");
}

#[tokio::test]
async fn stop_between_pieces_sends_no_more() {
    let t = T::new().await;
    t.yt().slow = Some(std::time::Duration::from_millis(400));
    let ch = t.connect().await;
    let n = t.new_post(&ch.id, vec![t.video(THREE).await], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    let (posta, clock) = (t.posta.clone(), t.clock.clone());
    let scheduler = tokio::spawn(async move {
        loop {
            posta.tick().await.unwrap();
            clock.advance(D::seconds(1));
            // A turn with nothing to do never lets the test go on by itself.
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });
    for _ in 0..1000 {
        if t.yt().pieces > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    t.posta.delete_post(&p.id).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    scheduler.abort();
    assert_eq!(t.counts(|y| (y.pieces, y.videos.len())), (1, 0));
    assert!(t.posta.get_post(&p.id).await.is_err());
}

/// Several pieces go in one turn of minutes: the person sees each one arrive.
#[tokio::test]
async fn progress_is_saved_after_every_piece() {
    let t = T::new().await;
    t.yt().slow = Some(std::time::Duration::from_millis(100));
    let ch = t.connect().await;
    let n = t.new_post(&ch.id, vec![t.video(THREE).await], settings());
    let p = t.posta.create_post(n).await.unwrap().remove(0);
    let (posta, clock) = (t.posta.clone(), t.clock.clone());
    let scheduler = tokio::spawn(async move {
        loop {
            posta.tick().await.unwrap();
            clock.advance(D::seconds(1));
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..1000 {
        let p = t.posta.get_post(&p.id).await.unwrap();
        if p.status == PostStatus::Published {
            break;
        }
        if let Some(up) = p.upload {
            seen.entry(up.sent).or_insert(t.posta.change_seq());
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    scheduler.abort();
    let (one, two) = (seen.get(&(PIECE as u64)), seen.get(&(2 * PIECE as u64)));
    assert!(one.is_some() && two.is_some(), "{seen:?}");
    assert!(one < two, "the app is told about each piece: {seen:?}");
}

/// The person deletes a post whose video has landed but isn't settled yet.
async fn deleted_after_landing(privacy: &str) -> (T, Result<()>) {
    let t = T::new().await;
    t.yt().lands_as = json!({"uploadStatus": "uploaded"});
    let p = t.send(1000, with(json!({ "privacy": privacy }))).await;
    assert_eq!(p.status, PostStatus::Publishing);
    assert_eq!(t.yt().videos.len(), 1);
    let r = t.posta.delete_post(&p.id).await;
    (t, r)
}

#[tokio::test]
async fn abandon_after_landing_deletes_a_private_video() {
    let (t, r) = deleted_after_landing("private").await;
    r.unwrap();
    assert!(t.yt().videos.is_empty());
}

#[tokio::test]
async fn abandon_after_landing_leaves_a_public_one() {
    let (t, r) = deleted_after_landing("public").await;
    let e = r.unwrap_err().to_string();
    assert!(e.contains("already public"), "{e}");
    assert_eq!(t.yt().videos.len(), 1);
}

// ------------------------------------------------------------- held videos

/// A public video that YouTube holds until two hours from now.
async fn held() -> (T, Post) {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    let s = with(json!({"ai": true, "tags": "a, b"}));
    let p = t.schedule(&ch.id, &v, s, t0() + D::hours(2)).await.unwrap();
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled, "{:?}", p.error);
    assert_eq!(t.yt().videos.len(), 1);
    (t, p)
}

fn text(s: &str) -> PostPatch {
    PostPatch {
        content: Some(s.into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn edit_keeps_what_youtube_holds() {
    let (t, p) = held().await;
    {
        // Set by the person in YouTube Studio.
        let mut yt = t.yt();
        let v = yt.videos.get_mut("vid1").unwrap();
        for (k, x) in [("categoryId", "27"), ("defaultLanguage", "vi")] {
            v["snippet"][k] = json!(x);
        }
        // Google tells these, but doesn't take them.
        v["snippet"]["channelTitle"] = json!("Ada makes things");
        v["snippet"]["publishedAt"] = json!("2026-12-22T00:00:00Z");
        v["status"]["embeddable"] = json!(false);
        v["status"]["license"] = json!("creativeCommon");
        v["status"]["madeForKids"] = json!(false);
    }
    let patch = PostPatch {
        settings: Some(with(json!({"title": "Better", "ai": true, "tags": "c"}))),
        ..text("New text")
    };
    let saved = t.posta.update_post(&p.id, patch).await.unwrap();
    assert_eq!(saved.content, "New text");
    assert_eq!(saved.status, PostStatus::Scheduled);
    let sent = t.yt().changes[0].clone();
    let at = (t0() + D::hours(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    assert_eq!(
        sent,
        json!({
            "id": "vid1",
            "snippet": {
                "title": "Better", "description": "New text", "tags": ["c"],
                "categoryId": "27", "defaultLanguage": "vi"
            },
            "status": {
                "privacyStatus": "private", "publishAt": at, "embeddable": false,
                "license": "creativeCommon", "selfDeclaredMadeForKids": false,
                "containsSyntheticMedia": true
            }
        })
    );
    assert_eq!(t.counts(|y| (y.sessions.len(), y.videos.len())), (1, 1));
}

#[tokio::test]
async fn edit_sends_the_ai_label_from_the_post() {
    let (t, p) = held().await;
    t.posta.update_post(&p.id, text("x")).await.unwrap();
    let label = |t: &T, n: usize| t.yt().changes[n]["status"]["containsSyntheticMedia"].clone();
    assert_eq!(label(&t, 0), true);
    let patch = PostPatch {
        settings: Some(with(json!({"ai": false}))),
        ..Default::default()
    };
    t.posta.update_post(&p.id, patch).await.unwrap();
    assert_eq!(label(&t, 1), false);
}

#[tokio::test]
async fn move_changes_publish_at() {
    let (t, p) = held().await;
    let at = t0() + D::days(3);
    let moved = t.posta.move_post(&p.id, Some(at)).await.unwrap();
    assert_eq!(moved.publish_at, Some(at));
    let s = t.yt().videos["vid1"]["status"]["publishAt"].clone();
    assert_eq!(s.as_str().unwrap().parse::<DateTime<Utc>>().unwrap(), at);
}

#[tokio::test]
async fn post_now_makes_it_public() {
    let (t, p) = held().await;
    let patch = PostPatch {
        publish_at: Some(t.clock.now()),
        ..Default::default()
    };
    let p = t.posta.update_post(&p.id, patch).await.unwrap();
    assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    let s = t.yt().changes[0]["status"].clone();
    assert_eq!(s["privacyStatus"], "public");
    assert!(s.get("publishAt").is_none(), "{s}");
}

#[tokio::test]
async fn unclear_edit_that_applied_is_saved() {
    let (t, p) = held().await;
    t.yt().unclear_change = Some(true);
    let saved = t.posta.update_post(&p.id, text("Better")).await.unwrap();
    assert_eq!(saved.content, "Better");
    assert_eq!(t.yt().changes.len(), 1);
}

#[tokio::test]
async fn unclear_edit_that_did_not_apply_is_refused() {
    let (t, p) = held().await;
    t.yt().unclear_change = Some(false);
    let e = t.posta.update_post(&p.id, text("Better")).await;
    let e = e.unwrap_err().to_string();
    assert!(e.contains("Nothing was changed"), "{e}");
    assert_eq!(t.post(&p.id).await.content, p.content);
}

#[tokio::test]
async fn unclear_edit_that_cannot_be_read_says_so() {
    let (t, p) = held().await;
    t.yt().unclear_change = Some(true);
    t.yt().unreadable = true;
    let e = t.posta.update_post(&p.id, text("Better")).await;
    let e = e.unwrap_err().to_string();
    assert!(e.contains("did not say whether"), "{e}");
}

#[tokio::test]
async fn edit_of_a_public_video_is_refused() {
    let (t, p) = held().await;
    t.yt().videos.get_mut("vid1").unwrap()["status"]["privacyStatus"] = json!("public");
    let e = t.posta.update_post(&p.id, text("Better")).await;
    let e = e.unwrap_err().to_string();
    assert!(e.contains("already public"), "{e}");
    assert!(t.yt().changes.is_empty());
    let p = t.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert!(p.release_url.unwrap().contains("vid1"));
}

#[tokio::test]
async fn new_cover_sets_the_thumbnail() {
    let (t, p) = held().await;
    let v = p.media[0].id.clone();
    covered(&t, &v).await;
    let patch = |s: &str| PostPatch {
        media: Some(vec![v.clone()]),
        ..text(s)
    };
    t.posta.update_post(&p.id, patch("a")).await.unwrap();
    assert_eq!(t.counts(|y| (y.thumbnails.len(), y.changes.len())), (1, 1));
    assert_eq!(t.counts(|y| (y.sessions.len(), y.videos.len())), (1, 1));
    // The same cover isn't sent again.
    t.posta.update_post(&p.id, patch("b")).await.unwrap();
    assert_eq!(t.counts(|y| (y.thumbnails.len(), y.changes.len())), (1, 2));
}

#[tokio::test]
async fn refused_new_cover_is_a_note() {
    let (t, p) = held().await;
    let v = p.media[0].id.clone();
    covered(&t, &v).await;
    t.yt().refuse_thumbnail = Some((403, "forbidden"));
    let patch = PostPatch {
        media: Some(vec![v.clone()]),
        ..Default::default()
    };
    let p = t.posta.update_post(&p.id, patch.clone()).await.unwrap();
    assert!(p.note.unwrap().contains("YouTube Studio"));
    // Verified in the meantime: the next save tries again.
    t.yt().refuse_thumbnail = None;
    let p = t.posta.update_post(&p.id, patch).await.unwrap();
    assert_eq!((p.note, t.yt().thumbnails.len()), (None, 1));
}

#[tokio::test]
async fn delete_removes_it_from_youtube() {
    let (t, p) = held().await;
    t.posta.delete_post(&p.id).await.unwrap();
    assert!(t.yt().videos.is_empty());
    assert!(t.posta.get_post(&p.id).await.is_err());
}

#[tokio::test]
async fn delete_of_one_already_gone_works() {
    let (t, p) = held().await;
    t.yt().videos.clear();
    t.posta.delete_post(&p.id).await.unwrap();
    assert!(t.posta.get_post(&p.id).await.is_err());
}

#[tokio::test]
async fn unclear_delete_is_settled_by_reading() {
    let (t, p) = held().await;
    t.yt().unclear_delete = true;
    t.posta.delete_post(&p.id).await.unwrap();
    assert!(t.posta.get_post(&p.id).await.is_err());
}

#[tokio::test]
async fn state_table() {
    use PostStatus::{Failed, NeedsReview, Published, Scheduled};
    let later = (t0() + D::hours(9)).to_rfc3339();
    for (status, expect, says) in [
        (json!({}), Published, ""),
        (json!({"privacyStatus": "unlisted"}), Published, ""),
        (json!({"publishAt": later}), Scheduled, ""),
        (
            json!({"publishAt": null}),
            NeedsReview,
            "no longer scheduled",
        ),
        (
            json!({"uploadStatus": "rejected", "rejectionReason": "duplicate"}),
            Failed,
            "YouTube rejected this video",
        ),
        (Value::Null, Failed, "deleted on YouTube"),
    ] {
        let (t, p) = held().await;
        if status.is_null() {
            t.yt().videos.clear();
        } else {
            let mut yt = t.yt();
            let v = yt.videos.get_mut("vid1").unwrap();
            for (k, x) in status.as_object().unwrap() {
                v["status"][k] = x.clone();
            }
        }
        t.clock.advance(D::minutes(125));
        t.posta.tick().await.unwrap();
        let got = t.post(&p.id).await;
        assert_eq!(got.status, expect, "{status} {:?}", got.error);
        let e = got.error.unwrap_or_default();
        assert!(e.contains(says), "{status}: {e}");
        if says.starts_with("YouTube") {
            assert!(e.starts_with(says), "said once: {e}");
        }
        if expect == Published && status == json!({}) {
            assert_eq!(got.published_at, Some(t0() + D::hours(2)));
        }
        if expect == Scheduled {
            assert_eq!(got.publish_at, Some(t0() + D::hours(9)));
        }
    }
}

/// The video is there; only asking about it failed. Calling that a failure
/// would let the person upload it a second time.
#[tokio::test]
async fn trouble_while_youtube_processes_is_not_a_failure() {
    let t = T::new().await;
    t.yt().lands_as = json!({"uploadStatus": "uploaded"});
    let ch = t.connect().await;
    let v = t.video(1000).await;
    let at = t0() + D::hours(2);
    let p = t.schedule(&ch.id, &v, settings(), at).await.unwrap();
    t.settle(&p.id).await;
    assert_eq!(t.yt().videos.len(), 1);
    for trouble in [(503, "backendError"), (429, "x"), (403, "quotaExceeded")] {
        t.yt().refuse_read = Some(trouble);
        let p = t.settle(&p.id).await;
        assert_eq!(
            p.status,
            PostStatus::Publishing,
            "{trouble:?} {:?}",
            p.error
        );
    }
    t.yt().refuse_read = None;
    t.yt().videos.get_mut("vid1").unwrap()["status"]["uploadStatus"] = json!("processed");
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled, "{:?}", p.error);
    assert_eq!(t.counts(|y| (y.sessions.len(), y.videos.len())), (1, 1));
}

#[tokio::test]
async fn unclear_delete_that_cannot_be_read_says_so() {
    let (t, p) = held().await;
    t.yt().unclear_delete = true;
    t.yt().unreadable = true;
    let e = t.posta.delete_post(&p.id).await.unwrap_err().to_string();
    assert!(e.contains("did not say whether"), "{e}");
}

/// What the person changed in YouTube Studio stays, unless they change the
/// same thing in Posta.
#[tokio::test]
async fn only_what_was_changed_in_posta_is_sent() {
    let (t, p) = held().await;
    {
        let mut yt = t.yt();
        let v = yt.videos.get_mut("vid1").unwrap();
        v["snippet"]["title"] = json!("From Studio");
        v["snippet"]["description"] = json!("Text from Studio");
        v["snippet"]["tags"] = json!(["studio"]);
        v["status"]["selfDeclaredMadeForKids"] = json!(true);
    }
    let at = t0() + D::days(3);
    t.posta.move_post(&p.id, Some(at)).await.unwrap();
    let sent = t.yt().changes[0].clone();
    assert_eq!(sent["snippet"]["title"], "From Studio");
    assert_eq!(sent["snippet"]["description"], "Text from Studio");
    assert_eq!(sent["snippet"]["tags"], json!(["studio"]));
    assert_eq!(sent["status"]["selfDeclaredMadeForKids"], true);
    t.posta.update_post(&p.id, text("Mine")).await.unwrap();
    let sent = t.yt().changes[1].clone();
    assert_eq!(sent["snippet"]["title"], "From Studio");
    assert_eq!(sent["snippet"]["description"], "Mine");
}

// ------------------------------------------- unlisted and private, ahead of time

fn privacy(to: &str) -> PostPatch {
    PostPatch {
        settings: Some(with(json!({ "privacy": to }))),
        ..Default::default()
    }
}

/// A scheduled video on YouTube that only some can watch.
async fn kept(privacy: &str) -> (T, Post) {
    let t = T::new().await;
    let ch = t.connect().await;
    let v = t.video(1000).await;
    let s = with(json!({ "privacy": privacy }));
    let p = t.schedule(&ch.id, &v, s, t0() + D::hours(2)).await.unwrap();
    let p = t.settle(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled, "{:?}", p.error);
    (t, p)
}

/// YouTube times public videos only, so these are uploaded as they stay.
#[tokio::test]
async fn unlisted_and_private_go_up_ahead_of_time() {
    for privacy in ["unlisted", "private"] {
        let (t, p) = kept(privacy).await;
        assert_eq!(p.send_from, SendFrom::Platform);
        let status = t.yt().sessions[0].details["status"].clone();
        assert_eq!(status["privacyStatus"], privacy);
        assert!(status.get("publishAt").is_none(), "{status}");
        // The computer was off at its time, and is on again much later.
        t.clock.advance(D::hours(30));
        t.posta.tick().await.unwrap();
        let p = t.post(&p.id).await;
        assert_eq!(p.status, PostStatus::Published, "{privacy} {:?}", p.error);
        assert_eq!(p.published_at, Some(t0() + D::hours(2)));
        assert!(p.release_url.unwrap().contains("vid1"));
        assert_eq!(t.counts(|y| (y.sessions.len(), y.videos.len())), (1, 1));
    }
}

#[tokio::test]
async fn kept_video_that_is_gone_or_rejected_is_a_failure() {
    for privacy in ["unlisted", "private"] {
        for gone in [true, false] {
            let (t, p) = kept(privacy).await;
            if gone {
                t.yt().videos.clear();
            } else {
                t.yt().videos.get_mut("vid1").unwrap()["status"]["uploadStatus"] =
                    json!("rejected");
            }
            t.clock.advance(D::hours(3));
            t.posta.tick().await.unwrap();
            let p = t.post(&p.id).await;
            assert_eq!(p.status, PostStatus::Failed, "{privacy} {gone}");
        }
    }
}

#[tokio::test]
async fn kept_video_is_edited_moved_and_deleted() {
    for privacy in ["unlisted", "private"] {
        let (t, p) = kept(privacy).await;
        t.posta.update_post(&p.id, text("New text")).await.unwrap();
        let at = t0() + D::days(3);
        let moved = t.posta.move_post(&p.id, Some(at)).await.unwrap();
        assert_eq!(moved.status, PostStatus::Scheduled);
        assert_eq!(moved.publish_at, Some(at));
        {
            let yt = t.yt();
            let v = &yt.videos["vid1"];
            assert_eq!(v["snippet"]["description"], "New text");
            assert_eq!(v["status"]["privacyStatus"], privacy);
            assert!(v["status"]["publishAt"].is_null(), "{v}");
            assert_eq!(yt.sessions.len(), 1);
        }
        t.posta.delete_post(&p.id).await.unwrap();
        assert!(t.yt().videos.is_empty(), "{privacy}");
        assert!(t.posta.get_post(&p.id).await.is_err());
    }
}

#[tokio::test]
async fn kept_video_can_be_sent_now() {
    for privacy in ["unlisted", "private"] {
        let (t, p) = kept(privacy).await;
        let patch = PostPatch {
            publish_at: Some(t.clock.now()),
            ..Default::default()
        };
        let p = t.posta.update_post(&p.id, patch).await.unwrap();
        assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
        let s = t.yt().videos["vid1"]["status"].clone();
        assert_eq!(s["privacyStatus"], privacy);
    }
}

/// The same video, with another audience. What is asked of YouTube at its time
/// has to follow.
#[tokio::test]
async fn who_can_watch_changes_on_youtube() {
    for (from, to) in [
        ("public", "unlisted"),
        ("public", "private"),
        ("private", "unlisted"),
        ("private", "public"),
    ] {
        let (t, p) = kept(from).await;
        let p = t.posta.update_post(&p.id, privacy(to)).await.unwrap();
        assert_eq!(p.status, PostStatus::Scheduled, "{from} {to}");
        let s = t.yt().videos["vid1"]["status"].clone();
        let there = if to == "public" { "private" } else { to };
        assert_eq!(s["privacyStatus"], there, "{from} {to}");
        assert_eq!(s["publishAt"].is_string(), to == "public", "{from} {to}");
        assert_eq!(t.yt().sessions.len(), 1, "not uploaded again");
        // Still Posta's to change.
        t.posta.update_post(&p.id, text("x")).await.unwrap();
        t.clock.advance(D::hours(3));
        if to == "public" {
            t.yt().videos.get_mut("vid1").unwrap()["status"]["privacyStatus"] = json!("public");
        }
        t.posta.tick().await.unwrap();
        let p = t.post(&p.id).await;
        assert_eq!(p.status, PostStatus::Published, "{from} {to} {:?}", p.error);
    }
}

/// YouTube takes a publish time only for a video nobody could watch before,
/// and a link that was given out should stop working.
#[tokio::test]
async fn unlisted_video_that_changes_audience_is_uploaded_again() {
    for to in ["public", "private"] {
        let (t, p) = kept("unlisted").await;
        t.posta.update_post(&p.id, privacy(to)).await.unwrap();
        assert!(t.yt().videos.is_empty(), "{to}");
        let p = t.settle(&p.id).await;
        assert_eq!(p.status, PostStatus::Scheduled, "{to} {:?}", p.error);
        assert_eq!(t.counts(|y| (y.sessions.len(), y.videos.len())), (2, 1));
        let s = t.yt().sessions[1].details["status"].clone();
        assert_eq!(s["privacyStatus"], "private");
        assert_eq!(s["publishAt"].is_string(), to == "public");
    }
}

/// Made public in YouTube Studio before its time: nothing is left to change.
#[tokio::test]
async fn made_public_by_hand_counts_as_out() {
    let (t, p) = kept("private").await;
    t.yt().videos.get_mut("vid1").unwrap()["status"]["privacyStatus"] = json!("public");
    let e = t.posta.update_post(&p.id, text("Better")).await;
    assert!(e.unwrap_err().to_string().contains("already public"));
    assert_eq!(t.post(&p.id).await.status, PostStatus::Published);
}

/// The app, the command line and assistants all show the field's hint.
#[tokio::test]
async fn hint_says_when_an_unlisted_link_works() {
    let t = T::new().await;
    let all = t.posta.providers().await;
    let yt = all.into_iter().find(|p| p.id == "youtube").unwrap();
    let f = yt.settings_fields.iter().find(|f| f.key == "privacy");
    let hint = f.unwrap().hint.clone().unwrap();
    assert!(hint.contains("link works as soon as"), "{hint}");
}
