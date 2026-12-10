//! Bluesky over plain XRPC: identifier + app password, text with link and
//! hashtag facets, up to 4 images via `uploadBlob`, threads as replies.
//!
//! The service URL comes from the channel's fields, so tests point it at a
//! local mock server. Like Postiz, every publish signs in again with the app
//! password, so there is no token to refresh.

use async_trait::async_trait;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use super::http::{Classified, Effect, HttpClient};
use super::{
    AccountDetails, Connected, MediaFile, OutgoingPost, Provider, ProviderError, Release, ReplyTo,
    Secrets, field,
};
use crate::types::{AuthKind, FieldKind, FieldSpec, Fields, ProviderInfo};

pub const MAX_GRAPHEMES: usize = 300;
pub const MAX_IMAGES: usize = 4;
/// Bluesky's blob limit is about 1 MB; Postiz shrinks images to 976 KB.
pub const MAX_IMAGE_BYTES: usize = 976 * 1024;

pub struct Bluesky {
    http: HttpClient,
    app_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    access_jwt: String,
    did: String,
    handle: String,
}

impl Bluesky {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            app_url: "https://bsky.app".into(),
        }
    }

    /// Base URL used to build links to published posts.
    pub fn with_app_url(mut self, url: &str) -> Self {
        self.app_url = url.trim_end_matches('/').into();
        self
    }

    async fn login(
        &self,
        service: &str,
        identifier: &str,
        password: &str,
    ) -> Result<Session, ProviderError> {
        let url = format!("{service}/xrpc/com.atproto.server.createSession");
        let body = json!({ "identifier": identifier, "password": password });
        self.http
            .send_json(Effect::Safe, classify_login, |c| c.post(&url).json(&body))
            .await
    }

    async fn upload(
        &self,
        service: &str,
        token: &str,
        m: &MediaFile,
    ) -> Result<Value, ProviderError> {
        if !m.mime.starts_with("image/") {
            return Err(ProviderError::BadBody(
                "Posta can't send video to Bluesky yet; remove the video and try again".into(),
            ));
        }
        let bytes = tokio::fs::read(&m.path).await.map_err(|e| {
            ProviderError::BadBody(format!("could not read media {}: {e}", m.path.display()))
        })?;
        let (bytes, mime) = shrink_image(bytes, &m.mime)?;
        let url = format!("{service}/xrpc/com.atproto.repo.uploadBlob");
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.post(&url)
                    .bearer_auth(token)
                    .header("Content-Type", &mime)
                    .body(bytes.clone())
            })
            .await?;
        v.get("blob").cloned().ok_or_else(|| {
            ProviderError::BadBody("Bluesky did not return the uploaded image".into())
        })
    }

    async fn post(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply: Option<&ReplyTo>,
    ) -> Result<Release, ProviderError> {
        let service = secret(secrets, "service")?;
        let session = self
            .login(
                &service,
                &secret(secrets, "identifier")?,
                &secret(secrets, "password")?,
            )
            .await?;

        let mut images = Vec::new();
        for m in &post.media {
            let blob = self.upload(&service, &session.access_jwt, m).await?;
            let mut img = json!({ "alt": m.alt.clone().unwrap_or_default(), "image": blob });
            if let (Some(w), Some(h)) = (m.width, m.height) {
                img["aspectRatio"] = json!({ "width": w, "height": h });
            }
            images.push(img);
        }

        let mut record = json!({
            "$type": "app.bsky.feed.post",
            "text": post.content,
            "createdAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        });
        let facets = facets(&post.content);
        if !facets.is_empty() {
            record["facets"] = Value::Array(facets);
        }
        if !images.is_empty() {
            record["embed"] = json!({ "$type": "app.bsky.embed.images", "images": images });
        }
        if let Some(r) = reply {
            record["reply"] =
                json!({ "root": strong_ref(&r.root)?, "parent": strong_ref(&r.parent)? });
        }

        let url = format!("{service}/xrpc/com.atproto.repo.createRecord");
        let body = json!({
            "repo": session.did,
            "collection": "app.bsky.feed.post",
            "record": record,
        });
        let token = session.access_jwt.clone();
        let created: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| {
                c.post(&url).bearer_auth(&token).json(&body)
            })
            .await?;
        let uri = created.get("uri").and_then(Value::as_str);
        let cid = created.get("cid").and_then(Value::as_str);
        let (Some(uri), Some(cid)) = (uri, cid) else {
            return Err(ProviderError::Unknown(
                "Bluesky accepted the post but did not return its address".into(),
            ));
        };
        let rkey = uri.rsplit('/').next().unwrap_or_default();
        Ok(Release {
            id: uri.into(),
            url: format!("{}/profile/{}/post/{rkey}", self.app_url, session.handle),
            meta: json!({ "uri": uri, "cid": cid }),
        })
    }
}

