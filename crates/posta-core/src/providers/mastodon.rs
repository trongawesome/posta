//! Mastodon with a pasted access token: text, media upload (v2 media API
//! with processing poll), threads as replies. Every status POST carries an
//! `Idempotency-Key` (the Posta post id), so Mastodon itself drops a
//! duplicate if the same post is ever sent twice.
//!
//! Statistics (additions 0.14): a post's favourites, boosts, replies and
//! quotes from `GET /api/v1/statuses/{id}` (Postiz `dynamicPostAnalytics`,
//! mastodon.provider.ts:622-683), and the account's follower, following
//! and post counts from `GET /api/v1/accounts/verify_credentials` (the
//! request `connect` already makes; `followers_count`, `following_count`,
//! `statuses_count` of Mastodon's Account entity; Postiz has no Mastodon
//! channel statistics). Postiz reads the status without a token because
//! its token has write scopes only; Posta's pasted token has read access
//! (the setup asks for it), so it is sent, and followers-only posts work.

use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::{
    AccountDetails, Connected, MediaFile, OutgoingPost, Provider, ProviderError, Release,
    RemotePost, ReplyTo, Secrets, field, parse_time, str_of,
};
use super::{ProviderContext, insights};
use crate::analytics::{Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use crate::types::{
    AuthKind, FieldKind, FieldSpec, Fields, LiveEditInfo, PlatformPostsInfo, ProviderInfo,
};

pub const MAX_LENGTH: usize = 500;
pub const MAX_MEDIA: usize = 4;
const MEDIA_POLLS: usize = 30;
const MEDIA_POLL_WAIT: Duration = Duration::from_secs(2);
/// Ranges offered: TikTok's, since every value is a count as of now.
pub const ANALYTICS_DAYS: &[u32] = &[7, 30];

pub struct Mastodon {
    http: HttpClient,
}

impl Mastodon {
    pub fn new(http: HttpClient) -> Self {
        Self { http }
    }

    async fn upload(
        &self,
        base: &str,
        token: &str,
        m: &MediaFile,
    ) -> Result<String, ProviderError> {
        let bytes = tokio::fs::read(&m.path).await.map_err(|e| {
            ProviderError::BadBody(format!("could not read media {}: {e}", m.path.display()))
        })?;
        let file_name = m
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload".into());
        let url = format!("{base}/api/v2/media");
        let resp = self
            .http
            .send(Effect::Safe, classify, |c| {
                let part = reqwest::multipart::Part::bytes(bytes.clone())
                    .file_name(file_name.clone())
                    .mime_str(&m.mime)
                    .expect("valid mime");
                let mut form = reqwest::multipart::Form::new().part("file", part);
                if let Some(alt) = &m.alt {
                    form = form.text("description", alt.clone());
                }
                c.post(&url).bearer_auth(token).multipart(form)
            })
            .await?;
        let v: Value = resp.json().map_err(|e| {
            ProviderError::BadBody(format!("unexpected media response from Mastodon: {e}"))
        })?;
        let id = v
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::BadBody("Mastodon did not return a media id".into()))?
            .to_string();

        // 202 means the server is still processing; GET answers 206 until done.
        if resp.status == 202 {
            let url = format!("{base}/api/v1/media/{id}");
            let mut ready = false;
            for _ in 0..MEDIA_POLLS {
                self.http.pause(MEDIA_POLL_WAIT).await;
                let r = self
                    .http
                    .send(Effect::Safe, classify, |c| c.get(&url).bearer_auth(token))
                    .await?;
                if r.status == 200 {
                    ready = true;
                    break;
                }
            }
            if !ready {
                return Err(ProviderError::Retryable(
                    "Mastodon is still processing the media".into(),
                ));
            }
        }
        Ok(id)
    }

    /// One statistics read with the channel's token (no retries).
    async fn stats_get(&self, secrets: &Secrets, path: &str) -> Result<Value, AnalyticsError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let url = format!("{base}{path}");
        insights::read(&self.http, "Mastodon", stats_pre, classify, |c| {
            c.get(&url).bearer_auth(&token)
        })
        .await
    }

    async fn post(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: Option<&str>,
    ) -> Result<Release, ProviderError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let mut media_ids = Vec::new();
        for m in &post.media {
            media_ids.push(self.upload(&base, &token, m).await?);
        }
        let visibility = post
            .settings
            .get("visibility")
            .and_then(Value::as_str)
            .unwrap_or("public");
        let mut body = json!({
            "status": post.content,
            "visibility": visibility,
        });
        if !media_ids.is_empty() {
            body["media_ids"] = json!(media_ids);
        }
        if let Some(id) = reply_to {
            body["in_reply_to_id"] = json!(id);
        }
        let url = format!("{base}/api/v1/statuses");
        // Mastodon keeps the status made with an `Idempotency-Key` (for about
        // an hour, per account) and answers it again for a repeat. The key is
        // Posta's post id, stored with the post, so it is the same for every
        // attempt and after a restart; a plug reply sends its own id. A
        // repeat is still never sent after a 5xx or a broken connection: the
        // first request may still be running, and the key is saved only when
        // it ends.
        let v: Value = self
            .http
            .send_json(Effect::PublishDeduplicated, classify, |c| {
                c.post(&url)
                    .bearer_auth(&token)
                    .header("Idempotency-Key", &post.post_id)
                    .json(&body)
            })
            .await?;
        let id = v.get("id").and_then(Value::as_str);
        let Some(id) = id else {
            return Err(ProviderError::Unknown(
                "Mastodon accepted the post but did not return its id".into(),
            ));
        };
        Ok(Release {
            id: id.into(),
            url: v
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            meta: Value::Null,
        })
    }
}

