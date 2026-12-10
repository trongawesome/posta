//! `mock-oauth`: a provider for a fictional platform that exercises every
//! part of the framework the big platforms need: browser sign-in with PKCE,
//! account selection, refresh-token rotation, asynchronous publishing
//! (pending -> ready -> finalize), media by public URL, per-post settings with
//! a dynamic list (tool), X-style weighted length, and platform-side
//! scheduling. Registered only with `POSTA_ENABLE_MOCK=1`; it talks to the
//! server at `POSTA_MOCK_OAUTH_URL` (tests start one with wiremock).
//!
//! It is also the worked example for `docs/PROVIDER-GUIDE.md`.
//!
//! The fictional API (all JSON, bearer token from the token endpoint):
//!
//! | Request | Answer |
//! |---|---|
//! | `POST /oauth/token` (form) | `{access_token, refresh_token, expires_in}` |
//! | `GET /me` | `{id, name, username}` |
//! | `GET /accounts` | `{data: [{id, name, username}]}` |
//! | `POST /accounts/{id}/posts` `{text, media_urls, settings, scheduled_at?, reply_to?}` | `{id, status: published\|scheduled\|processing, url?, check_after?}` |
//! | `GET /posts/{id}` | `{status: processing\|ready\|published\|failed, url?, error?, check_after?}` |
//!
//! `check_after` (seconds) is when to check again; it is kept in the pending
//! data and returned by `pending_check_after`.
//! | `POST /posts/{id}/publish` | `{status: published, url}` |
//! | `GET /accounts/{id}/boards` | `{data: [{id, name}]}` |

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::http::{Effect, HttpClient, no_classifier};
use super::{
    AccountDetails, Connected, GRANTED_SCOPES, OutgoingPost, PendingCheck, Provider,
    ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, ReplyTo, Secrets,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    AccountOption, FieldKind, FieldSpec, PlatformScheduling, ProviderInfo, ScopeOption,
    SettingField, SettingKind, ToolSpec,
};

pub const ID: &str = "mock-oauth";
/// The sign-in choice that adds [`STATS_SCOPE`].
pub const ANALYTICS_OPTION: &str = "analytics";
/// The optional permission (`analytics`).
pub const STATS_SCOPE: &str = "stats.read";
/// X-style weighted length limit.
pub const MAX_WEIGHTED: i64 = 280;

pub struct MockOAuth {
    http: HttpClient,
    base: String,
    redirect: RedirectStyle,
    pkce: Pkce,
    max_concurrent: usize,
}

/// Registered only with `POSTA_ENABLE_MOCK=1`.
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    if !env.mock_enabled {
        return None;
    }
    let base =
        std::env::var("POSTA_MOCK_OAUTH_URL").unwrap_or_else(|_| "http://127.0.0.1:9".into());
    Some(Arc::new(MockOAuth::new(env.http.clone(), &base)))
}

impl MockOAuth {
    /// Loopback on any port, PKCE S256.
    pub fn new(http: HttpClient, base: &str) -> Self {
        Self {
            http,
            base: base.trim_end_matches('/').into(),
            redirect: RedirectStyle::LoopbackAny {
                host: "127.0.0.1".into(),
                path: "/callback".into(),
            },
            pkce: Pkce::S256,
            max_concurrent: 1,
        }
    }

    pub fn with_max_concurrent(mut self, n: usize) -> Self {
        self.max_concurrent = n;
        self
    }

    pub fn with_redirect(mut self, r: RedirectStyle) -> Self {
        self.redirect = r;
        self
    }

