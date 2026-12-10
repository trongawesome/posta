//! `linkedin`: LinkedIn personal profiles through the self-serve products
//! "Share on LinkedIn" (`w_member_social`) and "Sign in with LinkedIn using
//! OpenID Connect" (`openid profile`, to learn the member id). Company pages
//! are not supported: they need the vetted Community Management API
//! (docs/PLATFORM-RULES.md).
//!
//! Ported from Postiz's `linkedin.provider.ts` (AGPL-3.0). Requests, checked
//! against learn.microsoft.com on 2026-12-10 (Marketing version 202611):
//!
//! | Step | Request |
//! |---|---|
//! | sign-in | `GET www.linkedin.com/oauth/v2/authorization` (HTTPS bounce redirect, no PKCE), `POST /oauth/v2/accessToken` (form, client secret in the body) |
//! | who am I | `GET api.linkedin.com/v2/userinfo` -> `sub` = person id |
//! | image | `POST /rest/images?action=initializeUpload`, one `PUT` of the bytes to `uploadUrl` |
//! | video | `POST /rest/videos?action=initializeUpload`, one `PUT` per `uploadInstructions` byte range (ETag kept), `POST /rest/videos?action=finalizeUpload`, then `GET /rest/videos/{urn}` until `AVAILABLE` |
//! | post | `POST /rest/posts` -> `201`, post URN in `x-restli-id` |
//! | thread reply | `POST /rest/socialActions/{post urn}/comments` |
//!
//! Text-only posts are created at once. Posts with media go through the
//! pending flow (`check_status` / `finalize`) like Postiz: LinkedIn processes
//! media after the upload and refuses a post whose media is not ready.
//!
//! Tokens last 60 days. Self-serve apps get no refresh token (LinkedIn's
//! programmatic refresh tokens are for selected partners only), so when the
//! token expires the channel needs reconnecting; a refresh token, if LinkedIn
//! returned one, is used.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient, platform_message};
use super::{
    AccountDetails, Connected, Editor, MediaFile, MentionFormat, OutgoingPost, PendingCheck,
    Provider, ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, ReplyTo,
    Secrets,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{FieldKind, FieldSpec, ProviderInfo};

pub const ID: &str = "linkedin";
/// The `LinkedIn-Version` header of the `/rest` endpoints. Verified as the
/// latest version on learn.microsoft.com/linkedin/marketing/versioning on
/// 2026-12-10; LinkedIn supports each version for at least a year. Postiz
/// sends the same value (linkedin.provider.ts:31).
pub const API_VERSION: &str = "202611";
/// Postiz `maxLength()` (linkedin.provider.ts:84).
pub const MAX_LENGTH: i64 = 3000;
/// MultiImage posts take 2 to 20 images (MultiImage API docs).
pub const MAX_IMAGES: usize = 20;
/// Images must have fewer than 36,152,320 pixels (Images API docs); Postiz
/// fits them in 6000x6000 (linkedin.provider.ts:680).
pub const MAX_IMAGE_SIDE: u32 = 6000;
const MAX_PIXELS: u64 = 36_152_320;
/// Consecutive failed media status reads before giving up (Postiz: 10,
/// linkedin.provider.ts:939).
const MAX_STATUS_STALLS: u64 = 10;
/// Requested scopes. Matches docs/guides/linkedin.md: the two self-serve
/// products. Postiz also asks for `r_basicprofile` and the organization
/// scopes (linkedin.provider.ts:70), which self-serve apps don't get.
pub const SCOPES: &[&str] = &["openid", "profile", "w_member_social"];
/// The HTTPS page LinkedIn redirects to; it forwards the query to the
/// loopback listener (port = last `.` part of `state`). Posta has no hosted
/// bounce page yet; `register` needs `POSTA_LINKEDIN_REDIRECT_URL`. This
/// placeholder is only the default of `Linkedin::new`.
pub const DEFAULT_REDIRECT_URL: &str = "https://oauth.posta.example/return";
const SECRET_PERSON: &str = "personId";
const RETRY_WAIT: Duration = Duration::from_secs(5);
const MAX_RETRIES: u32 = 3;

/// `encodeURIComponent`: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )`.
const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub struct Linkedin {
    http: HttpClient,
    /// Only for the two responses whose headers matter (`x-restli-id` of a
    /// new post, `ETag` of a video part): `HttpClient` returns status and
    /// body only. Errors are handled exactly like `HttpClient::send`.
    raw: reqwest::Client,
    api: String,
    oauth_base: String,
    redirect: RedirectStyle,
}

/// Registered only when `POSTA_LINKEDIN_REDIRECT_URL` names the HTTPS bounce
/// page: LinkedIn's standard flow accepts HTTPS redirects only and Posta has
/// no hosted bounce page yet, so without one the sign-in cannot complete.
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    let url = std::env::var("POSTA_LINKEDIN_REDIRECT_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    Some(Arc::new(Linkedin::new(env.http.clone()).with_redirect(
        RedirectStyle::Bounce {
            url,
            path: "/callback".into(),
        },
    )))
}

