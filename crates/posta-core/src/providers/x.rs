//! X (Twitter), ported from Postiz's `x.provider.ts`.
//!
//! Postiz signs in with OAuth 1.0a (twitter-api-v2 and an app secret). Posta
//! is a desktop app with no secret to keep, so it uses OAuth 2.0 with PKCE as
//! a public client ("Native App" on X), with the redirect on a fixed,
//! pre-registered loopback port (`docs/PLATFORM-RULES.md`). Everything else
//! follows Postiz: the same requests to `POST /2/tweets`, the same chunked
//! video upload, the same media processing wait and the same error texts
//! (`handleErrors`).
//!
//! Endpoints, checked against docs.x.com on 2026-12-10 (see the report of
//! the change for what could not be checked):
//!
//! | Request | Use |
//! |---|---|
//! | `GET https://x.com/i/oauth2/authorize` | browser sign-in (PKCE S256) |
//! | `POST /2/oauth2/token` (form, `client_id` in the body) | code exchange and refresh |
//! | `GET /2/users/me?user.fields=...` | the signed-in account |
//! | `POST /2/media/upload` (multipart `media`, `media_category`) | pictures and GIFs in one request |
//! | `POST /2/media/upload/initialize` (JSON) | start a video upload |
//! | `POST /2/media/upload/{id}/append` (multipart `segment_index`, `media`) | one video chunk |
//! | `POST /2/media/upload/{id}/finalize` | end a video upload |
//! | `GET /2/media/upload?command=STATUS&media_id=` | video processing state |
//! | `POST /2/tweets` (JSON) | publish a post or a reply |
//! | `GET /2/users/by/username/{username}?user.fields=...` | mention search: the account with exactly this username (`tweet.read`, `users.read`) |
//! | `GET /2/users/{id}/tweets?tweet.fields=public_metrics&exclude=replies,retweets&start_time=` | channel statistics (Postiz `loadAllTweets`, x.provider.ts:1515-1553) |
//! | `GET /2/tweets/{id}?tweet.fields=public_metrics,created_at` | post statistics (Postiz `postAnalytics`, x.provider.ts:1650-1740) |
//!
//! Videos that X still processes after the upload make the post `Pending`:
//! the scheduler polls `check_status` until every video is ready, then
//! `finalize` creates the post (Postiz `postPending` / `checkPostStatus` /
//! `finalizePost`). X says in `processing_info.check_after_secs` when to look
//! again; it is kept in the pending data as `checkAfterSecs` and the next
//! check waits that long (`pending_check_after`).

use std::sync::Arc;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde_json::{Map, Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::insights;
use super::{
    AccountDetails, Connected, Editor, MediaFile, MentionCandidate, MentionFormat, OutgoingPost,
    PendingCheck,
    Provider, ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, RemotePost,
    ReplyTo, Secrets, ValidationContext, VideoLimits, parse_time,
};
use crate::analytics::{Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use crate::types::{LiveEditInfo, PlatformPostsInfo};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{FieldKind, FieldSpec, ProviderInfo, SettingField, SettingKind};

pub const ID: &str = "x";
/// The port registered as the callback in the X developer app
/// (`http://127.0.0.1:8723/callback`).
pub const REDIRECT_PORT: u16 = 8723;
/// Weighted characters of a post (Postiz `maxLength`, x.provider.ts:94-106).
pub const MAX_WEIGHTED: i64 = 280;
/// Weighted characters with the "Verified" (X Premium) setting on. Postiz
/// uses 4000 (x.provider.ts:105).
pub const MAX_WEIGHTED_PREMIUM: i64 = 4000;
/// Video upload chunk size, as Postiz (x.provider.ts:587).
pub const CHUNK_SIZE: usize = 1024 * 1024;
/// Pictures the relay uploads in one request: "images up to 5 MB"
/// (docs.x.com, media upload).
const RELAY_MAX_IMAGE: u64 = 5 * 1024 * 1024;
/// Scopes asked at sign-in: post (`tweet.write`, which the create endpoint
/// lists with `tweet.read` and `users.read`), upload media (`media`, the
/// current name of `media.write`), and keep the sign-in (`offline.access`).
pub const SCOPES: &[&str] = &[
    "tweet.read",
    "tweet.write",
    "users.read",
    "media",
    "offline.access",
];

/// The "who can reply" choices (Postiz `XDto.who_can_reply_post`).
const REPLY_CHOICES: &[(&str, &str)] = &[
    ("everyone", "Everyone"),
    ("following", "Accounts you follow"),
    ("mentionedUsers", "Only accounts you mention"),
    ("subscribers", "Your subscribers"),
    ("verified", "Verified accounts"),
];

const IMAGE_TYPES: &[&str] = &["image/jpeg", "image/png", "image/gif", "image/webp"];
const VIDEO_TYPES: &[&str] = &["video/mp4", "video/quicktime"];
const COMMUNITY_PREFIX: &str = "https://x.com/i/communities/";

pub struct X {
    http: HttpClient,
    /// `https://api.x.com`
    api: String,
    /// `https://x.com`
    auth: String,
    redirect: RedirectStyle,
}

pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(X::new(
        env.http.clone(),
        "https://api.x.com",
        "https://x.com",
    )))
}

