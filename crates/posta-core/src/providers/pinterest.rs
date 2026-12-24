//! Pinterest: pictures, carousels and videos on a board, ported from
//! Postiz's `pinterest.provider.ts`.
//!
//! One provider, registered twice. Pinterest refuses pins on its normal
//! address until it has approved the person's app ("Standard access"); an
//! app that waits for that ("Trial access") works only in Pinterest's test
//! area, which has its own address and its own sign-in, and no video.
//! `pinterest` and `pinterest-sandbox` differ in the address, the name and
//! the video rule, and share the saved app.
//!
//! Checked against Pinterest's API description 5.32.0 on 2026-12-22 (not
//! live yet):
//!
//! | Request | Use |
//! |---|---|
//! | `https://www.pinterest.com/oauth/` | browser sign-in, both sides |
//! | `POST /v5/oauth/token` (form, HTTP Basic) | code exchange and renewal |
//! | `GET /v5/user_account` | the signed-in account |
//! | `GET /v5/boards?page_size=250&bookmark=` | the boards, page by page |
//! | `POST /v5/pins` | the pin, pictures inside it in Base64 |
//! | `POST /v5/media` | where to upload a video, and what to send along |
//! | `POST {upload_url}` (form, no sign-in) | the video, streamed |
//! | `GET /v5/media/{id}` | whether Pinterest has processed it |
//!
//! **A pin is never created twice.** Pinterest has no way to recognise a
//! repeat, so an unclear answer to `POST /v5/pins` means the post needs
//! review. A video that was uploaded without a pin is seen by nobody, so
//! those requests are safe to repeat.
//!
//! Differences from Postiz, on purpose: each renewal's new refresh token is
//! saved (Postiz keeps the first), every page of boards is read, the text
//! can have 800 characters (Pinterest's limit; Postiz stops at 500), and the
//! dominant colour is not asked for.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient, HttpResponse, platform_message, refusal};
use super::tiktok::photo_dims;
use super::{
    AccountDetails, Connected, Editor, MediaFile, OutgoingPost, PendingCheck, Provider,
    ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, Secrets,
};
use crate::messages::Msg;
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenAuth, TokenSet};
use crate::types::{
    ConnectionMethod, FieldKind, FieldSpec, ProviderInfo, SettingField, SettingKind, ToolSpec,
};

pub const ID: &str = "pinterest";
pub const SANDBOX_ID: &str = "pinterest-sandbox";
/// `PinCreate` in Pinterest's API description.
pub const MAX_TITLE: usize = 100;
pub const MAX_LENGTH: usize = 800;
pub const MAX_LINK: usize = 2048;
pub const MAX_ALT: usize = 500;
/// A carousel has 2 to 5 pictures.
pub const MAX_CAROUSEL: usize = 5;
/// The relay holds the whole form in memory while it sends a video.
const RELAY_MAX_VIDEO: u64 = 40 * 1024 * 1024;
/// `MediaUploadParameters` in Pinterest's API description. A relay can pass on
/// only what its plan names.
const UPLOAD_FIELDS: &[&str] = &[
    "Content-Type",
    "key",
    "policy",
    "x-amz-algorithm",
    "x-amz-credential",
    "x-amz-date",
    "x-amz-security-token",
    "x-amz-signature",
];
/// The texts `classify` knows as refusals, for the relay.
const REFUSALS: &[&str] = &[
    "PINNER_DATA_ACCESS_DENIED",
    "Trial access",
    "You are not permitted to access that resource",
    "Board not found",
    "We blocked this link because it may lead to spam",
];
/// For the upload of a whole video in one request. Shorter than the 30
/// minutes the scheduler gives a post.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(25 * 60);
pub const SCOPES: &[&str] = &[
    "boards:read",
    "boards:write",
    "pins:read",
    "pins:write",
    "user_accounts:read",
];
/// 5,000 boards.
const MAX_BOARD_PAGES: usize = 20;

