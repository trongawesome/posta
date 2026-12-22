//! TikTok (Content Posting API), ported from Postiz's
//! `libraries/nestjs-libraries/src/integrations/social/tiktok.provider.ts`
//! (AGPL-3.0) for a desktop app.
//!
//! Sign-in is Login Kit for Desktop: a loopback redirect on any port, PKCE
//! with TikTok's hex-encoded SHA-256 challenge, `client_key` instead of
//! `client_id`, comma-separated scopes, and the client secret on the token
//! call. Access tokens last about 2 hours (capped at 7200 s like Postiz) and
//! every refresh returns a new refresh token.
//!
//! Publishing is asynchronous: the post is initialised, the video is
//! uploaded in chunks (photos are pulled by TikTok from the user's storage
//! bucket), then `check_status` polls the publish status. The publish id is
//! the pending data, so polling survives a restart and nothing is sent twice.
//!
//! With the computer off, Posta Relay sends videos up to
//! [`RELAY_MAX_VIDEO`] (`relay_plan`): init, one PUT of the whole file (up
//! to [`RELAY_SINGLE_PUT`]) or one PUT per chunk, streamed from the R2
//! bucket to the `upload_url`, then the status polled
//! over runs, under the lease because the refresh token rotates. Photo
//! posts go too when the storage bucket has a public address on the
//! person's own domain, verified with TikTok (`relay_photo_plan`); without
//! one they stay on the computer.
//!
//! Endpoints and field names were checked on 2026-12-10 against
//! developers.tiktok.com: login-kit-desktop, oauth-get-a-user-access-token,
//! oauth-user-access-token-management, content-posting-api-reference-
//! direct-post, -upload-video, -photo-post, -query-creator-info,
//! -get-video-status, content-posting-api-media-transfer-guide. Where a field
//! comes from Postiz but is not in those pages, the code says so.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::http::{Classified, Effect, HttpClient, no_classifier};
use super::insights;
use crate::analytics::{Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use super::{
    AccountDetails, Connected, GRANTED_SCOPES, MediaFile, OutgoingPost, PROVISIONAL, PendingCheck,
    Provider, ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, ReleaseCheck,
    RemotePost, Secrets, ValidationContext, VideoLimits, is_provisional, parse_time,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo, ProviderInfo, ScopeOption,
    SettingField, SettingKind, ToolSpec,
};

pub const ID: &str = "tiktok";
/// Postiz `maxLength()`.
pub const MAX_LENGTH: usize = 2000;
/// Postiz caps `expires_in` at 2 hours (TikTok: "valid for 2 hours").
pub const MAX_TOKEN_SECONDS: i64 = 7200;
/// TikTok photo posts: at most 35 images (photo-post reference).
pub const MAX_PHOTOS: usize = 35;
/// Postiz `checkValidity`: at most 1080 px on the shorter side. Posta scales
/// a larger photo down to this instead of refusing it.
pub const MAX_PHOTO_SHORT_SIDE: u32 = 1080;
/// Postiz `TIKTOK_MAX_SINGLE_CHUNK`: up to 64 MB goes in one request.
pub const MAX_SINGLE_CHUNK: u64 = 64 * 1024 * 1024;
/// Postiz `TIKTOK_CHUNK_SIZE`: larger files are sent in 10 MB chunks.
pub const CHUNK_SIZE: u64 = 10 * 1024 * 1024;

/// The largest video the relay sends to TikTok in one PUT (a version 3
/// plan, which a version 3 relay still reads). TikTok's media transfer
/// guide (read 2026-12-11): "Each chunk must be at least 5 MB but no
/// greater than 64 MB" and "Videos with a total size greater than 64 MB
/// must be uploaded in multiple chunks"; 64 MB counted in decimal
/// megabytes, the smaller reading of TikTok's "MB".
pub const RELAY_SINGLE_PUT: u64 = 64_000_000;

/// The largest video the relay sends to TikTok (in chunks above
/// [`RELAY_SINGLE_PUT`], a version 4 plan): the largest video Posta takes
/// in at all ([`crate::media::MAX_VIDEO_BYTES`], 1 GiB). TikTok takes up to
/// 4 GB; the reasons the relay stops at 1 GiB on Cloudflare's free plan are
/// in `docs/CONTRACT.md` ("TikTok in chunks at the relay"). Larger videos
/// stay on this computer (`relay_media_too_big`).
pub const RELAY_MAX_VIDEO: u64 = crate::media::MAX_VIDEO_BYTES;

/// TikTok: "The upload_url is valid for one hour after issuance. The upload
/// must be completed in this time range." (direct-post reference).
pub const UPLOAD_URL_SECONDS: u32 = 3600;

/// TikTok's init refusals the relay explains as a local send does
/// (direct-post reference, error codes).
const RELAY_INIT_REFUSALS: &[&str] = &[
    "spam_risk_too_many_posts",
    "spam_risk_user_banned_from_posting",
    "reached_active_user_cap",
    "unaudited_client_can_only_post_to_private_accounts",
    "privacy_level_option_mismatch",
    "scope_not_authorized",
    "invalid_param",
];

/// Scopes requested at sign-in; they match `docs/guides/tiktok.md`.
pub const SCOPES: &[&str] = &["user.info.basic", "video.publish", "video.upload"];
/// The sign-in choice that adds [`ANALYTICS_SCOPES`] (statistics).
pub const ANALYTICS_OPTION: &str = "analytics";
/// `user.info.stats` gives the follower, following, like and video counts;
/// `video.list` lists and queries the account's videos. Postiz always asks
/// for both (tiktok.provider.ts:41-48); here only with the `analytics`
/// choice, so plain posting never needs them.
pub const ANALYTICS_SCOPES: &[&str] = &["user.info.stats", "video.list"];
/// Postiz `analyticsDays` (tiktok.provider.ts:1037-1039). TikTok has no date
/// range for any of these values: they are counts as of now.
pub const ANALYTICS_DAYS: &[u32] = &[7, 30];

const API: &str = "https://open.tiktokapis.com";
const AUTH: &str = "https://www.tiktok.com";
const JSON_UTF8: &str = "application/json; charset=UTF-8";

pub const DIRECT_POST: &str = "DIRECT_POST";
pub const UPLOAD: &str = "UPLOAD";

const PRIVACY: &[(&str, &str)] = &[
    ("PUBLIC_TO_EVERYONE", "Everyone"),
    ("MUTUAL_FOLLOW_FRIENDS", "Friends (followers you follow back)"),
    ("FOLLOWER_OF_CREATOR", "Followers"),
    ("SELF_ONLY", "Only me"),
];

pub struct TikTok {
    http: HttpClient,
    api: String,
    auth: String,
    max_single_chunk: u64,
    chunk_size: u64,
}

pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(TikTok::new(env.http.clone())))
}

/// `(chunk_size, total_chunk_count)` for a video of `size` bytes, as Postiz's
/// `tiktokChunkPlan` computes it: up to `max_single` in one chunk, otherwise
/// `chunk` bytes per chunk, `floor(size / chunk)` chunks, the last one carrying
/// the remainder (TikTok's media transfer guide allows that).
pub fn chunk_plan(size: u64, max_single: u64, chunk: u64) -> (u64, u64) {
    if size <= max_single {
        (size, 1)
    } else {
        (chunk, size / chunk)
    }
}

impl TikTok {
    pub fn new(http: HttpClient) -> Self {
        Self::with_base(http, API, AUTH)
    }

    /// `api` replaces `https://open.tiktokapis.com`, `auth` replaces
    /// `https://www.tiktok.com` (tests point both at a local server).
    pub fn with_base(http: HttpClient, api: &str, auth: &str) -> Self {
        Self {
            http,
            api: api.trim_end_matches('/').into(),
            auth: auth.trim_end_matches('/').into(),
            max_single_chunk: MAX_SINGLE_CHUNK,
            chunk_size: CHUNK_SIZE,
        }
    }