impl X {
    /// `api` serves `/2/...`, `auth` serves `/i/oauth2/authorize`.
    pub fn new(http: HttpClient, api: &str, auth: &str) -> Self {
        Self {
            http,
            api: api.trim_end_matches('/').into(),
            auth: auth.trim_end_matches('/').into(),
            redirect: RedirectStyle::LoopbackFixed {
                host: "127.0.0.1".into(),
                port: REDIRECT_PORT,
                path: "/callback".into(),
            },
        }
    }

    /// Another redirect (tests use a free port instead of 8723).
    pub fn with_redirect(mut self, r: RedirectStyle) -> Self {
        self.redirect = r;
        self
    }

    fn spec(&self) -> OAuthSpec {
        OAuthSpec::new(
            &format!("{}/i/oauth2/authorize", self.auth),
            &format!("{}/2/oauth2/token", self.api),
            SCOPES,
            Pkce::S256,
            self.redirect.clone(),
        )
    }

    /// The signed-in account (Postiz `authenticate`, x.provider.ts:493-503,
    /// same `user.fields`).
    async fn me(&self, token: &str) -> Result<Value, ProviderError> {
        let url = format!("{}/2/users/me", self.api);
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).bearer_auth(token).query(&[(
                    "user.fields",
                    "username,verified,verified_type,profile_image_url,name",
                )])
            })
            .await?;
        Ok(v["data"].clone())
    }

    /// Uploads one file. Pictures go in one request, videos in chunks.
    async fn upload(
        &self,
        ctx: &ProviderContext,
        token: &str,
        m: &MediaFile,
    ) -> Result<Uploaded, ProviderError> {
        if is_video(m) {
            return self.upload_video(ctx, token, m).await;
        }
        let bytes = ctx.media_bytes(m).await?;
        // Postiz re-encodes every picture as a GIF of width 1000 with sharp
        // (x.provider.ts:763-775); Posta sends the file as it is.
        let category = if m.mime == "image/gif" {
            "tweet_gif"
        } else {
            "tweet_image"
        };
        let url = format!("{}/2/media/upload", self.api);
        let mime = m.mime.clone();
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                let form = Form::new()
                    .text("media_category", category)
                    .part("media", media_part(bytes.clone(), &mime));
                c.post(&url).bearer_auth(token).multipart(form)
            })
            .await?;
        uploaded(&v)
    }

    /// INIT, APPEND per 1 MB, FINALIZE (Postiz `uploadVideoInChunks`,
    /// x.provider.ts:589-656). The file is read one chunk at a time.
    async fn upload_video(
        &self,
        ctx: &ProviderContext,
        token: &str,
        m: &MediaFile,
    ) -> Result<Uploaded, ProviderError> {
        let size = ctx.media_len(m)?;
        let url = format!("{}/2/media/upload/initialize", self.api);
        let init = json!({
            "media_type": m.mime,
            "total_bytes": size,
            "media_category": "tweet_video",
        });
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.post(&url).bearer_auth(token).json(&init)
            })
            .await?;
        let id = v["data"]["id"]
            .as_str()
            .ok_or_else(|| {
                ProviderError::BadBody("X did not start the video upload (no media id)".into())
            })?
            .to_string();

        let url = format!("{}/2/media/upload/{id}/append", self.api);
        let mut offset = 0u64;
        let mut i = 0usize;
        while offset < size {
            let len = (size - offset).min(CHUNK_SIZE as u64) as usize;
            let chunk = ctx.media_chunk(m, offset, len).await?;
            offset += len as u64;
            let index = i;
            i += 1;
            self.http
                .send(Effect::Safe, classify, |c| {
                    let form = Form::new()
                        .text("segment_index", index.to_string())
                        .part("media", media_part(chunk.clone(), "application/octet-stream"));
                    c.post(&url).bearer_auth(token).multipart(form)
                })
                .await?;
        }

        let url = format!("{}/2/media/upload/{id}/finalize", self.api);
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| c.post(&url).bearer_auth(token))
            .await?;
        let mut up = uploaded(&v)?;
        up.id = id;
        Ok(up)
    }

    /// One STATUS read (Postiz `mediaProcessingStatus`, x.provider.ts:661-674).
    async fn media_status(&self, token: &str, id: &str) -> Result<Value, ProviderError> {
        let url = format!("{}/2/media/upload", self.api);
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url)
                    .bearer_auth(token)
                    .query(&[("command", "STATUS"), ("media_id", id)])
            })
            .await?;
        Ok(v["data"]["processing_info"].clone())
    }

    /// `POST /2/tweets` (Postiz `finalizePost`, x.provider.ts:1323-1366).
    async fn tweet(
        &self,
        token: &str,
        body: &Value,
        username: &str,
    ) -> Result<Release, ProviderError> {
        let url = format!("{}/2/tweets", self.api);
        let v: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| {
                c.post(&url).bearer_auth(token).json(body)
            })
            .await?;
        let Some(id) = v["data"]["id"].as_str() else {
            if let Some(e) = v["errors"].as_array().and_then(|a| a.first()) {
                let msg = e["detail"]
                    .as_str()
                    .or(e["message"].as_str())
                    .unwrap_or("X refused the post");
                return Err(ProviderError::BadBody(msg.into()));
            }
            return Err(ProviderError::Unknown(
                "X accepted the post but returned no id".into(),
            ));
        };
        Ok(Release {
            id: id.into(),
            url: format!("https://x.com/{username}/status/{id}"),
            meta: Value::Null,
        })
    }

    async fn create(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: Option<&ReplyTo>,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let username = username(secrets);
        // Sequential on purpose, as Postiz (x.provider.ts:731-732).
        let mut media_ids = Vec::new();
        let mut processing = Vec::new();
        let mut check_after = None;
        for m in &post.media {
            let up = self.upload(ctx, &token, m).await?;
            if up.processing {
                processing.push(up.id.clone());
                check_after = check_after.max(up.check_after);
            }
            media_ids.push(up.id);
        }
        let body = tweet_body(
            &post.content,
            &post.settings,
            &media_ids,
            reply_to.map(|r| r.parent.id.as_str()),
        );
        if processing.is_empty() {
            return Ok(PublishResult::Done(
                self.tweet(&token, &body, &username).await?,
            ));
        }
        let mut data = json!({
            "tweet": body,
            "username": username,
            "processingIds": processing,
        });
        set_check_after(&mut data, check_after);
        Ok(PublishResult::Pending(data))
    }
}