impl Linkedin {
    /// The real LinkedIn endpoints.
    pub fn new(http: HttpClient) -> Self {
        let raw = reqwest::Client::builder()
            .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(300))
            .build()
            .expect("http client");
        Self {
            http,
            raw,
            api: "https://api.linkedin.com".into(),
            oauth_base: "https://www.linkedin.com".into(),
            redirect: RedirectStyle::Bounce {
                url: DEFAULT_REDIRECT_URL.into(),
                path: "/callback".into(),
            },
        }
    }

    /// Points the API (`api.linkedin.com`) and sign-in (`www.linkedin.com`)
    /// hosts elsewhere (tests).
    pub fn with_urls(mut self, api: &str, oauth: &str) -> Self {
        self.api = api.trim_end_matches('/').into();
        self.oauth_base = oauth.trim_end_matches('/').into();
        self
    }

    pub fn with_redirect(mut self, r: RedirectStyle) -> Self {
        self.redirect = r;
        self
    }

    fn spec(&self) -> OAuthSpec {
        OAuthSpec::new(
            &format!("{}/oauth/v2/authorization", self.oauth_base),
            &format!("{}/oauth/v2/accessToken", self.oauth_base),
            SCOPES,
            Pkce::None,
            self.redirect.clone(),
        )
    }

    /// The headers every `/rest` call carries (linkedin.provider.ts:339).
    fn rest(&self, r: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
        r.bearer_auth(token)
            .header("LinkedIn-Version", API_VERSION)
            .header("X-Restli-Protocol-Version", "2.0.0")
    }

    async fn rest_json(
        &self,
        effect: Effect,
        token: &str,
        path: &str,
        body: &Value,
    ) -> Result<Value, ProviderError> {
        let url = format!("{}{path}", self.api);
        self.http
            .send_json(effect, classify, |c| {
                self.rest(c.post(&url), token)
                    .header("Content-Type", "application/json")
                    .body(body.to_string())
            })
            .await
    }

    /// `HttpClient::send` with the response headers. Same rules: 2xx is
    /// success; 429, an unclassified 500, rate-limit text or `Retry` wait and
    /// retry (3 retries); then the classifier, 401 -> `RefreshToken`, else
    /// `BadBody`. Transport failures follow `Effect`.
    async fn send_raw<F>(
        &self,
        effect: Effect,
        build: F,
    ) -> Result<(reqwest::header::HeaderMap, Vec<u8>), ProviderError>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let mut retries = 0u32;
        let mut last_message = String::from("Unknown Error");
        loop {
            let resp = build(&self.raw)
                .send()
                .await
                .map_err(|e| transport_error(&e, effect))?;
            let status = resp.status().as_u16();
            let headers = resp.headers().clone();
            let body = match resp.bytes().await {
                Ok(b) => b.to_vec(),
                Err(e) if (200..300).contains(&status) => {
                    return Err(match effect {
                        Effect::Safe => {
                            ProviderError::Retryable(format!("could not read the response: {e}"))
                        }
                        Effect::Publish => ProviderError::Unknown(format!(
                            "LinkedIn accepted the request but the response could not be read: {e}"
                        )),
                    });
                }
                Err(_) => Vec::new(),
            };
            if (200..300).contains(&status) {
                return Ok((headers, body));
            }
            let text = String::from_utf8_lossy(&body).into_owned();
            if retries >= MAX_RETRIES {
                return Err(ProviderError::BadBody(format!(
                    "{last_message} (HTTP {status}: {})",
                    platform_message(&text)
                )));
            }
            let classified = classify(if text.is_empty() { "{}" } else { &text }, status);
            let rate_limited = status == 429
                || (status == 500 && classified.is_none())
                || text.contains("rate_limit_exceeded")
                || text.contains("Rate limit");
            if rate_limited || matches!(classified, Some(Classified::Retry(_))) {
                last_message = match &classified {
                    Some(Classified::Retry(m)) => m.clone(),
                    _ => format!("Rate limited or server error (HTTP {status})"),
                };
                self.http.pause(RETRY_WAIT).await;
                retries += 1;
                continue;
            }
            return Err(match classified {
                Some(Classified::Disconnect(m)) => ProviderError::Disconnected(m),
                Some(Classified::RefreshToken(_)) => ProviderError::RefreshToken,
                None if status == 401 => ProviderError::RefreshToken,
                Some(Classified::BadBody(m)) => ProviderError::BadBody(m),
                _ => ProviderError::BadBody(format!(
                    "LinkedIn refused the request (HTTP {status}: {})",
                    platform_message(&text)
                )),
            });
        }
    }

    // ------------------------------------------------------------ media

    /// Image upload (linkedin.provider.ts:331-425): initialize, then one PUT
    /// of the whole file.
    async fn upload_image(
        &self,
        token: &str,
        person: &str,
        bytes: Vec<u8>,
    ) -> Result<String, ProviderError> {
        let v = self
            .rest_json(
                Effect::Safe,
                token,
                "/rest/images?action=initializeUpload",
                &json!({ "initializeUploadRequest": { "owner": person_urn(person) } }),
            )
            .await?;
        let upload_url = v["value"]["uploadUrl"]
            .as_str()
            .ok_or_else(|| missing("an image upload address"))?
            .to_string();
        let urn = v["value"]["image"]
            .as_str()
            .ok_or_else(|| missing("an image id"))?
            .to_string();
        self.http
            .send(Effect::Safe, classify, |c| {
                self.rest(c.put(&upload_url), token).body(bytes.clone())
            })
            .await?;
        Ok(urn)
    }

    /// Video upload (linkedin.provider.ts:331-447, Videos API docs):
    /// initialize with the size, PUT each byte range LinkedIn lists (keeping
    /// the ETags), finalize.
    async fn upload_video(
        &self,
        token: &str,
        person: &str,
        bytes: Vec<u8>,
    ) -> Result<String, ProviderError> {
        let v = self
            .rest_json(
                Effect::Safe,
                token,
                "/rest/videos?action=initializeUpload",
                &json!({ "initializeUploadRequest": {
                    "owner": person_urn(person),
                    "fileSizeBytes": bytes.len(),
                    "uploadCaptions": false,
                    "uploadThumbnail": false,
                }}),
            )
            .await?;
        let value = &v["value"];
        let urn = value["video"]
            .as_str()
            .ok_or_else(|| missing("a video id"))?
            .to_string();
        let parts = value["uploadInstructions"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| missing("video upload instructions"))?;
        let mut etags = Vec::new();
        for p in parts {
            let url = p["uploadUrl"]
                .as_str()
                .ok_or_else(|| missing("a video upload address"))?
                .to_string();
            let first = p["firstByte"].as_u64().unwrap_or(0) as usize;
            let last = p["lastByte"]
                .as_u64()
                .map(|l| l as usize)
                .unwrap_or(bytes.len().saturating_sub(1));
            if first > last || last >= bytes.len() {
                return Err(ProviderError::BadBody(format!(
                    "LinkedIn asked for bytes {first}-{last} of a {}-byte video",
                    bytes.len()
                )));
            }
            let chunk = bytes[first..=last].to_vec();
            let (headers, _) = self
                .send_raw(Effect::Safe, |c| {
                    self.rest(c.put(&url), token)
                        .header("Content-Type", "application/octet-stream")
                        .body(chunk.clone())
                })
                .await?;
            let etag = headers
                .get("etag")
                .and_then(|h| h.to_str().ok())
                .map(|s| s.trim_matches('"').to_string())
                .ok_or_else(|| missing("the id of an uploaded video part (ETag)"))?;
            etags.push(etag);
        }
        self.http
            .send(Effect::Safe, classify, |c| {
                self.rest(
                    c.post(format!("{}/rest/videos?action=finalizeUpload", self.api)),
                    token,
                )
                .header("Content-Type", "application/json")
                .body(
                    json!({ "finalizeUploadRequest": {
                        "video": urn,
                        "uploadToken": value["uploadToken"].as_str().unwrap_or(""),
                        "uploadedPartIds": etags,
                    }})
                    .to_string(),
                )
            })
            .await?;
        Ok(urn)
    }

    // ------------------------------------------------------------ posts

    /// `POST /rest/posts` (linkedin.provider.ts:722-787). Returns the post URN
    /// from `x-restli-id`.
    async fn create_post(
        &self,
        token: &str,
        person: &str,
        text: &str,
        media: &[Value],
    ) -> Result<Release, ProviderError> {
        let body = post_payload(person, text, media);
        let url = format!("{}/rest/posts", self.api);
        let (headers, _) = self
            .send_raw(Effect::Publish, |c| {
                self.rest(c.post(&url), token)
                    .header("Content-Type", "application/json")
                    .body(body.to_string())
            })
            .await?;
        let id = headers
            .get("x-restli-id")
            .and_then(|h| h.to_str().ok())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Unknown(
                    "LinkedIn accepted the post but did not return its id".into(),
                )
            })?;
        Ok(Release {
            id: id.into(),
            url: format!("https://www.linkedin.com/feed/update/{id}"),
            meta: Value::Null,
        })
    }

    /// One read of a video's processing status (linkedin.provider.ts:480).
    async fn video_status(&self, token: &str, urn: &str) -> Result<Value, ProviderError> {
        let url = format!("{}/rest/videos/{}", self.api, encode(urn));
        self.http
            .send_json(Effect::Safe, classify, |c| self.rest(c.get(&url), token))
            .await
    }
}

