//! `youtube`: one video per post, on a channel, with the person's own Google
//! app (docs/guides/youtube.md).
//!
//! Ported from Postiz's `youtube.provider.ts` (AGPL-3.0), which uploads at
//! the scheduled time. Posta uploads a scheduled public video early, as
//! private with a publish time, so it goes out with the computer off
//! (docs/superpowers/specs/2026-12-22-youtube-design.md). Requests, read in
//! Google's documentation on 2026-12-22, not run live:
//!
//! | Step | Request |
//! |---|---|
//! | sign-in | `GET accounts.google.com/o/oauth2/v2/auth` (any-port loopback, PKCE S256, offline), `POST oauth2.googleapis.com/token` |
//! | who am I | `GET /youtube/v3/channels?part=snippet&mine=true` |
//! | open an upload | `POST /upload/youtube/v3/videos?uploadType=resumable&part=snippet,status`; its address is the `Location` header |
//! | how much arrived | `PUT {address}`, `Content-Range: bytes */{size}` -> `308` with `Range`, or the video |
//! | send a piece | `PUT {address}`, `Content-Range: bytes {first}-{last}/{size}` -> `308`, or the video after the last one |
//! | how is it doing | `GET /youtube/v3/videos?part=status&id=` |
//! | what became of a held one | `GET /youtube/v3/videos?part=snippet,status&id=` |
//! | change a held one | `PUT /youtube/v3/videos?part=snippet,status`, with everything that was read |
//! | delete a held one | `DELETE /youtube/v3/videos?id=` |
//! | thumbnail | `POST /upload/youtube/v3/thumbnails/set?videoId=`, once processed |
//!
//! No video exists until the last byte arrives, and the upload's address can
//! always be asked, so an unclear answer is settled by asking and nothing is
//! ever sent twice. The one gap: an address expires. When it does after the
//! last piece was sent, the person has to look.
//!
//! Google's refresh gives no new refresh token: the first one is kept. While
//! the Google app is in "Testing" it lasts 7 days.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient, HttpResponse, platform_message};
use super::{
    Abandoned, AccountDetails, Connected, Editor, HeldResult, HeldState, MediaFile, OutgoingPost, PendingCheck, Provider,
    ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, Secrets, UploadProgress,
    ValidationContext, VideoLimits,
};
use crate::messages::Msg;
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    LiveEditInfo,
    FieldKind, FieldSpec, PlatformScheduling, ProviderInfo, SettingField, SettingKind,
};

pub const ID: &str = "youtube";
/// Covers uploading, reading, changing and deleting. Postiz asks for eight.
pub const SCOPES: &[&str] = &["https://www.googleapis.com/auth/youtube.force-ssl"];
/// The longest description.
pub const MAX_LENGTH: usize = 5000;
pub const MAX_TITLE: usize = 100;
/// All tags together, as [`tags_len`] counts them.
pub const MAX_TAGS: usize = 500;
/// A piece of the upload (Google wants multiples of 256 KB).
pub const PIECE: u64 = 8 * 1024 * 1024;
/// Sending stops after the piece that passes this, so the app can show how
/// far it is. Never more than the design's 4 minutes.
const SEND_FOR: Duration = Duration::from_secs(10);
/// A video still being processed after this long counts as accepted.
const PROCESSING_MINUTES: i64 = 10;
/// "People & Blogs", what Google's own examples use.
const CATEGORY: &str = "22";

/// An upload between two turns of the scheduler.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Upload {
    file: PathBuf,
    size: u64,
    modified: i64,
    snippet: Value,
    status: Value,
    thumbnail: Option<Cover>,
    /// The upload's address, once it is open.
    session: Option<String>,
    sent: u64,
    /// The last piece may have been sent. Stored before it is.
    last: bool,
    video: Option<String>,
    landed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cover {
    file: PathBuf,
    mime: String,
    modified: i64,
}