/// What an upload returned.
struct Uploaded {
    id: String,
    /// X is still transcoding it: wait for `succeeded` before posting.
    processing: bool,
    /// X's `check_after_secs` while processing.
    check_after: Option<u64>,
}

fn uploaded(v: &Value) -> Result<Uploaded, ProviderError> {
    let id = v["data"]["id"]
        .as_str()
        .ok_or_else(|| ProviderError::BadBody("X did not return a media id for the upload".into()))?;
    let info = &v["data"]["processing_info"];
    let processing = processing_state(info)?;
    Ok(Uploaded {
        id: id.into(),
        processing,
        check_after: info["check_after_secs"].as_u64(),
    })
}

/// Stores X's `check_after_secs` in the pending data, or drops an old one.
fn set_check_after(data: &mut Value, secs: Option<u64>) {
    if let Some(o) = data.as_object_mut() {
        match secs {
            Some(s) => o.insert("checkAfterSecs".into(), json!(s)),
            None => o.remove("checkAfterSecs"),
        };
    }
}

/// `true` while X is still processing. A missing `processing_info` means the
/// media is ready (x.provider.ts:649-655); `failed` fails the post.
fn processing_state(info: &Value) -> Result<bool, ProviderError> {
    match info["state"].as_str() {
        None | Some("succeeded") => Ok(false),
        Some("failed") => Err(ProviderError::BadBody(match info["error"]["message"].as_str() {
            Some(m) => format!("X failed to process the uploaded video: {m}"),
            None => "X failed to process the uploaded video".into(),
        })),
        Some(_) => Ok(true),
    }
}

fn media_part(bytes: Vec<u8>, mime: &str) -> Part {
    let part = Part::bytes(bytes.clone()).file_name("media");
    part.mime_str(mime)
        .unwrap_or_else(|_| Part::bytes(bytes).file_name("media"))
}

fn is_video(m: &MediaFile) -> bool {
    m.mime.starts_with("video/")
}

fn username(s: &Secrets) -> String {
    s.get("username")
        .and_then(Value::as_str)
        .unwrap_or("i/web")
        .to_string()
}

/// Postiz `assetBoolean` (social.abstract.ts:318-323).
/// X Premium: the post's "Verified account" setting, the first post's (for
/// a reply), or the account's `verified` flag saved at sign-in.
fn premium(ctx: &ValidationContext, post: &OutgoingPost) -> bool {
    flag(&post.settings["verified"])
        || flag(ctx.root_setting("verified"))
        || flag(ctx.channel_value("verified"))
}