fn secret(s: &Secrets, key: &str) -> Result<String, ProviderError> {
    s.get(key)
        .and_then(Value::as_str)
        .map(|v| v.trim_end_matches('/').to_string())
        .ok_or_else(|| ProviderError::Disconnected(format!("stored sign-in is missing `{key}`")))
}

fn strong_ref(r: &Release) -> Result<Value, ProviderError> {
    let uri = r.meta.get("uri").and_then(Value::as_str);
    let cid = r.meta.get("cid").and_then(Value::as_str);
    match (uri, cid) {
        (Some(uri), Some(cid)) => Ok(json!({ "uri": uri, "cid": cid })),
        _ => Err(ProviderError::BadBody(
            "the post to reply to has no Bluesky address".into(),
        )),
    }
}

fn normalize_service(s: &str) -> String {
    let s = s.trim().trim_end_matches('/');
    if s.starts_with("http://") || s.starts_with("https://") {
        s.to_string()
    } else {
        format!("https://{s}")
    }
}

/// Errors from `createSession`: a refused password needs a reconnect.
fn classify_login(body: &str, status: u16) -> Option<Classified> {
    if body.contains("AuthFactorTokenRequired") {
        return Some(Classified::Disconnect(
            "Bluesky asked for a two-factor code; use an app password instead".into(),
        ));
    }
    if status == 401 || body.contains("AuthenticationRequired") {
        return Some(Classified::Disconnect(
            "Bluesky rejected the identifier or app password; reconnect the channel".into(),
        ));
    }
    classify(body, status)
}

fn classify(body: &str, _status: u16) -> Option<Classified> {
    if body.contains("ExpiredToken") || body.contains("InvalidToken") {
        return Some(Classified::RefreshToken("session expired".into()));
    }
    if body.contains("AccountTakedown") || body.contains("AccountDeactivated") {
        return Some(Classified::Disconnect(
            "the Bluesky account is suspended or deactivated".into(),
        ));
    }
    None
}

/// Link and hashtag facets with UTF-8 byte offsets.
pub fn facets(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let link = Regex::new(r#"https?://[^\s<>"]+"#).expect("regex");
    for m in link.find_iter(text) {
        let url = m
            .as_str()
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '"']);
        out.push(json!({
            "index": { "byteStart": m.start(), "byteEnd": m.start() + url.len() },
            "features": [{ "$type": "app.bsky.richtext.facet#link", "uri": url }],
        }));
    }
    let tag = Regex::new(r"(?:^|\s)(#[^\s#.,!?;:()\[\]{}]+)").expect("regex");
    for c in tag.captures_iter(text) {
        let m = c.get(1).expect("group");
        let name = &m.as_str()[1..];
        if name.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        out.push(json!({
            "index": { "byteStart": m.start(), "byteEnd": m.end() },
            "features": [{ "$type": "app.bsky.richtext.facet#tag", "tag": name }],
        }));
    }
    out
}

/// Shrinks an image over the blob limit by 10% steps, re-encoding as JPEG.
fn shrink_image(bytes: Vec<u8>, mime: &str) -> Result<(Vec<u8>, String), ProviderError> {
    if bytes.len() <= MAX_IMAGE_BYTES {
        return Ok((bytes, mime.to_string()));
    }
    let mut img = image::load_from_memory(&bytes)
        .map_err(|e| ProviderError::BadBody(format!("could not read the image: {e}")))?;
    loop {
        let mut out = std::io::Cursor::new(Vec::new());
        img.to_rgb8()
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .map_err(|e| ProviderError::BadBody(format!("could not shrink the image: {e}")))?;
        let out = out.into_inner();
        if out.len() <= MAX_IMAGE_BYTES || img.width() < 10 || img.height() < 10 {
            return Ok((out, "image/jpeg".into()));
        }
        let (w, h) = (img.width() * 9 / 10, img.height() * 9 / 10);
        img = img.resize(w, h, image::imageops::FilterType::Triangle);
    }
}

/// Registration hook for the `providers!` list.
pub fn register(env: &super::ProviderEnv) -> Option<std::sync::Arc<dyn Provider>> {
    Some(std::sync::Arc::new(Bluesky::new(env.http.clone())))
}