impl Upload {
    fn of(pending: &Value) -> Result<Self, ProviderError> {
        serde_json::from_value(pending.clone())
            .map_err(|e| ProviderError::Unknown(format!("the stored upload can't be read: {e}")))
    }
    fn data(&self) -> Value {
        serde_json::to_value(self).expect("an upload is plain data")
    }
    /// The file is the one the upload began with.
    fn check_file(&self) -> Result<(), ProviderError> {
        let file = file_name(&self.file);
        match file_state(&self.file) {
            None => Err(ProviderError::BadBody(Msg::YoutubeFileGone { file }.into())),
            Some(s) if s != (self.size, self.modified) => Err(ProviderError::BadBody(
                Msg::YoutubeFileChanged { file }.into(),
            )),
            Some(_) => Ok(()),
        }
    }
    /// Processing has had its time.
    fn waited_enough(&self, now: DateTime<Utc>) -> bool {
        let wait = chrono::Duration::minutes(PROCESSING_MINUTES);
        self.landed_at.is_some_and(|at| now >= at + wait)
    }
    /// What to keep of the video, once it is there.
    fn meta(&self, ctx: &ProviderContext) -> Value {
        let mut meta = json!({});
        if ctx.scheduled_for().is_some() && self.status["publishAt"].is_null() {
            note_kept(&mut meta, self.status["privacyStatus"].as_str().unwrap_or(""));
        }
        meta
    }

    fn landed(&mut self, id: String, now: DateTime<Utc>) {
        self.sent = self.size;
        self.video = Some(id);
        self.landed_at = Some(now);
    }
}

fn file_name(p: &Path) -> String {
    let n = p.file_name().unwrap_or(p.as_os_str());
    n.to_string_lossy().into_owned()
}

/// Size and time of change (milliseconds), to notice a file that changed.
fn file_state(p: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    let at = m.modified().ok().map(DateTime::<Utc>::from);
    Some((m.len(), at.map_or(0, |t| t.timestamp_millis())))
}

/// What an upload's address says.
enum Session {
    /// This much has arrived.
    Open(u64),
    Video(String),
    Expired,
}

pub struct Youtube {
    http: HttpClient,
    api: String,
    upload: String,
    auth_url: String,
    token_url: String,
}

pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Youtube::new(env.http.clone())))
}

