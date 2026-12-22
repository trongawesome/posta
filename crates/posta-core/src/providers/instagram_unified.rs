//! `instagram-unified`: Instagram professional accounts through Meta's
//! "Instagram API with Unified login" ("API setup with Unified login" in the
//! dashboard), Meta's recommended setup for new apps. No Facebook Page is
//! needed: the person signs in with Instagram or Facebook on Meta's business
//! login, and the app sees the Instagram accounts assigned to it. Shown to
//! people as "Instagram", method "Through Instagram (Unified login)";
//! `instagram-facebook` and `instagram` are the other methods.
//!
//! Not in Postiz. From Meta's pages (read 2026-12-11):
//! <https://developers.facebook.com/documentation/instagram-platform/instagram-api-with-unified-login>
//! and its `get-started`, `authentication` and `permissions` pages.
//!
//! | Step | Request |
//! |---|---|
//! | Sign-in page | `GET https://www.facebook.com/v27.0/dialog/oauth?client_id&config_id&redirect_uri&response_type=code&state` (no `scope`: the configuration holds the permissions) |
//! | Code exchange | `GET /v27.0/oauth/access_token?client_id&client_secret&redirect_uri&code` with the Meta App ID and secret: a business integration system user token |
//! | Accounts | `GET /v27.0/me/assigned_instagram_accounts?fields=id,username` (`/me` is the system user, not the account) |
//! | Account chosen | `GET /v27.0/{ig-user-id}?fields=username,name,profile_picture_url` |
//! | Publishing, comments, statistics | as `instagram-facebook` (shared `IgGraph`), on graph.facebook.com with this token in the query |
//!
//! The token belongs to the person's business portfolio. Its lifetime is
//! set in the configuration; Meta renews it only through the business token
//! management API, which needs `business_management`, so when it ends (or
//! the app is removed from the portfolio) the channel asks for a reconnect.
//!
//! Not yet tested live: written from Meta's documentation.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::facebook::{self, Hosts};
use super::http::{Classified, HttpClient};
use super::insights;
use super::instagram::{self, IgGraph, TokenIn, USER_ID, USERNAME};
use super::{
    AccountDetails, Connected, Editor, OutgoingPost, PendingCheck, Provider, ProviderContext,
    ProviderEnv, ProviderError, PublishResult, Release, RemotePost, ReplyTo, Secrets,
    ValidationContext, VideoLimits,
};
use crate::analytics::{AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use crate::oauth::{self, AppCredentials, AuthorizeRequest, OAuthSpec, TokenSet};
use crate::types::{
    AccountOption, ConnectionMethod, FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo,
    ProviderInfo, SettingField,
};

pub const ID: &str = "instagram-unified";
pub use facebook::GRAPH_VERSION;

/// The app field holding the configuration's id (Facebook Login for
/// Business), sent as `config_id`.
pub const CONFIG_ID: &str = "config_id";
/// Needed to post. Unified login uses the Facebook-family names
/// (`instagram_basic`, not `instagram_business_basic`).
pub const REQUIRED_SCOPES: &[&str] = &["instagram_basic", "instagram_content_publish"];
/// First comments and comment replies.
pub const COMMENT_SCOPE: &str = "instagram_manage_comments";
/// Statistics.
pub const INSIGHTS_SCOPE: &str = "instagram_manage_insights";
/// Channel secret: the permissions granted, when Meta says (not a credential).
const PERMISSIONS: &str = "permissions";

pub struct InstagramUnified {
    http: HttpClient,
    hosts: Hosts,
    bounce_url: String,
}

/// Always registered, like the other Instagram methods.
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(InstagramUnified::new(
        env.http.clone(),
        Hosts::default(),
        "",
    )))
}

impl InstagramUnified {
    /// `bounce_url` is the HTTPS page Meta redirects to; empty means Posta's
    /// sign-in page as configured in the core.
    pub fn new(http: HttpClient, hosts: Hosts, bounce_url: &str) -> Self {
        let trim = |s: &str| s.trim_end_matches('/').to_string();
        Self {
            http,
            hosts: Hosts {
                www: trim(&hosts.www),
                graph: trim(&hosts.graph),
                graph_video: trim(&hosts.graph_video),
            },
            bounce_url: bounce_url.into(),
        }
    }

    fn graph(&self, path: &str) -> String {
        format!("{}/{GRAPH_VERSION}/{path}", self.hosts.graph)
    }

