//! `instagram-facebook`: Instagram professional accounts through Facebook
//! Login ("API setup with Facebook login" in Meta's dashboard), for Meta apps
//! whose Instagram use case does not offer Instagram Login. Shown to people
//! as "Instagram", method "Through Facebook"; `instagram` is the other
//! method.
//!
//! Ported from Postiz `instagram.provider.ts` (the `instagram` provider, not
//! `instagram-standalone`), under
//! `reference/postiz-app/libraries/nestjs-libraries/src/integrations/social/`.
//! Line numbers below are from that file.
//!
//! Sign-in is Facebook Login with the person's main Meta App ID and secret,
//! the same as `facebook` (shared code in `facebook.rs`): the code for a
//! short-lived user token, that for a long-lived one, a permission check,
//! then a choice among the Instagram accounts linked to the person's Pages.
//! The channel keeps the Page token (publishing) and the user token (status
//! checks and permalinks), as Postiz does with `pageToken___userToken`.
//! Publishing is the same container flow as `instagram` (shared code in
//! `instagram.rs`, `IgGraph`), on graph.facebook.com with the token in the
//! query.
//!
//! | Step | Request | Postiz |
//! |---|---|---|
//! | Sign-in page | `GET https://www.facebook.com/v27.0/dialog/oauth?...&scope=a,b&auth_type=rerequest` | 497-514 |
//! | Code exchange | `GET /v27.0/oauth/access_token?client_id&redirect_uri&client_secret&code` | 521-533 |
//! | Long-lived token | `GET /v27.0/oauth/access_token?grant_type=fb_exchange_token&...` | 535-543 |
//! | Permissions | `GET /v27.0/me/permissions` | 545-554 |
//! | Person | `GET /v27.0/me?fields=id,name,picture` | 556-560 |
//! | Pages | `GET /v27.0/me/accounts?fields=id,instagram_business_account,username,name,access_token,picture.type(large)&limit=100` | 597-599 |
//! | Account in the list | `GET /v27.0/{ig-user-id}?fields=name,profile_picture_url` | 642-646 |
//! | Page token | `GET /v27.0/{page-id}?fields=access_token,name,picture.type(large)` | 666-676 |
//! | Account chosen | `GET /v27.0/{ig-user-id}?fields=username,name,profile_picture_url` | 678-682 |
//! | Container | `POST /v27.0/{ig-user-id}/media` | 900-907 |
//! | Container status | `GET /v27.0/{container-id}?fields=status_code,status` | 706-714 |
//! | Carousel parent | `POST /v27.0/{ig-user-id}/media` `{media_type: CAROUSEL, children, caption}` | 1073-1092 |
//! | Publish | `POST /v27.0/{ig-user-id}/media_publish` `{creation_id}` | 1107-1114 |
//! | Permalink | `GET /v27.0/{media-id}?fields=permalink` | 787-792 |
//! | Latest media | `GET /v27.0/{ig-user-id}/media?fields=id,permalink&limit=1` | 753-763 (Postiz asks `fields=id`) |
//! | First comment | `POST /v27.0/{media-id}/comments` `{message}` | 1222-1231 |
//!
//! Differences from Postiz, on purpose:
//! - Scopes: only what posting needs (see [`SCOPES`]);
//!   `instagram_manage_comments` (first comments) only with the sign-in
//!   choice [`COMMENTS_OPTION`]. Postiz always asks it, and also
//!   `business_management` and `instagram_manage_insights`.
//! - Pages: `/me/accounts`, and when that is empty the Pages the token's
//!   `debug_token` names (see `facebook::pages`). Postiz instead walks
//!   `/me/businesses` and each business's `owned_pages` and `client_pages`
//!   (603-633), which needs `business_management`; live, `/me/businesses`
//!   answered "(#100) Missing Permission" without it.
//! - Parameters go as a JSON body with `access_token` in the query (as
//!   facebook.rs does, live-tested for Page posts on 2026-12-10); Postiz puts
//!   them all in the query string.
//! - Graph API v27.0 (Postiz pins v25.0).
//!
//! Live-tested 2026-12-10: sign-in (with the empty `/me/accounts` case
//! above) and an image post, from a Meta app in development mode. Video,
//! carousels and first comments are not yet tested live.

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
use crate::oauth::{self, AppCredentials, OAuthSpec, TokenSet};
use crate::types::{
    AccountOption, ConnectionMethod, FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo,
    ProviderInfo, ScopeOption, SettingField,
};

