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
//! | relay (0.25, media 0.26) | posts, pictures and video, and their thread replies (comments); the plan reads `x-restli-id` (plan version 6) and uploads media in safe steps before the post (plan version 8); not a PDF carousel or a text post's link card |
//! | thread reply | `POST /rest/socialActions/{post urn}/comments` |
//! | PDF carousel (0.15) | the images drawn on PDF pages; `POST /rest/documents?action=initializeUpload`, one `PUT` with `Content-Type: application/pdf`; `content.media {title, id}` (Postiz linkedin.provider.ts:88-112, 304-475, 538-591, 697-711, 853-887; not run live) |
//! | link card (0.13) | the page's Open Graph tags read through `links::preview`; the picture uploaded as an image; `content.article {source, title, description?, thumbnail?}` (Posts API, "Article Post Creation", checked 2026-12-10). Postiz has no cards |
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

use async_trait::async_trait;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::{
    ValidationContext, VideoLimits, 
    AccountDetails, Connected, Editor, MediaFile, MentionFormat, OutgoingPost, PendingCheck,
    Provider, ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, ReplyTo,
    Secrets,
};
use crate::automation::Reach;
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo, ProviderInfo, SettingField, SettingKind,
};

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
const SECRET_PERSON: &str = "personId";
/// The size of each part LinkedIn asks for in a video upload (Videos API:
/// "the video file is split into 4 MB parts", 4,194,304 bytes; the last
/// part carries the rest).
const VIDEO_PART: u64 = 4_194_304;
/// The largest video the relay sends to LinkedIn: 120 parts, a few runs of
/// the relay's request budget.
pub const RELAY_MAX_VIDEO: u64 = 500 * 1024 * 1024;
/// How long the relay waits after uploading images before the post
/// (LinkedIn processes them; a member token can't ask how far it got).
const IMAGE_WAIT_SECONDS: u32 = 60;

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
    api: String,
    oauth_base: String,
    redirect: RedirectStyle,
    /// Which addresses a link card may read (public only, except in tests).
    card_reach: Reach,
}

/// Always registered. LinkedIn's standard flow accepts HTTPS redirects only,
/// so sign-in goes through Posta's sign-in page; when that page is turned
/// off, `ProviderInfo.oauth.signInPageMissing` says so and `begin_connect`
/// returns `Error::SignInPageMissing`.
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Linkedin::new(env.http.clone())))
}