    pub fn with_pkce(mut self, p: Pkce) -> Self {
        self.pkce = p;
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut s = OAuthSpec::new(
            &format!("{}/oauth/authorize", self.base),
            &format!("{}/oauth/token", self.base),
            &["posts.write", "offline"],
            self.pkce,
            self.redirect.clone(),
        );
        s.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Add stats.read to your mock app first.".into(),
            scopes: vec![STATS_SCOPE.into()],
            app: "Mock app".into(),
            steps: vec![
                "Open your mock app.".into(),
                "Find stats.read and add it.".into(),
            ],
            guide_anchor: String::new(),
        });
        s
    }

    async fn get(&self, token: &str, path: &str) -> Result<Value, ProviderError> {
        let url = format!("{}{path}", self.base);
        self.http
            .send_json(Effect::Safe, no_classifier, |c| c.get(&url).bearer_auth(token))
            .await
    }

    async fn accounts(&self, token: &str) -> Result<Vec<AccountOption>, ProviderError> {
        let v = self.get(token, "/accounts").await?;
        Ok(v["data"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|a| AccountOption {
                id: a["id"].as_str().unwrap_or_default().into(),
                name: a["name"].as_str().unwrap_or_default().into(),
                username: a["username"].as_str().map(String::from),
                avatar_url: None,
            })
            .collect())
    }

    async fn create(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: Option<&ReplyTo>,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let account = account_id(secrets)?;
        // Media goes to the user's bucket first; the platform fetches it.
        let mut media_urls = Vec::new();
        for m in &post.media {
            media_urls.push(ctx.public_url(m).await?);
        }
        let mut body = json!({
            "text": post.content,
            "media_urls": media_urls,
            "settings": post.settings,
            "idempotency_key": post.post_id,
        });
        if let Some(at) = ctx.scheduled_for() {
            body["scheduled_at"] = json!(at.timestamp());
        }
        if let Some(r) = reply_to {
            body["reply_to"] = json!(r.parent.id);
        }
        let url = format!("{}/accounts/{account}/posts", self.base);
        let v: Value = self
            .http
            .send_json(Effect::Publish, no_classifier, |c| {
                c.post(&url).bearer_auth(&token).json(&body)
            })
            .await?;
        let id = v["id"].as_str().ok_or_else(|| {
            ProviderError::Unknown("the platform accepted the post but returned no id".into())
        })?;
        match v["status"].as_str() {
            Some("processing") => Ok(PublishResult::Pending(with_check_after(
                json!({ "id": id }),
                &v,
            ))),
            _ => Ok(PublishResult::Done(Release {
                id: id.into(),
                url: v["url"].as_str().unwrap_or_default().into(),
                meta: Value::Null,
            })),
        }
    }

    fn status(&self, v: &Value, pending: &Value) -> Result<PendingCheck, ProviderError> {
        match v["status"].as_str() {
            Some("published") => Ok(PendingCheck::Completed(Release {
                id: pending["id"].as_str().unwrap_or_default().into(),
                url: v["url"].as_str().unwrap_or_default().into(),
                meta: Value::Null,
            })),
            Some("ready") => Ok(PendingCheck::Ready(pending.clone())),
            // The status service is down: a failed check, not a failed post.
            Some("unavailable") => Err(ProviderError::Retryable(
                "the platform's status service is unavailable".into(),
            )),
            Some("failed") => Err(ProviderError::BadBody(
                v["error"]
                    .as_str()
                    .unwrap_or("the platform could not process the post")
                    .into(),
            )),
            _ => Ok(PendingCheck::Pending(with_check_after(pending.clone(), v))),
        }
    }
}

/// Keeps the platform's `check_after` (or drops an old one).
fn with_check_after(mut pending: Value, answer: &Value) -> Value {
    if let Some(o) = pending.as_object_mut() {
        match answer["check_after"].as_u64() {
            Some(s) => o.insert("checkAfter".into(), json!(s)),
            None => o.remove("checkAfter"),
        };
    }
    pending
}

fn account_id(s: &Secrets) -> Result<String, ProviderError> {
    s.get("accountId")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| ProviderError::Disconnected("the stored sign-in has no account".into()))
}