pub const ID: &str = "instagram-facebook";
pub use facebook::GRAPH_VERSION;

/// Needed to post; checked after sign-in. Meta's content-publishing page
/// (Instagram API with Facebook Login, checked 2026-12-10) lists
/// `instagram_basic`, `instagram_content_publish` and
/// `pages_read_engagement`; `pages_show_list` lists the Pages
/// (`/me/accounts`). All four are in Postiz's `scopes` (55-63).
pub const REQUIRED_SCOPES: &[&str] = &[
    "instagram_basic",
    "pages_show_list",
    "pages_read_engagement",
    "instagram_content_publish",
];
/// First comments (`POST /{media-id}/comments`) need it. Asked for only
/// with the [`COMMENTS_OPTION`] sign-in choice: Meta refuses the whole
/// sign-in ("Invalid Scopes") when a requested permission is not added to
/// the app's use case. A channel without it can still post.
pub const COMMENT_SCOPE: &str = "instagram_manage_comments";
/// The sign-in choice that adds [`COMMENT_SCOPE`] (the same key and words as
/// `facebook` and `instagram`).
pub const COMMENTS_OPTION: &str = "comments";
/// The sign-in choice that adds [`INSIGHTS_SCOPE`] (statistics), the same key
/// as `facebook` and `instagram`.
pub const ANALYTICS_OPTION: &str = "analytics";
/// Account and media insights through Facebook Login. Postiz always asks for
/// it (instagram.provider.ts:55-63); here only with the `analytics` choice.
pub const INSIGHTS_SCOPE: &str = "instagram_manage_insights";
/// What every sign-in asks for, in Postiz's order: [`REQUIRED_SCOPES`].
/// Meta refuses the whole sign-in ("Invalid Scopes: <name>") unless every
/// one of these is added to the app, so the list is kept short. Live
/// (2026-12-10) these, with `instagram_manage_comments`, were enough;
/// `pages_read_user_content` was neither offered on the Instagram use case
/// nor needed.
pub const SCOPES: &[&str] = REQUIRED_SCOPES;
/// Channel secret: the permissions granted at sign-in (not a credential, so
/// checks can read it). This provider's own key, kept for channels already
/// connected with it; `GRANTED_SCOPES` is not used here.
const PERMISSIONS: &str = "permissions";
const USER_ACCESS_TOKEN: &str = "userAccessToken";
const PAGE_ID: &str = "pageId";

pub struct InstagramFacebook {
    http: HttpClient,
    hosts: Hosts,
    bounce_url: String,
}

/// Always registered, like `facebook` and `instagram`.
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(InstagramFacebook::new(
        env.http.clone(),
        Hosts::default(),
        "",
    )))
}

impl InstagramFacebook {
    /// `bounce_url` is the HTTPS page Facebook redirects to; empty means
    /// Posta's sign-in page as configured in the core. `hosts.graph_video`
    /// is not used.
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

    async fn get(&self, path: &str, token: &str, fields: &str) -> Result<Value, ProviderError> {
        facebook::graph_get(
            &self.http,
            classify,
            &self.graph(path),
            &[("fields", fields), ("access_token", token)],
        )
        .await
    }

    /// The person's Pages with the Instagram account linked to each.
    async fn pages(&self, user_token: &str) -> Result<Vec<Value>, ProviderError> {
        facebook::pages(
            &self.http,
            &self.hosts,
            user_token,
            "id,instagram_business_account,username,name,access_token,picture.type(large)",
        )
        .await
    }