/// Postiz `handleErrors` (linkedin.provider.ts:114-134). Everything else
/// follows the shared rules (401 -> refresh, 429/500 -> retry, else the
/// platform's message).
pub fn classify(body: &str, _status: u16) -> Option<Classified> {
    if body.contains("Unable to obtain activity") {
        return Some(Classified::Retry(
            "LinkedIn could not find the post yet (Unable to obtain activity)".into(),
        ));
    }
    if body.contains("resource is forbidden") || body.contains("Service Unavailable") {
        return Some(Classified::Retry(
            "LinkedIn refused access to the resource for now (Resource is forbidden)".into(),
        ));
    }
    None
}

fn transport_error(e: &reqwest::Error, effect: Effect) -> ProviderError {
    if e.is_builder() {
        return ProviderError::BadBody(format!("invalid request: {e}"));
    }
    if e.is_connect() || effect == Effect::Safe {
        return ProviderError::Retryable(format!("could not reach LinkedIn: {e}"));
    }
    ProviderError::Unknown(format!("the connection failed while sending the post: {e}"))
}

fn missing(what: &str) -> ProviderError {
    ProviderError::BadBody(format!("LinkedIn's answer did not include {what}"))
}

fn encode(urn: &str) -> String {
    utf8_percent_encode(urn, URI_COMPONENT).to_string()
}