#[async_trait]
impl Provider for Bluesky {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "bluesky".into(),
            name: "Bluesky".into(),
            auth_kind: AuthKind::Fields,
            fields: vec![
                FieldSpec::new(
                    "service",
                    "Service",
                    FieldKind::Text,
                    Some("https://bsky.social unless you use another server"),
                )
                .with_default("https://bsky.social")
                .optional(),
                FieldSpec::new(
                    "identifier",
                    "Handle or email",
                    FieldKind::Text,
                    Some("for example you.bsky.social"),
                ),
                FieldSpec::new(
                    "password",
                    "App password",
                    FieldKind::Password,
                    Some(
                        "Create one in Bluesky under Settings > Privacy and security > App passwords",
                    ),
                ),
            ],
            max_length: MAX_GRAPHEMES,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn mention_format(&self) -> Option<super::MentionFormat> {
        // bluesky.provider.ts mentionFormat: `@handle`.
        Some(super::MentionFormat::Handle)
    }

    fn max_concurrent(&self) -> usize {
        // Postiz: Bluesky limits are per account and per IP.
        6
    }

    /// Bluesky counts graphemes (the core checks the limit).
    fn length_rule(&self) -> String {
        "graphemes (what a reader sees as one character)".into()
    }

    fn text_length(&self, text: &str) -> usize {
        text.graphemes(true).count()
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        if post.media.len() > MAX_IMAGES {
            return Err(format!(
                "Bluesky allows at most {MAX_IMAGES} images per post"
            ));
        }
        if post.media.iter().any(|m| !m.mime.starts_with("image/")) {
            return Err("Posta can't send video to Bluesky yet".into());
        }
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err("the post is empty".into());
        }
        Ok(())
    }

    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let service = normalize_service(
            fields
                .get("service")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("https://bsky.social"),
        );
        let identifier = field(fields, "identifier")?
            .trim_start_matches('@')
            .to_string();
        let password = field(fields, "password")?.to_string();
        let session = self.login(&service, &identifier, &password).await?;

        let url = format!(
            "{service}/xrpc/app.bsky.actor.getProfile?actor={}",
            session.did
        );
        let token = session.access_jwt.clone();
        let profile: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| c.get(&url).bearer_auth(&token))
            .await
            .unwrap_or(Value::Null);
        let name = profile
            .get("displayName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&session.handle)
            .to_string();

        let mut secrets = Secrets::new();
        secrets.insert("service".into(), json!(service));
        secrets.insert("identifier".into(), json!(identifier));
        secrets.insert("password".into(), json!(password));
        secrets.insert("did".into(), json!(session.did));
        Ok(Connected {
            account: AccountDetails {
                external_id: session.did,
                name,
                username: Some(session.handle),
                avatar_url: profile
                    .get("avatar")
                    .and_then(Value::as_str)
                    .map(String::from),
            },
            secrets,
        })
    }

    async fn refresh(&self, secrets: &Secrets) -> Result<Secrets, ProviderError> {
        // Each publish signs in again; checking the password is enough.
        self.login(
            &secret(secrets, "service")?,
            &secret(secrets, "identifier")?,
            &secret(secrets, "password")?,
        )
        .await?;
        Ok(secrets.clone())
    }

    async fn publish(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        self.post(secrets, post, None).await
    }

    async fn comment(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<Release, ProviderError> {
        self.post(secrets, post, Some(reply_to)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_facets_use_byte_offsets() {
        let text = "héllo https://example.com/a. #rust #1";
        let f = facets(text);
        assert_eq!(f.len(), 2);
        let start = text.find("https").unwrap();
        assert_eq!(f[0]["index"]["byteStart"], start);
        assert_eq!(
            f[0]["index"]["byteEnd"],
            start + "https://example.com/a".len()
        );
        assert_eq!(f[0]["features"][0]["uri"], "https://example.com/a");
        assert_eq!(f[1]["features"][0]["tag"], "rust");
        assert_eq!(f[1]["index"]["byteStart"], text.find("#rust").unwrap());
    }

    #[test]
    fn shrinks_large_images() {
        let img = image::RgbImage::from_fn(1400, 1400, |x, y| {
            image::Rgb([
                (x * 7 % 256) as u8,
                (y * 13 % 256) as u8,
                ((x ^ y) % 256) as u8,
            ])
        });
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let bytes = buf.into_inner();
        assert!(
            bytes.len() > MAX_IMAGE_BYTES,
            "fixture too small: {}",
            bytes.len()
        );
        let (out, mime) = shrink_image(bytes, "image/png").unwrap();
        assert!(out.len() <= MAX_IMAGE_BYTES);
        assert_eq!(mime, "image/jpeg");
    }
}