    /// The insights calls for one channel: graph.facebook.com with the Page
    /// token in the query, as Postiz (`accessToken`).
    fn insights<'a>(&'a self, secrets: &Secrets) -> Result<insights::IgInsights<'a>, ProviderError> {
        Ok(insights::IgInsights {
            http: &self.http,
            base: format!("{}/{GRAPH_VERSION}", self.hosts.graph),
            token: oauth::access_token(secrets)?.to_string(),
            token_in: TokenIn::Query,
            classify,
            ig_user: secrets
                .get(USER_ID)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    fn publisher<'a>(&'a self, secrets: &Secrets) -> Result<IgGraph<'a>, ProviderError> {
        let page_token = oauth::access_token(secrets)?.to_string();
        let user_token = secrets
            .get(USER_ACCESS_TOKEN)
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| page_token.clone());
        Ok(IgGraph {
            http: &self.http,
            base: format!("{}/{GRAPH_VERSION}", self.hosts.graph),
            token_in: TokenIn::Query,
            classify,
            // Postiz: `accessToken` (the Page token) creates, publishes and
            // comments; `checkToken = userToken || accessToken` reads.
            publish_token: page_token,
            read_token: user_token,
            ig_user: secrets
                .get(USER_ID)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            profile: instagram::profile_url(secrets),
        })
    }
}