fn secret(s: &Secrets, key: &str) -> Result<String, ProviderError> {
    s.get(key)
        .and_then(Value::as_str)
        .map(|v| v.trim_end_matches('/').to_string())
        .ok_or_else(|| ProviderError::Disconnected(format!("stored sign-in is missing `{key}`")))
}

fn normalize_instance(s: &str) -> String {
    let s = s.trim().trim_end_matches('/');
    if s.starts_with("http://") || s.starts_with("https://") {
        s.to_string()
    } else {
        format!("https://{s}")
    }
}

/// Postiz's Mastodon `handleErrors`, plus: a pasted token can't be refreshed,
/// so a 401 means the channel must be reconnected.
fn classify(body: &str, status: u16) -> Option<Classified> {
    if body.contains("Your login is currently disabled") {
        return Some(Classified::Disconnect(
            "Your login is currently disabled".into(),
        ));
    }
    if body.contains("not finished processing") {
        return Some(Classified::BadBody(
            "The media was still processing when the post was published, please try again".into(),
        ));
    }
    if body.contains("could not be found") {
        return Some(Classified::BadBody(
            "The uploaded media expired before the post was published, please post again".into(),
        ));
    }
    if status == 401 {
        return Some(Classified::Disconnect(
            "Mastodon rejected the access token; reconnect the channel".into(),
        ));
    }
    None
}

/// Statistics classes: HTTP 429 is a rate limit; 403 is a token without
/// read access ("This action is outside the authorized scopes").
fn stats_pre(_body: &str, status: u16) -> Option<insights::Kind> {
    match status {
        429 => Some(insights::Kind::RateLimit),
        403 => Some(insights::Kind::Permission),
        _ => None,
    }
}

fn classify_connect(body: &str, status: u16) -> Option<Classified> {
    if status == 401 || status == 403 {
        return Some(Classified::BadBody(
            "Mastodon rejected the access token; check it and the instance address".into(),
        ));
    }
    classify(body, status)
}

/// Registration hook for the `providers!` list.
pub fn register(env: &super::ProviderEnv) -> Option<std::sync::Arc<dyn Provider>> {
    Some(std::sync::Arc::new(Mastodon::new(env.http.clone())))
}

#[async_trait]
impl Provider for Mastodon {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "mastodon".into(),
            name: "Mastodon".into(),
            auth_kind: AuthKind::Fields,
            fields: vec![
                FieldSpec::new(
                    "instanceUrl",
                    "Instance address",
                    FieldKind::Text,
                    Some("for example https://mastodon.social"),
                ),
                FieldSpec::new(
                    "accessToken",
                    "Access token",
                    FieldKind::Password,
                    Some("Preferences > Development > New application, with read and write scopes"),
                ),
            ],
            max_length: MAX_LENGTH,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    /// No search: Postiz's Mastodon provider has no `mention`.
    fn mention_hint(&self) -> Option<String> {
        Some("Posta can't search Mastodon accounts. Type @user@server; it goes out as you wrote it.".into())
    }

    fn max_concurrent(&self) -> usize {
        // Postiz: Mastodon limits are per user, not per app.
        10
    }

    /// Mastodon counts characters (the core checks the limit).
    fn length_rule(&self) -> String {
        "Unicode characters (code points)".into()
    }