pub struct Pinterest {
    http: HttpClient,
    /// With `/v5`.
    api: String,
    /// Pinterest's test area.
    sandbox: bool,
}

pub fn register(env: &ProviderEnv) -> Vec<Arc<dyn Provider>> {
    vec![
        Arc::new(Pinterest::new(env.http.clone())),
        Arc::new(Pinterest::sandbox(env.http.clone())),
    ]
}

impl Pinterest {
    /// For an app with Standard access.
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://api.pinterest.com/v5".into(),
            sandbox: false,
        }
    }

    /// Pinterest's test area, for an app with Trial access.
    pub fn sandbox(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://api-sandbox.pinterest.com/v5".into(),
            sandbox: true,
        }
    }

    /// Another address, `/v5` included (tests).
    pub fn api(mut self, url: &str) -> Self {
        self.api = url.trim_end_matches('/').into();
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut s = OAuthSpec::new(
            "https://www.pinterest.com/oauth/",
            &format!("{}/oauth/token", self.api),
            SCOPES,
            Pkce::None,
            RedirectStyle::sign_in_page(),
        );
        s.scope_separator = ",".into();
        s.token_auth = TokenAuth::Basic;
        // Without it, apps made before 25 September 2025 are asked for a kind
        // of refresh token Pinterest no longer supports. Others ignore it.
        s.extra_token_params = vec![("continuous_refresh".into(), "true".into())];
        s
    }

    /// One read, answered as JSON.
    async fn read(
        &self,
        token: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, ProviderError> {
        let url = format!("{}/{path}", self.api);
        self.http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).bearer_auth(token).query(query)
            })
            .await
    }

    /// Uploads a video; its number at Pinterest.
    async fn upload(
        &self,
        ctx: &ProviderContext,
        token: &str,
        video: &MediaFile,
    ) -> Result<String, ProviderError> {
        let size = ctx.media_len(video)?;
        let url = format!("{}/media", self.api);
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.post(&url)
                    .bearer_auth(token)
                    .json(&json!({ "media_type": "video" }))
            })
            .await?;
        if !(200..300).contains(&r.status) {
            return Err(refusal(&r, classify));
        }
        let v: Value = r.json().unwrap_or_default();
        let (Some(id), Some(to)) = (v["media_id"].as_str(), v["upload_url"].as_str()) else {
            return Err(ProviderError::Retryable(
                "Pinterest did not say where to upload the video".into(),
            ));
        };
        // Everything Pinterest names is passed on, and the file comes last:
        // the file server ignores what follows it.
        let mut form = reqwest::multipart::Form::new();
        for (name, value) in v["upload_parameters"].as_object().into_iter().flatten() {
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), String::from);
            form = form.text(name.clone(), value);
        }
        let unreadable = |e: std::io::Error| {
            ProviderError::BadBody(format!(
                "could not read the media file {}: {e}",
                video.path.display()
            ))
        };
        let file = tokio::fs::File::open(&video.path)
            .await
            .map_err(unreadable)?;
        let part = reqwest::multipart::Part::stream_with_length(file, size)
            .file_name("video.mp4")
            .mime_str(&video.mime)
            .map_err(|e| ProviderError::BadBody(e.to_string()))?;
        let form = form.part("file", part);
        // No sign-in: the address and the fields carry the permission.
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                c.post(to).timeout(UPLOAD_TIMEOUT).multipart(form)
            })
            .await?;
        match r.status {
            200..300 => Ok(id.into()),
            _ => Err(file_refusal(&r)),
        }
    }

    /// Creates a pin, once.
    async fn create_pin(&self, token: &str, pin: &Value) -> Result<Release, ProviderError> {
        let url = format!("{}/pins", self.api);
        let v: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| {
                c.post(&url).bearer_auth(token).json(pin)
            })
            .await?;
        let id = v["id"].as_str().ok_or_else(|| {
            ProviderError::Unknown("Pinterest's answer did not name the new pin".into())
        })?;
        Ok(Release {
            id: id.into(),
            url: format!("https://www.pinterest.com/pin/{id}/"),
            meta: Value::Null,
        })
    }

    /// The account's boards as the choices of a setting.
    async fn boards(&self, token: &str) -> Result<Value, ProviderError> {
        let mut boards = Vec::new();
        let mut bookmark = String::new();
        for _ in 0..MAX_BOARD_PAGES {
            let mut query = vec![("page_size", "250")];
            if !bookmark.is_empty() {
                query.push(("bookmark", &bookmark));
            }
            let v = self.read(token, "boards", &query).await?;
            for b in v["items"].as_array().into_iter().flatten() {
                boards.push(json!({ "value": b["id"], "label": b["name"] }));
            }
            match v["bookmark"].as_str() {
                Some(next) if !next.is_empty() => bookmark = next.into(),
                _ => break,
            }
        }
        Ok(Value::Array(boards))
    }
}

