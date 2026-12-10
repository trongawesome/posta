//! Bluesky over plain XRPC: identifier + app password, text with link and
//! hashtag facets, up to 4 images via `uploadBlob`, threads as replies.
//!
//! The service URL comes from the channel's fields, so tests point it at a
//! local mock server. Like Postiz, every publish signs in again with the app
//! password, so there is no token to refresh.
//!
//! Mentions (Postiz `mention` / `mentionFormat`, bluesky.provider.ts:1065-1098):
//! the composer searches accounts with `app.bsky.actor.searchActors` and
//! writes `@handle`. Postiz signs in for every search; Bluesky allows only
//! 30 sign-ins per 5 minutes per account, so searches here reuse one
//! session per account until Bluesky says it expired. When publishing,
//! each `@handle` becomes a mention facet with the account's DID
//! (`com.atproto.identity.resolveHandle`), as Postiz's `RichText.detectFacets`
//! does; a handle that does not resolve stays plain text.
//!
//! Statistics (additions 0.14) are read from Bluesky's public AppView
//! (`https://public.api.bsky.app`) without signing in, as Postiz does for
//! posts (bluesky.provider.ts:853-930): it indexes posts from every server,
//! self-hosted ones included, and spares the strictly limited sign-ins.
//! Post: `app.bsky.feed.getPosts?uris=` (Postiz). Channel:
//! `app.bsky.actor.getProfile?actor=` (the request `connect` already makes;
//! Postiz has no Bluesky channel statistics), with `followersCount`,
//! `followsCount` and `postsCount` from the `profileViewDetailed` lexicon.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use super::http::{Classified, Effect, HttpClient};
use super::{
    AccountDetails, Connected, MediaFile, MentionCandidate, OutgoingPost, Provider,
    ProviderContext, ProviderError, Release, RemotePost, ReplyTo, Secrets, field, parse_time,
};
use super::insights;
use crate::analytics::{Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use crate::types::{
    AuthKind, FieldKind, FieldSpec, Fields, LiveEditInfo, PlatformPostsInfo, ProviderInfo,
};

pub const MAX_GRAPHEMES: usize = 300;
pub const MAX_IMAGES: usize = 4;
/// Bluesky's blob limit is about 1 MB; Postiz shrinks images to 976 KB.
pub const MAX_IMAGE_BYTES: usize = 976 * 1024;

/// Most accounts one search asks Bluesky for.
const SEARCH_LIMIT: usize = 10;

/// Bluesky's public AppView (statistics, no sign-in).
pub const PUBLIC_APPVIEW: &str = "https://public.api.bsky.app";
/// Ranges offered: TikTok's, since every value is a count as of now.
pub const ANALYTICS_DAYS: &[u32] = &[7, 30];

pub struct Bluesky {
    http: HttpClient,
    app_url: String,
    /// The public AppView statistics are read from.
    appview: String,
    /// Access tokens for mention searches, per `service identifier`.
    search_sessions: Mutex<HashMap<String, String>>,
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
            appview: PUBLIC_APPVIEW.into(),
            search_sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Base URL used to build links to published posts.
    pub fn with_app_url(mut self, url: &str) -> Self {
        self.app_url = url.trim_end_matches('/').into();
        self
    }

    /// Another AppView for statistics (tests).
    pub fn with_appview(mut self, url: &str) -> Self {
        self.appview = url.trim_end_matches('/').into();
        self
    }

    /// One public read (no sign-in, no retries).
    async fn stats_get(&self, method: &str, query: &[(&str, &str)]) -> Result<Value, AnalyticsError> {
        let url = format!("{}/xrpc/{method}", self.appview);
        insights::read(&self.http, "Bluesky", stats_pre, classify, |c| {
            c.get(&url).query(query)
        })
        .await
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

    /// Mention facets for each `@handle` that resolves to an account
    /// (`RichText.detectFacets`). One request per handle, no retry; a
    /// failure leaves that handle as text.
    async fn mention_facets(&self, service: &str, token: &str, text: &str) -> Vec<Value> {
        let mut out = Vec::new();
        for (start, end, handle) in mention_handles(text) {
            let url = format!("{service}/xrpc/com.atproto.identity.resolveHandle");
            let Ok(r) = self
                .http
                .send_once(|c| c.get(&url).bearer_auth(token).query(&[("handle", &handle)]))
                .await
            else {
                continue;
            };
            if !(200..300).contains(&r.status) {
                continue;
            }
            let did = r.json::<Value>().ok().and_then(|v| v["did"].as_str().map(String::from));
            if let Some(did) = did {
                out.push(json!({
                    "index": { "byteStart": start, "byteEnd": end },
                    "features": [{ "$type": "app.bsky.richtext.facet#mention", "did": did }],
                }));
            }
        }
        out
    }

    /// An access token for searches, signing in when none is kept.
    async fn search_token(&self, secrets: &Secrets, fresh: bool) -> Result<String, ProviderError> {
        let service = secret(secrets, "service")?;
        let identifier = secret(secrets, "identifier")?;
        let key = format!("{service} {identifier}");
        if !fresh && let Some(t) = self.search_sessions.lock().unwrap().get(&key) {
            return Ok(t.clone());
        }
        let session = self
            .login(&service, &identifier, &secret(secrets, "password")?)
            .await?;
        self.search_sessions
            .lock()
            .unwrap()
            .insert(key, session.access_jwt.clone());
        Ok(session.access_jwt)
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
        let mut facets = facets(&post.content);
        facets.extend(
            self.mention_facets(&service, &session.access_jwt, &post.content)
                .await,
        );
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

        let rkey = record_key(POST_COLLECTION, &post.post_id);
        let created = self
            .create_once(&service, &session, POST_COLLECTION, &rkey, record)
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

    /// The record `rkey` of `collection` in the signed-in repo, if it
    /// exists (`com.atproto.repo.getRecord`; one request, no retry). `None`
    /// for "not found" and for a failed read.
    async fn get_record(
        &self,
        service: &str,
        session: &Session,
        collection: &str,
        rkey: &str,
    ) -> Option<Value> {
        let url = format!("{service}/xrpc/com.atproto.repo.getRecord");
        let r = self
            .http
            .send_once(|c| {
                c.get(&url).bearer_auth(&session.access_jwt).query(&[
                    ("repo", session.did.as_str()),
                    ("collection", collection),
                    ("rkey", rkey),
                ])
            })
            .await
            .ok()?;
        if !(200..300).contains(&r.status) {
            return None;
        }
        let v: Value = r.json().ok()?;
        (v["uri"].is_string() && v["cid"].is_string()).then_some(v)
    }

    /// `com.atproto.repo.createRecord` with a record key fixed by Posta, so
    /// the record is created at most once: an existing record under the key
    /// is the earlier attempt and is returned instead of creating another;
    /// a failure that may have created it is checked the same way. Bluesky
    /// refuses a second record under the same key, so a rate-limited request
    /// is safely sent again (`PublishDeduplicated`).
    async fn create_once(
        &self,
        service: &str,
        session: &Session,
        collection: &str,
        rkey: &str,
        record: Value,
    ) -> Result<Value, ProviderError> {
        if let Some(found) = self.get_record(service, session, collection, rkey).await {
            return Ok(found);
        }
        let url = format!("{service}/xrpc/com.atproto.repo.createRecord");
        let body = json!({
            "repo": session.did,
            "collection": collection,
            "rkey": rkey,
            "record": record,
        });
        let token = session.access_jwt.clone();
        let created = self
            .http
            .send_json::<Value, _>(Effect::PublishDeduplicated, classify, |c| {
                c.post(&url).bearer_auth(&token).json(&body)
            })
            .await;
        match created {
            Ok(v) => Ok(v),
            Err(e @ (ProviderError::RefreshToken | ProviderError::Disconnected(_))) => Err(e),
            Err(e) => match self.get_record(service, session, collection, rkey).await {
                Some(found) => Ok(found),
                None => Err(e),
            },
        }
    }
}

const POST_COLLECTION: &str = "app.bsky.feed.post";
const REPOST_COLLECTION: &str = "app.bsky.feed.repost";

/// The base-32 alphabet of TIDs (atproto "Record Key" / "TID" specs).
const TID_CHARS: &[u8; 32] = b"234567abcdefghijklmnopqrstuvwxyz";

/// A record key fixed by `key` (Posta's post id, or what is reposted), so
/// every attempt of the same post writes the same record. Shaped as a TID,
/// which is what the `app.bsky.feed.post` and `app.bsky.feed.repost`
/// lexicons declare (`"key": "tid"`): 13 base-32 characters for a 64-bit
/// number whose top bit is 0, a 53-bit microsecond time and a 10-bit clock
/// id. Both come from a SHA-256 of the key; the time falls in 2023-2024, so
/// it never sorts after a key the platform makes for a new record.
pub fn record_key(collection: &str, key: &str) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(format!("posta:{collection}:{key}").as_bytes());
    let n = u64::from_be_bytes(h[..8].try_into().expect("8 bytes"));
    const BASE_US: u64 = 1_672_531_200_000_000; // 2023-01-01T00:00:00Z
    let micros = BASE_US + (n >> 19) % (1u64 << 45);
    let clock = n & 0x3ff;
    let v = (micros << 10) | clock;
    (0..13)
        .rev()
        .map(|i| TID_CHARS[((v >> (i * 5)) & 31) as usize] as char)
        .collect()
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

/// XRPC rate limits: HTTP 429 or the `RateLimitExceeded` error name.
fn stats_pre(body: &str, status: u16) -> Option<insights::Kind> {
    (status == 429 || body.contains("RateLimitExceeded")).then_some(insights::Kind::RateLimit)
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

/// `@handle` mentions in `text` as (byte start of `@`, byte end, handle),
/// with the atproto `RichText` rule: `@` after the start, a space or `(`,
/// then a domain-like handle with at least one dot. A trailing `.` is not
/// part of the handle.
pub fn mention_handles(text: &str) -> Vec<(usize, usize, String)> {
    let re = Regex::new(r"(?:^|\s|\()(@)([a-zA-Z0-9.-]+)").expect("regex");
    let mut out = Vec::new();
    for c in re.captures_iter(text) {
        let at = c.get(1).expect("group");
        let h = c.get(2).expect("group");
        let handle = h.as_str().trim_end_matches('.');
        let valid = handle.contains('.')
            && handle
                .split('.')
                .all(|l| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-'))
            && handle
                .rsplit('.')
                .next()
                .is_some_and(|tld| tld.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic()));
        if valid {
            out.push((at.start(), h.start() + handle.len(), handle.to_string()));
        }
    }
    out
}

/// Shrinks an image over the blob limit by 10% steps, re-encoding as JPEG.
pub(crate) fn shrink_image(bytes: Vec<u8>, mime: &str) -> Result<(Vec<u8>, String), ProviderError> {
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

    fn searches_mentions(&self) -> bool {
        true
    }

    /// Postiz `mention`: `searchActors({ q })`, each actor as
    /// `{ id: handle, label: displayName, image: avatar }`. Postiz drops
    /// actors without a display name; here the handle stands in.
    async fn search_mentions(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        query: &str,
    ) -> Result<Vec<MentionCandidate>, ProviderError> {
        let service = secret(secrets, "service")?;
        let url = format!("{service}/xrpc/app.bsky.actor.searchActors");
        let limit = SEARCH_LIMIT.to_string();
        let mut fresh = false;
        loop {
            let token = self.search_token(secrets, fresh).await?;
            let r = self
                .http
                .send_once(|c| {
                    c.get(&url)
                        .bearer_auth(&token)
                        .query(&[("q", query), ("limit", limit.as_str())])
                })
                .await?;
            let body = r.text();
            let expired = r.status == 401
                || body.contains("ExpiredToken")
                || body.contains("InvalidToken");
            if expired && !fresh {
                fresh = true;
                continue;
            }
            if !(200..300).contains(&r.status) {
                if expired {
                    return Err(ProviderError::BadBody(
                        "Bluesky did not accept the sign-in for searching. Try again, or reconnect the channel".into(),
                    ));
                }
                return Err(super::http::search_error("Bluesky", r.status, &body));
            }
            let v: Value = serde_json::from_str(&body).map_err(|_| {
                ProviderError::BadBody("Bluesky sent an answer Posta could not read".into())
            })?;
            let actors = v["actors"].as_array().cloned().unwrap_or_default();
            return Ok(actors
                .iter()
                .filter_map(|a| {
                    let handle = a["handle"].as_str().filter(|h| !h.is_empty())?;
                    let label = a["displayName"]
                        .as_str()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .unwrap_or(handle);
                    Some(MentionCandidate {
                        id: handle.into(),
                        label: label.into(),
                        handle: Some(format!("@{handle}")),
                        avatar_url: a["avatar"].as_str().map(String::from),
                    })
                })
                .collect());
        }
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
            return Err(crate::messages::Msg::BlueskyTooManyImages { max: MAX_IMAGES }.into());
        }
        if post.media.iter().any(|m| !m.mime.starts_with("image/")) {
            return Err(crate::messages::Msg::BlueskyNoVideo.into());
        }
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err(crate::messages::Msg::PostEmpty.into());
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

    // ----------------------------------------------------------- plugs

    /// Postiz `bluesky-autoRepostPost` and `bluesky-autoPlugPost`
    /// (`@Plug`, bluesky.provider.ts:931-1060). Postiz has no `@PostPlug`
    /// for Bluesky. Likes come from the public AppView (`getPosts`), which
    /// costs nothing and needs no sign-in.
    fn plugs(&self) -> crate::plugs::PlugCaps {
        crate::plugs::PlugCaps {
            like_repost: true,
            like_reply: true,
            ..Default::default()
        }
    }

    /// Postiz `agent.repost(uri, cid)` (bluesky.provider.ts:974): a
    /// `app.bsky.feed.repost` record `{subject: {uri, cid}, createdAt}`
    /// made with `com.atproto.repo.createRecord` (`@atproto/api`
    /// `Agent.repost`). Signs in like `post`. The record key comes from the
    /// reposted post, so an account reposts it at most once. Addition (0.16).
    async fn repost(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        target: &Release,
    ) -> Result<(), ProviderError> {
        let subject = strong_ref(target)?;
        let service = secret(secrets, "service")?;
        let session = self
            .login(
                &service,
                &secret(secrets, "identifier")?,
                &secret(secrets, "password")?,
            )
            .await?;
        let record = json!({
            "$type": REPOST_COLLECTION,
            "subject": subject,
            "createdAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        });
        let rkey = record_key(REPOST_COLLECTION, &target.id);
        let created = self
            .create_once(&service, &session, REPOST_COLLECTION, &rkey, record)
            .await?;
        if created.get("uri").and_then(Value::as_str).is_none() {
            return Err(ProviderError::Unknown(
                "Bluesky accepted the repost but did not return its address".into(),
            ));
        }
        Ok(())
    }

    // ------------------------------------------------------- analytics

    /// No permission to ask for: everything is public. Counts are as of
    /// now, so the range changes nothing (presented as TikTok's).
    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: Vec::new(),
            option: None,
        })
    }

    /// The profile's follower, following and post counts as of now.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        _days: u32,
        _offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let did = secret(secrets, "did")?;
        let v = self
            .stats_get("app.bsky.actor.getProfile", &[("actor", did.as_str())])
            .await?;
        let today = insights::ymd(ctx.now());
        Ok([
            ("followersCount", "Followers"),
            ("followsCount", "Following"),
            ("postsCount", "Posts"),
        ]
        .into_iter()
        .filter(|(k, _)| !v[*k].is_null())
        .map(|(k, label)| {
            AnalyticsMetric::single(label, Aggregation::Latest, &today, insights::number(&v[k]))
        })
        .collect())
    }

    /// Postiz `postAnalytics` (bluesky.provider.ts:856-930): likes,
    /// reposts, replies, quotes and bookmarks of the post, by its at:// URI.
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        _secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = self
            .stats_get("app.bsky.feed.getPosts", &[("uris", release.id.as_str())])
            .await?;
        let post = &v["posts"][0];
        if post.is_null() {
            return Ok(Vec::new());
        }
        let today = insights::ymd(ctx.now());
        Ok([
            ("likeCount", "Likes"),
            ("repostCount", "Reposts"),
            ("replyCount", "Replies"),
            ("quoteCount", "Quotes"),
            ("bookmarkCount", "Bookmarks"),
        ]
        .into_iter()
        .filter(|(k, _)| !post[*k].is_null())
        .map(|(k, label)| {
            AnalyticsMetric::single(label, Aggregation::Sum, &today, insights::number(&post[k]))
        })
        .collect())
    }

    /// The account's latest posts from the public AppView (addition 0.18;
    /// no sign-in needed). Bluesky has no edit, so the default refusal
    /// stands for `live_edit`.
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            ..Default::default()
        }
    }

    /// `app.bsky.feed.getAuthorFeed` with `filter=posts_no_replies`; reposts
    /// of other accounts' posts are left out. The id is the at:// URI, as
    /// `publish` stores it.
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let did = secret(secrets, "did")?;
        let url = format!("{}/xrpc/app.bsky.feed.getAuthorFeed", self.appview);
        let limit = limit.clamp(1, 100).to_string();
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).query(&[
                    ("actor", did.as_str()),
                    ("filter", "posts_no_replies"),
                    ("limit", limit.as_str()),
                ])
            })
            .await?;
        Ok(v["feed"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|item| item["reason"].is_null())
            .map(|item| &item["post"])
            .filter(|p| p["author"]["did"].as_str() == Some(did.as_str()))
            .filter_map(|p| {
                let uri = p["uri"].as_str()?;
                let rkey = uri.rsplit('/').next().unwrap_or_default();
                let handle = p["author"]["handle"].as_str().unwrap_or(&did);
                let embed = &p["embed"];
                let thumb = embed["images"][0]["thumb"]
                    .as_str()
                    .or(embed["thumbnail"].as_str())
                    .or(embed["media"]["images"][0]["thumb"].as_str())
                    .or(embed["external"]["thumb"].as_str())
                    .map(String::from);
                Some(RemotePost {
                    id: uri.into(),
                    url: format!("{}/profile/{handle}/post/{rkey}", self.app_url),
                    text: p["record"]["text"].as_str().unwrap_or_default().into(),
                    created_at: parse_time(&p["record"]["createdAt"])
                        .or_else(|| parse_time(&p["indexedAt"])),
                    media_thumb: thumb,
                    meta: json!({ "uri": uri, "cid": p["cid"] }),
                })
            })
            .collect())
    }

    /// Relay plan, the same requests as `post` for a text post: sign in
    /// (`createSession`, a new session that leaves the app's alone), read
    /// the record under the post's fixed key (an earlier attempt ends the
    /// post there), then `createRecord` under that key (a repeat is
    /// refused by Bluesky, so it is `publish_dedup`). Replies point at the
    /// first post and the previous one by the values those steps
    /// extracted.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::*;
        input.media_allowed()?;
        if input
            .posts
            .iter()
            .flat_map(|p| &p.media)
            .any(|m| !m.mime.starts_with("image/") || m.mime == "image/gif")
        {
            return Err(crate::messages::Msg::RelayVideoNotYet {
                platform: "Bluesky".into(),
            }
            .into());
        }
        let mut parts = RelayParts::default();
        let service = secret(input.secrets, "service").map_err(|e| e.to_string())?;
        let mut secrets = std::collections::BTreeMap::new();
        for k in ["identifier", "password"] {
            secrets.insert(
                k.to_string(),
                secret(input.secrets, k).map_err(|e| e.to_string())?,
            );
        }
        let login_refused = |contains: Option<&str>, status: Option<u16>, m: &str| ClassifyRule {
            status,
            contains: contains.map(String::from),
            class: ClassAs::Disconnect,
            message: Some(m.into()),
        };
        let mut segments = Vec::new();
        for (i, p) in input.posts.iter().enumerate() {
            {
                let rkey = record_key(POST_COLLECTION, &p.post_id);
                let session = Step::new(
                    "session",
                    StepEffect::Safe,
                    crate::relay::plan::Request::new(
                        "POST",
                        format!("{service}/xrpc/com.atproto.server.createSession"),
                    )
                    .json(json!({
                        "identifier": "{{secret.identifier}}",
                        "password": "{{secret.password}}",
                    })),
                )
                .extract("jwt", "/accessJwt")
                .extract("did", "/did")
                .extract("handle", "/handle")
                .classify(login_refused(
                    Some("AuthFactorTokenRequired"),
                    None,
                    "Bluesky asked for a two-factor code; use an app password instead",
                ))
                .classify(login_refused(
                    None,
                    Some(401),
                    "Bluesky rejected the identifier or app password; reconnect the channel",
                ));
                let mut existing = Step::new(
                    "existing",
                    StepEffect::Safe,
                    crate::relay::plan::Request::new(
                        "GET",
                        format!(
                            "{service}/xrpc/com.atproto.repo.getRecord?repo={{{{v.did}}}}&collection={POST_COLLECTION}&rkey={rkey}"
                        ),
                    )
                    .header("Authorization", "Bearer {{v.jwt}}"),
                )
                .extract("uri", "/uri")
                .extract("cid", "/cid");
                existing.optional = true;
                existing.done_if = Some(DoneIf { status: 200 });
                let mut record = json!({
                    "$type": POST_COLLECTION,
                    "text": p.content,
                    "createdAt": "{{now}}",
                });
                let mut f = facets(&p.content);
                // Mentions: resolved to DIDs when the post was handed over
                // (`relay_resolve`). A handle that did not resolve stays
                // text, as a local publish leaves it.
                for (start, end, handle) in mention_handles(&p.content) {
                    if let Some(did) = input.handles.get(&handle.to_lowercase()) {
                        f.push(json!({
                            "index": { "byteStart": start, "byteEnd": end },
                            "features": [{ "$type": "app.bsky.richtext.facet#mention", "did": did }],
                        }));
                    }
                }
                if !f.is_empty() {
                    record["facets"] = Value::Array(f);
                }
                let mut uploads = Vec::new();
                let mut images = Vec::new();
                for (k, m) in p.media.iter().enumerate() {
                    // A blob not referenced by a record is never seen: safe.
                    let idx = parts.use_media(i, k, MediaConvert::BlueskyShrink);
                    let mut req = crate::relay::plan::Request::new(
                        "POST",
                        format!("{service}/xrpc/com.atproto.repo.uploadBlob"),
                    )
                    .header("Authorization", "Bearer {{v.jwt}}");
                    req.body = Body::Media { index: idx };
                    uploads.push(
                        Step::new(&format!("upload {k}"), StepEffect::Safe, req)
                            .extract(&format!("b{k}"), "/blob"),
                    );
                    images.push(json!({
                        "alt": m.alt.clone().unwrap_or_default(),
                        "image": format!("{{{{v.b{k}}}}}"),
                    }));
                }
                if !images.is_empty() {
                    record["embed"] = json!({ "$type": "app.bsky.embed.images", "images": images });
                }
                if i > 0 {
                    record["reply"] = json!({
                        "root": { "uri": seg_var(0, "uri"), "cid": seg_var(0, "cid") },
                        "parent": { "uri": seg_var(i - 1, "uri"), "cid": seg_var(i - 1, "cid") },
                    });
                }
                let create = Step::new(
                    "create",
                    StepEffect::PublishDedup,
                    crate::relay::plan::Request::new(
                        "POST",
                        format!("{service}/xrpc/com.atproto.repo.createRecord"),
                    )
                    .header("Authorization", "Bearer {{v.jwt}}")
                    .json(json!({
                        "repo": "{{v.did}}",
                        "collection": POST_COLLECTION,
                        "rkey": rkey,
                        "record": record,
                    })),
                )
                .extract("uri", "/uri")
                .extract("cid", "/cid");
                let mut steps = vec![session, existing];
                steps.extend(uploads);
                steps.push(create);
                segments.push(Segment {
                    post_id: p.post_id.clone(),
                    delay_minutes: if i == 0 { 0 } else { p.delay_minutes },
                    steps,
                    release: ReleaseTemplate {
                        id: "{{v.uri}}".into(),
                        url: format!("{}/profile/{{{{v.handle}}}}/post/{rkey}", self.app_url),
                        meta: json!({ "uri": "{{v.uri}}", "cid": "{{v.cid}}" }),
                        url_fallback: None,
                    },
                });
            }
        }
        Ok(RelayParts {
            auth: Auth::Static,
            segments,
            secrets,
            media: parts.media,
            ..Default::default()
        })
    }

    /// The DIDs of the handles the thread mentions, looked up when it is
    /// handed over (the relay sends them as they were then: a handle that
    /// changes owner later still points at the account it named at
    /// hand-over).
    async fn relay_resolve(
        &self,
        posts: &[crate::relay::plan::RelayPost],
        secrets: &Secrets,
    ) -> Result<std::collections::BTreeMap<String, String>, ProviderError> {
        let mut out = std::collections::BTreeMap::new();
        let handles: std::collections::BTreeSet<String> = posts
            .iter()
            .flat_map(|p| mention_handles(&p.content))
            .map(|(_, _, h)| h.to_lowercase())
            .collect();
        if handles.is_empty() {
            return Ok(out);
        }
        let service = secret(secrets, "service")?;
        let token = self.search_token(secrets, false).await?;
        for handle in handles {
            let url = format!("{service}/xrpc/com.atproto.identity.resolveHandle");
            let Ok(r) = self
                .http
                .send_once(|c| c.get(&url).bearer_auth(&token).query(&[("handle", &handle)]))
                .await
            else {
                continue;
            };
            if !(200..300).contains(&r.status) {
                continue;
            }
            if let Some(did) = r.json::<Value>().ok().and_then(|v| v["did"].as_str().map(String::from)) {
                out.insert(handle, did);
            }
        }
        Ok(out)
    }

    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: false,
            reason: Some(
                crate::messages::Msg::BlueskyNoEdit.into(),
            ),

            replies: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_mention_handles_like_richtext() {
        let t = "hi @alice.bsky.social and (@bob.dev. not@me.com @nodot @-x.com";
        let found: Vec<_> = mention_handles(t).into_iter().map(|(s, e, h)| (&t[s..e], h)).collect();
        assert_eq!(
            found,
            vec![
                ("@alice.bsky.social", "alice.bsky.social".to_string()),
                ("@bob.dev", "bob.dev".to_string()),
            ]
        );
    }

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