impl Youtube {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://www.googleapis.com".into(),
            upload: "https://www.googleapis.com/upload".into(),
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
        }
    }

    /// Where the API is (tests).
    pub fn api(mut self, url: &str) -> Self {
        self.api = url.trim_end_matches('/').into();
        self
    }

    /// Where uploads go (tests).
    pub fn upload(mut self, url: &str) -> Self {
        self.upload = url.trim_end_matches('/').into();
        self
    }

    /// Google's sign-in and token addresses (tests).
    pub fn oauth(mut self, auth_url: &str, token_url: &str) -> Self {
        self.auth_url = auth_url.into();
        self.token_url = token_url.into();
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut s = OAuthSpec::new(
            &self.auth_url,
            &self.token_url,
            SCOPES,
            Pkce::S256,
            RedirectStyle::LoopbackAny {
                host: "127.0.0.1".into(),
                path: "/callback".into(),
            },
        );
        // A refresh token comes only with these two.
        s.extra_auth_params = vec![
            ("access_type".into(), "offline".into()),
            ("prompt".into(), "consent".into()),
        ];
        s
    }

    /// One read, answered as JSON.
    async fn read(
        &self,
        token: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, ProviderError> {
        let url = format!("{}/youtube/v3/{path}", self.api);
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.get(&url).bearer_auth(token).query(query)
            })
            .await?;
        if r.status != 200 {
            return Err(refusal(&r));
        }
        serde_json::from_slice(&r.body)
            .map_err(|_| ProviderError::Retryable("YouTube's answer could not be read".into()))
    }

    /// Opens an upload; its address.
    async fn open_session(&self, token: &str, up: &Upload) -> Result<String, ProviderError> {
        let url = format!("{}/youtube/v3/videos", self.upload);
        let body = json!({ "snippet": up.snippet, "status": up.status });
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.post(&url)
                    .bearer_auth(token)
                    .query(&[("uploadType", "resumable"), ("part", "snippet,status")])
                    .header("X-Upload-Content-Length", up.size)
                    .header("X-Upload-Content-Type", "video/mp4")
                    .json(&body)
            })
            .await?;
        if r.status != 200 {
            return Err(refusal(&r));
        }
        r.header("location").ok_or_else(|| {
            ProviderError::BadBody("YouTube did not give an address for the upload".into())
        })
    }

    /// Sends `body` to the upload's address: a piece, or a question (empty).
    async fn session_put(
        &self,
        token: &str,
        up: &Upload,
        address: &str,
        range: String,
        body: Vec<u8>,
    ) -> Result<Session, ProviderError> {
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.put(address)
                    .bearer_auth(token)
                    .header("Content-Length", body.len())
                    .header("Content-Range", format!("bytes {range}/{}", up.size))
                    .body(body)
            })
            .await?;
        match r.status {
            // "Resume Incomplete": not a redirect.
            308 => Ok(Session::Open(received(&r))),
            200 | 201 => {
                let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                // Without an id the next question is answered with it again.
                let id = v["id"].as_str().ok_or_else(|| {
                    ProviderError::Retryable("YouTube's answer could not be read".into())
                })?;
                Ok(Session::Video(id.into()))
            }
            404 | 410 => Ok(Session::Expired),
            _ => Err(refusal(&r)),
        }
    }

    /// Asks an open upload what has arrived.
    async fn ask_session(&self, token: &str, up: &Upload) -> Result<Session, ProviderError> {
        let Some(address) = &up.session else {
            return Ok(Session::Expired);
        };
        self.session_put(token, up, address, "*".into(), Vec::new())
            .await
    }

    /// Sends pieces from where the upload stands.
    async fn send_pieces(
        &self,
        ctx: &ProviderContext,
        token: &str,
        mut up: Upload,
    ) -> Result<Upload, ProviderError> {
        let address = up.session.clone().unwrap_or_default();
        let may_send_last = up.last;
        let began = Instant::now();
        let video = MediaFile {
            path: up.file.clone(),
            mime: "video/mp4".into(),
            ..Default::default()
        };
        while began.elapsed() < SEND_FOR && !ctx.stop_requested() {
            let len = PIECE.min(up.size - up.sent);
            let end = up.sent + len;
            if end == up.size && !may_send_last {
                up.last = true;
                break;
            }
            up.check_file()?;
            let piece = ctx.media_chunk(&video, up.sent, len as usize).await?;
            // Checked again: the piece must come from the same file.
            up.check_file()?;
            let range = format!("{}-{}", up.sent, end - 1);
            match self.session_put(token, &up, &address, range, piece).await? {
                // It kept nothing: the next turn asks again.
                Session::Open(n) if n <= up.sent => break,
                Session::Open(n) => {
                    up.sent = n;
                    ctx.uploaded(up.sent, up.size);
                }
                Session::Video(id) => {
                    up.landed(id, ctx.now());
                    break;
                }
                // The next turn asks, and decides.
                Session::Expired => break,
            }
        }
        Ok(up)
    }

    /// One video, or `Null` when it isn't there.
    async fn video(&self, token: &str, part: &str, id: &str) -> Result<Value, ProviderError> {
        let v = self
            .read(token, "videos", &[("part", part), ("id", id)])
            .await?;
        Ok(v["items"][0].clone())
    }

    async fn set_thumbnail(
        &self,
        token: &str,
        id: &str,
        cover: &Cover,
    ) -> Result<(), ProviderError> {
        let image = tokio::fs::read(&cover.file).await.map_err(|_| {
            let file = file_name(&cover.file);
            ProviderError::BadBody(Msg::YoutubeFileGone { file }.into())
        })?;
        let url = format!("{}/youtube/v3/thumbnails/set", self.upload);
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.post(&url)
                    .bearer_auth(token)
                    .query(&[("videoId", id)])
                    .header("Content-Type", &cover.mime)
                    .body(image)
            })
            .await?;
        match r.status {
            200..=299 => Ok(()),
            _ => Err(refusal(&r)),
        }
    }

    /// Replaces a video's `snippet` and `status`. An unclear answer is
    /// settled by reading; `Unknown` when that fails too.
    async fn update_video(&self, token: &str, wanted: &Value) -> Result<(), ProviderError> {
        let url = format!("{}/youtube/v3/videos", self.api);
        let sent = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.put(&url)
                    .bearer_auth(token)
                    .query(&[("part", "snippet,status")])
                    .json(wanted)
            })
            .await;
        let unclear = match sent {
            Ok(r) if (200..300).contains(&r.status) => return Ok(()),
            Ok(r) => match refusal(&r) {
                ProviderError::Retryable(m) => m,
                e => return Err(e),
            },
            Err(ProviderError::Retryable(m)) => m,
            Err(e) => return Err(e),
        };
        let id = wanted["id"].as_str().unwrap_or_default();
        match self.video(token, "snippet,status", id).await {
            Ok(v) if same_video(&v, wanted) => Ok(()),
            Ok(_) => Err(ProviderError::Retryable(unclear)),
            Err(_) => Err(ProviderError::Unknown(unclear)),
        }
    }

    /// Sets the cover when it is a new one, and keeps in `meta` what came of
    /// it: the cover that is set, or a note for the person.
    async fn update_thumbnail(
        &self,
        token: &str,
        id: &str,
        cover: Option<Cover>,
        meta: &mut Value,
    ) -> Result<(), ProviderError> {
        if !meta.is_object() {
            *meta = json!({});
        }
        let Some(cover) = cover else {
            return Ok(());
        };
        let wanted = json!(cover);
        if meta["cover"] == wanted {
            return Ok(());
        }
        match self.set_thumbnail(token, id, &cover).await {
            Ok(()) => {
                meta["cover"] = wanted;
                meta.as_object_mut().expect("an object").remove("note");
                Ok(())
            }
            Err(ProviderError::BadBody(m)) => {
                meta["note"] = json!(thumbnail_refused(m));
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// Deletes a video. Already gone is fine; an unclear answer is settled
    /// by reading.
    async fn delete_video(&self, token: &str, id: &str) -> Result<(), ProviderError> {
        let url = format!("{}/youtube/v3/videos", self.api);
        let sent = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.delete(&url).bearer_auth(token).query(&[("id", id)])
            })
            .await;
        let e = match sent {
            Ok(r) if (200..300).contains(&r.status) || r.status == 404 => return Ok(()),
            Ok(r) => refusal(&r),
            Err(e) => e,
        };
        let ProviderError::Retryable(unclear) = e else {
            return Err(e);
        };
        match self.video(token, "status", id).await {
            Ok(v) if v.is_null() => Ok(()),
            Ok(_) => Err(ProviderError::Retryable(unclear)),
            Err(_) => Err(ProviderError::Unknown(unclear)),
        }
    }
}