    async fn get(&self, path: &str, token: &str, query: &[(&str, &str)]) -> Result<Value, ProviderError> {
        let mut q: Vec<(&str, &str)> = query.to_vec();
        q.push(("access_token", token));
        facebook::graph_get(&self.http, classify, &self.graph(path), &q).await
    }

    fn ig_user(secrets: &Secrets) -> String {
        secrets
            .get(USER_ID)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    fn insights<'a>(&'a self, secrets: &Secrets) -> Result<insights::IgInsights<'a>, ProviderError> {
        Ok(insights::IgInsights {
            http: &self.http,
            base: format!("{}/{GRAPH_VERSION}", self.hosts.graph),
            token: oauth::access_token(secrets)?.to_string(),
            token_in: TokenIn::Query,
            classify,
            ig_user: Self::ig_user(secrets),
        })
    }

    /// One token creates, publishes, comments and reads.
    fn publisher<'a>(&'a self, secrets: &Secrets) -> Result<IgGraph<'a>, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        Ok(IgGraph {
            http: &self.http,
            base: format!("{}/{GRAPH_VERSION}", self.hosts.graph),
            token_in: TokenIn::Query,
            classify,
            publish_token: token.clone(),
            read_token: token,
            ig_user: Self::ig_user(secrets),
            profile: instagram::profile_url(secrets),
        })
    }

    /// The Instagram accounts assigned to the app in the person's business
    /// portfolio.
    async fn assigned(&self, token: &str) -> Result<Vec<Value>, ProviderError> {
        let v = self
            .get(
                "me/assigned_instagram_accounts",
                token,
                &[("fields", "id,username"), ("limit", "100")],
            )
            .await?;
        Ok(v["data"].as_array().cloned().unwrap_or_default())
    }
}

/// The Instagram rules ([`instagram::classify`]), with two texts for this
/// route: an ended business sign-in asks for a reconnect, and `(#200)`
/// names the business portfolio rather than a Facebook Page.
pub fn classify(body: &str, status: u16) -> Option<Classified> {
    if body.contains("Error validating access token") {
        return Some(Classified::Disconnect(
            "The business sign-in behind this Instagram channel has ended (it expired, or the app was removed from your business portfolio). Reconnect the channel".into(),
        ));
    }
    if body.contains("(#200)") {
        return Some(Classified::BadBody(
            "Instagram rejected the request due to missing permissions. Check that your Meta app's configuration includes this permission and that the Instagram account is in the business portfolio you approved, then reconnect the channel".into(),
        ));
    }
    instagram::classify(body, status)
}

fn granted(secrets: &Secrets) -> Option<Vec<String>> {
    secrets.get(PERMISSIONS).and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect()
    })
}