/// A video that is uploaded, until its pin is made.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Upload {
    media_id: String,
    /// The pin without its video.
    pin: Value,
    cover: Cover,
    /// The pin is being created. Stored before it is, so that seeing it again
    /// means that Posta was stopped meanwhile.
    #[serde(default)]
    attempting: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Cover {
    Picture { path: PathBuf, mime: String },
    Second(u64),
}

impl Cover {
    fn of(video: &MediaFile) -> Self {
        match &video.thumbnail {
            Some(m) => Self::Picture {
                path: m.path.clone(),
                mime: m.mime.clone(),
            },
            None => Self::Second(video.thumbnail_ms.unwrap_or(0) / 1000),
        }
    }
}

impl Upload {
    fn read(pending: &Value) -> Result<Self, ProviderError> {
        serde_json::from_value(pending.clone())
            .map_err(|e| ProviderError::Unknown(format!("the stored upload can't be read: {e}")))
    }

    fn save(&self) -> Value {
        json!(self)
    }
}

/// Why the file server (Amazon S3) refused the video: its answer is XML.
fn file_refusal(r: &HttpResponse) -> ProviderError {
    let body = r.text();
    let message = body
        .split_once("<Message>")
        .and_then(|(_, rest)| rest.split_once("</Message>"))
        .map_or_else(|| platform_message(&body), |(m, _)| m.to_string());
    let message = Msg::PinterestFileRefused {
        detail: message.into(),
    };
    match r.status >= 500 || [408, 429].contains(&r.status) {
        true => ProviderError::Retryable(message.into()),
        false => ProviderError::BadBody(message.into()),
    }
}

fn is_video(m: &MediaFile) -> bool {
    m.mime.starts_with("video/")
}

fn setting<'a>(settings: &'a Value, key: &str) -> &'a str {
    settings[key].as_str().unwrap_or_default().trim()
}

fn check_pictures(pictures: &[MediaFile]) -> Result<(), Msg> {
    if pictures.len() > MAX_CAROUSEL {
        return Err(Msg::PinterestTooManyPictures {
            max: MAX_CAROUSEL,
            count: pictures.len(),
        });
    }
    if pictures.iter().any(|m| m.mime == "image/gif") {
        return Err(Msg::PinterestNoGif);
    }
    // A picture that can't be read is left to Pinterest.
    let size = |m: &MediaFile| photo_dims(m).map(|(w, h)| format!("{w}x{h}"));
    if let Some(first) = pictures.first().and_then(size) {
        for (i, m) in pictures.iter().enumerate() {
            if let Some(other) = size(m)
                && other != first
            {
                return Err(Msg::PinterestSizes {
                    first,
                    n: i + 1,
                    other,
                });
            }
        }
    }
    Ok(())
}