/// How much has arrived: `Range: bytes=0-999` is 1000 bytes; none is none.
fn received(r: &HttpResponse) -> u64 {
    r.header("range")
        .and_then(|h| h.rsplit('-').next()?.trim().parse::<u64>().ok())
        .map_or(0, |last| last + 1)
}

fn refusal(r: &HttpResponse) -> ProviderError {
    super::http::refusal(r, classify)
}

/// Why YouTube turned a video down (`uploadStatus` `failed`, `rejected` or
/// `deleted`); `None` when it didn't.
fn turned_down(video: &Value) -> Option<String> {
    let s = &video["status"];
    let why = match s["uploadStatus"].as_str()? {
        "failed" => s["failureReason"].as_str().unwrap_or("failed"),
        "rejected" => s["rejectionReason"].as_str().unwrap_or("rejected"),
        "deleted" => {
            let platform = "YouTube".into();
            return Some(Msg::HeldGone { platform }.into());
        }
        _ => return None,
    };
    let m = match why {
        "codec" | "conversion" | "emptyFile" | "invalidFile" | "tooSmall" => Msg::YoutubeUnreadable,
        "uploadAborted" => Msg::YoutubeBrokeOff,
        "duplicate" => Msg::YoutubeDuplicate,
        "length" => Msg::YoutubeTooLong,
        "claim" | "copyright" | "trademark" => Msg::YoutubeCopyright,
        "inappropriate" | "legal" | "termsOfUse" => Msg::YoutubeRules,
        "uploaderAccountClosed" | "uploaderAccountSuspended" => Msg::YoutubeAccountClosed,
        other => Msg::YoutubeRejected {
            reason: other.into(),
        },
    };
    Some(m.into())
}

fn release(id: &str, meta: Value) -> Release {
    Release {
        id: id.into(),
        url: format!("https://www.youtube.com/watch?v={id}"),
        meta,
    }
}

/// The details of a video that Google tells but doesn't take back.
const READ_ONLY: [(&str, &[&str]); 2] = [
    (
        "snippet",
        &[
            "publishedAt",
            "channelId",
            "channelTitle",
            "thumbnails",
            "liveBroadcastContent",
            "localized",
        ],
    ),
    (
        "status",
        &[
            "uploadStatus",
            "failureReason",
            "rejectionReason",
            "madeForKids",
        ],
    ),
];