#[async_trait]
impl Provider for InstagramUnified {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "Instagram".into(),
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, Some("App ID")),
                FieldSpec::new(
                    "client_secret",
                    "Client secret",
                    FieldKind::Password,
                    Some("App secret"),
                ),
                FieldSpec::new(
                    CONFIG_ID,
                    "Configuration ID",
                    FieldKind::Text,
                    Some("The configuration's ID, from API setup with Unified login"),
                ),
            ],
            max_length: instagram::MAX_CAPTION as usize,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn connection_method(&self) -> Option<ConnectionMethod> {
        Some(ConnectionMethod {
            group: instagram::ID.into(),
            label: "Through Instagram (Unified login)".into(),
            description: "No Facebook Page needed. Meta's recommended setup for new apps: the Instagram use case shows \"API setup with Unified login\". Uses your Meta App ID and App secret, and a configuration ID. The app must belong to a business portfolio.".into(),
            rank: 3,
        })
    }

    fn shares_app_with(&self) -> Option<&'static str> {
        Some(facebook::ID)
    }

    /// Facebook Login for Business: the configuration (not `scope`) says
    /// what is asked for, so the spec carries no scopes and no sign-in
    /// choices.
    fn oauth(&self) -> Option<OAuthSpec> {
        let mut spec = facebook::login_spec(&self.hosts, &self.bounce_url, &[]);
        // `auth_type=rerequest` belongs to plain Facebook Login.
        spec.extra_auth_params.retain(|(k, _)| k != "auth_type");
        Some(spec)
    }

    fn app_auth_params(&self, app: &AppCredentials) -> Vec<(String, String)> {
        app.get(CONFIG_ID)
            .map(|c| vec![(CONFIG_ID.to_string(), c.to_string())])
            .unwrap_or_default()
    }

    /// The standard query without `scope`.
    fn authorize_url(&self, spec: &OAuthSpec, req: &AuthorizeRequest) -> String {
        let mut url = reqwest::Url::parse(&spec.auth_url).expect("a valid sign-in address");
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("response_type", "code");
            q.append_pair(&spec.client_id_param, &req.client_id);
            q.append_pair("redirect_uri", &req.redirect_uri);
            q.append_pair("state", &req.state);
            for (k, v) in &spec.extra_auth_params {
                q.append_pair(k, v);
            }
        }
        url.to_string()
    }

    fn granted_scopes(&self, secrets: &Secrets) -> Option<Vec<String>> {
        granted(secrets)
    }

    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: instagram::ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: vec![INSIGHTS_SCOPE.into()],
            option: None,
        })
    }

    fn analytics_missing(&self, channel: &Secrets, needed: &[String]) -> Vec<String> {
        crate::analytics::lacking(channel, PERMISSIONS, needed)
    }

    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.insights(secrets)?.account(ctx.now(), days, offset).await
    }

    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.insights(secrets)?.media(ctx.now(), &release.id).await
    }

    fn needs_media_host(&self) -> bool {
        true
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        instagram::settings()
    }

    fn video_limits(&self, _ctx: &ValidationContext, post: &OutgoingPost) -> VideoLimits {
        instagram::video_limits(post)
    }

    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        instagram::validate_post(post, is_reply)
    }

    fn validate_with(&self, ctx: &ValidationContext, post: &OutgoingPost) -> Result<(), String> {
        self.validate(post, ctx.is_reply)?;
        if ctx.is_reply
            && let Some(perms) = granted(&ctx.channel)
            && !perms.iter().any(|p| p == COMMENT_SCOPE)
        {
            return Err(crate::messages::Msg::InstagramCommentPermission {
                permission: COMMENT_SCOPE.into(),
            }
            .into());
        }
        Ok(())
    }

    /// The code for a business integration system user token, with the
    /// Meta App ID and secret. No long-lived exchange: the configuration
    /// sets how long it lasts.
    async fn exchange_code(
        &self,
        _ctx: &ProviderContext,
        spec: &OAuthSpec,
        app: &AppCredentials,
        code: &str,
        _code_verifier: Option<&str>,
        redirect_uri: &str,
    ) -> Result<TokenSet, ProviderError> {
        let secret = app.client_secret().ok_or_else(|| {
            ProviderError::BadBody("Enter the App secret of your Meta app".into())
        })?;
        let v = facebook::graph_get(
            &self.http,
            classify,
            &spec.token_url,
            &[
                ("client_id", app.client_id()),
                ("redirect_uri", redirect_uri),
                ("client_secret", secret),
                ("code", code),
            ],
        )
        .await?;
        let mut t = TokenSet::from_json(v)?;
        t.refresh_token = None;
        Ok(t)
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let token = tokens.access_token.clone();
        // The granted list when Meta gives one for this token; a system user
        // token may not answer `/me/permissions`, and then publishing itself
        // tells what is missing.
        let perms = facebook::granted_permissions(&self.http, &self.hosts, &token)
            .await
            .ok()
            .filter(|p| !p.is_empty());
        if let Some(p) = &perms {
            let missing: Vec<&str> = REQUIRED_SCOPES
                .iter()
                .copied()
                .filter(|s| !p.iter().any(|g| g == s))
                .collect();
            if !missing.is_empty() {
                return Err(ProviderError::BadBody(format!(
                    "The sign-in didn't grant {}. Add it to your configuration in API setup with Unified login (Edit permissions), then connect again",
                    missing.join(", ")
                )));
            }
        }
        let accounts = self.assigned(&token).await?;
        if accounts.is_empty() {
            return Err(ProviderError::BadBody(
                "Meta shared no Instagram account with Posta. Connect again and pick your Instagram professional account on Meta's screen. It must be a Business or Creator account in the business portfolio you approve".into(),
            ));
        }
        let mut secrets = tokens.into_secrets(ctx.now());
        if let Some(p) = perms {
            secrets.insert(PERMISSIONS.into(), json!(p));
        }
        // A placeholder account until one is chosen (`select_account`).
        let first = &accounts[0];
        Ok(Connected {
            account: AccountDetails {
                external_id: first["id"].as_str().unwrap_or_default().into(),
                name: first["username"].as_str().unwrap_or_default().into(),
                username: first["username"].as_str().map(String::from),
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
        let token = oauth::access_token(secrets)?;
        let mut out = Vec::new();
        for a in self.assigned(token).await? {
            let Some(id) = a["id"].as_str() else { continue };
            let v = self
                .get(id, token, &[("fields", "username,name,profile_picture_url")])
                .await
                .unwrap_or(Value::Null);
            let username = v["username"]
                .as_str()
                .or_else(|| a["username"].as_str())
                .unwrap_or_default();
            out.push(AccountOption {
                id: id.into(),
                name: v["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .unwrap_or(username)
                    .into(),
                username: Some(username.to_string()).filter(|u| !u.is_empty()),
                avatar_url: v["profile_picture_url"].as_str().map(String::from),
            });
        }
        if out.is_empty() {
            return Err(ProviderError::BadBody(
                "Meta shared no Instagram account with Posta. Connect again and pick your Instagram professional account on Meta's screen".into(),
            ));
        }
        Ok(out)
    }

    async fn select_account(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        account_id: &str,
    ) -> Result<Connected, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        if !self
            .assigned(&token)
            .await?
            .iter()
            .any(|a| a["id"].as_str() == Some(account_id))
        {
            return Err(ProviderError::BadBody(
                "that Instagram account isn't shared with Posta any more. Connect again".into(),
            ));
        }
        let ig = self
            .get(account_id, &token, &[("fields", "username,name,profile_picture_url")])
            .await?;
        let username = ig["username"].as_str().unwrap_or_default().to_string();
        let mut s = secrets.clone();
        s.insert(USER_ID.into(), json!(account_id));
        s.insert(USERNAME.into(), json!(username));
        Ok(Connected {
            account: AccountDetails {
                external_id: account_id.into(),
                name: ig["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .unwrap_or(&username)
                    .to_string(),
                username: Some(username.clone()).filter(|u| !u.is_empty()),
                avatar_url: ig["profile_picture_url"].as_str().map(String::from),
            },
            secrets: s,
        })
    }

    /// Renewing needs Meta's business token management API (with
    /// `business_management`); until Posta does that, an ended sign-in is a
    /// reconnect.
    async fn refresh_with(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        Err(ProviderError::Disconnected(
            "This Instagram channel's business sign-in has ended. Reconnect the channel".into(),
        ))
    }

    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        if let Err(m) = self.validate(post, false) {
            return Err(ProviderError::BadBody(m));
        }
        self.publisher(secrets)?.create_containers(ctx, post).await
    }

    async fn comment_with(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        self.publisher(secrets)?.comment(post, reply_to).await
    }

    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        self.publisher(secrets)?.check_status(pending).await
    }

    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        self.publisher(secrets)?.finalize(pending).await
    }

    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            ..Default::default()
        }
    }

    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        self.publisher(secrets)?.recent_media(limit).await
    }

    fn comment_replies(&self) -> Option<crate::comment_replies::CommentReplyCaps> {
        Some(crate::comment_replies::CommentReplyCaps {
            permission: COMMENT_SCOPE.into(),
            option: String::new(),
        })
    }

    async fn recent_comments(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        window: &crate::comment_replies::CommentWindow,
    ) -> Result<Vec<crate::comment_replies::RemoteMedia>, crate::comment_replies::CommentError>
    {
        let own = secrets
            .get(USERNAME)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.publisher(secrets)
            .map_err(crate::comment_replies::CommentError::from)?
            .media_comments(window, &own)
            .await
    }

    async fn reply_to_comment(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        comment_id: &str,
        text: &str,
    ) -> Result<String, crate::comment_replies::CommentError> {
        self.publisher(secrets)
            .map_err(crate::comment_replies::CommentError::from)?
            .reply(comment_id, text)
            .await
    }

    fn relay_watch(
        &self,
        secrets: &Secrets,
    ) -> Option<Result<super::RelayWatch, String>> {
        let token = match oauth::access_token(secrets) {
            Ok(t) => t.to_string(),
            Err(e) => return Some(Err(e.to_string())),
        };
        Some(instagram::relay_watch(
            &format!("{}/{GRAPH_VERSION}", self.hosts.graph),
            TokenIn::Query,
            secrets,
            &token,
        ))
    }

    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        let relay = instagram::IgRelay {
            base: format!("{}/{GRAPH_VERSION}", self.hosts.graph),
            token_in: TokenIn::Query,
            read_secret: None,
        };
        relay.plan(
            input,
            &Self::ig_user(input.secrets),
            &instagram::profile_url(input.secrets),
        )
    }

    fn live_edit(&self) -> LiveEditInfo {
        instagram::no_live_edit()
    }
}