/// The pin to create. Empty details are left out.
fn pin_body(text: &str, settings: &Value, alt: Option<&str>, media_source: Value) -> Value {
    let mut pin = json!({ "board_id": setting(settings, "board") });
    for (key, text) in [
        ("title", setting(settings, "title")),
        ("description", text),
        ("link", setting(settings, "link")),
        ("alt_text", alt.unwrap_or_default()),
    ] {
        if !text.trim().is_empty() {
            pin[key] = json!(text);
        }
    }
    pin["media_source"] = media_source;
    pin
}

/// A picture as Pinterest takes it: its type and its bytes in Base64. Only
/// JPEG and PNG are listed, so anything else becomes JPEG.
async fn picture(ctx: &ProviderContext, m: &MediaFile) -> Result<(String, String), ProviderError> {
    let bytes = ctx.media_bytes(m).await?;
    if ["image/jpeg", "image/png"].contains(&m.mime.as_str()) {
        return Ok((m.mime.clone(), STANDARD.encode(bytes)));
    }
    let bytes = super::instagram::to_jpeg(&bytes)
        .map_err(|e| ProviderError::BadBody(format!("could not read the picture: {e}")))?;
    Ok(("image/jpeg".into(), STANDARD.encode(bytes)))
}

/// Pinterest's texts, most from Postiz's `handleErrors`. Two of Postiz's are
/// left out because Posta checks for them first: too many pictures, and a
/// video without a cover.
fn classify(body: &str, _status: u16) -> Option<Classified> {
    let bad = |m: Msg| Some(Classified::BadBody(m.into()));
    let has = |s: &str| body.contains(s);
    if has("PINNER_DATA_ACCESS_DENIED") {
        return bad(Msg::PinterestNeedsBusiness);
    }
    // Code 29. It has other reasons too, which Pinterest's own words name.
    if has("Trial access") {
        return bad(Msg::PinterestTrialApp);
    }
    if has("You are not permitted to access that resource") {
        return bad(Msg::PinterestBoardNotAllowed);
    }
    if has("Board not found") {
        return bad(Msg::PinterestBoardGone);
    }
    if has("We blocked this link because it may lead to spam") {
        return bad(Msg::PinterestLinkBlocked);
    }
    if has("does not match '^") && has("d+$'") {
        return bad(Msg::PinterestBoardNumber);
    }
    // Postiz sends the pin again here; it may have been created.
    if has("Something went wrong on our end") {
        return Some(Classified::Unclear(platform_message(body)));
    }
    if has("Unable to reach the URL") {
        return Some(Classified::Retry(platform_message(body)));
    }
    None
}