/// The change to send: all that was read (Google clears what is left out),
/// with what the person changed in the post over it. The rest may have been
/// changed in YouTube Studio, and stays.
fn changed(
    id: &str,
    read: &Value,
    was: &OutgoingPost,
    post: &OutgoingPost,
    publish_at: Option<DateTime<Utc>>,
) -> Value {
    let mut v = json!({ "id": id, "snippet": read["snippet"], "status": read["status"] });
    for (part, keys) in READ_ONLY {
        if let Some(p) = v[part].as_object_mut() {
            p.retain(|k, _| !keys.contains(&k.as_str()));
        }
    }
    let s = &mut v["snippet"];
    if title(&was.settings) != title(&post.settings) {
        s["title"] = json!(title(&post.settings));
    }
    if was.content != post.content {
        s["description"] = json!(post.content);
    }
    if tags_of(&was.settings) != tags_of(&post.settings) {
        s["tags"] = json!(tags_of(&post.settings));
    }
    if !s["categoryId"].is_string() {
        s["categoryId"] = json!(CATEGORY);
    }
    if let Some(s) = v["status"].as_object_mut() {
        s.remove("publishAt");
        if let Value::Object(mut ours) = status_of(&post.settings, publish_at) {
            // The AI label is always sent: YouTube doesn't tell it.
            if was.settings["madeForKids"] == post.settings["madeForKids"]
                && s.contains_key("selfDeclaredMadeForKids")
            {
                ours.remove("selfDeclaredMadeForKids");
            }
            s.extend(ours);
        }
    }
    v
}

/// Whether a video, as read, has the details of a change.
fn same_video(read: &Value, wanted: &Value) -> bool {
    let text = |v: &Value| {
        let t = v.as_str().unwrap_or_default().replace("\r\n", "\n");
        t.trim().to_string()
    };
    let tags = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let (a, b) = (&read["snippet"], &wanted["snippet"]);
    let (s, t) = (&read["status"], &wanted["status"]);
    text(&a["title"]) == text(&b["title"])
        && text(&a["description"]) == text(&b["description"])
        && tags(&a["tags"]) == tags(&b["tags"])
        && s["privacyStatus"] == t["privacyStatus"]
        && time(&s["publishAt"]) == time(&t["publishAt"])
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str()?.parse().ok()
}

/// Whether the video is out before its time. `held` is what Posta keeps of
/// it: an unlisted one is uploaded as it stays, so that alone says nothing.
fn is_out(video: &Value, held: &Release) -> bool {
    match video["status"]["privacyStatus"].as_str() {
        Some("public") => true,
        Some("unlisted") => held.meta[KEPT] != "unlisted",
        _ => false,
    }
}

/// In a held video's `meta`: `unlisted` or `private` when it was uploaded as
/// it stays, so YouTube has no publish time for it.
const KEPT: &str = "kept";

fn note_kept(meta: &mut Value, privacy: &str) {
    if let Some(m) = meta.as_object_mut() {
        m.remove(KEPT);
        if privacy != "public" {
            m.insert(KEPT.into(), json!(privacy));
        }
    }
}

/// The cover chosen for the video.
fn cover_of(video: &MediaFile) -> Option<Cover> {
    let c = video.thumbnail.as_ref()?;
    Some(Cover {
        file: c.path.clone(),
        mime: c.mime.clone(),
        modified: file_state(&c.path).map_or(0, |(_, at)| at),
    })
}

/// The post's own part of a video's `status`.
fn status_of(settings: &Value, publish_at: Option<DateTime<Utc>>) -> Value {
    let mut s = json!({
        "privacyStatus": privacy(settings),
        "selfDeclaredMadeForKids": settings["madeForKids"] == "yes",
        "containsSyntheticMedia": settings["ai"] == true,
    });
    // YouTube makes a video public at its publish time, whatever it was.
    if let Some(at) = publish_at.filter(|_| privacy(settings) == "public") {
        s["privacyStatus"] = json!("private");
        s["publishAt"] = json!(at.to_rfc3339_opts(SecondsFormat::Secs, true));
    }
    s
}

/// The `reason` of a Google error, the part meant for programs.
fn reason(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    v["error"]["errors"][0]["reason"].as_str().map(String::from)
}

fn classify(body: &str, status: u16) -> Option<Classified> {
    let bad = |m: Msg| Some(Classified::BadBody(m.into()));
    match reason(body).as_deref() {
        Some("accessNotConfigured") => bad(Msg::YoutubeApiOff),
        Some("youtubeSignupRequired") => bad(Msg::YoutubeNoChannel),
        Some("quotaExceeded" | "dailyLimitExceeded") => bad(Msg::YoutubeDailyLimit),
        Some("uploadLimitExceeded") => bad(Msg::YoutubeChannelLimit),
        Some("rateLimitExceeded" | "userRateLimitExceeded") => {
            Some(Classified::Retry(platform_message(body)))
        }
        _ if status == 401 => Some(Classified::RefreshToken("the sign-in expired".into())),
        _ => None,
    }
}