#[async_trait]
impl Provider for MockOAuth {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "Mock OAuth (testing)".into(),
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, None),
                FieldSpec::new(
                    "client_secret",
                    "Client secret",
                    FieldKind::Password,
                    Some("Optional"),
                )
                .optional(),
            ],
            max_length: MAX_WEIGHTED as usize,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    fn needs_media_host(&self) -> bool {
        true
    }

    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        Some(PlatformScheduling {
            min_lead_minutes: 10,
            max_lead_minutes: 30 * 24 * 60,
        })
    }

    /// Text threads, with the sign-in leased to the relay (its refresh
    /// tokens rotate, as X's do). For the relay's tests.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::*;
        if input.posts.iter().any(|p| !p.media.is_empty()) {
            return Err(crate::messages::Msg::RelayMediaNotYet {
                platform: "Mock OAuth".into(),
            }
            .into());
        }
        let app = crate::oauth::AppCredentials::from_secrets(input.secrets)
            .ok_or_else(|| String::from("the stored sign-in has no app credentials"))?;
        let account = account_id(input.secrets).map_err(|e| e.to_string())?;
        let spec = self.spec();
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("clientId".into(), app.client_id().to_string());
        let refresh = Request::new("POST", spec.token_url.clone()).form(vec![
            ("grant_type".into(), "refresh_token".into()),
            ("refresh_token".into(), "{{auth.refreshToken}}".into()),
            (spec.client_id_param.clone(), "{{secret.clientId}}".into()),
        ]);
        let segments = input
            .posts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut body = json!({
                    "text": p.content,
                    "media_urls": [],
                    "settings": p.settings,
                    "idempotency_key": "{{postId}}",
                });
                if i > 0 {
                    body["reply_to"] = json!(seg_var(i - 1, "id"));
                }
                Segment {
                    post_id: p.post_id.clone(),
                    delay_minutes: if i == 0 { 0 } else { p.delay_minutes },
                    steps: vec![
                        Step::new(
                            "post",
                            StepEffect::Publish,
                            Request::new("POST", format!("{}/accounts/{account}/posts", self.base))
                                .bearer()
                                .json(body),
                        )
                        .extract("id", "/id")
                        .extract("url", "/url"),
                    ],
                    release: ReleaseTemplate {
                        id: "{{v.id}}".into(),
                        url: "{{v.url}}".into(),
                        meta: Value::Null,
                        url_fallback: None,
                    },
                }
            })
            .collect();
        Ok(RelayParts {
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

    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new("visibility", "Visibility", SettingKind::Select)
                .required()
                .option("public", "Everyone")
                .option("private", "Only me"),
            SettingField::new("title", "Title", SettingKind::Text).max_length(50),
            SettingField::new("board", "Board", SettingKind::Select).options_tool("boards"),
        ]
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec::new("boards", "The account's boards, as {value, label}")]
    }

    /// Counted like X; the core checks `max_length`.
    fn length_rule(&self) -> String {
        "X weighted count: every link counts as 23, most emoji and CJK characters count as 2".into()
    }

    fn text_length(&self, text: &str) -> usize {
        crate::text::weighted_length(text).max(0) as usize
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err("the post is empty".into());
        }
        Ok(())
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let me = self.get(&tokens.access_token, "/me").await?;
        // The token answer's `scope`, when it has one: what was granted.
        let granted: Option<Vec<Value>> = tokens.scope.as_ref().map(|g| {
            g.split([',', ' '])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| json!(s))
                .collect()
        });
        let mut secrets = tokens.into_secrets(ctx.now());
        if let Some(g) = granted {
            secrets.insert(GRANTED_SCOPES.into(), Value::Array(g));
        }
        Ok(Connected {
            account: AccountDetails {
                external_id: me["id"].as_str().unwrap_or_default().into(),
                name: me["name"].as_str().unwrap_or_default().into(),
                username: me["username"].as_str().map(String::from),
                avatar_url: None,
            },
            secrets,
        })
    }

    fn needs_account_selection(&self) -> bool {
        true
    }

    async fn list_accounts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Vec<AccountOption>, ProviderError> {
        self.accounts(oauth::access_token(secrets)?).await
    }

    async fn select_account(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        account_id: &str,
    ) -> Result<Connected, ProviderError> {
        let a = self
            .accounts(oauth::access_token(secrets)?)
            .await?
            .into_iter()
            .find(|a| a.id == account_id)
            .ok_or_else(|| ProviderError::BadBody("that account is no longer available".into()))?;
        let mut s = secrets.clone();
        s.insert("accountId".into(), json!(a.id));
        Ok(Connected {
            account: AccountDetails {
                external_id: a.id,
                name: a.name,
                username: a.username,
                avatar_url: a.avatar_url,
            },
            secrets: s,
        })
    }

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

    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let id = pending["id"].as_str().unwrap_or_default();
        let v = self
            .get(oauth::access_token(secrets)?, &format!("/posts/{id}"))
            .await?;
        self.status(&v, pending)
    }

    fn pending_check_after(&self, pending: &Value) -> Option<std::time::Duration> {
        pending["checkAfter"]
            .as_u64()
            .map(std::time::Duration::from_secs)
    }

    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let id = pending["id"].as_str().unwrap_or_default();
        let url = format!("{}/posts/{id}/publish", self.base);
        let v: Value = self
            .http
            .send_json(Effect::Publish, no_classifier, |c| c.post(&url).bearer_auth(&token))
            .await?;
        self.status(&v, pending)
    }

    async fn run_tool(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        name: &str,
        _args: &Value,
    ) -> Result<Value, ProviderError> {
        match name {
            "boards" => {
                let account = account_id(secrets)?;
                let v = self
                    .get(
                        oauth::access_token(secrets)?,
                        &format!("/accounts/{account}/boards"),
                    )
                    .await?;
                Ok(Value::Array(
                    v["data"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|b| json!({ "value": b["id"], "label": b["name"] }))
                        .collect(),
                ))
            }
            other => Err(ProviderError::BadBody(format!("unknown tool `{other}`"))),
        }
    }
}