    /// Smaller chunk limits, so tests can exercise chunking with small files.
    pub fn with_chunk_limits(mut self, max_single: u64, chunk: u64) -> Self {
        self.max_single_chunk = max_single;
        self.chunk_size = chunk.max(1);
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut s = OAuthSpec::new(
            &format!("{}/v2/auth/authorize/", self.auth),
            &format!("{}/v2/oauth/token/", self.api),
            SCOPES,
            Pkce::HexSha256,
            // TikTok's examples register `http://127.0.0.1:*/callback/`.
            RedirectStyle::LoopbackAny {
                host: "127.0.0.1".into(),
                path: "/callback/".into(),
            },
        );
        s.scope_separator = ",".into();
        s.client_id_param = "client_key".into();
        s.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Posta reads follower, like and video counts, and the views, likes, comments and shares of your videos. Add the user.info.stats and video.list scopes to your TikTok app first.".into(),
            scopes: ANALYTICS_SCOPES.iter().map(|s| s.to_string()).collect(),
            app: "TikTok app".into(),
            // Worded by what to look for: TikTok's portal changes its
            // layout (docs/guides/tiktok.md marks the unverified labels).
            steps: vec![
                "Open developers.tiktok.com/apps (not the profile menu) and choose the app you use with Posta. A sandbox app is under the Sandbox toggle.".into(),
                "Find the app's list of scopes (next to Login Kit and Content Posting API).".into(),
                "Add user.info.stats and video.list. If video.list is not offered, add the product that lists it (Display API) first.".into(),
                "Click Apply changes (or Save) so TikTok keeps them.".into(),
            ],
            guide_anchor: "tiktok.md#optional-statistics".into(),
        });
        s
    }

    /// One statistics read (no retries). TikTok also reports some refusals
    /// as `error.code` in a 2xx answer.
    async fn stats_read(
        &self,
        token: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, AnalyticsError> {
        let url = format!("{}{path}", self.api);
        let v = insights::read(&self.http, "TikTok", insights::tiktok_pre, classify, |c| {
            match &body {
                Some(b) => c
                    .post(&url)
                    .bearer_auth(token)
                    .header("Content-Type", JSON_UTF8)
                    .body(b.to_string()),
                None => c.get(&url).bearer_auth(token),
            }
        })
        .await?;
        match v["error"]["code"].as_str() {
            None | Some("ok") | Some("") => Ok(v),
            Some(_) => Err(insights::error_of(
                "TikTok",
                insights::tiktok_pre,
                classify,
                &v.to_string(),
                200,
            )),
        }
    }

    /// A JSON POST to the Content Posting API. TikTok answers `error.code`
    /// `ok` on success; creator_info reports some refusals with HTTP 200.
    async fn post_api(
        &self,
        effect: Effect,
        token: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, ProviderError> {
        let url = format!("{}{path}", self.api);
        let v: Value = self
            .http
            .send_json(effect, classify, |c| {
                let r = c
                    .post(&url)
                    .bearer_auth(token)
                    .header("Content-Type", JSON_UTF8);
                match &body {
                    Some(b) => r.body(b.to_string()),
                    None => r,
                }
            })
            .await?;
        check_ok(&v)?;
        Ok(v)
    }

    async fn user_info(&self, token: &str) -> Result<Value, ProviderError> {
        // Only user.info.basic fields: Postiz also asks for `username`,
        // which needs user.info.profile (not requested, see the guide).
        let url = format!(
            "{}/v2/user/info/?fields=open_id,union_id,avatar_url,display_name",
            self.api
        );
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| c.get(&url).bearer_auth(token))
            .await?;
        check_ok(&v)?;
        Ok(v["data"]["user"].clone())
    }

    async fn creator_info(&self, token: &str) -> Result<Value, ProviderError> {
        let v = self
            .post_api(
                Effect::Safe,
                token,
                "/v2/post/publish/creator_info/query/",
                None,
            )
            .await?;
        Ok(v["data"].clone())
    }

    /// The relay's sign-in for TikTok: it holds the channel's lease, since
    /// every refresh returns a new refresh token.
    fn relay_lease(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<(crate::relay::plan::Auth, std::collections::BTreeMap<String, String>), String> {
        use crate::relay::plan::*;
        let app = AppCredentials::from_secrets(input.secrets)
            .ok_or_else(|| String::from("the stored sign-in has no app credentials"))?;
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("clientId".into(), app.client_id().to_string());
        secrets.insert(
            "clientSecret".into(),
            app.client_secret().unwrap_or_default().to_string(),
        );
        let refresh = Request::new("POST", self.spec().token_url).form(vec![
            ("client_key".into(), "{{secret.clientId}}".into()),
            ("client_secret".into(), "{{secret.clientSecret}}".into()),
            ("grant_type".into(), "refresh_token".into()),
            ("refresh_token".into(), "{{auth.refreshToken}}".into()),
        ]);
        let auth = Auth::Lease {
            refresh,
            map: TokenMap {
                access_token: "/access_token".into(),
                refresh_token: "/refresh_token".into(),
                expires_in: "/expires_in".into(),
            },
        };
        Ok((auth, secrets))
    }

    /// A photo post with the computer off: the core puts each photo in the
    /// bucket at hand-over (upright JPEG, at most 1080 px on the shorter
    /// side), and at the post's time the relay asks TikTok to pull them
    /// from the bucket's own domain, which the person verified with TikTok
    /// (an r2.dev address or the relay's own can't be). Then the publish
    /// status is polled over runs, as for a video. The files stay in the
    /// bucket until the plan is final, so TikTok can still fetch them.
    fn relay_photo_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
        post: &crate::relay::plan::RelayPost,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::messages::Msg;
        use crate::relay::plan::*;
        if post.media.iter().any(|m| m.mime.starts_with("video/")) {
            return Err(Msg::TiktokVideoOrPhotos.into());
        }
        if post.media.len() > MAX_PHOTOS {
            return Err(Msg::TiktokTooManyPhotos {
                max: MAX_PHOTOS,
                count: post.media.len(),
            }
            .into());
        }
        input.media_allowed()?;
        if input.public_media.is_none() {
            return Err(Msg::RelayTikTokPhotos.into());
        }
        let method = posting_method(&post.settings);
        let info = post_info_of(&post.settings, &post.content, None, true)
            .map_err(|e| e.to_string())?;
        let mut parts = RelayParts::default();
        let urls: Vec<String> = (0..post.media.len())
            .map(|k| media_public_url(parts.use_media(0, k, MediaConvert::TiktokPhoto)))
            .collect();

        // Init: creating, sent once; its publish id is kept. TikTok's
        // refusals keep their explanations.
        let mut init = Step::new(
            "init",
            StepEffect::Publish,
            Request::new("POST", format!("{}/v2/post/publish/content/init/", self.api))
                .bearer()
                .json(json!({
                    "post_info": info,
                    "post_mode": if method == DIRECT_POST { "DIRECT_POST" } else { "MEDIA_UPLOAD" },
                    "media_type": "PHOTO",
                    "source_info": {
                        "source": "PULL_FROM_URL",
                        "photo_cover_index": 0,
                        "photo_images": urls,
                    },
                })),
        )
        .extract("publish_id", "/data/publish_id");
        for code in RELAY_INIT_REFUSALS {
            let class = match classify(code, 403) {
                Some(Classified::Disconnect(m)) => Some((ClassAs::Disconnect, m)),
                Some(Classified::BadBody(m)) => Some((ClassAs::Bad, m)),
                _ => None,
            };
            if let Some((class, message)) = class {
                init = init.classify(ClassifyRule {
                    status: None,
                    contains: Some((*code).into()),
                    class,
                    message: Some(message),
                });
            }
        }

        let done = if method == DIRECT_POST {
            "PUBLISH_COMPLETE"
        } else {
            "SEND_TO_USER_INBOX"
        };
        let mut poll = poll_runs(
            Match::any_of("/data/status", &[done]),
            Some(Match::any_of("/data/status", &["FAILED"])),
            30,
        );
        poll.fail_detail = Some("/data/fail_reason".into());
        let status = Step::new(
            "status",
            StepEffect::Safe,
            Request::new("POST", format!("{}/v2/post/publish/status/fetch/", self.api))
                .bearer()
                .json(json!({ "publish_id": "{{v.publish_id}}" })),
        )
        .poll(poll);

        let username = input
            .secrets
            .get("username")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty());
        let url = if method == UPLOAD {
            "https://www.tiktok.com/messages?lang=en#{{v.publish_id}}".to_string()
        } else {
            release_url(username, "", None)
        };
        let mut meta = json!({ "publishId": "{{v.publish_id}}", "mode": method, "isPhoto": true });
        meta[PROVISIONAL] = json!(true);
        if let Some(u) = username {
            meta["username"] = json!(u);
        }
        let (auth, secrets) = self.relay_lease(input)?;
        Ok(RelayParts {
            media: parts.media,
            auth,
            segments: vec![Segment {
                post_id: post.post_id.clone(),
                delay_minutes: 0,
                steps: vec![init, status],
                release: ReleaseTemplate {
                    id: "{{v.publish_id}}".into(),
                    url,
                    meta,
                    url_fallback: None,
                },
            }],
            secrets,
            // Polled for up to 30 runs a minute or more apart.
            wait_minutes: 32,
        })
    }

    /// Hosts each photo and returns the URLs. PNG is converted to JPEG
    /// first (Postiz `convertToJPEG`, quality 100): TikTok takes JPEG and
    /// WebP only. A photo over [`MAX_PHOTO_SHORT_SIDE`] on its shorter
    /// side is scaled down to it on the way, so a camera photo posts as
    /// it is instead of being refused.
    async fn photo_urls(
        &self,
        ctx: &ProviderContext,
        media: &[MediaFile],
    ) -> Result<Vec<String>, ProviderError> {
        let mut urls = Vec::new();
        for m in media {
            let url = if m.mime == "image/png" || too_big(m) {
                let bytes = ctx.media_bytes(m).await?;
                let jpeg = to_jpeg(&bytes)?;
                let tmp: PathBuf = ctx.temp_file("tiktok", "jpg")?;
                tokio::fs::write(&tmp, &jpeg).await.map_err(|e| {
                    ProviderError::Retryable(format!("could not write a temporary file: {e}"))
                })?;
                let converted = MediaFile {
                    path: tmp.clone(),
                    mime: "image/jpeg".into(),
                    ..m.clone()
                };
                let r = ctx.public_url(&converted).await;
                let _ = tokio::fs::remove_file(&tmp).await;
                r
            } else {
                ctx.public_url(m).await
            };
            urls.push(url.map_err(photo_host_error)?);
        }
        Ok(urls)
    }

    /// PUTs the video to `upload_url` in the chunks announced at init
    /// (Postiz `uploadTikTokVideoBytes` / `uploadTikTokChunk`).
    async fn upload_video(
        &self,
        upload_url: &str,
        m: &MediaFile,
        size: u64,
    ) -> Result<(), ProviderError> {
        let (chunk, count) = chunk_plan(size, self.max_single_chunk, self.chunk_size);
        let mut file = tokio::fs::File::open(&m.path).await.map_err(|e| {
            ProviderError::BadBody(format!("could not read the video {}: {e}", m.path.display()))
        })?;
        for i in 0..count {
            let start = i * chunk;
            let end = if i == count - 1 {
                size - 1
            } else {
                start + chunk - 1
            };
            let mut buf = vec![0u8; (end - start + 1) as usize];
            file.seek(std::io::SeekFrom::Start(start))
                .await
                .map_err(|e| ProviderError::BadBody(format!("could not read the video: {e}")))?;
            file.read_exact(&mut buf)
                .await
                .map_err(|e| ProviderError::BadBody(format!("could not read the video: {e}")))?;
            let range = format!("bytes {start}-{end}/{size}");
            let mime = if m.mime.starts_with("video/") {
                m.mime.clone()
            } else {
                "video/mp4".into()
            };
            self.http
                .send(Effect::Safe, classify_upload, |c| {
                    c.put(upload_url)
                        .header("Content-Type", &mime)
                        .header("Content-Range", &range)
                        .body(buf.clone())
                })
                .await?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ helpers

fn to_error(c: Classified) -> ProviderError {
    match c {
        Classified::RefreshToken(_) => ProviderError::RefreshToken,
        Classified::BadBody(m) => ProviderError::BadBody(m),
        Classified::Retry(m) => ProviderError::Retryable(m),
        Classified::Unclear(m) => ProviderError::Unknown(m),
        Classified::Disconnect(m) => ProviderError::Disconnected(m),
    }
}

/// `error.code` other than `ok` in a 2xx answer.
fn check_ok(v: &Value) -> Result<(), ProviderError> {
    match v["error"]["code"].as_str() {
        None | Some("ok") | Some("") => Ok(()),
        Some(code) => {
            let body = v.to_string();
            Err(classify(&body, 200).map(to_error).unwrap_or_else(|| {
                ProviderError::BadBody(format!(
                    "TikTok refused the request: {}",
                    v["error"]["message"].as_str().unwrap_or(code)
                ))
            }))
        }
    }
}

/// TikTok's error texts, after Postiz `handleErrors` (tiktok.provider.ts
/// lines 93-296), in the same order (`spam_risk` must come after its longer
/// variants). Where the class or wording differs from Postiz, the comment
/// says why.
pub fn classify(body: &str, _status: u16) -> Option<Classified> {
    let has = |s: &str| body.contains(s);
    let bad = |s: &str| Some(Classified::BadBody(s.into()));
    if has("access_token_invalid") {
        return Some(Classified::RefreshToken(
            "TikTok says the access token is invalid".into(),
        ));
    }
    // Postiz: bad-body. Here: the channel must be signed in again, which is
    // what Disconnect means in Posta.
    if has("scope_not_authorized") {
        return Some(Classified::Disconnect(
            "your TikTok sign-in does not include posting (video.publish and video.upload). Check the scopes of your TikTok app, then reconnect the channel".into(),
        ));
    }
    if has("scope_permission_missed") {
        return Some(Classified::Disconnect(
            "TikTok needs additional permissions. Reconnect the channel".into(),
        ));
    }
    if has("rate_limit_exceeded") {
        return bad("TikTok's API rate limit was exceeded. Try again in a few minutes");
    }
    if has("file_format_check_failed") {
        return bad("TikTok refused the file format. Check that the video meets TikTok's specifications");
    }
    if has("app_version_check_failed") {
        return bad(
            "To use TikTok's upload feature, update the TikTok app on your phone to the latest version",
        );
    }
    if has("duration_check_failed") {
        return bad("TikTok refused the video's duration. Check the longest video your account may post");
    }
    if has("frame_rate_check_failed") {
        return bad("TikTok refused the video's frame rate. Check TikTok's video specifications");
    }
    if has("video_pull_failed") {
        return bad("TikTok could not download the video. Check its web address and try again");
    }
    if has("photo_pull_failed") {
        return bad(
            "TikTok could not download the photos from your storage bucket. Check that the bucket serves them over HTTPS without redirects, then try again",
        );
    }
    if has("spam_risk_user_banned_from_posting") {
        return bad("TikTok has banned this account from posting. Check the account's status in the TikTok app");
    }
    if has("spam_risk_text") {
        return bad("TikTok flagged the post's text as possible spam. Change the text and try again");
    }
    if has("spam_risk_too_many_posts") {
        return bad(
            "You reached TikTok's daily post limit for this account. Try again tomorrow",
        );
    }
    if has("spam_risk_too_many_pending_share") {
        return bad(
            "TikTok allows at most 5 pending posts in 24 hours. Finish or delete the drafts in your TikTok inbox, or try again after 24 hours",
        );
    }
    if has("spam_risk") {
        return bad("TikTok flagged this post as possible spam");
    }
    // Postiz: disconnect (so the channel can move to another app). Here the
    // user owns the app and the cap resets daily, so reconnecting does not
    // help: the post fails with an explanation.
    if has("reached_active_user_cap") {
        return bad(
            "Too many accounts posted through your TikTok app today (TikTok's daily user limit). Try again tomorrow",
        );
    }
    // Postiz: "App not approved for public posting, contact support". Here
    // the user owns the unaudited app, so the message says what to do.
    if has("unaudited_client_can_only_post_to_private_accounts") {
        return bad(
            "TikTok lets an app it has not audited post only to private accounts. Set your TikTok account to private in the TikTok app, choose \"Only me\" as who can see the post, and try again",
        );
    }
    // Postiz: "You have to upload the picture/video to Postiz...".
    if has("url_ownership_unverified") {
        return bad(&photo_domain_message(
            "TikTok refused the photo addresses because their domain is not verified for your TikTok app",
        ));
    }
    if has("privacy_level_option_mismatch") {
        return bad(
            "This account can't post with the chosen \"Who can see this post\" option. Pick one of the options TikTok offers for the account (an unaudited app can only use \"Only me\")",
        );
    }
    if has("invalid_file_upload") {
        return bad("TikTok refused the file: its format or specifications are not supported");
    }
    // Postiz matches `invalid_params`; TikTok's documented code is
    // `invalid_param`, which this also matches.
    if has("invalid_param") {
        return bad("TikTok refused the request parameters. Check the post's content and settings");
    }
    if has("auth_removed") {
        // Documented fail_reason (get-video-status); not in Postiz.
        return Some(Classified::Disconnect(
            "the TikTok account removed Posta's access. Reconnect the channel".into(),
        ));
    }
    if has("publish_cancelled") {
        // Documented fail_reason; not in Postiz.
        return bad("The post was cancelled on TikTok");
    }
    if has("internal") {
        return bad("There is a problem with TikTok's servers. Try again later");
    }
    if has("picture_size_check_failed") {
        return bad(
            "TikTok refused the media size: photos may be at most 1080 px on the shorter side, videos at least 360 px on both sides",
        );
    }
    if has("TikTok API error") {
        return bad("TikTok API error. Try again");
    }
    None
}

/// Chunk uploads: a 5xx is "submit the chunk again" (media transfer guide;
/// Postiz retries 5xx and 429 up to 3 times). Anything else fails the post.
fn classify_upload(body: &str, status: u16) -> Option<Classified> {
    if status >= 500 {
        return Some(Classified::Retry(format!(
            "TikTok's upload server failed (HTTP {status})"
        )));
    }
    match classify(body, status) {
        Some(c) => Some(c),
        None => Some(Classified::BadBody(match status {
            403 => "TikTok's upload address expired before the video was sent".into(),
            416 => "TikTok refused a video chunk (Content-Range did not match the upload)".into(),
            _ => format!("TikTok refused the video upload (HTTP {status})"),
        })),
    }
}

fn photo_domain_message(lead: &str) -> String {
    format!(
        "{lead}. TikTok only takes photos from a web address on a domain (or URL prefix) you have verified in your TikTok developer app, served over HTTPS without redirects. Verify your storage bucket's public domain there, or post a video instead"
    )
}

/// The framework's "connect a storage bucket" error, with TikTok's
/// verified-domain rule added.
fn photo_host_error(e: ProviderError) -> ProviderError {
    match e {
        ProviderError::MediaHostRequired(_) => ProviderError::MediaHostRequired(
            photo_domain_message(
                "TikTok photo posts need a storage bucket: TikTok downloads each photo from its web address. Connect a storage bucket in Settings",
            ),
        ),
        other => other,
    }
}

/// The photo's width and height as stored, or read from the file.
pub(crate) fn photo_dims(m: &MediaFile) -> Option<(u32, u32)> {
    match (m.width, m.height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => image::image_dimensions(&m.path).ok(),
    }
}

/// Over TikTok's limit on the shorter side.
fn too_big(m: &MediaFile) -> bool {
    photo_dims(m).is_some_and(|(w, h)| w.min(h) > MAX_PHOTO_SHORT_SIDE)
}

/// Decodes the photo, turns it upright (re-encoding drops the camera's
/// orientation tag), scales it so the shorter side is at most
/// [`MAX_PHOTO_SHORT_SIDE`], and encodes it as JPEG.
pub(crate) fn to_jpeg(bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
    use image::ImageDecoder;
    let read = |e: image::ImageError| ProviderError::BadBody(format!("could not read the photo: {e}"));
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ProviderError::BadBody(format!("could not read the photo: {e}")))?
        .into_decoder()
        .map_err(read)?;
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(read)?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    let (w, h) = (img.width(), img.height());
    let short = w.min(h);
    if short > MAX_PHOTO_SHORT_SIDE {
        let scale = |side: u32| {
            ((u64::from(side) * u64::from(MAX_PHOTO_SHORT_SIDE) + u64::from(short) / 2)
                / u64::from(short)) as u32
        };
        img = img.resize_exact(scale(w), scale(h), image::imageops::FilterType::Lanczos3);
    }
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 100)
        .encode_image(&rgb)
        .map_err(|e| ProviderError::BadBody(format!("could not convert the photo to JPEG: {e}")))?;
    Ok(out)
}