fn person_urn(id: &str) -> String {
    format!("urn:li:person:{id}")
}

fn person_id(s: &Secrets) -> Result<String, ProviderError> {
    s.get(SECRET_PERSON)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            ProviderError::Disconnected(
                "the stored LinkedIn sign-in has no member id; reconnect LinkedIn".into(),
            )
        })
}

fn is_video(m: &MediaFile) -> bool {
    m.mime.starts_with("video/")
}

/// Postiz `fixText` (linkedin.provider.ts:503-536): escapes the characters
/// LinkedIn's "little" text format reserves, except inside organization
/// mentions (`@[Name](urn:li:organization:id)`), which are kept as written.
pub fn escape_commentary(text: &str) -> String {
    static MENTION: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?s)@\[.+?\]\(urn:li:organization.+?\)").expect("regex")
    });
    let mut out = String::with_capacity(text.len() + 16);
    let mut last = 0;
    for m in MENTION.find_iter(text) {
        escape_into(&text[last..m.start()], &mut out);
        out.push_str(m.as_str());
        last = m.end();
    }
    escape_into(&text[last..], &mut out);
    out
}

fn escape_into(s: &str, out: &mut String) {
    for c in s.chars() {
        if matches!(
            c,
            '\\' | '<' | '>' | '#' | '~' | '_' | '|' | '[' | ']' | '*' | '(' | ')' | '{' | '}' | '@'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// The `/rest/posts` body (linkedin.provider.ts:697-746). `media` holds
/// `{id, altText?}` entries.
pub fn post_payload(person: &str, text: &str, media: &[Value]) -> Value {
    let mut body = json!({
        "author": person_urn(person),
        "commentary": escape_commentary(text),
        "visibility": "PUBLIC",
        "distribution": {
            "feedDistribution": "MAIN_FEED",
            "targetEntities": [],
            "thirdPartyDistributionChannels": [],
        },
        "lifecycleState": "PUBLISHED",
        "isReshareDisabledByAuthor": false,
    });
    match media.len() {
        0 => {}
        1 => body["content"] = json!({ "media": media[0] }),
        _ => body["content"] = json!({ "multiImage": { "images": media } }),
    }
    body
}

/// Image bytes LinkedIn accepts (Postiz `prepareMediaBuffer`,
/// linkedin.provider.ts:664-695): GIFs untouched; PNG and JPEG kept unless
/// over the pixel limit; anything else (WebP) or too large is decoded, fitted
/// in 6000x6000 and written as JPEG (PNG stays PNG).
pub fn prepare_image(bytes: Vec<u8>, mime: &str) -> Result<Vec<u8>, ProviderError> {
    if mime == "image/gif" {
        return Ok(bytes);
    }
    let keep = mime == "image/png" || mime == "image/jpeg";
    if keep
        && let Ok((w, h)) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|_| ())
            .and_then(|r| r.into_dimensions().map_err(|_| ()))
        && (w as u64) * (h as u64) < MAX_PIXELS
        && w <= MAX_IMAGE_SIDE
        && h <= MAX_IMAGE_SIDE
    {
        return Ok(bytes);
    }
    let img = image::load_from_memory(&bytes)
        .map_err(|e| ProviderError::BadBody(format!("could not read the image: {e}")))?;
    let img = if img.width() > MAX_IMAGE_SIDE || img.height() > MAX_IMAGE_SIDE {
        img.resize(
            MAX_IMAGE_SIDE,
            MAX_IMAGE_SIDE,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        img
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let written = if mime == "image/png" {
        img.write_to(&mut out, image::ImageFormat::Png)
    } else {
        image::DynamicImage::ImageRgb8(img.to_rgb8()).write_to(&mut out, image::ImageFormat::Jpeg)
    };
    written.map_err(|e| ProviderError::BadBody(format!("could not convert the image: {e}")))?;
    Ok(out.into_inner())
}

#[async_trait]
impl Provider for Linkedin {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "LinkedIn".into(),
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, None),
                FieldSpec::new("client_secret", "Client secret", FieldKind::Password, None),
            ],
            max_length: MAX_LENGTH as usize,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    /// Postiz `maxConcurrentJob = 8` (linkedin.provider.ts:79).
    fn max_concurrent(&self) -> usize {
        8
    }

    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn mention_format(&self) -> Option<MentionFormat> {
        Some(MentionFormat::LinkedIn)
    }

    /// Postiz `checkValidity` (linkedin.provider.ts:88-112), without the
    /// carousel rule, plus the length and the documented image count.
    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        if is_reply && !post.media.is_empty() {
            return Err("Comments can only contain text.".into());
        }
        let n = posta_text::count_length(ID, &post.content);
        if n > MAX_LENGTH {
            return Err(format!(
                "LinkedIn posts can be at most {MAX_LENGTH} characters (this one has {n})"
            ));
        }
        let videos = post.media.iter().filter(|m| is_video(m)).count();
        if videos > 0 && post.media.len() > 1 {
            return Err("Can have maximum 1 media when selecting a video.".into());
        }
        if post.media.len() > MAX_IMAGES {
            return Err(format!(
                "LinkedIn posts can have at most {MAX_IMAGES} images (this one has {})",
                post.media.len()
            ));
        }
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err("the post is empty".into());
        }
        Ok(())
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    /// Postiz `authenticate` second half (linkedin.provider.ts:234-264): the
    /// scopes are checked, then `/v2/userinfo` gives the member id. Postiz's
    /// `/v2/me` call (vanity name) needs `r_basicprofile`, which self-serve
    /// apps don't get, so the channel has no username.
    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        if let Some(scope) = &tokens.scope
            && !scope
                .split([' ', ','])
                .any(|s| s.trim() == "w_member_social")
        {
            return Err(ProviderError::BadBody(
                "LinkedIn did not allow Posta to post (the w_member_social permission is missing). Add the Share on LinkedIn product to your app, then connect again".into(),
            ));
        }
        let url = format!("{}/v2/userinfo", self.api);
        let token = tokens.access_token.clone();
        let me: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| c.get(&url).bearer_auth(&token))
            .await?;
        let sub = me["sub"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| missing("your member id"))?
            .to_string();
        let mut secrets = tokens.into_secrets(ctx.now());
        secrets.insert(SECRET_PERSON.into(), json!(sub));
        Ok(Connected {
            account: AccountDetails {
                external_id: sub,
                name: me["name"].as_str().unwrap_or("LinkedIn member").into(),
                username: None,
                avatar_url: me["picture"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from),
            },
            secrets,
        })
    }

    /// With a refresh token (partner apps), the standard refresh grant
    /// (Postiz `refreshToken`, linkedin.provider.ts:136). Without one, the
    /// 60-day sign-in has ended and the channel must be reconnected.
    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        if secrets
            .get(oauth::REFRESH_TOKEN)
            .and_then(Value::as_str)
            .is_none()
        {
            return Err(ProviderError::Disconnected(
                "LinkedIn sign-ins last 60 days and this one has ended. Reconnect LinkedIn in Posta to keep posting".into(),
            ));
        }
        oauth::refresh_secrets(ctx.http(), &self.spec(), secrets, ctx.now()).await
    }

    /// Text only: the post is created at once. With media: the media is
    /// uploaded and the post waits for LinkedIn's processing (Postiz
    /// `postPending`, linkedin.provider.ts:844-895).
    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let person = person_id(secrets)?;
        if post.media.is_empty() {
            return self
                .create_post(&token, &person, &post.content, &[])
                .await
                .map(PublishResult::Done);
        }
        let mut media = Vec::new();
        let mut poll = Vec::new();
        let mut grace = 0;
        for m in &post.media {
            let bytes = ctx.media_bytes(m).await?;
            let mut entry = if is_video(m) {
                let urn = self.upload_video(&token, &person, bytes).await?;
                poll.push(json!(urn));
                json!({ "id": urn })
            } else {
                let bytes = prepare_image(bytes, &m.mime)?;
                // A member token can't read images back (Images API docs:
                // w_member_social is write-only), so wait one check cycle
                // instead of polling, like Postiz.
                grace = 1;
                json!({ "id": self.upload_image(&token, &person, bytes).await? })
            };
            if let Some(alt) = m.alt.as_deref().filter(|a| !a.trim().is_empty())
                && !is_video(m)
            {
                entry["altText"] = json!(alt);
            }
            media.push(entry);
        }
        Ok(PublishResult::Pending(json!({
            "personId": person,
            "message": post.content,
            "media": media,
            "poll": poll,
            "graceChecks": grace,
            "statusStalls": 0,
            "attempting": false,
        })))
    }

    /// A thread reply is a comment on the first post (Postiz
    /// `createCommentPost`, linkedin.provider.ts:789-825): plain text, not
    /// escaped.
    async fn comment_with(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let person = person_id(secrets)?;
        let root = &reply_to.root.id;
        let v = self
            .rest_json(
                Effect::Publish,
                &token,
                &format!("/rest/socialActions/{}/comments", encode(root)),
                &json!({
                    "actor": person_urn(&person),
                    "object": root,
                    "message": { "text": post.content },
                }),
            )
            .await?;
        let id = v["commentUrn"]
            .as_str()
            .or_else(|| v["id"].as_str())
            .ok_or_else(|| {
                ProviderError::Unknown(
                    "LinkedIn accepted the comment but did not return its id".into(),
                )
            })?;
        Ok(PublishResult::Done(Release {
            id: id.into(),
            url: format!("https://www.linkedin.com/feed/update/{root}"),
            meta: json!({ "object": v["object"] }),
        }))
    }

    /// Postiz `checkPostStatus` (linkedin.provider.ts:897-1015). `Ready`
    /// carries `attempting: true`, which the core stores before calling
    /// `finalize`: if it is seen again, a create may have reached LinkedIn
    /// and is never run twice.
    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        if pending["attempting"].as_bool() == Some(true) {
            return Err(ProviderError::Unknown(
                "LinkedIn may have already published this post. Check your profile before posting it again".into(),
            ));
        }
        let token = oauth::access_token(secrets)?.to_string();
        let mut data = pending.clone();
        let stalls = pending["statusStalls"].as_u64().unwrap_or(0);
        let mut still = Vec::new();
        for urn in pending["poll"].as_array().cloned().unwrap_or_default() {
            let urn = urn.as_str().unwrap_or_default();
            let status = match self.video_status(&token, urn).await {
                Ok(v) if v["status"].is_string() => v,
                Err(ProviderError::RefreshToken) => return Err(ProviderError::RefreshToken),
                _ => {
                    if stalls >= MAX_STATUS_STALLS {
                        return Err(ProviderError::BadBody(
                            "LinkedIn kept failing the media status check; nothing was published. Try again".into(),
                        ));
                    }
                    data["statusStalls"] = json!(stalls + 1);
                    return Ok(PendingCheck::Pending(data));
                }
            };
            match status["status"].as_str() {
                Some("PROCESSING_FAILED") => {
                    return Err(ProviderError::BadBody(match status
                        ["processingFailureReason"]
                        .as_str()
                    {
                        Some(r) => format!("LinkedIn video processing failed: {r}"),
                        None => "LinkedIn video processing failed".into(),
                    }));
                }
                Some("AVAILABLE") => {}
                _ => still.push(json!(urn)),
            }
        }
        data["statusStalls"] = json!(0);
        if !still.is_empty() {
            data["poll"] = json!(still);
            return Ok(PendingCheck::Pending(data));
        }
        data["poll"] = json!([]);
        let grace = pending["graceChecks"].as_u64().unwrap_or(0);
        if grace > 0 {
            data["graceChecks"] = json!(grace - 1);
            return Ok(PendingCheck::Pending(data));
        }
        data["attempting"] = json!(true);
        Ok(PendingCheck::Ready(data))
    }

    /// Creates the post once the media is ready (Postiz `finalizePost`,
    /// linkedin.provider.ts:1017-1047).
    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let person = pending["personId"]
            .as_str()
            .map(String::from)
            .map_or_else(|| person_id(secrets), Ok)?;
        let media = pending["media"].as_array().cloned().unwrap_or_default();
        let text = pending["message"].as_str().unwrap_or_default();
        self.create_post(&token, &person, text, &media)
            .await
            .map(PendingCheck::Completed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_postiz_and_keeps_org_mentions() {
        // Postiz fixText, linkedin.provider.ts:503-536.
        assert_eq!(
            escape_commentary("a_b *c* (d) [e] {f} #g @h <i> ~j| \\k"),
            "a\\_b \\*c\\* \\(d\\) \\[e\\] \\{f\\} \\#g \\@h \\<i\\> \\~j\\| \\\\k"
        );
        assert_eq!(
            escape_commentary("Hi @[Acme Co](urn:li:organization:42) and #news!"),
            "Hi @[Acme Co](urn:li:organization:42) and \\#news!"
        );
    }

    #[test]
    fn encodes_like_encode_uri_component() {
        assert_eq!(encode("urn:li:share:123"), "urn%3Ali%3Ashare%3A123");
        assert_eq!(encode("urn:li:x:(a,b)"), "urn%3Ali%3Ax%3A(a%2Cb)");
    }
}