fn flag(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// The JSON for `POST /2/tweets`. Root posts carry the reply settings and the
/// community (x.provider.ts:1324-1343); replies carry `reply`
/// (x.provider.ts:1477-1485). Both carry the two disclosure flags.
fn tweet_body(text: &str, settings: &Value, media_ids: &[String], reply_to: Option<&str>) -> Value {
    let mut b = Map::new();
    if reply_to.is_none() {
        if let Some(w) = settings["who_can_reply_post"].as_str()
            && !w.is_empty()
            && w != "everyone"
        {
            b.insert("reply_settings".into(), json!(w));
        }
        if let Some(c) = settings["community"].as_str()
            && !c.trim().is_empty()
        {
            b.insert("share_with_followers".into(), json!(true));
            b.insert(
                "community_id".into(),
                json!(c.trim().rsplit('/').next().unwrap_or_default()),
            );
        }
    }
    // X needs text unless there is media; an empty text is left out.
    if !text.is_empty() {
        b.insert("text".into(), json!(text));
    }
    if !media_ids.is_empty() {
        b.insert("media".into(), json!({ "media_ids": media_ids }));
    }
    if let Some(id) = reply_to {
        b.insert("reply".into(), json!({ "in_reply_to_tweet_id": id }));
    }
    b.insert("made_with_ai".into(), json!(flag(&settings["made_with_ai"])));
    b.insert(
        "paid_partnership".into(),
        json!(flag(&settings["paid_partnership"])),
    );
    Value::Object(b)
}

/// Postiz `handleErrors` (x.provider.ts:160-308), in the same order. Two
/// changes: depleted credits (402) are explained first, and a suspended
/// account disconnects the channel (Postiz fails the post with "please
/// reconnect with another account").
pub fn classify(body: &str, status: u16) -> Option<Classified> {
    let bad = |m: &str| Some(Classified::BadBody(m.into()));
    let has = |s: &str| body.contains(s);
    // Not in Postiz: pay-per-use X answers 402 Payment Required when the
    // prepaid API balance is used up.
    if status == 402 || body.to_ascii_lowercase().contains("credits depleted") {
        return bad(
            "Your X API credits have run out. Buy credits or raise your spending limit in the X Developer Console (Billing, then Credits), then try again",
        );
    }
    if has("You are not permitted to perform this action") {
        return bad(
            "There is a problem posting, please edit your post and check character count and media attachments",
        );
    }
    if has("Service Unavailable") {
        return Some(Classified::Retry(
            "X is currently unavailable, please try again later".into(),
        ));
    }
    if has("Too Many Requests") {
        return Some(Classified::Retry(
            "X rate limit reached, please try again later".into(),
        ));
    }
    if has("maximum of one cashtag") {
        return bad("There can be maximum of one cashtag ($SYMBOL) per post");
    }
    if has("maximum of 4 items") {
        return bad("There must be a maximum of 4 items per post");
    }
    if has("Unsupported Authentication") {
        return Some(Classified::RefreshToken(
            "X authentication has expired, please reconnect your account".into(),
        ));
    }
    if has("You are not allowed to create a Tweet") {
        return bad("You are not allowed to create a post with duplicate content");
    }
    if has("usage-capped") {
        return bad("Posting failed - capped reached. Please try again later");
    }
    if has("user-suspended") {
        return Some(Classified::Disconnect(
            "Your X account has been suspended, please reconnect with another account".into(),
        ));
    }
    if has("duplicate-rules") {
        return bad("You have already posted this post, please wait before posting again");
    }
    if has("Your account is not permitted to access this feature") {
        return bad("X blocked your request");
    }
    if has("The Tweet contains an invalid URL.") {
        return bad("The Tweet contains a URL that is not allowed on X");
    }
    if has("This user is not allowed to post a video longer than 2 minutes") {
        return bad(
            "The video you are trying to post is longer than 2 minutes, which is not allowed for this account",
        );
    }
    if has("This user is not allowed to post a video longer than 10 minutes") {
        return bad(
            "The video you are trying to post is longer than 10 minutes, which is not allowed for this account",
        );
    }
    if has("Your account is temporarily locked") {
        return bad(
            "Your X account is temporarily locked, log in to x.com to unlock it and then try again",
        );
    }
    if has("Crypto addresses are prohibited") {
        return bad(
            "X does not allow crypto addresses in posts for the first 7 days after connecting the account",
        );
    }
    if has("Your media IDs are invalid") {
        return bad("X rejected the attached media, please re-upload the media and try again");
    }
    if has("Please include either text or media in your Tweet") {
        return bad(
            "One of the posts in this thread has no text or media, please add some text or remove it",
        );
    }
    if has("\"title\":\"Unauthorized\"") {
        return Some(Classified::RefreshToken(
            "X rejected the connected account, please reconnect your account".into(),
        ));
    }
    None
}

/// Whether `s` can be an X username: 1 to 15 letters, digits or `_`.
fn is_username(s: &str) -> bool {
    (1..=15).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[async_trait]
impl Provider for X {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "X".into(),
            // A Native App on X has no client secret (docs/guides/x.md).
            fields: vec![FieldSpec::new(
                "client_id",
                "Client ID",
                FieldKind::Text,
                None,
            )],
            max_length: MAX_WEIGHTED as usize,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    /// Postiz hands the provider HTML and flattens tweets with the `normal`
    /// conversion (`toTweetText`, x.provider.ts:125-133); without articles
    /// that is the `normal` editor.
    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn mention_format(&self) -> Option<MentionFormat> {
        Some(MentionFormat::Handle)
    }

    fn searches_mentions(&self) -> bool {
        true
    }

    fn mention_hint(&self) -> Option<String> {
        Some("X finds an account by its exact username, like @posta_app. Accounts found before are offered as you type.".into())
    }

    /// Postiz `mention` (x.provider.ts:1740-1769): the one account whose
    /// username is exactly the query (`userByUsername`), or nothing. X
    /// usernames are 1 to 15 letters, digits and `_`; anything else can't
    /// be one, so X is not asked.
    async fn search_mentions(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        query: &str,
    ) -> Result<Vec<MentionCandidate>, ProviderError> {
        if !is_username(query) {
            return Ok(Vec::new());
        }
        let token = oauth::access_token(secrets)?.to_string();
        let url = format!("{}/2/users/by/username/{query}", self.api);
        let r = ctx
            .http()
            .send_once(|c| {
                c.get(&url)
                    .bearer_auth(&token)
                    .query(&[("user.fields", "username,name,profile_image_url")])
            })
            .await?;
        let body = r.text();
        if !(200..300).contains(&r.status) {
            return Err(super::http::search_error("X", r.status, &body));
        }
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        // An unknown username is a 200 with `errors` and no `data`.
        let Some(username) = v["data"]["username"].as_str().filter(|u| !u.is_empty()) else {
            return Ok(Vec::new());
        };
        let name = v["data"]["name"].as_str().unwrap_or(username);
        Ok(vec![MentionCandidate {
            id: username.into(),
            label: name.into(),
            handle: Some(format!("@{username}")),
            avatar_url: v["data"]["profile_image_url"].as_str().map(String::from),
        }])
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        let mut who = SettingField::new("who_can_reply_post", "Who can reply", SettingKind::Select)
            .default_value(json!("everyone"));
        for (v, l) in REPLY_CHOICES {
            who = who.option(v, l);
        }
        vec![
            who,
            SettingField::new("community", "Community", SettingKind::Text)
                .hint("Post to an X community: https://x.com/i/communities/1493446837214187523"),
            SettingField::new("made_with_ai", "Made with AI", SettingKind::Checkbox)
                .default_value(json!(false)),
            SettingField::new("paid_partnership", "Paid partnership", SettingKind::Checkbox)
                .default_value(json!(false)),
            SettingField::new("verified", "Verified account (X Premium)", SettingKind::Checkbox)
                .hint("Allows posts up to 4,000 characters")
                .default_value(json!(false)),
        ]
    }

    /// 280 weighted characters, 4,000 with X Premium (x.provider.ts:94-106).
    /// Premium is the post's "Verified account" setting, the thread's first
    /// post's (replies have no settings of their own), or the account's
    /// `verified` flag saved at sign-in.
    fn max_length_for(&self, ctx: &ValidationContext, post: &OutgoingPost) -> usize {
        if premium(ctx, post) {
            MAX_WEIGHTED_PREMIUM as usize
        } else {
            MAX_WEIGHTED as usize
        }
    }

    /// "512 MB" and "20 minutes"; Premium "16 GB" (more than Posta takes in)
    /// and "6 hours" (docs.x.com media best practices, 2026-12-22).
    fn video_limits(&self, ctx: &ValidationContext, post: &OutgoingPost) -> VideoLimits {
        if premium(ctx, post) {
            VideoLimits {
                bytes: None,
                minutes: Some(360),
            }
        } else {
            VideoLimits {
                bytes: Some(512_000_000),
                minutes: Some(20),
            }
        }
    }

    fn length_hint(
        &self,
        ctx: &ValidationContext,
        post: &OutgoingPost,
        length: usize,
    ) -> Option<String> {
        (!premium(ctx, post) && length <= MAX_WEIGHTED_PREMIUM as usize).then(|| {
            crate::messages::Msg::XLengthHint.into()
        })
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err(crate::messages::Msg::XEmpty.into());
        }
        for m in &post.media {
            if !IMAGE_TYPES.contains(&m.mime.as_str()) && !VIDEO_TYPES.contains(&m.mime.as_str()) {
                return Err(crate::messages::Msg::XFileType {
                    mime: m.mime.clone(),
                }
                .into());
            }
        }
        let videos = post.media.iter().filter(|m| is_video(m)).count();
        let pictures = post.media.len() - videos;
        if videos > 1 || (videos == 1 && pictures > 0) {
            return Err(crate::messages::Msg::XPicturesOrVideo.into());
        }
        if pictures > 4 {
            return Err(crate::messages::Msg::XTooManyPictures.into());
        }
        if let Some(c) = post.settings["community"].as_str() {
            let c = c.trim();
            let ok = c.is_empty()
                || c.strip_prefix(COMMUNITY_PREFIX)
                    .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
            if !ok {
                // XDto.community (x.dto.ts:17-20).
                return Err(crate::messages::Msg::XCommunityUrl.into());
            }
        }
        Ok(())
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let me = self.me(&tokens.access_token).await?;
        let id = me["id"]
            .as_str()
            .ok_or_else(|| ProviderError::BadBody("X did not say which account signed in".into()))?
            .to_string();
        let username = me["username"].as_str().map(String::from);
        let mut secrets = tokens.into_secrets(ctx.now());
        secrets.insert("userId".into(), json!(id));
        if let Some(u) = &username {
            secrets.insert("username".into(), json!(u));
        }
        secrets.insert("verified".into(), json!(flag(&me["verified"])));
        Ok(Connected {
            account: AccountDetails {
                external_id: id,
                name: me["name"].as_str().unwrap_or_default().into(),
                username,
                avatar_url: me["profile_image_url"].as_str().map(String::from),
            },
            secrets,
        })
    }

    /// X rotates refresh tokens; the core saves the new one.
    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        oauth::refresh_secrets(ctx.http(), &self.spec(), secrets, ctx.now()).await
    }

    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        self.create(ctx, secrets, post, None).await
    }

    async fn comment_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        self.create(ctx, secrets, post, Some(reply_to)).await
    }

    /// Relay plan: the same `POST /2/tweets` bodies as `create` (no media),
    /// replies chained on the previous post's id. X rotates refresh tokens,
    /// so the relay holds the channel's lease and refreshes with the same
    /// grant as `oauth::refresh_tokens`.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::*;
        input.media_allowed()?;
        for m in input.posts.iter().flat_map(|p| &p.media) {
            // Pictures go in one request (`POST /2/media/upload`); videos
            // and GIFs are processed after the upload, which the relay
            // does not follow yet.
            if !matches!(m.mime.as_str(), "image/jpeg" | "image/png" | "image/webp") {
                return Err(crate::messages::Msg::RelayVideoNotYet {
                    platform: "X".into(),
                }
                .into());
            }
            if m.size > RELAY_MAX_IMAGE {
                return Err(crate::messages::Msg::RelayMediaTooBig {
                    platform: "X".into(),
                    limit: "5 MB".into(),
                }
                .into());
            }
        }
        let mut parts = RelayParts::default();
        let app = AppCredentials::from_secrets(input.secrets)
            .ok_or_else(|| String::from("the stored sign-in has no app credentials"))?;
        let spec = self.spec();
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("clientId".into(), app.client_id().to_string());
        let mut fields = vec![
            ("grant_type".into(), "refresh_token".into()),
            ("refresh_token".into(), "{{auth.refreshToken}}".into()),
            (spec.client_id_param.clone(), "{{secret.clientId}}".into()),
        ];
        if let Some(s) = app.client_secret() {
            secrets.insert("clientSecret".into(), s.to_string());
            fields.push(("client_secret".into(), "{{secret.clientSecret}}".into()));
        }
        let refresh = crate::relay::plan::Request::new("POST", spec.token_url.clone())
            .header("Accept", "application/json")
            .form(fields);
        let user = username(input.secrets);
        let mut segments = Vec::new();
        for (i, p) in input.posts.iter().enumerate() {
            let reply = (i > 0).then(|| seg_var(i - 1, "id"));
            let mut steps = Vec::new();
            let mut ids = Vec::new();
            for k in 0..p.media.len() {
                // An upload not attached to a post is never seen: safe.
                let idx = parts.use_media(i, k, MediaConvert::None);
                let mut req =
                    crate::relay::plan::Request::new("POST", format!("{}/2/media/upload", self.api))
                        .bearer();
                req.body = Body::Multipart {
                    parts: vec![
                        Part {
                            name: "media_category".into(),
                            value: Some("tweet_image".into()),
                            media: None,
                            filename: None,
                        },
                        Part {
                            name: "media".into(),
                            value: None,
                            media: Some(idx),
                            filename: Some("media".into()),
                        },
                    ],
                };
                steps.push(
                    Step::new(&format!("upload {k}"), StepEffect::Safe, req)
                        .extract(&format!("m{k}"), "/data/id"),
                );
                ids.push(format!("{{{{v.m{k}}}}}"));
            }
            let body = tweet_body(&p.content, &p.settings, &ids, reply.as_deref());
            steps.push(
                Step::new(
                    "tweet",
                    StepEffect::Publish,
                    crate::relay::plan::Request::new("POST", format!("{}/2/tweets", self.api))
                        .bearer()
                        .json(body),
                )
                .extract("id", "/data/id"),
            );
            segments.push(Segment {
                post_id: p.post_id.clone(),
                delay_minutes: if i == 0 { 0 } else { p.delay_minutes },
                steps,
                release: ReleaseTemplate {
                    id: "{{v.id}}".into(),
                    url: format!("https://x.com/{user}/status/{{{{v.id}}}}"),
                    meta: Value::Null,
                    url_fallback: None,
                },
            });
        }
        Ok(RelayParts {
            media: parts.media,
            auth: Auth::Lease {
                refresh,
                map: TokenMap {
                    access_token: "/access_token".into(),
                    refresh_token: "/refresh_token".into(),
                    expires_in: "/expires_in".into(),
                },
            },
            segments,
            secrets,
            ..Default::default()
        })
    }

    /// Postiz `checkPostStatus` (x.provider.ts:918-1009).
    ///
    /// `attempting` is set when the post was handed to `finalize` (the core
    /// stores it before calling `finalize`). Seeing it again means a create
    /// was interrupted with an unknown result: X has no idempotency key, so
    /// the post is never created again.
    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        if flag(&pending["attempting"]) {
            return Err(ProviderError::Unknown(
                "X may have already published this post. Check your X account before posting it again, to avoid a duplicate".into(),
            ));
        }
        let token = oauth::access_token(secrets)?.to_string();
        let mut data = pending.clone();
        // `finalize` was refused with an expired sign-in: check the sign-in
        // so the core can renew it before the post is created.
        if flag(&data["authCheck"]) {
            self.me(&token).await?;
            if let Some(o) = data.as_object_mut() {
                o.remove("authCheck");
            }
        }
        let ids: Vec<String> = data["processingIds"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let mut still = Vec::new();
        let mut check_after = None;
        for id in ids {
            match self.media_status(&token, &id).await {
                Ok(info) => {
                    if processing_state(&info)? {
                        still.push(id);
                        check_after = check_after.max(info["check_after_secs"].as_u64());
                    }
                }
                Err(e @ ProviderError::RefreshToken)
                | Err(e @ ProviderError::BadBody(_))
                | Err(e @ ProviderError::Disconnected(_)) => return Err(e),
                // A transient status error: the media may still finish.
                Err(_) => return Ok(PendingCheck::Pending(data)),
            }
        }
        if !still.is_empty() {
            data["processingIds"] = json!(still);
            set_check_after(&mut data, check_after);
            return Ok(PendingCheck::Pending(data));
        }
        data["processingIds"] = json!([]);
        set_check_after(&mut data, None);
        data["attempting"] = json!(true);
        Ok(PendingCheck::Ready(data))
    }

    /// X's own `check_after_secs`, kept by `create` and `check_status`.
    fn pending_check_after(&self, pending: &Value) -> Option<std::time::Duration> {
        pending["checkAfterSecs"]
            .as_u64()
            .map(std::time::Duration::from_secs)
    }

    /// Postiz `finalizePost` (x.provider.ts:1298-1367): creates the post.
    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let username = pending["username"].as_str().unwrap_or("i/web");
        let mut back = pending.clone();
        back["attempting"] = json!(false);
        match self.tweet(&token, &pending["tweet"], username).await {
            Ok(r) => Ok(PendingCheck::Completed(r)),
            // The connection was never made: nothing was created.
            Err(ProviderError::Retryable(_)) => Ok(PendingCheck::Pending(back)),
            // Refused before creating: renew the sign-in at the next check.
            Err(ProviderError::RefreshToken) => {
                back["authCheck"] = json!(true);
                Ok(PendingCheck::Pending(back))
            }
            Err(e) => Err(e),
        }
    }

    // ----------------------------------------------------------- plugs

    /// Postiz `x-autoRepostPost` and `x-autoPlugPost` (`@Plug`,
    /// x.provider.ts:310-441) and `x-repost-post-users` (`@PostPlug`,
    /// x.provider.ts:355-385). No other-account comment on X in Postiz.
    /// Likes are read with the post statistics request (one billed read).
    fn plugs(&self) -> crate::plugs::PlugCaps {
        crate::plugs::PlugCaps {
            like_repost: true,
            like_reply: true,
            others_repost: true,
            others_comment: false,
            read_cost: Some(
                "X charges your developer app for every read. Each check of a post's likes is one read".into(),
            ),
        }
    }

    /// `POST /2/users/{id}/retweets {"tweet_id"}` (Postiz
    /// `client.v2.retweet(userId, id)`, x.provider.ts:349 and 379;
    /// twitter-api-v2 `retweet` posts to `users/:id/retweets`; docs.x.com
    /// "Repost Post", scopes `tweet.read tweet.write users.read`, which every
    /// X channel has). Addition (0.16).
    async fn repost(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        target: &Release,
    ) -> Result<(), ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let user = secrets
            .get("userId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Disconnected(
                    "the stored X sign-in has no account id; reconnect the channel".into(),
                )
            })?
            .to_string();
        let url = format!("{}/2/users/{user}/retweets", self.api);
        let body = json!({ "tweet_id": target.id });
        // A repost is a state of the account (reposted or not), not a new
        // post: a repeat can't make a second one, so a rate-limited request
        // may be sent again. 5xx and broken connections still stay unknown.
        let v: Value = self
            .http
            .send_json(Effect::PublishDeduplicated, classify, |c| {
                c.post(&url).bearer_auth(&token).json(&body)
            })
            .await?;
        if v["data"]["retweeted"].as_bool() == Some(true) {
            return Ok(());
        }
        if let Some(e) = v["errors"].as_array().and_then(|a| a.first()) {
            let msg = e["detail"]
                .as_str()
                .or(e["message"].as_str())
                .unwrap_or("X refused the repost");
            return Err(ProviderError::BadBody(msg.into()));
        }
        Err(ProviderError::Unknown(
            "X answered without saying whether the post was reposted".into(),
        ))
    }

    // ------------------------------------------------------- analytics

    /// Postiz `analyticsDays` (x.provider.ts:1555-1557) and `postAnalytics`.
    /// The reads use the scopes every X channel already has (`tweet.read`,
    /// `users.read`), so there is no sign-in choice. `previous_period` stays
    /// off as in Postiz: X bills every read (x.provider.ts:1570-1572).
    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: Vec::new(),
            option: None,
        })
    }

    /// Postiz `analytics` and `loadAllTweets` (x.provider.ts:1515-1648): the
    /// account's own posts of the period (no replies, no reposts), 100 per
    /// page, at most 32 more pages, with their `public_metrics` added up.
    /// Each metric is the period's total over the posts published in it.
    ///
    /// Difference: Postiz sends `end_time` at the end of today, which is in
    /// the future; Posta leaves it out for the current period (X then reads
    /// up to now) and sends it only for an earlier window.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let user = secrets
            .get("userId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Disconnected(
                    "the stored X sign-in has no account id; reconnect the channel".into(),
                )
            })?
            .to_string();
        let end = ctx.now() - chrono::Duration::days(offset as i64);
        let since = end - chrono::Duration::days(days.min(100) as i64);
        let url = format!("{}/2/users/{user}/tweets", self.api);
        let mut totals = [0f64; 6];
        let mut seen = std::collections::HashSet::new();
        let mut next: Option<String> = None;
        for _page in 0..=32 {
            let mut q: Vec<(&str, String)> = vec![
                ("tweet.fields", "public_metrics".into()),
                ("exclude", "replies,retweets".into()),
                ("start_time", rfc3339(since)),
                ("max_results", "100".into()),
            ];
            if offset > 0 {
                q.push(("end_time", rfc3339(end)));
            }
            if let Some(t) = &next {
                q.push(("pagination_token", t.clone()));
            }
            let v = stats_read(&self.http, &token, &url, &q).await?;
            for t in v["data"].as_array().into_iter().flatten() {
                let id = t["id"].as_str().unwrap_or_default().to_string();
                if !seen.insert(id) {
                    continue;
                }
                for (i, (key, _)) in METRICS.iter().enumerate() {
                    totals[i] += insights::number(&t["public_metrics"][*key]);
                }
            }
            next = v["meta"]["next_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
            if next.is_none() {
                break;
            }
        }
        if seen.is_empty() {
            return Ok(Vec::new());
        }
        let today = insights::ymd(end);
        Ok(METRICS
            .iter()
            .zip(totals)
            .map(|((_, label), v)| AnalyticsMetric::single(label, Aggregation::Sum, &today, v))
            .collect())
    }

    /// Postiz `postAnalytics` (x.provider.ts:1650-1740): `GET /2/tweets/{id}`
    /// with `public_metrics`; each count present becomes a metric.
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let url = format!("{}/2/tweets/{}", self.api, release.id);
        let v = stats_read(
            &self.http,
            &token,
            &url,
            &[("tweet.fields", "public_metrics,created_at".into())],
        )
        .await?;
        let m = &v["data"]["public_metrics"];
        let today = insights::ymd(ctx.now());
        Ok(METRICS
            .iter()
            .filter(|(key, _)| !m[*key].is_null())
            .map(|(key, label)| {
                AnalyticsMetric::single(label, Aggregation::Sum, &today, insights::number(&m[*key]))
            })
            .collect())
    }

    /// The account's latest posts (addition 0.18), with the `tweet.read`
    /// permission Posta already asks for. Every listing is a billed read,
    /// so the core lists only when the person asks (`cost_note`).
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            cost_note: Some(
                "X charges your developer app for every read. Listing your latest posts is one read".into(),
            ),
            ..Default::default()
        }
    }

    /// `GET /2/users/{id}/tweets` without replies and reposts, one page.
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let user = secrets
            .get("userId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Disconnected(
                    "the stored X sign-in has no account id; reconnect the channel".into(),
                )
            })?
            .to_string();
        let name = username(secrets);
        let url = format!("{}/2/users/{user}/tweets", self.api);
        // X takes 5 to 100.
        let max = limit.clamp(5, 100).to_string();
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).bearer_auth(&token).query(&[
                    ("tweet.fields", "created_at,attachments"),
                    ("expansions", "attachments.media_keys"),
                    ("media.fields", "preview_image_url,url"),
                    ("exclude", "replies,retweets"),
                    ("max_results", max.as_str()),
                ])
            })
            .await?;
        let media = v["includes"]["media"].as_array().cloned().unwrap_or_default();
        let thumb_of = |t: &Value| {
            let key = t["attachments"]["media_keys"][0].as_str()?;
            let m = media.iter().find(|m| m["media_key"].as_str() == Some(key))?;
            m["preview_image_url"]
                .as_str()
                .or(m["url"].as_str())
                .map(String::from)
        };
        Ok(v["data"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|t| {
                let id = t["id"].as_str()?;
                Some(RemotePost {
                    id: id.into(),
                    url: format!("https://x.com/{name}/status/{id}"),
                    text: t["text"].as_str().unwrap_or_default().into(),
                    created_at: parse_time(&t["created_at"]),
                    media_thumb: thumb_of(t),
                    meta: Value::Null,
                })
            })
            .take(limit)
            .collect())
    }

    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: false,
            reason: Some(
                "X doesn't let apps change a post after it is published (editing is only in X's own app, for a short time)".into(),
            ),

            replies: false,
        }
    }
}