/// Postiz's `handleErrors` for this provider is the one `instagram` ports
/// ([`instagram::classify`]); two texts differ for this route:
/// - "Error validating access token" (an expired, revoked or invalidated
///   Facebook sign-in) asks for a reconnect, as `facebook` does; these
///   sign-ins can't be renewed without the person.
/// - `(#200)` keeps Postiz's text, which names the Facebook Page (344-350).
pub fn classify(body: &str, status: u16) -> Option<Classified> {
    if body.contains("Error validating access token") {
        return Some(Classified::Disconnect(
            "The Facebook sign-in behind this Instagram channel is no longer valid. Reconnect the channel".into(),
        ));
    }
    if body.contains("(#200)") {
        return Some(Classified::BadBody(
            "Facebook rejected the post due to missing permissions. Make sure your Facebook account has full content access to the Page linked to this Instagram account, then reconnect the channel".into(),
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

fn ig_id(page: &Value) -> Option<&str> {
    page["instagram_business_account"]["id"].as_str()
}

#[async_trait]
impl Provider for InstagramFacebook {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "Instagram".into(),
            // The main Meta app keys, as for Facebook Pages.
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, Some("App ID")),
                FieldSpec::new(
                    "client_secret",
                    "Client secret",
                    FieldKind::Password,
                    Some("App secret"),
                ),
            ],
            max_length: instagram::MAX_CAPTION as usize,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn editor(&self) -> Editor {
        // Postiz `editor = 'normal'` (67).
        Editor::Normal
    }

    fn connection_method(&self) -> Option<ConnectionMethod> {
        Some(ConnectionMethod {
            group: instagram::ID.into(),
            label: "Through Facebook".into(),
            description: "Works with most Meta apps today: the Instagram use case shows \"API setup with Facebook login\". Uses your Meta App ID and App secret, the same as for Facebook Pages. The Instagram account must be linked to a Facebook Page you manage.".into(),
            rank: 1,
        })
    }

    fn shares_app_with(&self) -> Option<&'static str> {
        Some(facebook::ID)
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        let mut spec = facebook::login_spec(&self.hosts, &self.bounce_url, SCOPES);
        spec.optional_scopes.push(ScopeOption {
            key: COMMENTS_OPTION.into(),
            label: "Comments: post and reply".into(),
            hint: "Lets Posta post follow-up comments under your posts, such as a first comment or the replies in a thread, and answer comments automatically. Add instagram_manage_comments to your Meta app's Instagram use case first, or Facebook refuses the sign-in.".into(),
            scopes: vec![COMMENT_SCOPE.into()],
            app: "Meta app".into(),
            steps: facebook::meta_use_case_steps(facebook::INSTAGRAM_USE_CASE, &[COMMENT_SCOPE]),
            guide_anchor: "instagram-facebook.md#optional-comments".into(),
        });
        spec.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Posta reads the account's reach, views and interactions, and each post's statistics. Add instagram_manage_insights to your Meta app's Instagram use case first, or Facebook refuses the sign-in.".into(),
            scopes: vec![INSIGHTS_SCOPE.into()],
            app: "Meta app".into(),
            steps: facebook::meta_use_case_steps(facebook::INSTAGRAM_USE_CASE, &[INSIGHTS_SCOPE]),
            guide_anchor: "instagram-facebook.md#optional-statistics".into(),
        });
        Some(spec)
    }

    /// Kept under this provider's own key (`permissions`).
    fn granted_scopes(&self, secrets: &Secrets) -> Option<Vec<String>> {
        granted(secrets)
    }

    /// Postiz `analyticsDays` (instagram.provider.ts:1306-1308).
    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: instagram::ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: vec![INSIGHTS_SCOPE.into()],
            option: Some(ANALYTICS_OPTION.into()),
        })
    }

    /// This provider keeps the granted list under its own key.
    fn analytics_missing(&self, channel: &Secrets, needed: &[String]) -> Vec<String> {
        crate::analytics::lacking(channel, PERMISSIONS, needed)
    }

    /// Postiz `analytics` (instagram.provider.ts:1310-1459), with the Page
    /// token (`token.split('___')[0]`) on graph.facebook.com.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.insights(secrets)?.account(ctx.now(), days, offset).await
    }

    /// Postiz `postAnalytics` (instagram.provider.ts:1529-1735).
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

    /// `validate`, and a first comment on a channel whose sign-in did not
    /// grant `instagram_manage_comments` is refused before it is scheduled.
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

    async fn exchange_code(
        &self,
        _ctx: &ProviderContext,
        spec: &OAuthSpec,
        app: &AppCredentials,
        code: &str,
        _code_verifier: Option<&str>,
        redirect_uri: &str,
    ) -> Result<TokenSet, ProviderError> {
        let mut long =
            facebook::exchange_long_lived(&self.http, spec, app, code, redirect_uri).await?;
        // What this sign-in asked for (base plus chosen options), checked
        // against what was granted in `oauth_connect`.
        long.scope = Some(spec.scopes.join(","));
        Ok(long)
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let token = tokens.access_token.clone();
        // Postiz `checkScopes(this.scopes, permissions)` (551-554): what
        // this sign-in asked for must be granted, except the permissions of
        // sign-in choices: without them the channel is connected without
        // the choice (the core reports it, `ConnectOutcome.declined`).
        let granted = facebook::granted_permissions(&self.http, &self.hosts, &token).await?;
        let requested: Vec<String> = match &tokens.scope {
            Some(s) => s
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
            None => REQUIRED_SCOPES.iter().map(|s| s.to_string()).collect(),
        };
        let optional = self
            .oauth()
            .map(|s| facebook::optional_scope_names(&s))
            .unwrap_or_default();
        let missing: Vec<&str> = requested
            .iter()
            .map(String::as_str)
            .filter(|s| !granted.iter().any(|g| g == s) && !optional.iter().any(|o| o == s))
            .collect();
        if !missing.is_empty() {
            return Err(ProviderError::BadBody(format!(
                "Facebook did not grant {}. Check that it is added to your Meta app's Instagram use case, then connect again and approve every permission",
                missing.join(", ")
            )));
        }
        let me = facebook::graph_get(
            &self.http,
            classify,
            &self.graph("me"),
            &[("fields", "id,name,picture"), ("access_token", &token)],
        )
        .await?;
        let mut secrets = tokens.into_secrets(ctx.now());
        secrets.insert(USER_ACCESS_TOKEN.into(), json!(token));
        secrets.insert(PERMISSIONS.into(), json!(granted));
        Ok(Connected {
            account: AccountDetails {
                external_id: me["id"].as_str().unwrap_or_default().into(),
                name: me["name"].as_str().unwrap_or_default().into(),
                username: None,
                avatar_url: me["picture"]["data"]["url"].as_str().map(String::from),
            },
            secrets,
        })
    }

    fn needs_account_selection(&self) -> bool {
        true
    }

    /// Postiz `pages` (575-659): the Instagram accounts linked to the
    /// person's Pages. Pages without one are left out; with none at all, a
    /// sentence says why.
    async fn list_accounts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Vec<AccountOption>, ProviderError> {
        let user_token = oauth::access_token(secrets)?;
        let pages = self.pages(user_token).await?;
        if pages.is_empty() {
            return Err(ProviderError::BadBody(
                "Facebook shared no Pages with Posta. Your Instagram account must be linked to a Facebook Page you manage, and that Page must be shared with your app. On Facebook, open Settings & privacy > Settings > Business integrations, choose your app, View and edit, tick the Page and the Instagram account, then sign in again".into(),
            ));
        }
        let linked: Vec<&Value> = pages.iter().filter(|p| ig_id(p).is_some()).collect();
        if linked.is_empty() {
            let names: Vec<&str> = pages.iter().filter_map(|p| p["name"].as_str()).collect();
            return Err(ProviderError::BadBody(format!(
                "None of the Facebook Pages shared with Posta ({}) has an Instagram professional account linked to it. Link your Instagram account to one of them (in the Page's settings, or in Instagram under Accounts Center). If it is already linked, check what your app may see: on Facebook, open Settings & privacy > Settings > Business integrations, choose your app, View and edit, and tick the Page and the Instagram account. Then sign in again",
                names.join(", ")
            )));
        }
        let mut out = Vec::new();
        for p in linked {
            let id = ig_id(p).unwrap_or_default();
            let v = self.get(id, user_token, "name,profile_picture_url").await?;
            out.push(AccountOption {
                id: id.into(),
                name: v["name"]
                    .as_str()
                    .or_else(|| p["name"].as_str())
                    .unwrap_or_default()
                    .into(),
                username: None,
                avatar_url: v["profile_picture_url"].as_str().map(String::from),
            });
        }
        Ok(out)
    }

    /// Postiz `fetchPageInformation` (661-691): the Page's own token, then
    /// the Instagram account's details.
    async fn select_account(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        account_id: &str,
    ) -> Result<Connected, ProviderError> {
        let user_token = oauth::access_token(secrets)?.to_string();
        let pages = self.pages(&user_token).await?;
        let page = pages
            .iter()
            .find(|p| ig_id(p) == Some(account_id))
            .ok_or_else(|| {
                ProviderError::BadBody(
                    "that Instagram account is not linked to any of your Facebook Pages".into(),
                )
            })?;
        let page_id = page["id"].as_str().unwrap_or_default().to_string();
        let info = self
            .get(
                &page_id,
                &user_token,
                "access_token,name,picture.type(large)",
            )
            .await?;
        let Some(page_token) = info["access_token"].as_str() else {
            return Err(ProviderError::BadBody(
                "Your Facebook user has no permission to manage this page. Ask a page admin for full content access, then reconnect the channel".into(),
            ));
        };
        let ig = self
            .get(account_id, &user_token, "username,name,profile_picture_url")
            .await?;
        let username = ig["username"].as_str().unwrap_or_default().to_string();
        let mut s = secrets.clone();
        s.insert(oauth::ACCESS_TOKEN.into(), json!(page_token));
        s.insert(USER_ACCESS_TOKEN.into(), json!(user_token));
        s.insert(PAGE_ID.into(), json!(page_id));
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

    /// Postiz `refreshToken` (114-124) returns empty tokens: the sign-in
    /// (stored as 59 days) can't be renewed without the person.
    async fn refresh_with(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        Err(ProviderError::Disconnected(
            "Instagram channels connected through Facebook stay signed in for about 60 days and can't be renewed automatically. Reconnect the channel".into(),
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

    /// The account's latest posts (addition 0.18), with the basic
    /// permission every Instagram sign-in asks for. Instagram can't change
    /// a caption through its API, so `live_edit` keeps the refusal.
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

    /// Comment replies (Additions 0.23) on graph.facebook.com with the Page
    /// token (Meta's Comment Moderation page: "Facebook Page token"), with
    /// `instagram_manage_comments` (the `comments` choice). Proven live by
    /// the owner on 2026-12-11: the media list with nested comments and
    /// `POST /{ig-comment-id}/replies`.
    fn comment_replies(&self) -> Option<crate::comment_replies::CommentReplyCaps> {
        Some(crate::comment_replies::CommentReplyCaps {
            permission: COMMENT_SCOPE.into(),
            option: COMMENTS_OPTION.into(),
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

    /// The Page token answers comments (as [`Self::reply_to_comment`]); it
    /// can't be renewed, so the relay never renews anything here.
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
            read_secret: Some(USER_ACCESS_TOKEN),
        };
        let ig_user = input
            .secrets
            .get(USER_ID)
            .and_then(Value::as_str)
            .unwrap_or_default();
        relay.plan(input, ig_user, &instagram::profile_url(input.secrets))
    }

    fn live_edit(&self) -> LiveEditInfo {
        instagram::no_live_edit()
    }
}