    fn text_length(&self, text: &str) -> usize {
        text.chars().count()
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        if post.media.len() > MAX_MEDIA {
            return Err(format!(
                "Mastodon allows at most {MAX_MEDIA} attachments per post"
            ));
        }
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err("the post is empty".into());
        }
        Ok(())
    }

    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let base = normalize_instance(field(fields, "instanceUrl")?);
        let token = field(fields, "accessToken")?.to_string();
        let url = format!("{base}/api/v1/accounts/verify_credentials");
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify_connect, |c| {
                c.get(&url).bearer_auth(&token)
            })
            .await?;
        let id = v
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::BadBody("Mastodon did not return an account".into()))?;
        let username = v.get("username").and_then(Value::as_str).unwrap_or(id);
        let display = v
            .get("display_name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(username);
        let host = base.split("://").nth(1).unwrap_or(&base);

        let mut secrets = Secrets::new();
        secrets.insert("instanceUrl".into(), json!(base));
        secrets.insert("accessToken".into(), json!(token));
        Ok(Connected {
            account: AccountDetails {
                external_id: format!("{host}:{id}"),
                name: display.into(),
                username: Some(username.into()),
                avatar_url: v.get("avatar").and_then(Value::as_str).map(String::from),
            },
            secrets,
        })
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
        self.post(secrets, post, Some(&reply_to.parent.id)).await
    }

    // ------------------------------------------------------- analytics

    /// No sign-in choice: the pasted token already reads. Counts are as of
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

    /// The account's follower, following and post counts as of now.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        _days: u32,
        _offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = self
            .stats_get(secrets, "/api/v1/accounts/verify_credentials")
            .await?;
        let today = insights::ymd(ctx.now());
        Ok([
            ("followers_count", "Followers"),
            ("following_count", "Following"),
            ("statuses_count", "Posts"),
        ]
        .into_iter()
        .filter(|(k, _)| !v[*k].is_null())
        .map(|(k, label)| {
            AnalyticsMetric::single(label, Aggregation::Latest, &today, insights::number(&v[k]))
        })
        .collect())
    }

    /// Postiz `dynamicPostAnalytics` (mastodon.provider.ts:622-683), same
    /// labels.
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = self
            .stats_get(secrets, &format!("/api/v1/statuses/{}", release.id))
            .await?;
        if v["id"].is_null() {
            return Ok(Vec::new());
        }
        let today = insights::ymd(ctx.now());
        Ok([
            ("favourites_count", "Favorites"),
            ("reblogs_count", "Boosts"),
            ("replies_count", "Replies"),
            ("quotes_count", "Quotes"),
        ]
        .into_iter()
        .filter(|(k, _)| !v[*k].is_null())
        .map(|(k, label)| {
            AnalyticsMetric::single(label, Aggregation::Sum, &today, insights::number(&v[k]))
        })
        .collect())
    }

    /// The account's latest statuses (addition 0.18). The pasted token has
    /// read access (the setup asks for it); a token without it gets 403.
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            ..Default::default()
        }
    }

    /// `GET /api/v1/accounts/verify_credentials` for the account id, then
    /// `GET /api/v1/accounts/{id}/statuses` without boosts and replies.
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let me: Value = self
            .http
            .send_json(Effect::Safe, classify_list, |c| {
                c.get(format!("{base}/api/v1/accounts/verify_credentials"))
                    .bearer_auth(&token)
            })
            .await?;
        let id = str_of(&me, "id");
        if id.is_empty() {
            return Err(ProviderError::BadBody(
                "Mastodon did not say which account this is".into(),
            ));
        }
        let limit = limit.clamp(1, 40).to_string();
        let list: Value = self
            .http
            .send_json(Effect::Safe, classify_list, |c| {
                c.get(format!("{base}/api/v1/accounts/{id}/statuses"))
                    .query(&[
                        ("limit", limit.as_str()),
                        ("exclude_reblogs", "true"),
                        ("exclude_replies", "true"),
                    ])
                    .bearer_auth(&token)
            })
            .await?;
        Ok(list
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|s| !str_of(s, "id").is_empty())
            .map(|s| {
                let thumb = s["media_attachments"]
                    .as_array()
                    .and_then(|m| m.first())
                    .and_then(|m| m["preview_url"].as_str().or(m["url"].as_str()))
                    .map(String::from);
                RemotePost {
                    id: str_of(s, "id"),
                    url: str_of(s, "url"),
                    text: crate::text::to_preview_text(s["content"].as_str().unwrap_or_default()),
                    created_at: parse_time(&s["created_at"]),
                    media_thumb: thumb,
                    meta: Value::Null,
                }
            })
            .collect())
    }

    /// Mastodon 3.5 and later let the author change a status's text.
    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: true,
            reason: None,
            replies: true,
        }
    }

    /// `PUT /api/v1/statuses/{id}` with the new `status` text (sent once).
    /// The visibility and media stay as they are.
    async fn edit_live(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
        post: &OutgoingPost,
    ) -> Result<(), ProviderError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let url = format!("{base}/api/v1/statuses/{}", release.id);
        let body = json!({ "status": post.content });
        self.http
            .send(Effect::Edit, classify_edit, |c| {
                c.put(&url).bearer_auth(&token).json(&body)
            })
            .await?;
        Ok(())
    }
}

/// Listing errors: a token without read access gets 403.
fn classify_list(body: &str, status: u16) -> Option<Classified> {
    if status == 403 {
        return Some(super::listing_forbidden("Mastodon"));
    }
    classify(body, status)
}

/// Live edit errors: an older server has no edit (404 on the route), and
/// a token without write access gets 403.
fn classify_edit(body: &str, status: u16) -> Option<Classified> {
    match status {
        404 => Some(Classified::BadBody(
            "Mastodon could not find this post to change it (it may be deleted, or the server is older than Mastodon 3.5, which can't change posts)".into(),
        )),
        403 => Some(Classified::BadBody(
            "Mastodon did not let Posta change this post with this sign-in".into(),
        )),
        _ => classify(body, status),
    }
}
