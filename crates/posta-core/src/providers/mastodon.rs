//! Mastodon with a pasted access token: text, media upload (v2 media API
//! with processing poll), threads as replies. Every status POST carries an
//! `Idempotency-Key` (the Posta post id), so Mastodon itself drops a
//! duplicate if the same post is ever sent twice.

use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::{
    AccountDetails, Connected, MediaFile, OutgoingPost, Provider, ProviderError, Release, ReplyTo,
    Secrets, field,
};
use crate::types::{AuthKind, FieldKind, FieldSpec, Fields, ProviderInfo};

pub const MAX_LENGTH: usize = 500;
pub const MAX_MEDIA: usize = 4;
const MEDIA_POLLS: usize = 30;
const MEDIA_POLL_WAIT: Duration = Duration::from_secs(2);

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
        let v: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| {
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
}