fn is_video(m: &MediaFile) -> bool {
    m.mime.starts_with("video/")
}

/// Postiz `assetBoolean`: `true` or `"true"`.
fn flag(settings: &Value, key: &str) -> bool {
    match &settings[key] {
        Value::Bool(b) => *b,
        Value::String(s) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn text<'a>(settings: &'a Value, key: &str) -> Option<&'a str> {
    settings[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Postiz `contentPostingMethod`: only an explicit `UPLOAD` goes to the
/// inbox; anything else publishes.
fn posting_method(settings: &Value) -> &'static str {
    if text(settings, "content_posting_method") == Some(UPLOAD) {
        UPLOAD
    } else {
        DIRECT_POST
    }
}

fn utf16(s: &str) -> usize {
    crate::text::count_length("tiktok", s) as usize
}

fn with_secret_extras(s: &mut Secrets, open_id: Option<&str>, username: Option<&str>) {
    if let Some(o) = open_id {
        s.insert("openId".into(), json!(o));
    }
    if let Some(u) = username {
        s.insert("username".into(), json!(u));
    }
}

fn cap_expiry(t: &mut TokenSet) {
    t.expires_in = Some(t.expires_in.unwrap_or(MAX_TOKEN_SECONDS).min(MAX_TOKEN_SECONDS));
}

/// `post_info` for the init call (Postiz `buildTikokPostInfoBody`, lines
/// 564-626).
fn post_info(post: &OutgoingPost, is_photo: bool) -> Result<Value, ProviderError> {
    post_info_of(
        &post.settings,
        &post.content,
        post.media.first().and_then(|m| m.thumbnail_ms),
        is_photo,
    )
}

/// `post_info` from a post's settings, caption and chosen cover frame (a
/// local send and a relay plan build the same one).
fn post_info_of(
    s: &Value,
    caption: &str,
    thumbnail_ms: Option<u64>,
    is_photo: bool,
) -> Result<Value, ProviderError> {
    let mut info = serde_json::Map::new();
    if posting_method(s) == UPLOAD {
        if is_photo {
            if let Some(t) = text(s, "title") {
                info.insert("title".into(), json!(t));
            }
            info.insert("description".into(), json!(caption));
        } else if !caption.is_empty() {
            // Postiz sends the caption as the inbox video's title. TikTok's
            // upload-video reference documents only `source_info` for this
            // call; TikTok drops the caption (Postiz rules, line 32).
            info.insert("title".into(), json!(caption));
        }
        return Ok(Value::Object(info));
    }
    let privacy = text(s, "privacy_level").ok_or_else(|| {
        ProviderError::BadBody("choose who can see this TikTok post before sending it".into())
    })?;
    if is_photo {
        if let Some(t) = text(s, "title") {
            // Postiz slices to 90; validate refuses longer titles instead.
            info.insert("title".into(), json!(t));
        }
        info.insert("description".into(), json!(caption));
    } else if !caption.is_empty() {
        info.insert("title".into(), json!(caption));
    }
    info.insert("privacy_level".into(), json!(privacy));
    if !is_photo {
        info.insert("disable_duet".into(), json!(!flag(s, "duet")));
    }
    info.insert("disable_comment".into(), json!(!flag(s, "comment")));
    if !is_photo {
        info.insert("disable_stitch".into(), json!(!flag(s, "stitch")));
        info.insert("is_aigc".into(), json!(flag(s, "video_made_with_ai")));
    }
    info.insert(
        "brand_content_toggle".into(),
        json!(flag(s, "brand_content_toggle")),
    );
    info.insert(
        "brand_organic_toggle".into(),
        json!(flag(s, "brand_organic_toggle")),
    );
    // The cover frame the person chose (Postiz buildTikokPostInfoBody,
    // tiktok.provider.ts:607-612), for direct-posted videos only.
    if !is_photo && let Some(ms) = thumbnail_ms {
        info.insert("video_cover_timestamp_ms".into(), json!(ms));
    }
    if is_photo {
        info.insert(
            "auto_add_music".into(),
            json!(text(s, "autoAddMusic") == Some("yes")),
        );
    }
    Ok(Value::Object(info))
}

fn release_url(username: Option<&str>, publish_id: &str, post_id: Option<&str>) -> String {
    let Some(u) = username.filter(|u| !u.is_empty()) else {
        return "https://www.tiktok.com/".into();
    };
    match post_id {
        // Postiz `postUrl`: photo posts (p_...) live under /photo/.
        Some(id) => format!(
            "https://www.tiktok.com/@{u}/{}/{id}",
            if publish_id.starts_with("p_") {
                "photo"
            } else {
                "video"
            }
        ),
        None => format!("https://www.tiktok.com/@{u}"),
    }
}

fn public_post_id(data: &Value) -> Option<String> {
    let first = data["publicaly_available_post_id"].as_array()?.first()?;
    match first {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

// ------------------------------------------------------------------ provider

#[async_trait]
impl Provider for TikTok {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "TikTok".into(),
            fields: vec![
                FieldSpec::new(
                    "client_id",
                    "Client ID",
                    FieldKind::Text,
                    Some("TikTok calls it Client key"),
                ),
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

    // Postiz: `editor = 'normal'`, no mention format.

    /// Relay plan (docs/CONTRACT.md, "TikTok at the relay"): a video is
    /// pushed (`FILE_UPLOAD`), since a pulled one (`PULL_FROM_URL`) needs a
    /// domain verified with TikTok, which the relay's `workers.dev` address
    /// is not. Init (creating: it opens the publish id, kept before the
    /// upload), one PUT of the whole file streamed from the bucket to the
    /// returned `upload_url` (an `upload` step; above 64,000,000 bytes one
    /// PUT per chunk, version 4), then the publish status
    /// polled over runs. TikTok rotates refresh tokens, so the relay holds
    /// the channel's lease, as for X. Photo posts: `relay_photo_plan`.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::messages::Msg;
        use crate::relay::plan::*;
        let [post] = input.posts.as_slice() else {
            return Err(Msg::TiktokNoThreads.into());
        };
        let Some(video) = post.media.first() else {
            return Err(Msg::TiktokNeedsMedia.into());
        };
        if !video.mime.starts_with("video/") {
            return self.relay_photo_plan(input, post);
        }
        if post.media.len() > 1 {
            return Err(Msg::TiktokVideoOrPhotos.into());
        }
        if video.size > RELAY_MAX_VIDEO {
            return Err(Msg::RelayMediaTooBig {
                platform: "TikTok".into(),
                limit: "1 GB".into(),
            }
            .into());
        }
        if video.size == 0 {
            return Err("the video file is empty".into());
        }
        // One PUT up to 64,000,000 bytes (a version 3 plan); above, chunks
        // of `chunk_size` (10 MiB: at least 5 MB and at most 64 MB in either
        // reading of "MB"), `floor(size / chunk)` of them, the last carrying
        // the rest (under 2 chunks, so under TikTok's 128 MB), as the
        // desktop sends them. Smaller limits only in tests.
        let (chunk, count) = match chunk_plan(
            video.size,
            RELAY_SINGLE_PUT.min(self.max_single_chunk),
            self.chunk_size,
        ) {
            (_, 0) => (video.size, 1),
            plan => plan,
        };
        input.media_allowed()?;
        let method = posting_method(&post.settings);
        let info = post_info_of(&post.settings, &post.content, video.thumbnail_ms, false)
            .map_err(|e| e.to_string())?;
        let mut parts = RelayParts::default();
        let i = parts.use_media(0, 0, MediaConvert::None);
        let size = format!("{{{{media.{i}.size}}}}");

        // Init: creating (a second one would open a second post), so it is
        // sent once; its publish id and upload address are kept before the
        // upload. TikTok's refusals keep their explanations.
        let path = if method == DIRECT_POST {
            "/v2/post/publish/video/init/"
        } else {
            "/v2/post/publish/inbox/video/init/"
        };
        let mut init = Step::new(
            "init",
            StepEffect::Publish,
            Request::new("POST", format!("{}{path}", self.api))
                .bearer()
                .json(json!({
                    "post_info": info,
                    "source_info": if count == 1 {
                        json!({
                            "source": "FILE_UPLOAD",
                            "video_size": size,
                            "chunk_size": size,
                            "total_chunk_count": 1,
                        })
                    } else {
                        json!({
                            "source": "FILE_UPLOAD",
                            "video_size": size,
                            "chunk_size": chunk,
                            "total_chunk_count": count,
                        })
                    },
                })),
        )
        .extract("publish_id", "/data/publish_id")
        .extract("upload_url", "/data/upload_url");
        for code in RELAY_INIT_REFUSALS {
            let class = match classify(code, 403) {
                Some(Classified::Disconnect(m)) => Some((ClassAs::Disconnect, m)),
                Some(Classified::BadBody(m)) => Some((ClassAs::Bad, m)),
                _ => None,
            };
            if let Some((class, message)) = class {
                init = init.classify(ClassifyRule {
                    status: None,
                    contains: Some((*code).into()),
                    class,
                    message: Some(message),
                });
            }
        }

        // The whole file in one PUT (TikTok: a single chunk up to 64 MB), or
        // one PUT per chunk, each streamed from a range of the bucket object.
        let range = if count == 1 {
            format!("bytes 0-{{{{media.{i}.lastByte}}}}/{size}")
        } else {
            format!("bytes {{{{chunk.first}}}}-{{{{chunk.last}}}}/{size}")
        };
        let mut put = Request::new("PUT", "{{v.upload_url}}").header("Content-Range", range);
        put.body = Body::media(i);
        let mut upload = Step::new("upload", StepEffect::Upload, put);
        if count > 1 {
            upload.chunks = Some(Chunks {
                size: chunk,
                count,
                within_seconds: UPLOAD_URL_SECONDS,
            });
        }

        // The publish status, about once a minute for half an hour: an
        // unclear upload is settled here, never sent as a new post.
        let done = if method == DIRECT_POST {
            "PUBLISH_COMPLETE"
        } else {
            "SEND_TO_USER_INBOX"
        };
        let mut poll = poll_runs(
            Match::any_of("/data/status", &[done]),
            Some(Match::any_of("/data/status", &["FAILED"])),
            30,
        );
        poll.fail_detail = Some("/data/fail_reason".into());
        let status = Step::new(
            "status",
            StepEffect::Safe,
            Request::new("POST", format!("{}/v2/post/publish/status/fetch/", self.api))
                .bearer()
                .json(json!({ "publish_id": "{{v.publish_id}}" })),
        )
        .poll(poll);

        // The release as a local send stores it before TikTok names the
        // public post: provisional, looked up again later by the scheduler.
        let username = input
            .secrets
            .get("username")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty());
        let url = if method == UPLOAD {
            "https://www.tiktok.com/messages?lang=en#{{v.publish_id}}".to_string()
        } else {
            release_url(username, "", None)
        };
        let mut meta = json!({ "publishId": "{{v.publish_id}}", "mode": method });
        meta[PROVISIONAL] = json!(true);
        if let Some(u) = username {
            meta["username"] = json!(u);
        }

        let (auth, secrets) = self.relay_lease(input)?;
        Ok(RelayParts {
            media: parts.media,
            auth,
            segments: vec![Segment {
                post_id: post.post_id.clone(),
                delay_minutes: 0,
                steps: vec![init, upload, status],
                release: ReleaseTemplate {
                    id: "{{v.publish_id}}".into(),
                    url,
                    meta,
                    url_fallback: None,
                },
            }],
            secrets,
            // Chunks within the upload address's hour, then polled for up
            // to 30 runs a minute or more apart.
            wait_minutes: if count == 1 { 32 } else { 92 },
        })
    }

    fn needs_media_host(&self) -> bool {
        false
    }

    /// Photo posts do: TikTok downloads each photo from a verified domain
    /// (`PULL_FROM_URL`), so scheduling one without a bucket is refused.
    fn needs_media_host_for(&self, _ctx: &ValidationContext, post: &OutgoingPost) -> bool {
        post.media.iter().any(|m| !is_video(m))
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        let mut privacy = SettingField::new("privacy_level", "Who can see this post", SettingKind::Select)
            .options_tool("privacy_levels")
            .hint("Required when posting directly. TikTok offers different choices per account; an app TikTok has not audited can only use \"Only me\".");
        for (v, l) in PRIVACY {
            privacy = privacy.option(v, l);
        }
        vec![
            SettingField::new("content_posting_method", "How to send", SettingKind::Select)
                .option(DIRECT_POST, "Post directly to TikTok")
                .option(UPLOAD, "Send to my TikTok inbox as a draft")
                .default_value(json!(DIRECT_POST))
                .hint("A draft waits in the TikTok app's inbox, where you finish and publish it. TikTok ignores the settings below for drafts (photo drafts keep the title)."),
            privacy,
            SettingField::new("title", "Title", SettingKind::Text)
                .max_length(90)
                .hint("Photo posts only. The post text is the caption."),
            SettingField::new("comment", "Allow comments", SettingKind::Checkbox)
                .default_value(json!(false)),
            SettingField::new("duet", "Allow Duet", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("Videos only."),
            SettingField::new("stitch", "Allow Stitch", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("Videos only."),
            SettingField::new("video_made_with_ai", "Video made with AI", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("Videos only."),
            SettingField::new("autoAddMusic", "Add recommended music", SettingKind::Select)
                .option("no", "No")
                .option("yes", "Yes")
                .default_value(json!("no"))
                .hint("Photo posts only."),
            SettingField::new("disclose", "Disclose post content", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("Turn on if this post promotes goods or services in exchange for something of value."),
            SettingField::new("brand_organic_toggle", "Your brand", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("You are promoting yourself or your own business. The post is labeled \"Promotional content\". By posting, you agree to TikTok's Music Usage Confirmation."),
            SettingField::new("brand_content_toggle", "Branded content", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("You are promoting another brand or a third party. The post is labeled \"Paid partnership\" and can't be private. By posting, you agree to TikTok's Branded Content Policy and Music Usage Confirmation."),
        ]
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec::new(
                "creator_info",
                "The account's posting screen data: {nickname, username, avatarUrl, privacyLevelOptions: [{value, label}], commentDisabled, duetDisabled, stitchDisabled, maxVideoPostDurationSec}",
            ),
            ToolSpec::new(
                "privacy_levels",
                "The privacy choices this account allows, as {value, label}",
            ),
        ]
    }

    /// "<= 10 minutes"; an account may be allowed less, which TikTok says
    /// when the post is sent. Its 4 GB is more than Posta takes in
    /// (content-posting-api-media-requirements, 2026-12-22).
    fn video_limits(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> VideoLimits {
        VideoLimits {
            bytes: None,
            minutes: Some(10),
        }
    }

    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        if is_reply {
            return Err(crate::messages::Msg::TiktokNoThreads.into());
        }
        let media = &post.media;
        // Postiz checkValidity (lines 56-91).
        if media.is_empty() {
            return Err(crate::messages::Msg::TiktokNeedsMedia.into());
        }
        let videos = media.iter().filter(|m| is_video(m)).count();
        if videos > 0 && media.len() > 1 {
            return Err(crate::messages::Msg::TiktokVideoOrPhotos.into());
        }
        let is_photo = videos == 0;
        if is_photo {
            if media.len() > MAX_PHOTOS {
                return Err(crate::messages::Msg::TiktokTooManyPhotos {
                    max: MAX_PHOTOS,
                    count: media.len(),
                }
                .into());
            }
            for (i, m) in media.iter().enumerate() {
                if !matches!(m.mime.as_str(), "image/jpeg" | "image/png" | "image/webp") {
                    return Err(crate::messages::Msg::TiktokPhotoType {
                        n: i + 1,
                        mime: m.mime.clone(),
                    }
                    .into());
                }
                // Larger than MAX_PHOTO_SHORT_SIDE is fine: photo_urls
                // scales it down before TikTok fetches it.
            }
        }
        // Caption length (MAX_LENGTH, UTF-16) is checked by the core.
        let s = &post.settings;
        if let Some(t) = text(s, "title")
            && utf16(t) > 90
        {
            return Err(crate::messages::Msg::TiktokTitleTooLong.into());
        }
        if posting_method(s) == DIRECT_POST {
            let privacy = text(s, "privacy_level");
            let Some(privacy) = privacy else {
                return Err(crate::messages::Msg::TiktokChooseAudience.into());
            };
            let organic = flag(s, "brand_organic_toggle");
            let branded = flag(s, "brand_content_toggle");
            if flag(s, "disclose") && !organic && !branded {
                return Err(crate::messages::Msg::TiktokDisclosure.into());
            }
            if branded && privacy == "SELF_ONLY" {
                return Err(crate::messages::Msg::TiktokBrandedPrivate.into());
            }
        }
        Ok(())
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        mut tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        // Postiz `checkScopes` (social.abstract.ts lines 764-783).
        if let Some(granted) = &tokens.scope {
            let got: Vec<&str> = granted.split([',', ' ']).map(str::trim).collect();
            let missing: Vec<&str> = SCOPES
                .iter()
                .copied()
                .filter(|s| !got.contains(s))
                .collect();
            if !missing.is_empty() {
                return Err(ProviderError::BadBody(format!(
                    "TikTok did not grant {}. Add them to your TikTok app (Login Kit and Content Posting API), then connect again and approve every permission",
                    missing.join(", ")
                )));
            }
        }
        let user = self.user_info(&tokens.access_token).await?;
        // The username (for post links) comes from creator_info, which
        // needs only video.publish; best effort.
        let creator = self.creator_info(&tokens.access_token).await.ok();
        let username = creator
            .as_ref()
            .and_then(|c| c["creator_username"].as_str())
            .filter(|s| !s.is_empty())
            .map(String::from);
        let open_id = user["open_id"]
            .as_str()
            .or_else(|| tokens.raw["open_id"].as_str())
            .unwrap_or_default()
            .to_string();
        // What TikTok granted (the token answer's `scope`), kept with the
        // channel so statistics can say a permission is missing.
        let granted: Option<Vec<Value>> = tokens.scope.as_ref().map(|g| {
            g.split([',', ' '])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| json!(s))
                .collect()
        });
        cap_expiry(&mut tokens);
        let mut secrets = tokens.into_secrets(ctx.now());
        with_secret_extras(&mut secrets, Some(&open_id), username.as_deref());
        if let Some(g) = granted {
            secrets.insert(GRANTED_SCOPES.into(), Value::Array(g));
        }
        Ok(Connected {
            account: AccountDetails {
                // Postiz: `open_id.replace(/-/g, '')`.
                external_id: open_id.replace('-', ""),
                name: user["display_name"]
                    .as_str()
                    .or_else(|| creator.as_ref().and_then(|c| c["creator_nickname"].as_str()))
                    .unwrap_or("TikTok")
                    .into(),
                username,
                avatar_url: user["avatar_url"].as_str().map(String::from),
            },
            secrets,
        })
    }

    /// Postiz `refreshToken` (lines 298-341). TikTok answers a refused
    /// refresh with an `error` field; the refresh token rotates.
    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        let app = AppCredentials::from_secrets(secrets).ok_or_else(|| {
            ProviderError::Disconnected("the stored sign-in has no app credentials".into())
        })?;
        let refresh = secrets
            .get(oauth::REFRESH_TOKEN)
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ProviderError::Disconnected(
                    "the TikTok sign-in expired and has no refresh token; reconnect the channel"
                        .into(),
                )
            })?
            .to_string();
        let body = {
            let mut form = form_urlencoded::Serializer::new(String::new());
            form.append_pair("client_key", app.client_id());
            form.append_pair("client_secret", app.client_secret().unwrap_or_default());
            form.append_pair("grant_type", "refresh_token");
            form.append_pair("refresh_token", &refresh);
            form.finish()
        };
        let url = self.spec().token_url;
        let v: Value = ctx
            .http()
            .send_json(Effect::Safe, classify_token, |c| {
                c.post(&url)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .body(body.clone())
            })
            .await?;
        if let Some(err) = v["error"].as_str().filter(|e| !e.is_empty()) {
            return Err(ProviderError::Disconnected(format!(
                "TikTok refused to renew the sign-in ({}); reconnect the channel",
                v["error_description"].as_str().unwrap_or(err)
            )));
        }
        let mut tokens = TokenSet::from_json(v)?;
        cap_expiry(&mut tokens);
        let mut out = secrets.clone();
        tokens.write_to(&mut out, ctx.now());
        with_secret_extras(&mut out, tokens.raw["open_id"].as_str(), None);
        Ok(out)
    }

    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: ANALYTICS_SCOPES.iter().map(|s| s.to_string()).collect(),
            option: Some(ANALYTICS_OPTION.into()),
        })
    }

    /// Postiz `analytics` (tiktok.provider.ts:1041-1180): the account's
    /// counts, then the latest 20 videos' views, likes, comments and shares
    /// added up. Every value is a snapshot ("latest").
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        _days: u32,
        _offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let today = insights::ymd(ctx.now());
        let latest = |label: &str, v: &Value| {
            AnalyticsMetric::single(label, Aggregation::Latest, &today, insights::number(v))
        };
        let mut out = Vec::new();
        // 1049-1058.
        let info = self
            .stats_read(
                &token,
                "/v2/user/info/?fields=follower_count,following_count,likes_count,video_count",
                None,
            )
            .await?;
        let user = &info["data"]["user"];
        for (key, label) in [
            ("follower_count", "Followers"),
            ("following_count", "Following"),
            ("likes_count", "Total Likes"),
            ("video_count", "Videos"),
        ] {
            if !user[key].is_null() {
                out.push(latest(label, &user[key]));
            }
        }
        // 1103-1116.
        let list = self
            .stats_read(
                &token,
                "/v2/video/list/?fields=id",
                Some(json!({ "max_count": 20 })),
            )
            .await?;
        let ids: Vec<Value> = list["data"]["videos"]
            .as_array()
            .map(|a| a.iter().map(|v| v["id"].clone()).filter(|v| !v.is_null()).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return Ok(out);
        }
        // 1118-1176.
        let q = self
            .stats_read(
                &token,
                "/v2/video/query/?fields=id,like_count,comment_count,share_count,view_count",
                Some(json!({ "filters": { "video_ids": ids } })),
            )
            .await?;
        let videos = q["data"]["videos"].as_array().cloned().unwrap_or_default();
        if videos.is_empty() {
            return Ok(out);
        }
        let sum = |k: &str| -> f64 { videos.iter().map(|v| insights::number(&v[k])).sum() };
        out.push(latest("Views", &json!(sum("view_count"))));
        out.push(latest("Recent Likes", &json!(sum("like_count"))));
        out.push(latest("Recent Comments", &json!(sum("comment_count"))));
        out.push(latest("Recent Shares", &json!(sum("share_count"))));
        Ok(out)
    }

    /// Postiz `postAnalytics` (tiktok.provider.ts:1315-1390). Only a public
    /// post has a video id: drafts and private posts keep their publish id
    /// (Postiz `resolveReleaseId`, 1213-1265).
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        if release.id.is_empty() || !release.id.chars().all(|c| c.is_ascii_digit()) {
            return Err(AnalyticsError::NotAvailable(
                "TikTok has no public post id for this post, so it has no statistics. TikTok gives one only to posts published for everyone, after moderation, and never to inbox drafts".into(),
            ));
        }
        let token = oauth::access_token(secrets)?.to_string();
        let today = insights::ymd(ctx.now());
        let q = self
            .stats_read(
                &token,
                "/v2/video/query/?fields=id,like_count,comment_count,share_count,view_count",
                Some(json!({ "filters": { "video_ids": [release.id] } })),
            )
            .await?;
        let video = &q["data"]["videos"][0];
        if video.is_null() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (key, label) in [
            ("view_count", "Views"),
            ("like_count", "Likes"),
            ("comment_count", "Comments"),
            ("share_count", "Shares"),
        ] {
            if !video[key].is_null() {
                out.push(AnalyticsMetric::single(
                    label,
                    Aggregation::Sum,
                    &today,
                    insights::number(&video[key]),
                ));
            }
        }
        Ok(out)
    }

    /// TikTok documents token revocation: "Revoke a User Access Token",
    /// https://developers.tiktok.com/doc/oauth-revoke-a-user-access-token
    /// (`POST /v2/oauth/revoke/`, form `client_key`, `client_secret`,
    /// `token`; an empty `{}` body on success).
    fn supports_revoke(&self) -> bool {
        true
    }

    async fn revoke(&self, ctx: &ProviderContext, secrets: &Secrets) -> Result<(), ProviderError> {
        let app = AppCredentials::from_secrets(secrets).ok_or_else(|| {
            ProviderError::BadBody("the stored sign-in has no app credentials".into())
        })?;
        let token = oauth::access_token(secrets)?.to_string();
        let body = {
            let mut form = form_urlencoded::Serializer::new(String::new());
            form.append_pair("client_key", app.client_id());
            form.append_pair("client_secret", app.client_secret().unwrap_or_default());
            form.append_pair("token", &token);
            form.finish()
        };
        let url = format!("{}/v2/oauth/revoke/", self.api);
        let v: Value = ctx
            .http()
            .send_json(Effect::Safe, no_classifier, |c| {
                c.post(&url)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .body(body.clone())
            })
            .await?;
        if let Some(err) = v["error"].as_str().filter(|e| !e.is_empty()) {
            return Err(ProviderError::BadBody(format!(
                "TikTok did not revoke the access: {}",
                v["error_description"].as_str().unwrap_or(err)
            )));
        }
        Ok(())
    }

    /// Postiz `postPending` (lines 906-979): init, upload, then `Pending`.
    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let Some(first) = post.media.first() else {
            return Err(ProviderError::BadBody(
                "a TikTok post needs a video or photos".into(),
            ));
        };
        let is_photo = !is_video(first);
        let method = posting_method(&post.settings);
        let mut body = json!({ "post_info": post_info(post, is_photo)? });
        let (path, video_size) = if is_photo {
            let urls = self.photo_urls(ctx, &post.media).await?;
            body["post_mode"] = json!(if method == DIRECT_POST {
                "DIRECT_POST"
            } else {
                "MEDIA_UPLOAD"
            });
            body["media_type"] = json!("PHOTO");
            body["source_info"] = json!({
                "source": "PULL_FROM_URL",
                "photo_cover_index": 0,
                "photo_images": urls,
            });
            ("/v2/post/publish/content/init/", None)
        } else {
            // A regular file within the video cap; sent in parts below.
            let size = ctx.media_len(first)?;
            if size == 0 {
                return Err(ProviderError::BadBody("the video file is empty".into()));
            }
            let (chunk, count) = chunk_plan(size, self.max_single_chunk, self.chunk_size);
            body["source_info"] = json!({
                "source": "FILE_UPLOAD",
                "video_size": size,
                "chunk_size": chunk,
                "total_chunk_count": count,
            });
            let path = if method == DIRECT_POST {
                "/v2/post/publish/video/init/"
            } else {
                "/v2/post/publish/inbox/video/init/"
            };
            (path, Some(size))
        };
        let v = self
            .post_api(Effect::Publish, &token, path, Some(body))
            .await?;
        let publish_id = v["data"]["publish_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Unknown("TikTok accepted the post but returned no publish id".into())
            })?
            .to_string();
        if let Some(size) = video_size {
            let Some(upload_url) = v["data"]["upload_url"].as_str() else {
                return Err(ProviderError::Unknown(
                    "TikTok started the post but returned no upload address".into(),
                ));
            };
            match self.upload_video(upload_url, first, size).await {
                Ok(()) => {}
                // An explicit refusal: the post won't publish.
                Err(e @ ProviderError::BadBody(_)) => return Err(e),
                // Anything else is ambiguous (TikTok may have every byte):
                // poll for TikTok's own verdict instead of sending again.
                Err(e) => tracing::warn!("tiktok upload ended unclearly: {e}"),
            }
        }
        Ok(PublishResult::Pending(json!({
            "publishId": publish_id,
            "mode": method,
            "isPhoto": is_photo,
            "username": secrets.get("username").cloned().unwrap_or(Value::Null),
        })))
    }

    /// Postiz `checkPostStatus` (lines 447-520): one read-only status fetch.
    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let publish_id = pending["publishId"].as_str().unwrap_or_default().to_string();
        let v = match self
            .post_api(
                Effect::Safe,
                &token,
                "/v2/post/publish/status/fetch/",
                Some(json!({ "publish_id": publish_id })),
            )
            .await
        {
            Ok(v) => v,
            Err(e @ (ProviderError::RefreshToken | ProviderError::Disconnected(_))) => {
                return Err(e);
            }
            // Postiz keeps polling on any other error (the post may be live);
            // here that is a failed check, which never fails the post.
            Err(e) => {
                return Err(ProviderError::Retryable(format!(
                    "TikTok's status check failed: {e}"
                )));
            }
        };
        let data = &v["data"];
        let username = pending["username"]
            .as_str()
            .or_else(|| secrets.get("username").and_then(Value::as_str));
        let mut meta = json!({ "publishId": publish_id, "mode": pending["mode"] });
        if let Some(u) = username {
            meta["username"] = json!(u);
        }
        match data["status"].as_str() {
            Some("SEND_TO_USER_INBOX") => {
                // Postiz: the draft has no post id; it opens the inbox. The
                // id is provisional: once the person posts the draft, the
                // scheduler finds the video's id (addition 0.18).
                meta[PROVISIONAL] = json!(true);
                Ok(PendingCheck::Completed(Release {
                    id: publish_id.clone(),
                    url: format!("https://www.tiktok.com/messages?lang=en#{publish_id}"),
                    meta,
                }))
            }
            Some("PUBLISH_COMPLETE") => {
                // The post id appears only for public posts after moderation;
                // until then the id is provisional and the scheduler asks
                // again later (addition 0.18, Postiz `resolveReleaseId`).
                let post_id = public_post_id(data);
                if post_id.is_none() {
                    meta[PROVISIONAL] = json!(true);
                }
                Ok(PendingCheck::Completed(Release {
                    id: post_id.clone().unwrap_or_else(|| publish_id.clone()),
                    url: release_url(username, &publish_id, post_id.as_deref()),
                    meta,
                }))
            }
            Some("FAILED") => {
                let body = v.to_string();
                Err(match classify(&body, 200).map(to_error) {
                    // A failed post is final; only the access class matters.
                    Some(ProviderError::RefreshToken) | None => ProviderError::BadBody(format!(
                        "TikTok could not publish the post ({})",
                        data["fail_reason"].as_str().unwrap_or("no reason given")
                    )),
                    Some(e) => e,
                })
            }
            _ => Ok(PendingCheck::Pending(pending.clone())),
        }
    }

    async fn run_tool(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        name: &str,
        _args: &Value,
    ) -> Result<Value, ProviderError> {
        let options = |c: &Value| -> Vec<Value> {
            c["privacy_level_options"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .map(|v| {
                    let label = PRIVACY
                        .iter()
                        .find(|(k, _)| *k == v)
                        .map(|(_, l)| *l)
                        .unwrap_or(v);
                    json!({ "value": v, "label": label })
                })
                .collect()
        };
        match name {
            "creator_info" => {
                let c = self.creator_info(oauth::access_token(secrets)?).await?;
                Ok(json!({
                    "nickname": c["creator_nickname"],
                    "username": c["creator_username"],
                    "avatarUrl": c["creator_avatar_url"],
                    "privacyLevelOptions": options(&c),
                    "commentDisabled": c["comment_disabled"].as_bool().unwrap_or(false),
                    "duetDisabled": c["duet_disabled"].as_bool().unwrap_or(false),
                    "stitchDisabled": c["stitch_disabled"].as_bool().unwrap_or(false),
                    "maxVideoPostDurationSec": c["max_video_post_duration_sec"],
                }))
            }
            "privacy_levels" => {
                let c = self.creator_info(oauth::access_token(secrets)?).await?;
                Ok(Value::Array(options(&c)))
            }
            other => Err(ProviderError::BadBody(format!("unknown tool `{other}`"))),
        }
    }

    /// The account's latest videos (addition 0.18, Postiz `missing`). Needs
    /// `video.list`, which Posta asks for only with the statistics choice
    /// ([`ANALYTICS_OPTION`]).
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            permissions: vec!["video.list".into()],
            option: Some(ANALYTICS_OPTION.into()),
            ..Default::default()
        }
    }

    /// `POST /v2/video/list/` (at most 20 per page).
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let v = self
            .post_api(
                Effect::Safe,
                &token,
                "/v2/video/list/?fields=id,title,video_description,create_time,cover_image_url,share_url",
                Some(json!({ "max_count": limit.clamp(1, 20) })),
            )
            .await?;
        let username = secrets.get("username").and_then(Value::as_str);
        Ok(v["data"]["videos"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|video| {
                let id = match &video["id"] {
                    Value::String(s) if !s.is_empty() => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return None,
                };
                let share = video["share_url"]
                    .as_str()
                    .map(|u| u.split('?').next().unwrap_or(u).to_string())
                    .filter(|u| !u.is_empty());
                let text = video["video_description"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .or(video["title"].as_str())
                    .unwrap_or_default();
                Some(RemotePost {
                    url: share.unwrap_or_else(|| release_url(username, "", Some(&id))),
                    id,
                    text: text.into(),
                    created_at: parse_time(&video["create_time"]),
                    media_thumb: video["cover_image_url"].as_str().map(String::from),
                    meta: Value::Null,
                })
            })
            .collect())
    }

    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: false,
            reason: Some(
                "TikTok doesn't let apps change a post after it is published".into(),
            ),
            replies: false,
        }
    }

    /// Postiz `resolveReleaseId` (tiktok.provider.ts:1229): one read-only
    /// status fetch for a published post whose id is provisional. A video
    /// only for me or for friends never gets a public id.
    async fn resolve_release(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
        settings: &Value,
    ) -> Result<ReleaseCheck, ProviderError> {
        if !is_provisional(&release.meta) {
            return Ok(ReleaseCheck::Never("the post already has its id".into()));
        }
        let publish_id = release.meta["publishId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&release.id)
            .to_string();
        if matches!(
            settings["privacy_level"].as_str(),
            Some("SELF_ONLY" | "MUTUAL_FOLLOW_FRIENDS")
        ) {
            return Ok(ReleaseCheck::Never(
                "TikTok gives a post seen only by you or your friends no public address".into(),
            ));
        }
        let token = oauth::access_token(secrets)?.to_string();
        let v = self
            .post_api(
                Effect::Safe,
                &token,
                "/v2/post/publish/status/fetch/",
                Some(json!({ "publish_id": publish_id })),
            )
            .await?;
        let data = &v["data"];
        match data["status"].as_str() {
            Some("FAILED") => Ok(ReleaseCheck::Never(format!(
                "TikTok says the post failed ({})",
                data["fail_reason"].as_str().unwrap_or("no reason given")
            ))),
            _ => match public_post_id(data) {
                Some(post_id) => {
                    let username = release.meta["username"]
                        .as_str()
                        .or_else(|| secrets.get("username").and_then(Value::as_str));
                    let mut meta = release.meta.clone();
                    if let Some(m) = meta.as_object_mut() {
                        m.remove(PROVISIONAL);
                    }
                    Ok(ReleaseCheck::Resolved(Release {
                        url: release_url(username, &publish_id, Some(&post_id)),
                        id: post_id,
                        meta,
                    }))
                }
                None => Ok(ReleaseCheck::NotYet),
            },
        }
    }
}