// ----------------------------------------------------------- analytics

/// Postiz `analyticsDays` (x.provider.ts:1555-1557).
pub const ANALYTICS_DAYS: &[u32] = &[7, 30, 90];

/// `public_metrics` keys and their labels, in Postiz `postAnalytics` order
/// (x.provider.ts:1684-1730). Postiz says "Retweets"; X now calls them
/// reposts.
const METRICS: [(&str, &str); 6] = [
    ("impression_count", "Impressions"),
    ("like_count", "Likes"),
    ("retweet_count", "Reposts"),
    ("reply_count", "Replies"),
    ("quote_count", "Quotes"),
    ("bookmark_count", "Bookmarks"),
];

fn rfc3339(d: chrono::DateTime<chrono::Utc>) -> String {
    d.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// What an X error answer means for statistics: Postiz's `usage-capped`
/// text and rate limits are "try later"; a 403 that is not a suspension is
/// the developer app's access level (X sells read access separately from
/// posting); the rest as publishing does.
fn stats_error(body: &str, status: u16) -> AnalyticsError {
    if body.contains("usage-capped") {
        return AnalyticsError::TryLater(
            "X says this developer app has used up its reads for now. Try again later, or check your app's usage in the X developer console".into(),
        );
    }
    if status == 403 && !matches!(classify(body, status), Some(Classified::Disconnect(_))) {
        return AnalyticsError::NotAvailable(format!(
            "X refused to give statistics to your developer app. Reading posts needs X API access that includes reads, which X bills separately from posting. X said: {}",
            super::http::platform_message(body)
        ));
    }
    insights::error_of("X", x_pre, classify, body, status)
}

/// Rate limits: HTTP 429 or X's "Too Many Requests" title.
fn x_pre(body: &str, status: u16) -> Option<insights::Kind> {
    (status == 429 || body.contains("Too Many Requests")).then_some(insights::Kind::RateLimit)
}

/// One statistics read (no retries).
async fn stats_read(
    http: &HttpClient,
    token: &str,
    url: &str,
    query: &[(&str, String)],
) -> Result<Value, AnalyticsError> {
    let resp = http
        .send_once(|c| c.get(url).bearer_auth(token).query(query))
        .await?;
    let text = resp.text();
    if !(200..300).contains(&resp.status) {
        return Err(stats_error(&text, resp.status));
    }
    serde_json::from_str(&text).map_err(|e| {
        ProviderError::BadBody(format!("unexpected statistics answer from X: {e}")).into()
    })
}