impl Linkedin {
    /// The real LinkedIn endpoints, signing in through Posta's sign-in page
    /// (the core fills in its address; see [`RedirectStyle::sign_in_page`]).
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://api.linkedin.com".into(),
            oauth_base: "https://www.linkedin.com".into(),
            redirect: RedirectStyle::sign_in_page(),
            card_reach: Reach::PublicOnly,
        }
    }

    /// Lets link cards read pages on this computer (tests with a local
    /// server).
    pub fn with_card_reach(mut self, reach: Reach) -> Self {
        self.card_reach = reach;
        self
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

    /// Document upload for a PDF carousel (Postiz `uploadPicture` with a
    /// `.pdf`, linkedin.provider.ts:304-475): initialize on `/rest/documents`
    /// with the owner only, then one PUT of the whole file with
    /// `Content-Type: application/pdf`.
    async fn upload_document(
        &self,
        token: &str,
        person: &str,
        pdf: Vec<u8>,
    ) -> Result<String, ProviderError> {
        let v = self
            .rest_json(
                Effect::Safe,
                token,
                "/rest/documents?action=initializeUpload",
                &json!({ "initializeUploadRequest": { "owner": person_urn(person) } }),
            )
            .await?;
        let upload_url = v["value"]["uploadUrl"]
            .as_str()
            .ok_or_else(|| missing("a document upload address"))?
            .to_string();
        let urn = v["value"]["document"]
            .as_str()
            .ok_or_else(|| missing("a document id"))?
            .to_string();
        self.http
            .send(Effect::Safe, classify, |c| {
                self.rest(c.put(&upload_url), token)
                    .header("Content-Type", "application/pdf")
                    .body(pdf.clone())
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
            let resp = self
                .http
                .send(Effect::Safe, classify, |c| {
                    self.rest(c.put(&url), token)
                        .header("Content-Type", "application/octet-stream")
                        .body(chunk.clone())
                })
                .await?;
            let etag = resp
                .header("etag")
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
        article: Option<&Value>,
    ) -> Result<Release, ProviderError> {
        let mut body = post_payload(person, text, media);
        if let Some(a) = article.filter(|a| a.is_object()) {
            body["content"] = json!({ "article": a });
        }
        let url = format!("{}/rest/posts", self.api);
        let resp = self
            .http
            .send(Effect::Publish, classify, |c| {
                self.rest(c.post(&url), token)
                    .header("Content-Type", "application/json")
                    .body(body.to_string())
            })
            .await?;
        let id = resp
            .header("x-restli-id")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Unknown(
                    "LinkedIn accepted the post but did not return its id".into(),
                )
            })?;
        Ok(Release {
            url: format!("https://www.linkedin.com/feed/update/{id}"),
            id,
            meta: Value::Null,
        })
    }

    /// The article card for the first link of a text-only post
    /// (`content.article`, Posts API "Article Post Creation"): `source`,
    /// `title`, `description`, and the picture's address as `thumbnailUrl`
    /// (replaced by an uploaded image's URN before posting). `None` when the
    /// text has no link or the page can't be read: the post goes out as
    /// text, as before.
    async fn link_card(&self, text: &str) -> Option<Value> {
        let url = crate::links::first_link(text)?;
        let card = crate::links::preview::fetch_preview(&url, self.card_reach)
            .await
            .ok()?;
        let mut a = json!({ "source": card.url, "title": card.title });
        if let Some(d) = card.description {
            a["description"] = json!(d);
        }
        if let Some(i) = card.image_url {
            a["thumbnailUrl"] = json!(i);
        }
        Some(a)
    }

    /// Downloads the card's picture and uploads it like a post image
    /// (Images API). A picture that can't be read or converted is left out;
    /// LinkedIn refusing the upload is an error like any image upload.
    async fn card_thumbnail(
        &self,
        token: &str,
        person: &str,
        url: &str,
    ) -> Result<Option<String>, ProviderError> {
        let Ok((bytes, mime)) = crate::links::preview::fetch_image(url, self.card_reach).await
        else {
            return Ok(None);
        };
        let Ok(bytes) = prepare_image(bytes, &mime) else {
            return Ok(None);
        };
        self.upload_image(token, person, bytes).await.map(Some)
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

/// Postiz `assetBoolean`: `true` or `"true"`.
fn carousel(post: &OutgoingPost) -> bool {
    carousel_settings(&post.settings)
}

fn carousel_settings(settings: &Value) -> bool {
    match settings.get("post_as_images_carousel") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

/// Postiz `convertImagesToPdfCarousel` (linkedin.provider.ts:538-591, with
/// the `image-to-pdf` package): one page per image, every page the size of
/// the largest image (by area, one point per pixel); each image is fitted
/// inside the page, keeping its shape, and centered. Images go in as JPEG.
pub fn images_to_pdf(images: &[Vec<u8>]) -> Result<Vec<u8>, ProviderError> {
    let mut pages = Vec::new();
    for bytes in images {
        let img = image::load_from_memory(bytes)
            .map_err(|e| ProviderError::BadBody(format!("could not read an image for the carousel: {e}")))?;
        let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
        let mut jpeg = std::io::Cursor::new(Vec::new());
        rgb.write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .map_err(|e| ProviderError::BadBody(format!("could not convert an image for the carousel: {e}")))?;
        pages.push((rgb.width(), rgb.height(), jpeg.into_inner()));
    }
    let (pw, ph) = pages
        .iter()
        .map(|(w, h, _)| (*w, *h))
        .max_by_key(|(w, h)| u64::from(*w) * u64::from(*h))
        .ok_or_else(|| ProviderError::BadBody("the carousel has no images".into()))?;
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let n = pages.len();
    // Objects: 1 catalog, 2 page tree, then per page: page, content, image.
    let page_obj = |i: usize| 3 + i * 3;
    let mut object = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    object(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", page_obj(i))).collect();
    object(
        &mut out,
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).as_bytes(),
    );
    for (i, (w, h, jpeg)) in pages.iter().enumerate() {
        let scale = (f64::from(pw) / f64::from(*w)).min(f64::from(ph) / f64::from(*h));
        let (dw, dh) = (f64::from(*w) * scale, f64::from(*h) * scale);
        let (x, y) = ((f64::from(pw) - dw) / 2.0, (f64::from(ph) - dh) / 2.0);
        object(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im0 {} 0 R >> >> /Contents {} 0 R >>",
                page_obj(i) + 2,
                page_obj(i) + 1
            )
            .as_bytes(),
        );
        let draw = format!("q {dw:.2} 0 0 {dh:.2} {x:.2} {y:.2} cm /Im0 Do Q");
        object(
            &mut out,
            format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).as_bytes(),
        );
        let mut img = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg.len()
        )
        .into_bytes();
        img.extend_from_slice(jpeg);
        img.extend_from_slice(b"\nendstream");
        object(&mut out, &img);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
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

    /// Relay plan (0.25; media 0.26): the post, with mentions escaped as
    /// here, and a thread's replies as comments on the first post. The
    /// post's id comes only in the `x-restli-id` header (plan version 6).
    /// LinkedIn has no way to recognise a resend, so the post is
    /// `publish`: an unclear answer is unknown and never sent again.
    ///
    /// Media (plan version 8) goes up in safe steps before the post, as a
    /// local send does: images are initialized and PUT one by one, then
    /// the post waits [`IMAGE_WAIT_SECONDS`]; a video is initialized with
    /// its size, each 4 MiB part PUT from its range of the bucket object to
    /// the address LinkedIn gave for it (ETags kept), finalized, and its
    /// status polled until `AVAILABLE`. Left out, each with its reason: a
    /// PDF carousel (the images are drawn into a PDF here), and a text post
    /// with a link (its preview card is read from the linked page when the
    /// post is sent). The sign-in is static: LinkedIn's 60-day token,
    /// renewed only here.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::*;
        let first = input
            .posts
            .first()
            .ok_or("a plan needs at least one post")?;
        if carousel_settings(&first.settings) && !first.media.is_empty() {
            return Err(crate::messages::Msg::RelayLinkedinCarousel.into());
        }
        // A link card is made only for a post without media, as a local send does.
        if first.media.is_empty() && crate::links::first_link(&first.content).is_some() {
            return Err(crate::messages::Msg::RelayLinkedinLink.into());
        }
        for (i, p) in input.posts.iter().enumerate() {
            let outgoing = OutgoingPost {
                post_id: p.post_id.clone(),
                content: p.content.clone(),
                media: p
                    .media
                    .iter()
                    .map(|m| MediaFile {
                        path: Default::default(),
                        mime: m.mime.clone(),
                        alt: m.alt.clone(),
                        width: None,
                        height: None,
                        thumbnail: None,
                        thumbnail_ms: m.thumbnail_ms,
                    })
                    .collect(),
                settings: p.settings.clone(),
            };
            self.validate(&outgoing, i > 0)?;
        }
        input.media_allowed()?;
        let person = person_id(input.secrets).map_err(|e| e.to_string())?;
        let token = oauth::access_token(input.secrets).map_err(|e| e.to_string())?;
        let mut parts = RelayParts::default();
        parts.secrets.insert("accessToken".into(), token.to_string());
        let rest = |url: String| {
            Request::new("POST", url)
                .bearer()
                .header("LinkedIn-Version", API_VERSION)
                .header("X-Restli-Protocol-Version", "2.0.0")
        };
        // The same answers as `classify` and `refresh_with` here.
        let rules = |step: Step| {
            let retry = |text: &str| ClassifyRule {
                status: None,
                contains: Some(text.into()),
                class: ClassAs::Retry,
                message: None,
            };
            step.classify(retry("Unable to obtain activity"))
                .classify(retry("resource is forbidden"))
                .classify(retry("Service Unavailable"))
                .classify(ClassifyRule {
                    status: Some(401),
                    contains: None,
                    class: ClassAs::Disconnect,
                    message: Some(
                        "LinkedIn sign-ins last 60 days and this one has ended. Reconnect LinkedIn in Posta to keep posting".into(),
                    ),
                })
        };
        // The media, each uploaded by safe steps before the post: a
        // failure before the post publishes nothing, and an upload sent
        // again only leaves an unused file at LinkedIn.
        let mut steps = Vec::new();
        let mut media = Vec::new();
        let mut wait = 0;
        let video = first.media.iter().position(|m| m.mime.starts_with("video/"));
        if let Some(k) = video {
            let size = first.media[k].size;
            if size == 0 {
                return Err("the video file is empty".into());
            }
            if size > RELAY_MAX_VIDEO {
                return Err(crate::messages::Msg::RelayMediaTooBig {
                    platform: "LinkedIn".into(),
                    limit: "500 MB".into(),
                }
                .into());
            }
            let i = parts.use_media(0, k, MediaConvert::None);
            let count = size.div_ceil(VIDEO_PART);
            // Videos API: initialize with the size; LinkedIn answers with one
            // upload address per 4 MiB part (`uploadInstructions`).
            let mut init = Step::new(
                "video",
                StepEffect::Safe,
                rest(format!("{}/rest/videos?action=initializeUpload", self.api)).json(json!({
                    "initializeUploadRequest": {
                        "owner": person_urn(&person),
                        "fileSizeBytes": format!("{{{{media.{i}.size}}}}"),
                        "uploadCaptions": false,
                        "uploadThumbnail": false,
                    }
                })),
            )
            .extract("video", "/value/video")
            .extract("uploadToken", "/value/uploadToken");
            for n in 0..count {
                let at = format!("/value/uploadInstructions/{n}");
                init = init
                    .extract(&format!("url{n}"), &format!("{at}/uploadUrl"))
                    .extract(&format!("first{n}"), &format!("{at}/firstByte"))
                    .extract(&format!("last{n}"), &format!("{at}/lastByte"));
            }
            steps.push(rules(init));
            // Each part from its range of the bucket object, its ETag kept.
            for n in 0..count {
                let mut put = rest(format!("{{{{v.url{n}}}}}"))
                    .header("Content-Type", "application/octet-stream");
                put.method = "PUT".into();
                put.body = Body::Media {
                    index: i,
                    range: Some(MediaRange {
                        first: format!("{{{{v.first{n}}}}}"),
                        last: format!("{{{{v.last{n}}}}}"),
                    }),
                };
                steps.push(rules(
                    Step::new(&format!("part{n}"), StepEffect::Safe, put)
                        .extract_etag(&format!("etag{n}")),
                ));
            }
            let ids: Vec<String> = (0..count).map(|n| format!("{{{{v.etag{n}}}}}")).collect();
            steps.push(rules(Step::new(
                "finalize",
                StepEffect::Safe,
                rest(format!("{}/rest/videos?action=finalizeUpload", self.api)).json(json!({
                    "finalizeUploadRequest": {
                        "video": "{{v.video}}",
                        "uploadToken": "{{v.uploadToken}}",
                        "uploadedPartIds": ids,
                    }
                })),
            )));
            // Processed when the status is AVAILABLE (about once a minute
            // for half an hour, as a local send checks).
            let mut poll = poll_runs(
                Match::any_of("/status", &["AVAILABLE"]),
                Some(Match::any_of("/status", &["PROCESSING_FAILED"])),
                30,
            );
            poll.fail_detail = Some("/processingFailureReason".into());
            let mut status = rest(format!("{}/rest/videos/{{{{v.video|uri}}}}", self.api));
            status.method = "GET".into();
            steps.push(rules(Step::new("processed", StepEffect::Safe, status).poll(poll)));
            media.push(json!({ "id": "{{v.video}}" }));
            parts.wait_minutes = 35;
        } else {
            for (k, m) in first.media.iter().enumerate() {
                let i = parts.use_media(0, k, MediaConvert::LinkedinImage);
                steps.push(rules(
                    Step::new(
                        &format!("image{k}"),
                        StepEffect::Safe,
                        rest(format!("{}/rest/images?action=initializeUpload", self.api)).json(
                            json!({ "initializeUploadRequest": { "owner": person_urn(&person) } }),
                        ),
                    )
                    .extract(&format!("image{k}"), "/value/image")
                    .extract(&format!("imageUrl{k}"), "/value/uploadUrl"),
                ));
                let mut put = rest(format!("{{{{v.imageUrl{k}}}}}"));
                put.method = "PUT".into();
                put.body = Body::media(i);
                steps.push(rules(Step::new(&format!("imagePut{k}"), StepEffect::Safe, put)));
                let mut entry = json!({ "id": format!("{{{{v.image{k}}}}}") });
                if let Some(alt) = m.alt.as_deref().filter(|a| !a.trim().is_empty()) {
                    entry["altText"] = json!(alt);
                }
                media.push(entry);
            }
            if !media.is_empty() {
                // A member token can't read images back, so the post waits
                // a while for LinkedIn to process them, as a local send
                // waits one check.
                wait = IMAGE_WAIT_SECONDS;
                parts.wait_minutes = 2;
            }
        }
        let post = rules(
            Step::new(
                "post",
                StepEffect::Publish,
                rest(format!("{}/rest/posts", self.api))
                    .json(post_payload(&person, &first.content, &media)),
            )
            .extract_header("id", "x-restli-id", false)
            .extract_header("idUri", "x-restli-id", true)
            .wait(wait),
        );
        steps.push(post);
        parts.segments.push(Segment {
            post_id: first.post_id.clone(),
            delay_minutes: 0,
            steps,
            release: ReleaseTemplate {
                id: "{{v.id}}".into(),
                url: "https://www.linkedin.com/feed/update/{{v.id}}".into(),
                meta: Value::Null,
                url_fallback: None,
            },
        });
        for p in input.posts.iter().skip(1) {
            // As `comment_with`: plain text, on the first post.
            let comment = rules(
                Step::new(
                    "comment",
                    StepEffect::Publish,
                    rest(format!(
                        "{}/rest/socialActions/{}/comments",
                        self.api,
                        seg_var(0, "idUri")
                    ))
                    .json(json!({
                        "actor": person_urn(&person),
                        "object": seg_var(0, "id"),
                        "message": { "text": p.content },
                    })),
                )
                .extract("id", "/commentUrn"),
            );
            parts.segments.push(Segment {
                post_id: p.post_id.clone(),
                delay_minutes: p.delay_minutes,
                steps: vec![comment],
                release: ReleaseTemplate {
                    id: "{{v.id}}".into(),
                    url: format!("https://www.linkedin.com/feed/update/{}", seg_var(0, "id")),
                    meta: json!({ "object": seg_var(0, "id") }),
                    url_fallback: None,
                },
            });
        }
        Ok(parts)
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

    /// No search. Postiz finds company pages by vanity name
    /// (linkedin.provider.ts:1224, `GET /v2/organizations?q=vanityName`),
    /// which needs `rw_organization_admin` from the vetted Community
    /// Management API (Organization Lookup API docs, checked 2026-12-10);
    /// this provider signs in with the self-serve scopes only. LinkedIn has
    /// no people search for ordinary apps.
    fn mention_hint(&self) -> Option<String> {
        Some("Posta can't search LinkedIn. Only company pages can be mentioned, and finding them needs a LinkedIn permission Posta's sign-in doesn't have; people can't be looked up by apps. A typed @name goes out as plain text.".into())
    }

    /// Analytics: not available. Postiz has none for personal profiles
    /// (linkedin.provider.ts has no `analytics`/`postAnalytics`); its Page
    /// statistics (linkedin.page.provider.ts:361-620:
    /// `organizationPageStatistics`, `organizationalEntityFollowerStatistics`,
    /// `organizationalEntityShareStatistics`, `socialActions`) need the
    /// organization scopes of the vetted Community Management API, which a
    /// self-serve app with [`SCOPES`] does not get.
    fn analytics_unavailable(&self) -> Option<String> {
        Some(crate::messages::Msg::LinkedinNoStats.to_string())
    }

    /// Postiz `LinkedinDto` (dtos/posts/providers-settings/linkedin.dto.ts):
    /// `post_as_images_carousel`, `carousel_name`.
    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new(
                "post_as_images_carousel",
                "Post images as a carousel",
                SettingKind::Checkbox,
            )
            .default_value(json!(false))
            .hint("Two or more images, no videos. Posta turns them into one document people swipe through, one image per page."),
            SettingField::new("carousel_name", "Carousel title", SettingKind::Text)
                .hint("Shown on the carousel. Leave empty for \"slides\"."),
        ]
    }

    /// Postiz `checkValidity` (linkedin.provider.ts:88-112), plus the length
    /// and the documented image count.
    /// "Three seconds to 30 minutes". The size isn't checked: the same page
    /// says both 500 MB and 5 GB (videos-api, 2026-12-22).
    fn video_limits(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> VideoLimits {
        VideoLimits {
            bytes: None,
            minutes: Some(30),
        }
    }

    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        if is_reply && !post.media.is_empty() {
            return Err(crate::messages::Msg::LinkedinCommentsText.into());
        }
        if !is_reply && carousel(post) && (post.media.len() < 2 || post.media.iter().any(is_video)) {
            return Err(crate::messages::Msg::LinkedinCarousel.into());
        }
        let videos = post.media.iter().filter(|m| is_video(m)).count();
        if videos > 0 && post.media.len() > 1 {
            return Err(crate::messages::Msg::LinkedinOneVideo.into());
        }
        if post.media.len() > MAX_IMAGES {
            return Err(crate::messages::Msg::LinkedinTooManyImages {
                max: MAX_IMAGES,
                count: post.media.len(),
            }
            .into());
        }
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err(crate::messages::Msg::PostEmpty.into());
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
            let Some(mut article) = self.link_card(&post.content).await else {
                return self
                    .create_post(&token, &person, &post.content, &[], None)
                    .await
                    .map(PublishResult::Done);
            };
            let thumbnail = match article["thumbnailUrl"].take().as_str() {
                Some(u) => self.card_thumbnail(&token, &person, u).await?,
                None => None,
            };
            article.as_object_mut().map(|o| o.remove("thumbnailUrl"));
            let Some(urn) = thumbnail else {
                return self
                    .create_post(&token, &person, &post.content, &[], Some(&article))
                    .await
                    .map(PublishResult::Done);
            };
            // Like an image post: the picture must be processed first, and
            // a member token can't read it back, so wait one check.
            article["thumbnail"] = json!(urn);
            return Ok(PublishResult::Pending(json!({
                "personId": person,
                "message": post.content,
                "media": [],
                "article": article,
                "poll": [],
                "graceChecks": 1,
                "statusStalls": 0,
                "attempting": false,
            })));
        }
        if carousel(post) {
            // Postiz postPending (linkedin.provider.ts:853-887): the images
            // become one PDF; a member token can't read documents back, so
            // wait one check like an image post.
            let mut images = Vec::new();
            for m in &post.media {
                images.push(ctx.media_bytes(m).await?);
            }
            let pdf = tokio::task::spawn_blocking(move || images_to_pdf(&images))
                .await
                .map_err(|e| ProviderError::BadBody(format!("could not make the carousel: {e}")))??;
            let urn = self.upload_document(&token, &person, pdf).await?;
            let title = post.settings["carousel_name"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or("slides");
            return Ok(PublishResult::Pending(json!({
                "personId": person,
                "message": post.content,
                "media": [{ "title": title, "id": urn }],
                "poll": [],
                "graceChecks": 1,
                "statusStalls": 0,
                "attempting": false,
            })));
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

    /// Postiz `linkedin-add-comment` and `linkedin-repost-post-users`
    /// (`@PostPlug`, linkedin.provider.ts:1134-1214): another LinkedIn
    /// channel comments on or reshares the post. The `@Plug` auto-repost is
    /// on company pages only (linkedin.page.provider.ts:625-760), which
    /// Posta does not have. Addition (0.16).
    fn plugs(&self) -> crate::plugs::PlugCaps {
        crate::plugs::PlugCaps {
            others_repost: true,
            others_comment: true,
            ..Default::default()
        }
    }

    /// Postiz `repostPostUsers` (linkedin.provider.ts:1182-1214): `POST
    /// /rest/posts` with an empty commentary and `reshareContext.parent` =
    /// the post's URN, as the member in `secrets`. Addition (0.16).
    async fn repost(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        target: &Release,
    ) -> Result<(), ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let person = person_id(secrets)?;
        let body = json!({
            "author": person_urn(&person),
            "commentary": "",
            "visibility": "PUBLIC",
            "distribution": {
                "feedDistribution": "MAIN_FEED",
                "targetEntities": [],
                "thirdPartyDistributionChannels": [],
            },
            "lifecycleState": "PUBLISHED",
            "isReshareDisabledByAuthor": false,
            "reshareContext": { "parent": target.id },
        });
        let url = format!("{}/rest/posts", self.api);
        self.http
            .send(Effect::Publish, classify, |c| {
                self.rest(c.post(&url), token.as_str())
                    .header("Content-Type", "application/json")
                    .body(body.to_string())
            })
            .await?;
        Ok(())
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
        let article = pending.get("article").filter(|a| a.is_object());
        self.create_post(&token, &person, text, &media, article)
            .await
            .map(PendingCheck::Completed)
    }

    /// Listing a member's posts needs `r_member_social`, which LinkedIn
    /// gives only to approved partners; Posta's sign-in has [`SCOPES`].
    /// Addition (0.18).
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: false,
            reason: Some(
                crate::messages::Msg::LinkedinNoPostList.into(),
            ),
            permissions: vec!["r_member_social".into()],
            ..Default::default()
        }
    }

    /// The Posts API "Update Posts" changes a post's `commentary` with the
    /// `w_member_social` permission Posta already has. Addition (0.18).
    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: true,
            reason: None,
            replies: false,
        }
    }

    /// `POST /rest/posts/{urn}` with `X-RestLi-Method: PARTIAL_UPDATE` and
    /// `{"patch":{"$set":{"commentary": ...}}}`, sent once. Only a post
    /// (share or ugcPost URN); a thread reply is a comment, which this
    /// doesn't change.
    async fn edit_live(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
        post: &OutgoingPost,
    ) -> Result<(), ProviderError> {
        if !(release.id.starts_with("urn:li:share:") || release.id.starts_with("urn:li:ugcPost:"))
        {
            return Err(ProviderError::BadBody(
                crate::messages::Msg::LinkedinEditPostsOnly.into(),
            ));
        }
        let token = oauth::access_token(secrets)?.to_string();
        let url = format!("{}/rest/posts/{}", self.api, encode(&release.id));
        let body = json!({ "patch": { "$set": { "commentary": escape_commentary(&post.content) } } });
        self.http
            .send(Effect::Edit, classify, |c| {
                self.rest(c.post(&url), &token)
                    .header("X-RestLi-Method", "PARTIAL_UPDATE")
                    .header("Content-Type", "application/json")
                    .body(body.to_string())
            })
            .await?;
        Ok(())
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