#[async_trait]
impl Provider for Pinterest {
    fn info(&self) -> ProviderInfo {
        let (id, name) = match self.sandbox {
            false => (ID, "Pinterest"),
            true => (SANDBOX_ID, "Pinterest test area"),
        };
        ProviderInfo {
            id: id.into(),
            name: name.into(),
            fields: vec![
                FieldSpec::new("client_id", "App ID", FieldKind::Text, None),
                FieldSpec::new("client_secret", "App secret key", FieldKind::Password, None),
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

    fn connection_method(&self) -> Option<ConnectionMethod> {
        let (label, description, rank) = match self.sandbox {
            false => (
                "My app has Standard access",
                "Pinterest has approved your app. Pins are public.",
                1,
            ),
            true => (
                "My app has Trial access",
                "For a new app that Pinterest hasn't approved yet. Pins go to Pinterest's test area, where only you see them. Pictures only, no video.",
                2,
            ),
        };
        Some(ConnectionMethod {
            group: ID.into(),
            label: label.into(),
            description: description.into(),
            rank,
        })
    }

    fn shares_app_with(&self) -> Option<&'static str> {
        // Both ways: a new app starts in the test area, and is the same app
        // once Pinterest gives it Standard access.
        Some(if self.sandbox { ID } else { SANDBOX_ID })
    }

    /// The access token lasts 30 days and the refresh token 60: renewed once
    /// a week, a channel survives Posta being closed for over 50 days.
    fn renew_idle(&self) -> Option<chrono::Duration> {
        Some(chrono::Duration::days(23))
    }

    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new("board", "Board", SettingKind::Select)
                .required()
                .options_tool("boards"),
            SettingField::new("title", "Title", SettingKind::Text).max_length(MAX_TITLE),
            SettingField::new("link", "Link", SettingKind::Text)
                .max_length(MAX_LINK)
                .hint("The page that opens when someone clicks the pin"),
        ]
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec::new("boards", "The account's boards")]
    }

    async fn run_tool(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        name: &str,
        _args: &Value,
    ) -> Result<Value, ProviderError> {
        match name {
            "boards" => self.boards(oauth::access_token(secrets)?).await,
            _ => Err(ProviderError::BadBody(format!("unknown tool `{name}`"))),
        }
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        // Pinterest names a board only by its number (Postiz `PinterestSettingsDto`).
        if !setting(&post.settings, "board")
            .bytes()
            .all(|b| b.is_ascii_digit())
        {
            return Err(Msg::PinterestBoardNumber.into());
        }
        let link = setting(&post.settings, "link");
        let is_web = |u: reqwest::Url| ["http", "https"].contains(&u.scheme());
        if !link.is_empty() && !reqwest::Url::parse(link).is_ok_and(is_web) {
            return Err(Msg::PinterestLink.into());
        }
        let videos = post.media.iter().filter(|m| is_video(m)).count();
        match (videos, post.media.len()) {
            (_, 0) => Err(Msg::PinterestNeedsMedia.into()),
            (0, _) => check_pictures(&post.media).map_err(Into::into),
            _ if self.sandbox => Err(Msg::PinterestNoTestVideo.into()),
            (1, 1) => Ok(()),
            (n, all) if n == all => Err(Msg::PinterestOneVideo.into()),
            _ => Err(Msg::PinterestPicturesOrVideo.into()),
        }
    }

    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        self.validate(post, false).map_err(ProviderError::BadBody)?;
        let token = oauth::access_token(secrets)?;
        let alt = post.media.first().and_then(|m| m.alt.as_deref());
        if let Some(video) = post.media.first().filter(|m| is_video(m)) {
            let up = Upload {
                media_id: self.upload(ctx, token, video).await?,
                pin: pin_body(&post.content, &post.settings, alt, Value::Null),
                cover: Cover::of(video),
                attempting: false,
            };
            return Ok(PublishResult::Pending(up.save()));
        }
        let mut items = Vec::new();
        for m in &post.media {
            items.push(picture(ctx, m).await?);
        }
        let source = match items.as_slice() {
            [(kind, data)] => json!({
                "source_type": "image_base64", "content_type": kind, "data": data
            }),
            _ => json!({
                "source_type": "multiple_image_base64",
                "items": items
                    .iter()
                    .map(|(kind, data)| json!({ "content_type": kind, "data": data }))
                    .collect::<Vec<_>>(),
            }),
        };
        let pin = pin_body(&post.content, &post.settings, alt, source);
        Ok(PublishResult::Done(self.create_pin(token, &pin).await?))
    }

    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let mut up = Upload::read(pending)?;
        if up.attempting {
            return Err(ProviderError::Unknown(Msg::PinterestMaybePosted.into()));
        }
        let token = oauth::access_token(secrets)?;
        let url = format!("{}/media/{}", self.api, up.media_id);
        let r = self
            .http
            .send_once_effect(Effect::Safe, |c| c.get(&url).bearer_auth(token))
            .await?;
        if !(200..300).contains(&r.status) {
            return Err(refusal(&r, classify));
        }
        let v: Value = r.json().unwrap_or_default();
        Ok(match v["status"].as_str() {
            Some("succeeded") => {
                up.attempting = true;
                PendingCheck::Ready(up.save())
            }
            Some("failed") => PendingCheck::Failed(Msg::PinterestNotProcessed.into()),
            _ => PendingCheck::Pending(up.save()),
        })
    }

    async fn finalize(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let mut up = Upload::read(pending)?;
        let token = oauth::access_token(secrets)?;
        let mut source = json!({ "source_type": "video_id", "media_id": up.media_id });
        match &up.cover {
            Cover::Picture { path, mime } => {
                let cover = MediaFile {
                    path: path.clone(),
                    mime: mime.clone(),
                    alt: None,
                    width: None,
                    height: None,
                    thumbnail: None,
                    thumbnail_ms: None,
                };
                let (kind, data) = picture(ctx, &cover).await?;
                source["cover_image_content_type"] = json!(kind);
                source["cover_image_data"] = json!(data);
            }
            Cover::Second(s) => source["cover_image_key_frame_time"] = json!(s),
        }
        let mut pin = up.pin.clone();
        pin["media_source"] = source;
        match self.create_pin(token, &pin).await {
            Ok(r) => Ok(PendingCheck::Completed(r)),
            // Nothing was created: the connection was never made, or the
            // sign-in has expired, which the next check finds and renews.
            Err(ProviderError::Retryable(_) | ProviderError::RefreshToken) => {
                up.attempting = false;
                Ok(PendingCheck::Pending(up.save()))
            }
            Err(e) => Err(e),
        }
    }

    /// With the computer off: pictures as links to the relay's own copies,
    /// which Pinterest reads while it makes the pin; a video as here, uploaded,
    /// waited for and pinned.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::*;
        let [post] = input.posts.as_slice() else {
            return Err("a pin has no replies".into());
        };
        let Some(first) = post.media.first() else {
            return Err(Msg::PinterestNeedsMedia.into());
        };
        input.media_allowed()?;
        let convert = |mime: &str| match mime {
            "image/jpeg" | "image/png" => MediaConvert::None,
            _ => MediaConvert::Jpeg,
        };
        let mut parts = RelayParts::default();
        let mut steps = Vec::new();
        let source = if first.mime.starts_with("video/") {
            if first.size > RELAY_MAX_VIDEO {
                return Err(Msg::RelayMediaTooBig {
                    platform: "Pinterest".into(),
                    limit: "40 MB".into(),
                }
                .into());
            }
            let file = parts.use_media(0, 0, MediaConvert::None);
            let part = |name: &str, value, media| Part {
                name: name.into(),
                value,
                media,
                filename: media.map(|_| "video.mp4".into()),
            };
            let var = |field: &str| field.to_lowercase().replace('-', "_");
            let mut register = Step::new(
                "register",
                StepEffect::Safe,
                Request::new("POST", format!("{}/media", self.api))
                    .bearer()
                    .json(json!({ "media_type": "video" })),
            )
            .extract("media_id", "/media_id")
            .extract("upload_url", "/upload_url");
            let mut form = Vec::new();
            for field in UPLOAD_FIELDS {
                let var = var(field);
                register = register.extract(&var, &format!("/upload_parameters/{field}"));
                form.push(part(field, Some(format!("{{{{v.{var}}}}}")), None));
            }
            form.push(part("file", None, Some(file)));
            // No sign-in: the address and the fields carry the permission.
            let mut upload = Request::new("POST", "{{v.upload_url}}");
            upload.body = Body::Multipart { parts: form };
            let state = Request::new("GET", format!("{}/media/{{{{v.media_id}}}}", self.api));
            steps.push(register);
            steps.push(Step::new("upload", StepEffect::Safe, upload));
            steps.push(
                Step::new("processed", StepEffect::Safe, state.bearer()).poll(poll_runs(
                    Match::any_of("/status", &["succeeded"]),
                    Some(Match::any_of("/status", &["failed"])),
                    30,
                )),
            );
            parts.wait_minutes = 35;
            let mut source = json!({ "source_type": "video_id", "media_id": "{{v.media_id}}" });
            match &first.cover {
                Some(mime) => {
                    let cover = parts.use_cover(0, 0, convert(mime));
                    source["cover_image_url"] = json!(media_url(cover));
                }
                None => {
                    source["cover_image_key_frame_time"] =
                        json!(first.thumbnail_ms.unwrap_or(0) / 1000);
                }
            }
            source
        } else {
            let urls: Vec<String> = (post.media.iter().enumerate())
                .map(|(k, m)| media_url(parts.use_media(0, k, convert(&m.mime))))
                .collect();
            match urls.as_slice() {
                [url] => json!({ "source_type": "image_url", "url": url }),
                _ => json!({
                    "source_type": "multiple_image_urls",
                    "items": urls.iter().map(|u| json!({ "url": u })).collect::<Vec<_>>(),
                }),
            }
        };
        let pin = pin_body(&post.content, &post.settings, first.alt.as_deref(), source);
        let mut create = Step::new(
            "pin",
            StepEffect::Publish,
            Request::new("POST", format!("{}/pins", self.api))
                .bearer()
                .json(pin),
        )
        .extract("id", "/id");
        for text in REFUSALS {
            if let Some(Classified::BadBody(message)) = classify(text, 403) {
                create = create.classify(ClassifyRule {
                    status: None,
                    contains: Some((*text).into()),
                    class: ClassAs::Bad,
                    message: Some(message),
                });
            }
        }
        create = create.classify(ClassifyRule {
            status: None,
            contains: Some("Something went wrong on our end".into()),
            class: ClassAs::Unclear,
            message: None,
        });
        // Pinterest couldn't fetch the relay's copy; nothing was pinned.
        create = create.classify(ClassifyRule {
            status: None,
            contains: Some("Unable to reach the URL".into()),
            class: ClassAs::Retry,
            message: None,
        });
        steps.push(create);
        parts.segments = vec![Segment {
            post_id: post.post_id.clone(),
            delay_minutes: 0,
            steps,
            release: ReleaseTemplate {
                id: "{{v.id}}".into(),
                url: "https://www.pinterest.com/pin/{{v.id}}/".into(),
                meta: Value::Null,
                url_fallback: None,
            },
        }];
        let app = AppCredentials::from_secrets(input.secrets)
            .ok_or_else(|| String::from("the stored sign-in has no app credentials"))?;
        let basic = format!(
            "{}:{}",
            app.client_id(),
            app.client_secret().unwrap_or_default()
        );
        parts.secrets.insert("basic".into(), STANDARD.encode(basic));
        parts.auth = Auth::Lease {
            refresh: Request::new("POST", self.spec().token_url)
                .header("Authorization", "Basic {{secret.basic}}")
                .form(vec![
                    ("grant_type".into(), "refresh_token".into()),
                    ("refresh_token".into(), "{{auth.refreshToken}}".into()),
                ]),
            map: TokenMap {
                access_token: "/access_token".into(),
                refresh_token: "/refresh_token".into(),
                expires_in: "/expires_in".into(),
            },
        };
        Ok(parts)
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let v = self.read(&tokens.access_token, "user_account", &[]).await?;
        let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        let id = text("id").ok_or_else(|| {
            ProviderError::BadBody("Pinterest did not say whose account this is".into())
        })?;
        // The same account through another method is taken for the same
        // channel (`Posta::save_connected`). Not here: a pin scheduled for
        // the test area must never become a public one.
        let external_id = match self.sandbox {
            false => id,
            true => format!("sandbox:{id}"),
        };
        Ok(Connected {
            account: AccountDetails {
                external_id,
                name: text("username").unwrap_or_default(),
                username: text("username"),
                avatar_url: text("profile_image"),
            },
            secrets: tokens.into_secrets(ctx.now()),
        })
    }

    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        // Pinterest refuses in its own form, without the standard codes. A
        // renewal that is refused, whatever the words, takes a new sign-in.
        match oauth::refresh_secrets(ctx.http(), &self.spec(), secrets, ctx.now()).await {
            Err(ProviderError::BadBody(why)) => Err(ProviderError::Disconnected(why)),
            r => r,
        }
    }
}