/// Token endpoint: a refused refresh token needs a new sign-in.
fn classify_token(body: &str, status: u16) -> Option<Classified> {
    if body.contains("invalid_grant") || body.contains("invalid_client") || status == 401 {
        return Some(Classified::Disconnect(format!(
            "TikTok refused to renew the sign-in ({}); reconnect the channel",
            super::http::platform_message(body)
        )));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_plan_matches_postiz_and_tiktok() {
        // Up to 64 MB: one request with the whole file.
        assert_eq!(chunk_plan(1, MAX_SINGLE_CHUNK, CHUNK_SIZE), (1, 1));
        assert_eq!(
            chunk_plan(MAX_SINGLE_CHUNK, MAX_SINGLE_CHUNK, CHUNK_SIZE),
            (MAX_SINGLE_CHUNK, 1)
        );
        // Above: 10 MB chunks, floor(size / chunk), remainder in the last.
        let size = MAX_SINGLE_CHUNK + 1;
        assert_eq!(chunk_plan(size, MAX_SINGLE_CHUNK, CHUNK_SIZE), (CHUNK_SIZE, 6));
        let size = 70 * 1024 * 1024 + 123;
        assert_eq!(chunk_plan(size, MAX_SINGLE_CHUNK, CHUNK_SIZE), (CHUNK_SIZE, 7));
        // The last chunk stays under TikTok's 128 MB limit for any size.
        let (c, n) = chunk_plan(size, MAX_SINGLE_CHUNK, CHUNK_SIZE);
        assert!(size - c * (n - 1) < 128 * 1024 * 1024);
    }

    #[test]
    fn classification_order_follows_postiz() {
        let msg = |b: &str| match classify(b, 403) {
            Some(Classified::BadBody(m)) => m,
            other => panic!("{other:?}"),
        };
        assert!(msg("spam_risk_too_many_posts").contains("daily post limit"));
        assert!(msg("spam_risk_too_many_pending_share").contains("5 pending"));
        assert!(msg("spam_risk").contains("possible spam"));
        assert!(msg("invalid_param").contains("parameters"));
        assert_eq!(classify("something else", 400), None);
    }
}