/// The post's tags: one text field, separated by commas.
pub fn tags_of(settings: &Value) -> Vec<String> {
    settings["tags"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// The tags' length as Google counts it: a comma between tags, and quotes
/// around a tag with a space.
pub fn tags_len(tags: &[String]) -> usize {
    let each = |t: &String| t.chars().count() + if t.contains(' ') { 2 } else { 0 };
    tags.iter().map(each).sum::<usize>() + tags.len().saturating_sub(1)
}

fn title(settings: &Value) -> &str {
    settings["title"].as_str().unwrap_or_default().trim()
}

/// `public`, `unlisted` or `private`.
fn privacy(settings: &Value) -> &str {
    match settings["privacy"].as_str() {
        Some(p) if !p.is_empty() => p,
        _ => "public",
    }
}

#[async_trait]
impl Provider for Youtube {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "YouTube".into(),
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, None),
                FieldSpec::new("client_secret", "Client secret", FieldKind::Password, None),
            ],
            max_length: MAX_LENGTH,
            supports_threads: false,
            supports_media: true,
            ..Default::default()
        }
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new("title", "Title", SettingKind::Text)
                .required()
                .max_length(MAX_TITLE),
            SettingField::new("privacy", "Who can watch", SettingKind::Select)
                .option("public", "Public")
                .option("unlisted", "Unlisted")
                .option("private", "Private")
                .default_value(json!("public"))
                .hint("YouTube can only time public videos. A scheduled unlisted video's link works as soon as Posta has uploaded it, before its time."),
            // A legal declaration, so there is no default.
            SettingField::new("madeForKids", "Made for kids", SettingKind::Select)
                .required()
                .option("no", "No")
                .option("yes", "Yes")
                .hint("YouTube asks this for every video. Say yes when children are the audience."),
            SettingField::new("tags", "Tags", SettingKind::Text).hint("Separate tags with commas"),
            SettingField::new(
                "ai",
                "Altered or AI content that looks real",
                SettingKind::Checkbox,
            )
            .default_value(json!(false)),
        ]
    }

    /// YouTube holds a public video until its time. It has no time for the
    /// others, so they are uploaded ahead as they stay: private is seen by
    /// nobody, unlisted by whoever has the link. The 15 minutes leave room
    /// for the upload.
    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        Some(PlatformScheduling {
            min_lead_minutes: 15,
            max_lead_minutes: 365 * 24 * 60,
        })
    }

    /// YouTube's API could, but a published post stays as it is in Posta.
    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: false,
            reason: Some(Msg::YoutubeNoEdit.into()),
            replies: false,
        }
    }

    /// Later repeats would not be on YouTube with the computer off, and each
    /// would upload the same video again.
    fn repeats(&self) -> bool {
        false
    }

    /// "12 hours" and "256 GB" (more than Posta takes in).
    fn video_limits(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> VideoLimits {
        VideoLimits {
            bytes: None,
            minutes: Some(720),
        }
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        let [video] = post.media.as_slice() else {
            return Err(Msg::YoutubeNeedsVideo.into());
        };
        if video.mime != "video/mp4" {
            return Err(Msg::YoutubeNeedsVideo.into());
        }
        if title(&post.settings).contains(['<', '>']) {
            return Err(Msg::YoutubeTitleCharacters.into());
        }
        if post.content.contains(['<', '>']) {
            return Err(Msg::YoutubeTextCharacters.into());
        }
        let count = tags_len(&tags_of(&post.settings));
        if count > MAX_TAGS {
            return Err(Msg::YoutubeTagsTooLong { count }.into());
        }
        if let Some(cover) = &video.thumbnail
            && !["image/jpeg", "image/png"].contains(&cover.mime.as_str())
        {
            return Err(Msg::YoutubeCoverType.into());
        }
        Ok(())
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let query = [("part", "snippet"), ("mine", "true")];
        let v = self.read(&tokens.access_token, "channels", &query).await?;
        let channel = &v["items"][0];
        let Some(id) = channel["id"].as_str() else {
            return Err(ProviderError::BadBody(Msg::YoutubeNoChannel.into()));
        };
        let s = &channel["snippet"];
        let text = |v: &Value| v.as_str().map(String::from);
        Ok(Connected {
            account: AccountDetails {
                external_id: id.into(),
                name: text(&s["title"]).unwrap_or_default(),
                username: text(&s["customUrl"]),
                avatar_url: text(&s["thumbnails"]["medium"]["url"])
                    .or_else(|| text(&s["thumbnails"]["default"]["url"])),
            },
            secrets: tokens.into_secrets(ctx.now()),
        })
    }

    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        oauth::refresh_secrets(ctx.http(), &self.spec(), secrets, ctx.now())
            .await
            .map_err(|e| match e {
                ProviderError::Disconnected(_) => {
                    ProviderError::Disconnected(Msg::YoutubeSignInEnded.into())
                }
                e => e,
            })
    }

    /// Asks nothing of YouTube: the first `finalize` opens the upload, so
    /// every step after this one can be repeated.
    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        _secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        self.validate(post, false).map_err(ProviderError::BadBody)?;
        let video = &post.media[0];
        ctx.media_len(video)?;
        let (size, modified) = file_state(&video.path).unwrap_or_default();
        let up = Upload {
            file: video.path.clone(),
            size,
            modified,
            snippet: json!({
                "title": title(&post.settings),
                "description": post.content,
                "tags": tags_of(&post.settings),
                "categoryId": CATEGORY,
            }),
            status: status_of(&post.settings, ctx.scheduled_for()),
            thumbnail: cover_of(video),
            session: None,
            sent: 0,
            last: false,
            video: None,
            landed_at: None,
        };
        Ok(PublishResult::Pending(up.data()))
    }

    async fn check_status(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let mut up = Upload::of(pending)?;
        if up.session.is_none() {
            return Ok(PendingCheck::Ready(up.data()));
        }
        let token = oauth::access_token(secrets)?;
        if up.video.is_none() {
            match self.ask_session(token, &up).await? {
                Session::Open(sent) => {
                    up.sent = sent;
                    return Ok(PendingCheck::Ready(up.data()));
                }
                Session::Video(id) => up.landed(id, ctx.now()),
                Session::Expired if up.last => {
                    return Err(ProviderError::Unknown(Msg::YoutubeSessionGone.into()));
                }
                // The last piece was never sent, so there is no video.
                Session::Expired => {
                    up.session = None;
                    up.sent = 0;
                    return Ok(PendingCheck::Ready(up.data()));
                }
            }
        }
        let id = up.video.clone().unwrap_or_default();
        let video = self.video(token, "status", &id).await?;
        if let Some(why) = turned_down(&video) {
            return Ok(PendingCheck::Failed(why));
        }
        let processed = video["status"]["uploadStatus"] == "processed";
        if !processed && !up.waited_enough(ctx.now()) {
            return Ok(PendingCheck::Pending(up.data()));
        }
        if video.is_null() {
            let platform = "YouTube".into();
            return Ok(PendingCheck::Failed(Msg::HeldGone { platform }.into()));
        }
        Ok(match up.thumbnail {
            Some(_) => PendingCheck::Ready(up.data()),
            None => PendingCheck::Completed(release(&id, up.meta(ctx))),
        })
    }

    async fn finalize(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let mut up = Upload::of(pending)?;
        let token = oauth::access_token(secrets)?;
        if let Some(id) = &up.video {
            let mut meta = up.meta(ctx);
            let cover = up.thumbnail.clone();
            match self.update_thumbnail(token, id, cover, &mut meta).await {
                Ok(()) => {}
                // Trouble that lasts: the video is there all the same.
                Err(ProviderError::Retryable(m)) if up.waited_enough(ctx.now()) => {
                    meta["note"] = json!(thumbnail_refused(m));
                }
                Err(e) => return Err(e),
            }
            return Ok(PendingCheck::Completed(release(id, meta)));
        }
        if ctx.stop_requested() {
            return Ok(PendingCheck::Pending(up.data()));
        }
        // The check before this found the upload incomplete, so there is no
        // video, and the right file is needed to go on.
        if let Err(ProviderError::BadBody(why)) = up.check_file() {
            return Ok(PendingCheck::Failed(why));
        }
        if up.session.is_none() {
            up.session = Some(self.open_session(token, &up).await?);
        } else {
            up = self.send_pieces(ctx, token, up).await?;
        }
        Ok(PendingCheck::Pending(up.data()))
    }

    fn pending_check_after(&self, pending: &Value) -> Option<Duration> {
        let landed = pending["video"].is_string();
        Some(Duration::from_secs(if landed { 10 } else { 1 }))
    }

    fn upload_progress(&self, pending: &Value) -> Option<UploadProgress> {
        let up = Upload::of(pending).ok()?;
        Some(UploadProgress {
            sent: up.sent,
            total: up.size,
            may_exist: up.last || up.video.is_some(),
        })
    }

    async fn abandon_upload(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<Abandoned, ProviderError> {
        let up = Upload::of(pending)?;
        if !up.last && up.video.is_none() {
            return Ok(Abandoned::Nothing);
        }
        let token = oauth::access_token(secrets)?;
        let id = match &up.video {
            Some(id) => id.clone(),
            None => match self.ask_session(token, &up).await? {
                Session::Open(_) => return Ok(Abandoned::Nothing),
                Session::Video(id) => id,
                Session::Expired => {
                    return Err(ProviderError::Unknown(Msg::YoutubeSessionGone.into()));
                }
            },
        };
        let video = self.video(token, "status", &id).await?;
        // One that YouTube turned down is seen by nobody, whatever it says.
        if video["status"]["privacyStatus"] == "public" && turned_down(&video).is_none() {
            return Ok(Abandoned::AlreadyPublic(release(&id, json!({}))));
        }
        self.delete_video(token, &id).await?;
        Ok(Abandoned::Nothing)
    }

    fn manages_held(&self) -> bool {
        true
    }

    /// An unlisted video may have been watched, and YouTube takes a publish
    /// time only for one that never was; its link should stop working too.
    fn can_change_held(&self, was: &Value, new: &Value) -> bool {
        privacy(was) != "unlisted" || privacy(new) == "unlisted"
    }

    async fn change_held(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        held: &Release,
        was: &OutgoingPost,
        post: &OutgoingPost,
        publish_at: Option<DateTime<Utc>>,
    ) -> Result<HeldResult, ProviderError> {
        let token = oauth::access_token(secrets)?;
        let video = self.video(token, "snippet,status", &held.id).await?;
        if video.is_null() {
            let platform = "YouTube".into();
            return Err(ProviderError::BadBody(Msg::HeldGone { platform }.into()));
        }
        if let Some(why) = turned_down(&video) {
            return Err(ProviderError::BadBody(why));
        }
        if is_out(&video, held) {
            return Ok(HeldResult::AlreadyPublic(held.clone()));
        }
        let wanted = changed(&held.id, &video, was, post, publish_at);
        self.update_video(token, &wanted).await?;
        let mut meta = held.meta.clone();
        note_kept(&mut meta, privacy(&post.settings));
        let cover = post.media.first().and_then(cover_of);
        match self
            .update_thumbnail(token, &held.id, cover, &mut meta)
            .await
        {
            Ok(()) => {}
            // The change itself is made.
            Err(ProviderError::Retryable(m)) => meta["note"] = json!(thumbnail_refused(m)),
            Err(e) => return Err(e),
        }
        Ok(HeldResult::Done(release(&held.id, meta)))
    }

    async fn held_state(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        held: &Release,
    ) -> Result<HeldState, ProviderError> {
        let token = oauth::access_token(secrets)?;
        let video = self.video(token, "snippet,status", &held.id).await?;
        if video.is_null() {
            return Ok(HeldState::Gone);
        }
        if let Some(why) = turned_down(&video) {
            return Ok(HeldState::Rejected(why));
        }
        if is_out(&video, held) {
            return Ok(HeldState::Public {
                release: held.clone(),
                at: time(&video["snippet"]["publishedAt"]),
            });
        }
        Ok(match time(&video["status"]["publishAt"]) {
            Some(at) => HeldState::Held(at),
            None if held.meta[KEPT].is_string() => HeldState::Public {
                release: held.clone(),
                at: None,
            },
            None => HeldState::Unscheduled,
        })
    }

    async fn cancel_held(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        held: &Release,
    ) -> Result<HeldResult, ProviderError> {
        let token = oauth::access_token(secrets)?;
        let video = self.video(token, "status", &held.id).await?;
        if video.is_null() {
            return Ok(HeldResult::Done(held.clone()));
        }
        if is_out(&video, held) && turned_down(&video).is_none() {
            return Ok(HeldResult::AlreadyPublic(held.clone()));
        }
        self.delete_video(token, &held.id).await?;
        Ok(HeldResult::Done(held.clone()))
    }
}

fn thumbnail_refused(detail: String) -> String {
    Msg::YoutubeThumbnailRefused {
        detail: detail.into(),
    }
    .into()
}
