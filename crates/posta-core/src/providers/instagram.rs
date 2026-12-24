//! `instagram`: Instagram API with Instagram Login, for Instagram
//! professional (Business or Creator) accounts.
//!
//! Ported from Postiz `instagram.standalone.provider.ts` (sign-in, refresh)
//! and `instagram.provider.ts` (publishing, `handleErrors`), both under
//! `libraries/nestjs-libraries/src/integrations/social/`.
//!
//! Endpoints and parameters were checked against Meta's official pages on
//! 2026-12-10 (`instagram-platform/content-publishing` and
//! `instagram-api-with-instagram-login/business-login`). The examples there
//! use `graph.instagram.com/v27.0` and send the token as
//! `Authorization: Bearer` with a JSON body; Postiz uses `v25.0` and puts
//! everything, token included, in the query string.
//!
//! | Step | Request |
//! |---|---|
//! | Sign-in page | `GET https://www.instagram.com/oauth/authorize?...&scope=a,b&enable_fb_login=0` |
//! | Code exchange | `POST https://api.instagram.com/oauth/access_token` (multipart form) |
//! | Long-lived token | `GET https://graph.instagram.com/access_token?grant_type=ig_exchange_token` |
//! | Account | `GET /v27.0/me?fields=user_id,username,name,profile_picture_url` |
//! | Refresh | `GET https://graph.instagram.com/refresh_access_token?grant_type=ig_refresh_token` |
//! | Container | `POST /v27.0/{ig-user-id}/media` |
//! | Container status | `GET /v27.0/{container-id}?fields=status_code,status` |
//! | Publish | `POST /v27.0/{ig-user-id}/media_publish` `{creation_id}` |
//! | Permalink | `GET /v27.0/{media-id}?fields=permalink` |
//! | Latest media | `GET /v27.0/{ig-user-id}/media?fields=id,permalink&limit=1` |
//! | First comment | `POST /v27.0/{media-id}/comments` `{message}` |
//!
//! Publishing is asynchronous: `publish_with` creates the containers and
//! returns `Pending`; `check_status` polls them; `finalize` creates the
//! carousel parent (then polls again) or calls `media_publish`. A container
//! is invisible until it is published, so creating one again after a crash is
//! harmless; `media_publish` is only called after a check that saw the
//! container unpublished, and a container found `PUBLISHED` completes the
//! post instead of publishing it again.
//!
//! Always registered. Instagram does not accept `http://127.0.0.1` redirects
//! (docs/PLATFORM-RULES.md), so sign-in goes through Posta's HTTPS sign-in
//! page (`docs/bounce/`), which forwards to the loopback listener. When that
//! page is turned off, `ProviderInfo.oauth.signInPageMissing` says so and
//! `begin_connect` returns `Error::SignInPageMissing`.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use super::http::{Classified, Effect, HttpClient, platform_message};
use super::insights;
use crate::analytics::{AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use super::{
    AccountDetails, Connected, Editor, GRANTED_SCOPES, MediaFile, OutgoingPost, PendingCheck,
    Provider, ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, RemotePost,
    ReplyTo, Secrets, ValidationContext, VideoLimits, lacks_permission, parse_time,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    ConnectionMethod, FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo, ProviderInfo,
    ScopeOption, SettingField, SettingKind,
};

pub const ID: &str = "instagram";
/// Graph API version used in Meta's examples on 2026-12-10 (Postiz: v25.0).
pub const GRAPH_VERSION: &str = "v27.0";
/// Caption and comment limit (Postiz `maxLength`).
pub const MAX_CAPTION: i64 = 2200;
/// Carousel size. Meta's content-publishing page and Postiz both say 20.
pub const MAX_ITEMS: usize = 20;
/// Alt text limit (Postiz `checkValidity`).
pub const MAX_ALT: usize = 1000;
/// Permissions always requested and checked after sign-in; the same as
/// docs/guides/instagram.md step 7.
pub const SCOPES: [&str; 2] = [
    "instagram_business_basic",
    "instagram_business_content_publish",
];
/// The sign-in choice that adds [`COMMENT_PERMISSION`].
pub const COMMENTS_OPTION: &str = "comments";
/// Posts the first comment (`POST /{media-id}/comments`; the IG Media
/// comments reference lists it for Instagram Login). Asked for only with the
/// `comments` choice, like Facebook's comment permissions: a permission the
/// app lacks can stop the whole sign-in, and plain posting does not need it.
pub const COMMENT_PERMISSION: &str = "instagram_business_manage_comments";
/// The sign-in choice that adds [`INSIGHTS_PERMISSION`] (statistics).
pub const ANALYTICS_OPTION: &str = "analytics";
/// Account and media insights with Instagram Login. Postiz always asks for
/// it (instagram.standalone.provider.ts:44-49); here only with the
/// `analytics` choice.
pub const INSIGHTS_PERMISSION: &str = "instagram_business_manage_insights";
/// Postiz `analyticsDays` (instagram.standalone.provider.ts:317-319). No
/// previous period: `follower_count` covers only the last 30 days
/// (instagram.provider.ts:1318-1319).
pub const ANALYTICS_DAYS: &[u32] = &[7, 30];
/// The stored `expiresAt` is this long before the real expiry, so the core's
/// refresh-before-expiry (5 minutes) runs during the last week instead.
pub const REFRESH_AHEAD_SECONDS: i64 = 7 * 24 * 3600;
/// Long-lived tokens last 60 days (used when Instagram gives no `expires_in`).
pub const DEFAULT_LIFETIME_SECONDS: i64 = 60 * 24 * 3600;
/// The environment variable naming Posta's sign-in page (kept for
/// callers; the core reads it, see [`crate::oauth::BOUNCE_URL_ENV`]).
pub const BOUNCE_ENV: &str = crate::oauth::BOUNCE_URL_ENV;

/// Secret keys besides the standard OAuth ones.
pub(crate) const USER_ID: &str = "userId";
pub(crate) const USERNAME: &str = "username";
/// The real expiry of the long-lived token (Unix seconds).
const TOKEN_EXPIRES_AT: &str = "tokenExpiresAt";

pub struct Instagram {
    http: HttpClient,
    /// `https://www.instagram.com` (sign-in page).
    auth_base: String,
    /// `https://api.instagram.com` (code exchange).
    api_base: String,
    /// `https://graph.instagram.com`.
    graph_base: String,
    redirect: RedirectStyle,
}

/// Always registered (see the module docs).
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Instagram::new(env.http.clone(), "")))
}

impl Instagram {
    /// The real hosts, with Instagram's redirect going to `bounce_url`
    /// (empty: Posta's sign-in page as configured in the core).
    pub fn new(http: HttpClient, bounce_url: &str) -> Self {
        Self {
            http,
            auth_base: "https://www.instagram.com".into(),
            api_base: "https://api.instagram.com".into(),
            graph_base: "https://graph.instagram.com".into(),
            redirect: RedirectStyle::Bounce {
                url: bounce_url.into(),
                path: "/callback".into(),
            },
        }
    }

    /// Sends every request to `base` instead (tests).
    pub fn with_base(mut self, base: &str) -> Self {
        let b = base.trim_end_matches('/').to_string();
        self.auth_base = b.clone();
        self.api_base = b.clone();
        self.graph_base = b;
        self
    }

    pub fn with_redirect(mut self, r: RedirectStyle) -> Self {
        self.redirect = r;
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut spec = OAuthSpec::new(
            &format!("{}/oauth/authorize", self.auth_base),
            &format!("{}/oauth/access_token", self.api_base),
            &SCOPES,
            Pkce::None,
            self.redirect.clone(),
        );
        // Postiz instagram.standalone.provider.ts:131-142: comma-separated
        // scopes and `enable_fb_login=0`.
        spec.scope_separator = ",".into();
        spec.extra_auth_params
            .push(("enable_fb_login".into(), "0".into()));
        spec.optional_scopes.push(ScopeOption {
            key: COMMENTS_OPTION.into(),
            label: "Comments: post and reply".into(),
            hint: "Lets Posta post follow-up comments under your posts, such as a first comment or the replies in a thread, and answer comments automatically. Add instagram_business_manage_comments to your app first.".into(),
            scopes: vec![COMMENT_PERMISSION.into()],
            app: "Meta app".into(),
            steps: super::facebook::meta_use_case_steps(
                super::facebook::INSTAGRAM_USE_CASE,
                &[COMMENT_PERMISSION],
            ),
            guide_anchor: "instagram.md#optional-comments".into(),
        });
        spec.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Posta reads the account's reach, views and interactions, and each post's statistics. Add instagram_business_manage_insights to your app first.".into(),
            scopes: vec![INSIGHTS_PERMISSION.into()],
            app: "Meta app".into(),
            steps: super::facebook::meta_use_case_steps(
                super::facebook::INSTAGRAM_USE_CASE,
                &[INSIGHTS_PERMISSION],
            ),
            guide_anchor: "instagram.md#optional-statistics".into(),
        });
        spec
    }

    /// The insights calls for one channel (graph.instagram.com, Bearer).
    fn insights<'a>(&'a self, secrets: &Secrets) -> Result<insights::IgInsights<'a>, ProviderError> {
        Ok(insights::IgInsights {
            http: &self.http,
            base: format!("{}/{GRAPH_VERSION}", self.graph_base),
            token: oauth::access_token(secrets)?.to_string(),
            token_in: TokenIn::Bearer,
            classify,
            ig_user: secrets
                .get(USER_ID)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    /// The publishing calls for one channel: graph.instagram.com, the token
    /// as `Authorization: Bearer`, one token for everything.
    fn publisher<'a>(&'a self, secrets: &Secrets) -> Result<IgGraph<'a>, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        Ok(IgGraph {
            http: &self.http,
            base: format!("{}/{GRAPH_VERSION}", self.graph_base),
            token_in: TokenIn::Bearer,
            classify,
            publish_token: token.clone(),
            read_token: token,
            ig_user: secrets
                .get(USER_ID)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            profile: profile_url(secrets),
        })
    }

    async fn get(&self, token: &str, path: &str, query: &[(&str, &str)]) -> Result<Value, ProviderError> {
        let url = format!("{}/{GRAPH_VERSION}/{path}", self.graph_base);
        self.http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).bearer_auth(token).query(query)
            })
            .await
    }
}

/// Where the access token goes on a Graph request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenIn {
    /// `Authorization: Bearer` (Instagram Login, as Meta's examples).
    Bearer,
    /// `access_token` in the query (Facebook Login, as Postiz and
    /// facebook.rs).
    Query,
}

/// Instagram's content-publishing calls (containers, status, publish,
/// comments), shared by both sign-in routes: `instagram` (graph.instagram.com)
/// and `instagram-facebook` (graph.facebook.com). Postiz has one
/// implementation for both too: `instagram.provider.ts`, which the standalone
/// provider calls with `type = 'graph.instagram.com'`.
pub(crate) struct IgGraph<'a> {
    pub http: &'a HttpClient,
    /// `https://<host>/<version>`.
    pub base: String,
    pub token_in: TokenIn,
    pub classify: fn(&str, u16) -> Option<Classified>,
    /// Creates containers, publishes, comments (Postiz `accessToken`).
    pub publish_token: String,
    /// Status checks, permalinks, the latest media (Postiz `checkToken`).
    pub read_token: String,
    /// The Instagram professional account id (empty if unknown).
    pub ig_user: String,
    /// `https://www.instagram.com/<username>`.
    pub profile: String,
}

impl IgGraph<'_> {
    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }

    fn user(&self) -> Result<&str, ProviderError> {
        if self.ig_user.is_empty() {
            Err(ProviderError::Disconnected(
                "the stored Instagram sign-in has no account".into(),
            ))
        } else {
            Ok(&self.ig_user)
        }
    }

    async fn get(&self, token: &str, path: &str, query: &[(&str, &str)]) -> Result<Value, ProviderError> {
        let url = self.url(path);
        let token_in = self.token_in;
        self.http
            .send_json(Effect::Safe, self.classify, |c| match token_in {
                TokenIn::Bearer => c.get(&url).bearer_auth(token).query(query),
                TokenIn::Query => c.get(&url).query(query).query(&[("access_token", token)]),
            })
            .await
    }

    async fn post(
        &self,
        effect: Effect,
        token: &str,
        path: &str,
        body: &Value,
    ) -> Result<Value, ProviderError> {
        let url = self.url(path);
        let token_in = self.token_in;
        self.http
            .send_json(effect, self.classify, |c| match token_in {
                TokenIn::Bearer => c.post(&url).bearer_auth(token).json(body),
                TokenIn::Query => c.post(&url).query(&[("access_token", token)]).json(body),
            })
            .await
    }

    /// One read-only container status check (Postiz `igContainerStatus`,
    /// instagram.provider.ts:701-737).
    async fn container_status(&self, id: &str) -> Result<String, ProviderError> {
        let v = self
            .get(&self.read_token, id, &[("fields", "status_code,status")])
            .await?;
        let code = v["status_code"].as_str().unwrap_or_default().to_string();
        if code == "ERROR" || code == "EXPIRED" {
            let status = v["status"].as_str().unwrap_or_default();
            return Err(match (self.classify)(status, 200) {
                Some(Classified::Disconnect(m)) => ProviderError::Disconnected(m),
                Some(
                    Classified::BadBody(m)
                    | Classified::Retry(m)
                    | Classified::Unclear(m)
                    | Classified::RefreshToken(m),
                ) => {
                    ProviderError::BadBody(m)
                }
                None if !status.is_empty() && status != code => {
                    ProviderError::BadBody(format!("Instagram could not process the media: {status}"))
                }
                None if code == "EXPIRED" => ProviderError::BadBody(
                    "Instagram's copy of the media expired before it was published. Schedule the post again".into(),
                ),
                None => ProviderError::BadBody("Instagram could not process the media".into()),
            });
        }
        Ok(code)
    }

    /// The permalink of a live post; never fails (Postiz `igPermalink`,
    /// instagram.provider.ts:781-797).
    async fn permalink(&self, media_id: &str) -> String {
        match self
            .get(&self.read_token, media_id, &[("fields", "permalink")])
            .await
        {
            Ok(v) => v["permalink"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| self.profile.clone()),
            Err(_) => self.profile.clone(),
        }
    }

    /// The account's latest media, for a container found already published
    /// (Postiz `igPublishedMediaId`, instagram.provider.ts:741-777). Falls
    /// back to the container id and the profile address.
    async fn published_release(&self, container: &str) -> Release {
        let latest = self
            .get(
                &self.read_token,
                &format!("{}/media", self.ig_user),
                &[("fields", "id,permalink"), ("limit", "1")],
            )
            .await
            .ok()
            .and_then(|v| v["data"].get(0).cloned());
        match latest.as_ref().and_then(|d| d["id"].as_str()) {
            Some(id) => Release {
                id: id.into(),
                url: latest
                    .as_ref()
                    .and_then(|d| d["permalink"].as_str())
                    .map(String::from)
                    .unwrap_or_else(|| self.profile.clone()),
                meta: Value::Null,
            },
            None => Release {
                id: container.into(),
                url: self.profile.clone(),
                meta: Value::Null,
            },
        }
    }

    /// `media_publish`, with Postiz's check for 2207051 ("action is
    /// blocked"), which Instagram sometimes answers while still publishing
    /// (instagram.provider.ts:1105-1132).
    async fn media_publish(&self, creation_id: &str) -> Result<Release, ProviderError> {
        let ig = self.user()?;
        match self
            .post(
                Effect::Publish,
                &self.publish_token,
                &format!("{ig}/media_publish"),
                &json!({ "creation_id": creation_id }),
            )
            .await
        {
            Ok(v) => {
                let id = v["id"].as_str().ok_or_else(|| {
                    ProviderError::Unknown("Instagram accepted the post but returned no id".into())
                })?;
                Ok(Release {
                    id: id.into(),
                    url: self.permalink(id).await,
                    meta: Value::Null,
                })
            }
            Err(ProviderError::BadBody(m)) if m.contains("blocked") => {
                match self.container_status(creation_id).await {
                    Ok(s) if s == "PUBLISHED" => Ok(self.published_release(creation_id).await),
                    _ => Err(ProviderError::BadBody(m)),
                }
            }
            // A 5xx or an unknown error: never published again, but a
            // container Instagram reports as published settles it.
            Err(ProviderError::Unknown(m)) => match self.container_status(creation_id).await {
                Ok(s) if s == "PUBLISHED" => Ok(self.published_release(creation_id).await),
                _ => Err(ProviderError::Unknown(m)),
            },
            Err(e) => Err(e),
        }
    }

    /// Creates the containers and answers `Pending` (Postiz `postPending`,
    /// instagram.provider.ts:799-943). The caller validates the post first.
    pub(crate) async fn create_containers(
        &self,
        ctx: &ProviderContext,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        let ig = self.user()?;
        let story = post.settings["post_type"].as_str() == Some("story");
        let single = post.media.len() == 1;
        let carousel = !single && !story;
        // Postiz postPending (instagram.provider.ts:812-826, 869-889): the
        // collaborators (no leading @, never on stories) go on a single item
        // or on the carousel container; the AI label on anything but a
        // carousel item (the container gets it then); trial parameters on
        // every item.
        let collaborators = if story { Vec::new() } else { collaborators(post) };
        let made_with_ai = flag(&post.settings, "made_with_ai");
        let trial = flag(&post.settings, "is_trial_reel");
        // Containers (Postiz postPending, instagram.provider.ts:821-911).
        let mut containers = Vec::new();
        for m in &post.media {
            let url = media_url(ctx, m).await?;
            let video = m.mime == "video/mp4";
            let mut body = Map::new();
            body.insert(
                if video { "video_url" } else { "image_url" }.into(),
                json!(url),
            );
            if story {
                body.insert("media_type".into(), json!("STORIES"));
            } else if video {
                body.insert(
                    "media_type".into(),
                    json!(if single { "REELS" } else { "VIDEO" }),
                );
            }
            if carousel {
                body.insert("is_carousel_item".into(), json!(true));
            }
            // The cover the person chose (Postiz postPending,
            // instagram.provider.ts:831-846): a picture (`cover_url`) for a
            // single Reel, else the frame (`thumb_offset`, milliseconds).
            // Stories take neither. Posta leaves both out when nothing was
            // chosen; Postiz sends `thumb_offset=0` then.
            if video && !story {
                match (&m.thumbnail, m.thumbnail_ms) {
                    (Some(cover), _) if single => {
                        body.insert("cover_url".into(), json!(media_url(ctx, cover).await?));
                    }
                    (_, Some(ms)) => {
                        body.insert("thumb_offset".into(), json!(ms));
                    }
                    _ => {}
                }
            }
            if let Some(alt) = m.alt.as_deref().filter(|a| !a.is_empty())
                && !story
                && !video
            {
                body.insert("alt_text".into(), json!(alt));
            }
            if single && !collaborators.is_empty() {
                body.insert(
                    "collaborators".into(),
                    json!(serde_json::to_string(&collaborators).unwrap_or_default()),
                );
            }
            if made_with_ai && !carousel {
                body.insert("is_ai_generated".into(), json!(true));
            }
            if trial {
                let strategy = match post.settings["graduation_strategy"].as_str() {
                    Some("SS_PERFORMANCE") => "SS_PERFORMANCE",
                    _ => "MANUAL",
                };
                body.insert(
                    "trial_params".into(),
                    json!(json!({ "graduation_strategy": strategy }).to_string()),
                );
            }
            if single {
                body.insert("caption".into(), json!(post.content));
            }
            // A container is invisible until published: safe to repeat.
            let v = self
                .post(
                    Effect::Safe,
                    &self.publish_token,
                    &format!("{ig}/media"),
                    &Value::Object(body),
                )
                .await?;
            let id = v["id"].as_str().ok_or_else(|| {
                ProviderError::BadBody("Instagram did not return a media container".into())
            })?;
            containers.push(json!(id));
        }
        let post_type = if story && !single {
            "stories"
        } else if single {
            "single"
        } else {
            "carousel"
        };
        let mut pending = json!({
            "postType": post_type,
            "containers": containers,
            "caption": post.content,
        });
        if !collaborators.is_empty() {
            pending["collaborators"] = json!(collaborators);
        }
        if made_with_ai {
            pending["madeWithAi"] = json!(true);
        }
        Ok(PublishResult::Pending(pending))
    }

    /// A text comment on the thread's first post (Postiz `comment`,
    /// instagram.provider.ts:1210-1250).
    pub(crate) async fn comment(
        &self,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        let v = self
            .post(
                Effect::Publish,
                &self.publish_token,
                &format!("{}/comments", reply_to.root.id),
                &json!({ "message": post.content }),
            )
            .await?;
        let id = v["id"].as_str().ok_or_else(|| {
            ProviderError::Unknown("Instagram accepted the comment but returned no id".into())
        })?;
        Ok(PublishResult::Done(Release {
            id: id.into(),
            url: if reply_to.root.url.is_empty() {
                self.profile.clone()
            } else {
                reply_to.root.url.clone()
            },
            meta: Value::Null,
        }))
    }

    /// Postiz `checkPostStatus` (instagram.provider.ts:945-1011).
    pub(crate) async fn check_status(&self, pending: &Value) -> Result<PendingCheck, ProviderError> {
        if let Some(parent) = pending["carouselId"].as_str() {
            return match self.container_status(parent).await?.as_str() {
                "IN_PROGRESS" => Ok(PendingCheck::Pending(pending.clone())),
                // A finalize that published but died before reporting.
                "PUBLISHED" => Ok(PendingCheck::Completed(
                    self.published_release(parent).await,
                )),
                _ => Ok(PendingCheck::Ready(pending.clone())),
            };
        }
        for c in containers(pending) {
            match self.container_status(&c).await?.as_str() {
                "IN_PROGRESS" => return Ok(PendingCheck::Pending(pending.clone())),
                "PUBLISHED" if pending["postType"] == "single" => {
                    return Ok(PendingCheck::Completed(self.published_release(&c).await));
                }
                _ => {}
            }
        }
        Ok(PendingCheck::Ready(pending.clone()))
    }

    /// Postiz `finalizePost` (instagram.provider.ts:1013-1144).
    pub(crate) async fn finalize(&self, pending: &Value) -> Result<PendingCheck, ProviderError> {
        let ig = self.user()?;
        let list = containers(pending);
        match pending["postType"].as_str() {
            Some("stories") => {
                // Each story on its own; skip the ones a crashed run published.
                let mut last: Option<Release> = None;
                for c in &list {
                    if self.container_status(c).await? == "PUBLISHED" {
                        continue;
                    }
                    last = Some(self.media_publish(c).await?);
                }
                let release = match last {
                    Some(r) => r,
                    None => self.published_release(list.last().map_or("", |s| s)).await,
                };
                Ok(PendingCheck::Completed(release))
            }
            Some("carousel") if pending["carouselId"].is_null() => {
                // The parent container, then wait for it.
                let mut body = json!({
                    "media_type": "CAROUSEL",
                    "children": list.join(","),
                    "caption": pending["caption"].as_str().unwrap_or_default(),
                });
                // Postiz finalizePost (instagram.provider.ts:1073-1084).
                if pending["collaborators"].as_array().is_some_and(|c| !c.is_empty()) {
                    body["collaborators"] = json!(pending["collaborators"].to_string());
                }
                if pending["madeWithAi"] == true {
                    body["is_ai_generated"] = json!(true);
                }
                let v = self
                    .post(Effect::Safe, &self.publish_token, &format!("{ig}/media"), &body)
                    .await?;
                let id = v["id"].as_str().ok_or_else(|| {
                    ProviderError::BadBody("Instagram did not return a carousel container".into())
                })?;
                let mut next = pending.clone();
                next["carouselId"] = json!(id);
                Ok(PendingCheck::Pending(next))
            }
            _ => {
                let creation = pending["carouselId"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| list.first().cloned())
                    .ok_or_else(|| ProviderError::BadBody("the post has no media container".into()))?;
                Ok(PendingCheck::Completed(self.media_publish(&creation).await?))
            }
        }
    }

    /// The account's latest media (addition 0.18): `GET {ig-user}/media`
    /// with the read token. Reads only.
    pub(crate) async fn recent_media(&self, limit: usize) -> Result<Vec<RemotePost>, ProviderError> {
        let user = self.user()?.to_string();
        let limit = limit.clamp(1, 100).to_string();
        let v = self
            .get(
                &self.read_token,
                &format!("{user}/media"),
                &[
                    (
                        "fields",
                        "id,caption,media_type,media_url,thumbnail_url,permalink,timestamp",
                    ),
                    ("limit", limit.as_str()),
                ],
            )
            .await?;
        Ok(v["data"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                let thumb = m["thumbnail_url"]
                    .as_str()
                    .or_else(|| {
                        (m["media_type"].as_str() != Some("VIDEO"))
                            .then(|| m["media_url"].as_str())
                            .flatten()
                    })
                    .map(String::from);
                Some(RemotePost {
                    id: id.into(),
                    url: m["permalink"].as_str().unwrap_or_default().into(),
                    text: m["caption"].as_str().unwrap_or_default().into(),
                    created_at: parse_time(&m["timestamp"]),
                    media_thumb: thumb,
                    meta: Value::Null,
                })
            })
            .collect())
    }
}

// ------------------------------------------------------- comment replies

/// A request's address and query.
type UrlQuery = (String, Vec<(&'static str, String)>);

/// Comment replies (Additions 0.23), shared by both sign-in routes. Meta's
/// pages read 2026-12-11: IG Comment (`from`, `parent_id`, `timestamp`,
/// `username`, `text`), IG Media comments ("Returns a maximum of 50 comments
/// per query", newest first, top-level only unless `replies` is expanded),
/// IG Comment replies (`POST /{ig-comment-id}/replies?message=`, "Replies can
/// only be made to top-level comments"), Comment Moderation (both hosts:
/// graph.instagram.com with `instagram_business_manage_comments`,
/// graph.facebook.com with `instagram_manage_comments`).
impl IgGraph<'_> {
    /// Where the latest posts and their comments are read: one request.
    pub(crate) fn comments_request(
        &self,
        window: &crate::comment_replies::CommentWindow,
    ) -> Result<UrlQuery, crate::comment_replies::CommentError> {
        let user = self
            .user()
            .map_err(|e| crate::comment_replies::CommentError::Disconnected(e.to_string()))?;
        Ok((self.url(&format!("{user}/media")), comments_query(window)))
    }

    /// The latest posts with their newest top-level comments (Effect::Safe).
    pub(crate) async fn media_comments(
        &self,
        window: &crate::comment_replies::CommentWindow,
        own_username: &str,
    ) -> Result<Vec<crate::comment_replies::RemoteMedia>, crate::comment_replies::CommentError> {
        use crate::comment_replies::CommentError;
        let (url, query) = self.comments_request(window)?;
        let token = self.publish_token.clone();
        let token_in = self.token_in;
        let resp = self
            .http
            .send_once_effect(Effect::Safe, |c| {
                let b = c.get(&url).query(&query);
                match token_in {
                    TokenIn::Bearer => b.bearer_auth(&token),
                    TokenIn::Query => b.query(&[("access_token", token.as_str())]),
                }
            })
            .await
            .map_err(|e| CommentError::Retry(e.to_string()))?;
        let body = resp.text();
        if !(200..300).contains(&resp.status) {
            return Err(comment_error(resp.status, &body, false));
        }
        let v: Value = serde_json::from_str(&body).map_err(|e| {
            CommentError::Retry(format!("Instagram's answer could not be read ({e})"))
        })?;
        Ok(parse_media_comments(&v, &self.ig_user, own_username))
    }

    /// A public reply to a top-level comment (`Effect::Publish`: sent once).
    pub(crate) async fn reply(
        &self,
        comment_id: &str,
        text: &str,
    ) -> Result<String, crate::comment_replies::CommentError> {
        use crate::comment_replies::CommentError;
        let url = self.url(&format!("{comment_id}/replies"));
        let token = self.publish_token.clone();
        let token_in = self.token_in;
        // `message` in the query, as tried by hand against the real API.
        let message = text.to_string();
        let resp = self
            .http
            .send_once_effect(Effect::Publish, |c| {
                let b = c.post(&url).query(&[("message", message.as_str())]);
                match token_in {
                    TokenIn::Bearer => b.bearer_auth(&token),
                    TokenIn::Query => b.query(&[("access_token", token.as_str())]),
                }
            })
            .await
            .map_err(|e| match e {
                ProviderError::Retryable(m) => CommentError::Retry(m),
                other => CommentError::Unknown(other.to_string()),
            })?;
        let text = resp.text();
        if !(200..300).contains(&resp.status) {
            return Err(comment_error(resp.status, &text, true));
        }
        serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["id"].as_str().map(String::from))
            .ok_or_else(|| {
                CommentError::Unknown(
                    "Instagram accepted the reply but returned no id".into(),
                )
            })
    }
}

/// The query of the comments read: the latest `max_posts` posts with their
/// permalink and time, and each post's newest `comments_per_post` comments
/// (field expansion; the comments edge is top-level only and newest first).
pub(crate) fn comments_query(
    window: &crate::comment_replies::CommentWindow,
) -> Vec<(&'static str, String)> {
    vec![
        (
            "fields",
            format!(
                "id,permalink,timestamp,comments.limit({}){{id,text,timestamp,username,from,parent_id}}",
                window.comments_per_post.clamp(1, 50)
            ),
        ),
        ("limit", window.max_posts.clamp(1, 25).to_string()),
    ]
}

/// Reads the media list with nested comments. A comment is the account's
/// own when `from.id` is the account or its username is the account's.
pub(crate) fn parse_media_comments(
    v: &Value,
    ig_user: &str,
    own_username: &str,
) -> Vec<crate::comment_replies::RemoteMedia> {
    use crate::comment_replies::{RemoteComment, RemoteMedia};
    let list = |v: &Value| -> Vec<Value> { v["data"].as_array().cloned().unwrap_or_default() };
    list(v)
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            let comments = list(&m["comments"])
                .iter()
                .filter_map(|c| {
                    let id = c["id"].as_str()?.to_string();
                    let author = c["username"]
                        .as_str()
                        .or_else(|| c["from"]["username"].as_str())
                        .map(String::from);
                    let author_id = c["from"]["id"].as_str().map(String::from);
                    let own = (!ig_user.is_empty() && author_id.as_deref() == Some(ig_user))
                        || (!own_username.is_empty()
                            && author
                                .as_deref()
                                .is_some_and(|a| a.eq_ignore_ascii_case(own_username)));
                    Some(RemoteComment {
                        id,
                        text: c["text"].as_str().unwrap_or_default().to_string(),
                        author,
                        author_id,
                        created_at: parse_time(&c["timestamp"]),
                        parent_id: c["parent_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        own,
                    })
                })
                .collect();
            Some(RemoteMedia {
                id,
                url: m["permalink"].as_str().unwrap_or_default().to_string(),
                created_at: parse_time(&m["timestamp"]),
                comments,
            })
        })
        .collect()
}

/// The relay's comment watch for either sign-in route (Comment replies at
/// the relay, 0.24): the same read and reply as [`IgGraph::media_comments`]
/// and [`IgGraph::reply`], and [`comment_error`]'s codes as tables.
pub(crate) fn relay_watch(
    base: &str,
    token_in: TokenIn,
    secrets: &Secrets,
    token: &str,
) -> std::result::Result<super::RelayWatch, String> {
    let ig_user = secrets
        .get(USER_ID)
        .and_then(Value::as_str)
        .unwrap_or_default();
    if ig_user.is_empty() {
        return Err(crate::messages::Msg::ChannelNeedsReconnect.into());
    }
    let username = secrets
        .get(USERNAME)
        .and_then(Value::as_str)
        .unwrap_or_default();
    let query: Vec<Value> = comments_query(&crate::comment_replies::CommentWindow::default())
        .into_iter()
        .map(|(k, v)| json!([k, v]))
        .collect();
    let place = match token_in {
        TokenIn::Bearer => "bearer",
        TokenIn::Query => "query",
    };
    let token_expires_at = secrets
        .get(TOKEN_EXPIRES_AT)
        .or_else(|| secrets.get("expiresAt"))
        .and_then(parse_time);
    Ok(super::RelayWatch {
        watch: json!({
            "v": 1,
            "read": { "url": format!("{base}/{ig_user}/media"), "query": query, "token": place },
            "reply": {
                "url": format!("{base}/{{commentId}}/replies"),
                "method": "POST",
                "token": place,
                "messageParam": "message",
            },
            "ownId": ig_user,
            "ownUsername": username,
            "errors": {
                "unclearTexts": ["An unknown error occurred"],
                "blocked": [368],
                "blockedSub": [2207051],
                "rate": [4, 17, 32, 613, 80002],
                "token": 190,
                "tokenExpiredSub": [463],
                "tokenExpiredText": "session has expired",
                "permission": [10],
                "permissionRange": [200, 299],
                "gone": [[100, 33]],
            },
            "auth": { "kind": "static" },
        }),
        token: token.to_string(),
        token_expires_at,
    })
}

/// A Graph API error on a comments read or a reply, in Posta's terms.
/// Codes from Meta's pages (read 2026-12-11): rate limiting 4, 17, 32, 613
/// and the Instagram business use case limit 80002; 190 an invalid or
/// expired token (subcode 463: expired); 10 and 200-299 permissions; 368
/// and 2207051 activity restricted ("We restrict certain activity to
/// protect our community"). `publish`: the request was a reply, so a 5xx
/// or an "unknown error" answer may have posted it.
pub fn comment_error(status: u16, body: &str, publish: bool) -> crate::comment_replies::CommentError {
    use crate::comment_replies::CommentError as E;
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v["error"]["code"].as_i64();
    let sub = v["error"]["error_subcode"].as_i64();
    let msg = meta_message(body);
    let unclear = body.contains("An unknown error occurred")
        || v["error"]["is_transient"].as_bool() == Some(true);
    if status >= 500 || unclear {
        return if publish {
            E::Unknown(format!("Instagram answered {status}: {msg}"))
        } else {
            E::Retry(format!("Instagram answered {status}: {msg}"))
        };
    }
    // Code 4 with subcode 2207051 is "restricted activity" (spam), not a
    // rate limit: a longer pause.
    if matches!(code, Some(368)) || matches!(sub, Some(2207051)) {
        return E::Blocked(msg);
    }
    if status == 429 || matches!(code, Some(4 | 17 | 32 | 613 | 80002)) {
        return E::RateLimited(msg);
    }
    if code == Some(190) {
        return if sub == Some(463) || msg.to_lowercase().contains("session has expired") {
            E::SignIn
        } else {
            E::Disconnected(msg)
        };
    }
    if status == 401 {
        return E::SignIn;
    }
    if matches!(code, Some(10)) || matches!(code, Some(c) if (200..300).contains(&c)) || status == 403 {
        return E::Permission(msg);
    }
    // "Unsupported post request. Object with ID ... does not exist, cannot
    // be loaded due to missing permissions, or does not support this
    // operation" (code 100, subcode 33): a deleted or hidden comment.
    if code == Some(100) && sub == Some(33) {
        return E::Gone(msg);
    }
    E::Refused(msg)
}

/// Instagram's API can change only whether comments are allowed on a
/// published post, never its caption.
pub(crate) fn no_live_edit() -> LiveEditInfo {
    LiveEditInfo {
        available: false,
        reason: Some(
            crate::messages::Msg::InstagramNoEdit.into(),
        ),
        replies: false,
    }
}

/// A public URL for one file; images that are not JPEG are converted first
/// (Instagram takes JPEG only).
async fn media_url(ctx: &ProviderContext, m: &MediaFile) -> Result<String, ProviderError> {
    if !ctx.has_media_host() || !needs_conversion(m) {
        return ctx.public_url(m).await;
    }
    let bytes = ctx.media_bytes(m).await?;
    let jpeg = tokio::task::spawn_blocking(move || to_jpeg(&bytes))
        .await
        .map_err(|e| ProviderError::BadBody(format!("could not convert the image: {e}")))?
        .map_err(|e| {
            ProviderError::BadBody(format!(
                "Instagram takes JPEG images only, and this image could not be converted to JPEG ({e})"
            ))
        })?;
    let tmp = ctx.temp_file("instagram", "jpg")?;
    tokio::fs::write(&tmp, &jpeg)
        .await
        .map_err(|e| ProviderError::Retryable(format!("could not write the converted image: {e}")))?;
    let converted = MediaFile {
        path: tmp.clone(),
        mime: "image/jpeg".into(),
        alt: m.alt.clone(),
        width: m.width,
        height: m.height,
        ..Default::default()
    };
    let url = ctx.public_url(&converted).await;
    let _ = tokio::fs::remove_file(&tmp).await;
    url
}

/// Postiz `InstagramDto` (dtos/posts/providers-settings/instagram.dto.ts),
/// for both sign-in routes: `post_type`, `collaborators`, `is_trial_reel`,
/// `graduation_strategy`, `made_with_ai`. Not ported: `audio` (a search
/// picker, and its permission is not known).
pub(crate) fn settings() -> Vec<SettingField> {
    vec![
        SettingField::new("post_type", "Post as", SettingKind::Select)
            .option("post", "Post (photo, Reel or carousel)")
            .option("story", "Story")
            .default_value(json!("post")),
        SettingField::new("collaborators", "Collaborators", SettingKind::Text).hint(
            "Up to 3 usernames, separated by commas. Each account must be public and is invited to share the post. Not used on stories.",
        ),
        SettingField::new("is_trial_reel", "Trial Reel", SettingKind::Checkbox)
            .default_value(json!(false))
            .hint("Shown first to people who don't follow you. Needs exactly one video."),
        SettingField::new("graduation_strategy", "Share with followers", SettingKind::Select)
            .option("MANUAL", "When I choose")
            .option("SS_PERFORMANCE", "Automatically, if it does well")
            .default_value(json!("MANUAL"))
            .hint("Trial Reels only"),
        SettingField::new("made_with_ai", "Made with AI", SettingKind::Checkbox)
            .default_value(json!(false))
            .hint("Instagram shows an AI info label on the post."),
    ]
}

/// Postiz caps collaborators at 3 (the composer's "Collaborators (max 3)").
pub const MAX_COLLABORATORS: usize = 3;

/// The collaborator handles without a leading @ (Postiz `stripHandle`,
/// instagram.provider.ts:693-697): a comma-separated text, or a list of
/// strings or of Postiz's `{label}` objects.
pub(crate) fn collaborators(post: &OutgoingPost) -> Vec<String> {
    let raw: Vec<String> = match &post.settings["collaborators"] {
        Value::String(s) => s.split([',', ' ', '\n']).map(String::from).collect(),
        Value::Array(a) => a
            .iter()
            .filter_map(|v| v.as_str().or_else(|| v["label"].as_str()).map(String::from))
            .collect(),
        _ => Vec::new(),
    };
    raw.iter()
        .map(|h| h.trim().trim_start_matches('@').to_string())
        .filter(|h| !h.is_empty())
        .collect()
}

/// A checkbox setting (Postiz `assetBoolean`: `true` or `"true"`).
fn flag(settings: &Value, key: &str) -> bool {
    match settings.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

/// Reels: "300MB maximum", "15 mins maximum". Stories: "100MB maximum",
/// "60 seconds maximum". Videos in a carousel have no published limit
/// (instagram-graph-api/reference/ig-user/media, 2026-12-22).
pub(crate) fn video_limits(post: &OutgoingPost) -> VideoLimits {
    let (bytes, minutes) = if post.settings["post_type"].as_str() == Some("story") {
        (100_000_000, 1)
    } else if post.media.len() == 1 {
        (300_000_000, 15)
    } else {
        return VideoLimits::default();
    };
    VideoLimits {
        bytes: Some(bytes),
        minutes: Some(minutes),
    }
}

/// The post rules of both sign-in routes (Postiz `checkValidity`).
pub(crate) fn validate_post(post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
    // Caption and comment length (MAX_CAPTION) is checked by the core.
    if is_reply {
        if !post.media.is_empty() {
            return Err(crate::messages::Msg::InstagramCommentText.into());
        }
        if post.content.trim().is_empty() {
            return Err(crate::messages::Msg::InstagramCommentEmpty.into());
        }
        return Ok(());
    }
    if post.media.is_empty() {
        return Err(crate::messages::Msg::InstagramNeedsMedia.into());
    }
    if post.media.len() > MAX_ITEMS {
        return Err(crate::messages::Msg::InstagramTooManyItems {
            max: MAX_ITEMS,
            count: post.media.len(),
        }
        .into());
    }
    if collaborators(post).len() > MAX_COLLABORATORS {
        return Err(crate::messages::Msg::InstagramTooManyCollaborators {
            max: MAX_COLLABORATORS,
        }
        .into());
    }
    // Postiz checkValidity (instagram.provider.ts:83-93).
    if flag(&post.settings, "is_trial_reel") {
        if post.media.len() > 1 {
            return Err(crate::messages::Msg::InstagramTrialReelOneVideo.into());
        }
        if post.media.iter().all(|m| m.mime != "video/mp4") {
            return Err(crate::messages::Msg::InstagramTrialReelVideo.into());
        }
    }
    for m in &post.media {
        if !is_image(m) && m.mime != "video/mp4" {
            return Err(crate::messages::Msg::InstagramFileType {
                mime: m.mime.clone(),
            }
            .into());
        }
        if m.alt.as_deref().is_some_and(|a| a.chars().count() > MAX_ALT) {
            return Err(crate::messages::Msg::AltTooLong { max: MAX_ALT }.into());
        }
    }
    Ok(())
}

#[async_trait]
impl Provider for Instagram {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "Instagram".into(),
            // docs/guides/instagram.md, "Copy these into Posta".
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, Some("Instagram App ID")),
                FieldSpec::new(
                    "client_secret",
                    "Client secret",
                    FieldKind::Password,
                    Some("Instagram app secret"),
                ),
            ],
            max_length: MAX_CAPTION as usize,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn editor(&self) -> Editor {
        // Postiz `editor = 'normal'`.
        Editor::Normal
    }

    /// One of the two ways to connect Instagram; the other is
    /// `instagram-facebook`, shown first.
    fn connection_method(&self) -> Option<ConnectionMethod> {
        Some(ConnectionMethod {
            group: ID.into(),
            label: "Through Instagram".into(),
            description: "Older Meta apps only: Meta no longer offers \"API setup with Instagram login\" to newer apps (use Unified login there). Uses the Instagram App ID and Instagram app secret. No Facebook Page needed.".into(),
            rank: 2,
        })
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    fn needs_media_host(&self) -> bool {
        true
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        settings()
    }

    /// Replies are comments: a channel known to lack the comment permission
    /// can't take them (channels with nothing recorded let Instagram decide).
    fn validate_with(&self, ctx: &ValidationContext, post: &OutgoingPost) -> Result<(), String> {
        if ctx.is_reply && lacks_permission(ctx, COMMENT_PERMISSION) {
            return Err(crate::messages::Msg::RepliesNeedCommentPermission.into());
        }
        self.validate(post, ctx.is_reply)
    }

    fn video_limits(&self, _ctx: &ValidationContext, post: &OutgoingPost) -> VideoLimits {
        video_limits(post)
    }

    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        validate_post(post, is_reply)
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
        let id = app.client_id().to_string();
        let secret = app.client_secret().unwrap_or_default().to_string();
        let code = code.to_string();
        let redirect = redirect_uri.to_string();
        // Short-lived token: multipart form, as Postiz
        // (instagram.standalone.provider.ts:153-172) and Meta's curl -F example.
        let url = format!("{}/oauth/access_token", self.api_base);
        let short: Value = self
            .http
            .send_json(Effect::Safe, classify_sign_in, |c| {
                let form = reqwest::multipart::Form::new()
                    .text("client_id", id.clone())
                    .text("client_secret", secret.clone())
                    .text("grant_type", "authorization_code")
                    .text("redirect_uri", redirect.clone())
                    .text("code", code.clone());
                c.post(&url).multipart(form)
            })
            .await?;
        // Meta documents `{data: [{...}]}`; Postiz reads the fields at the top.
        let short = match short.get("data").and_then(|d| d.get(0)) {
            Some(d) => d.clone(),
            None => short,
        };
        let short_token = short["access_token"].as_str().ok_or_else(|| {
            ProviderError::BadBody(format!(
                "Instagram did not return a sign-in token ({})",
                meta_message(&short.to_string())
            ))
        })?;
        // The permissions of sign-in choices may be declined: the channel is
        // then connected without the choice (`ConnectOutcome.declined`).
        let optional = super::facebook::optional_scope_names(spec);
        let required: Vec<String> = spec
            .scopes
            .iter()
            .filter(|s| !optional.contains(s))
            .cloned()
            .collect();
        check_permissions(&short["permissions"], &required)?;

        // Long-lived token (instagram.standalone.provider.ts:184-192). Meta's
        // page lists grant_type, client_secret and access_token; Postiz also
        // sends client_id, which is left out here.
        let url = format!("{}/access_token", self.graph_base);
        let long: Value = self
            .http
            .send_json(Effect::Safe, classify_sign_in, |c| {
                c.get(&url).query(&[
                    ("grant_type", "ig_exchange_token"),
                    ("client_secret", secret.as_str()),
                    ("access_token", short_token),
                ])
            })
            .await?;
        let mut tokens = TokenSet::from_json(long)?;
        tokens.raw["permissions"] = short["permissions"].clone();
        Ok(tokens)
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        // instagram.standalone.provider.ts:221-225.
        let me = self
            .get(
                &tokens.access_token,
                "me",
                &[("fields", "user_id,username,name,profile_picture_url")],
            )
            .await?;
        let id = me["user_id"]
            .as_str()
            .map(String::from)
            .or_else(|| me["user_id"].as_i64().map(|n| n.to_string()))
            .ok_or_else(|| ProviderError::BadBody("Instagram did not say which account signed in".into()))?;
        let username = me["username"].as_str().unwrap_or_default().to_string();
        let mut secrets = Secrets::new();
        write_token(&mut secrets, &tokens, ctx.now());
        secrets.insert(USER_ID.into(), json!(id));
        secrets.insert(USERNAME.into(), json!(username));
        // What Instagram granted, when it said (nothing recorded otherwise:
        // a thread is then left to Instagram to accept or refuse).
        if let Some(granted) = granted_permissions(&tokens.raw["permissions"]) {
            secrets.insert(
                GRANTED_SCOPES.into(),
                Value::Array(granted.into_iter().map(Value::String).collect()),
            );
        }
        Ok(Connected {
            account: AccountDetails {
                external_id: id,
                name: me["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&username)
                    .to_string(),
                username: Some(username.clone()).filter(|s| !s.is_empty()),
                avatar_url: me["profile_picture_url"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from),
            },
            secrets,
        })
    }

    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: vec![INSIGHTS_PERMISSION.into()],
            option: Some(ANALYTICS_OPTION.into()),
        })
    }

    /// Postiz `analytics` with `graph.instagram.com`
    /// (instagram.standalone.provider.ts:321-329).
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.insights(secrets)?.account(ctx.now(), days, offset).await
    }

    /// Postiz `postAnalytics` with `graph.instagram.com`
    /// (instagram.standalone.provider.ts:331-347).
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        self.insights(secrets)?.media(ctx.now(), &release.id).await
    }

    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        // An expired long-lived token can't be refreshed (business-login page).
        if let Some(at) = secrets.get(TOKEN_EXPIRES_AT).and_then(Value::as_i64)
            && at <= ctx.now().timestamp()
        {
            return Err(ProviderError::Disconnected(
                "the Instagram sign-in expired after 60 days without a post. Sign in again from Posta"
                    .into(),
            ));
        }
        // instagram.standalone.provider.ts:99-104.
        let url = format!("{}/refresh_access_token", self.graph_base);
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify_refresh, |c| {
                c.get(&url)
                    .query(&[("grant_type", "ig_refresh_token"), ("access_token", token.as_str())])
            })
            .await?;
        let tokens = TokenSet::from_json(v)?;
        let mut out = secrets.clone();
        write_token(&mut out, &tokens, ctx.now());
        Ok(out)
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

    /// Comment replies (Additions 0.23) on graph.instagram.com, with
    /// `instagram_business_manage_comments` (the `comments` choice).
    fn comment_replies(&self) -> Option<crate::comment_replies::CommentReplyCaps> {
        Some(crate::comment_replies::CommentReplyCaps {
            permission: COMMENT_PERMISSION.into(),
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
        let own = secrets.get(USERNAME).and_then(Value::as_str).unwrap_or_default().to_string();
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

    fn relay_watch(&self, secrets: &Secrets) -> Option<Result<super::RelayWatch, String>> {
        let token = match oauth::access_token(secrets) {
            Ok(t) => t.to_string(),
            Err(e) => return Some(Err(e.to_string())),
        };
        Some(relay_watch(
            &format!("{}/{GRAPH_VERSION}", self.graph_base),
            TokenIn::Bearer,
            secrets,
            &token,
        ))
    }

    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        let relay = IgRelay {
            base: format!("{}/{GRAPH_VERSION}", self.graph_base),
            token_in: TokenIn::Bearer,
            read_secret: None,
        };
        let ig_user = input
            .secrets
            .get(USER_ID)
            .and_then(Value::as_str)
            .unwrap_or_default();
        relay.plan(input, ig_user, &profile_url(input.secrets))
    }

    fn live_edit(&self) -> LiveEditInfo {
        super::instagram::no_live_edit()
    }
}

// ------------------------------------------------------------------ relay

/// How a relay plan reaches the Graph API: the host and where the token
/// goes, for both sign-in routes.
pub(crate) struct IgRelay {
    /// `https://<host>/<version>`.
    pub base: String,
    pub token_in: TokenIn,
    /// The secret that reads (status, permalink) when it is not the access
    /// token (Facebook Login: `userAccessToken`).
    pub read_secret: Option<&'static str>,
}

/// Runs a container status is asked at, about a minute apart: Meta asks
/// for "once per minute, for no more than 5 minutes" for images; a video
/// gets half an hour.
const RELAY_IMAGE_RUNS: u32 = 5;
const RELAY_VIDEO_RUNS: u32 = 30;

impl IgRelay {
    fn request(&self, method: &str, path: &str, read: bool) -> crate::relay::plan::Request {
        use crate::relay::plan::Request;
        let token = match (read, self.read_secret) {
            (true, Some(s)) => format!("{{{{secret.{s}}}}}"),
            _ => "{{auth.accessToken}}".to_string(),
        };
        let url = format!("{}/{path}", self.base);
        match self.token_in {
            TokenIn::Bearer => {
                Request::new(method, url).header("Authorization", format!("Bearer {token}"))
            }
            TokenIn::Query => {
                let sep = if path.contains('?') { '&' } else { '?' };
                Request::new(method, format!("{url}{sep}access_token={token}"))
            }
        }
    }

    /// A container status step that waits for `FINISHED` over `runs` runs.
    fn wait_for(&self, name: &str, var: &str, runs: u32) -> crate::relay::plan::Step {
        use crate::relay::plan::{Match, Step, StepEffect, poll_runs};
        Step::new(
            name,
            StepEffect::Safe,
            self.request("GET", &format!("{{{{v.{var}}}}}?fields=status_code,status"), true),
        )
        .poll(poll_runs(
            Match::any_of("/status_code", &["FINISHED"]),
            Some(Match::any_of("/status_code", &["ERROR", "EXPIRED"])),
            runs,
        ))
    }

    /// The plan for a post and its thread (comments): containers (safe:
    /// invisible until published, so a repeat leaves at most an unused
    /// container that expires in a day), their status polled over several
    /// runs, then `media_publish` (creating, never repeated: Meta does not
    /// say a repeat is recognised), then the permalink (optional).
    pub(crate) fn plan(
        &self,
        input: &crate::relay::plan::RelayInput,
        ig_user: &str,
        profile: &str,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::messages::Msg;
        use crate::relay::plan::{
            ClassAs, ClassifyRule, MediaConvert, RelayParts, ReleaseTemplate, Segment, Step,
            StepEffect, media_url, seg_var,
        };
        input.media_allowed()?;
        if ig_user.is_empty() {
            return Err(Msg::ChannelNeedsReconnect.into());
        }
        let mut parts = RelayParts::default();
        let token = oauth::access_token(input.secrets).map_err(|e| e.to_string())?;
        parts.secrets.insert("accessToken".into(), token.to_string());
        if let Some(s) = self.read_secret
            && let Some(v) = input.secrets.get(s).and_then(Value::as_str)
        {
            parts.secrets.insert(s.into(), v.into());
        }
        let read_secret = self.read_secret.filter(|s| parts.secrets.contains_key(*s));
        let me = IgRelay {
            base: self.base.clone(),
            token_in: self.token_in,
            read_secret,
        };
        let blocked = ClassifyRule {
            status: None,
            contains: Some("blocked".into()),
            class: ClassAs::Unclear,
            message: None,
        };
        let mut wait = 0;
        for (i, p) in input.posts.iter().enumerate() {
            let outgoing = OutgoingPost {
                post_id: p.post_id.clone(),
                content: p.content.clone(),
                media: p
                    .media
                    .iter()
                    .map(|m| MediaFile {
                        mime: m.mime.clone(),
                        alt: m.alt.clone(),
                        thumbnail_ms: m.thumbnail_ms,
                        ..Default::default()
                    })
                    .collect(),
                settings: p.settings.clone(),
            };
            validate_post(&outgoing, i > 0)?;
            if i > 0 {
                // A comment on the first post.
                let comment = Step::new(
                    "comment",
                    StepEffect::Publish,
                    me.request("POST", &format!("{}/comments", seg_var(0, "mediaId")), false)
                        .json(json!({ "message": p.content })),
                )
                .extract("id", "/id");
                parts.segments.push(Segment {
                    post_id: p.post_id.clone(),
                    delay_minutes: p.delay_minutes,
                    steps: vec![comment],
                    release: ReleaseTemplate {
                        id: "{{v.id}}".into(),
                        url: seg_var(0, "permalink"),
                        meta: Value::Null,
                        url_fallback: Some(profile.into()),
                    },
                });
                continue;
            }
            let story = p.settings["post_type"].as_str() == Some("story");
            let single = p.media.len() == 1;
            // Several stories are several posts, each its own container and
            // its own `media_publish`, as a local send does (`finalize`,
            // "stories"); no carousel.
            let stories = story && !single;
            let carousel = !single && !story;
            let collaborators = if story { Vec::new() } else { collaborators(&outgoing) };
            let made_with_ai = flag(&p.settings, "made_with_ai");
            let trial = flag(&p.settings, "is_trial_reel");
            let mut steps = Vec::new();
            let mut children = Vec::new();
            for (k, m) in p.media.iter().enumerate() {
                let video = m.mime == "video/mp4";
                let convert = if !video && m.mime != "image/jpeg" {
                    MediaConvert::Jpeg
                } else {
                    MediaConvert::None
                };
                let idx = parts.use_media(i, k, convert);
                let mut body = Map::new();
                body.insert(
                    if video { "video_url" } else { "image_url" }.into(),
                    json!(media_url(idx)),
                );
                if story {
                    body.insert("media_type".into(), json!("STORIES"));
                } else if video {
                    body.insert("media_type".into(), json!(if single { "REELS" } else { "VIDEO" }));
                }
                if carousel {
                    body.insert("is_carousel_item".into(), json!(true));
                }
                // The cover the person chose, as a local send does: a
                // picture (`cover_url`, fetched by Instagram from the relay's
                // link like the video) for a single Reel, else the frame
                // (`thumb_offset`). Stories take neither.
                if video && !story {
                    match (&m.cover, m.thumbnail_ms) {
                        (Some(mime), _) if single => {
                            let convert = if mime == "image/jpeg" {
                                MediaConvert::None
                            } else {
                                MediaConvert::Jpeg
                            };
                            let cover = parts.use_cover(i, k, convert);
                            body.insert("cover_url".into(), json!(media_url(cover)));
                        }
                        (_, Some(ms)) => {
                            body.insert("thumb_offset".into(), json!(ms));
                        }
                        _ => {}
                    }
                }
                if let Some(alt) = m.alt.as_deref().filter(|a| !a.is_empty())
                    && !story
                    && !video
                {
                    body.insert("alt_text".into(), json!(alt));
                }
                if single && !collaborators.is_empty() {
                    body.insert(
                        "collaborators".into(),
                        json!(serde_json::to_string(&collaborators).unwrap_or_default()),
                    );
                }
                if made_with_ai && !carousel {
                    body.insert("is_ai_generated".into(), json!(true));
                }
                if trial {
                    let strategy = match p.settings["graduation_strategy"].as_str() {
                        Some("SS_PERFORMANCE") => "SS_PERFORMANCE",
                        _ => "MANUAL",
                    };
                    body.insert(
                        "trial_params".into(),
                        json!(json!({ "graduation_strategy": strategy }).to_string()),
                    );
                }
                if single {
                    body.insert("caption".into(), json!(p.content));
                }
                let var = format!("c{k}");
                steps.push(
                    Step::new(
                        &format!("container {k}"),
                        StepEffect::Safe,
                        me.request("POST", &format!("{ig_user}/media"), false)
                            .json(Value::Object(body)),
                    )
                    .extract(&var, "/id"),
                );
                let runs = if video { RELAY_VIDEO_RUNS } else { RELAY_IMAGE_RUNS };
                wait = wait.max(runs);
                steps.push(me.wait_for(&format!("container {k} ready"), &var, runs));
                children.push(format!("{{{{v.{var}}}}}"));
            }
            if stories {
                // Each story published on its own, in order: one creating
                // step per story, each written before it is sent and never
                // sent again. Once one is out, anything unclear or refused
                // on a later one is unknown (the post is partly live and
                // needs review), on any relay: every answer that is not a
                // success is `unclear` there. The stories after it are not
                // sent.
                let n = p.media.len();
                for k in 0..n {
                    let last = k + 1 == n;
                    let mut publish = Step::new(
                        &format!("publish {k}"),
                        StepEffect::Publish,
                        me.request("POST", &format!("{ig_user}/media_publish"), false)
                            .json(json!({ "creation_id": format!("{{{{v.c{k}}}}}") })),
                    )
                    .extract(&format!("m{k}"), "/id")
                    .classify(blocked.clone());
                    if last {
                        publish = publish.extract("mediaId", "/id");
                    }
                    if k > 0 {
                        publish = publish.classify(ClassifyRule {
                            status: None,
                            contains: None,
                            class: ClassAs::Unclear,
                            message: None,
                        });
                    }
                    steps.push(publish);
                }
                steps.push(
                    Step::new(
                        "permalink",
                        StepEffect::Safe,
                        me.request("GET", "{{v.mediaId}}?fields=permalink", true),
                    )
                    .extract("permalink", "/permalink")
                    .optional(),
                );
                parts.segments.push(Segment {
                    post_id: p.post_id.clone(),
                    delay_minutes: 0,
                    steps,
                    release: ReleaseTemplate {
                        id: "{{v.mediaId}}".into(),
                        url: "{{v.permalink}}".into(),
                        meta: Value::Null,
                        url_fallback: Some(profile.into()),
                    },
                });
                continue;
            }
            let creation = if carousel {
                let mut body = json!({
                    "media_type": "CAROUSEL",
                    "children": children.join(","),
                    "caption": p.content,
                });
                if !collaborators.is_empty() {
                    body["collaborators"] = json!(serde_json::to_string(&collaborators).unwrap_or_default());
                }
                if made_with_ai {
                    body["is_ai_generated"] = json!(true);
                }
                steps.push(
                    Step::new(
                        "carousel",
                        StepEffect::Safe,
                        me.request("POST", &format!("{ig_user}/media"), false).json(body),
                    )
                    .extract("carousel", "/id"),
                );
                steps.push(me.wait_for("carousel ready", "carousel", RELAY_IMAGE_RUNS));
                wait += RELAY_IMAGE_RUNS;
                "{{v.carousel}}"
            } else {
                "{{v.c0}}"
            };
            steps.push(
                Step::new(
                    "publish",
                    StepEffect::Publish,
                    me.request("POST", &format!("{ig_user}/media_publish"), false)
                        .json(json!({ "creation_id": creation })),
                )
                .extract("mediaId", "/id")
                .classify(blocked.clone()),
            );
            steps.push(
                Step::new(
                    "permalink",
                    StepEffect::Safe,
                    me.request("GET", "{{v.mediaId}}?fields=permalink", true),
                )
                .extract("permalink", "/permalink")
                .optional(),
            );
            parts.segments.push(Segment {
                post_id: p.post_id.clone(),
                delay_minutes: 0,
                steps,
                release: ReleaseTemplate {
                    id: "{{v.mediaId}}".into(),
                    url: "{{v.permalink}}".into(),
                    meta: Value::Null,
                    url_fallback: Some(profile.into()),
                },
            });
        }
        parts.wait_minutes = wait * 2;
        Ok(parts)
    }
}

// ------------------------------------------------------------------ helpers

fn is_image(m: &MediaFile) -> bool {
    matches!(
        m.mime.as_str(),
        "image/jpeg" | "image/png" | "image/gif" | "image/webp"
    )
}

fn needs_conversion(m: &MediaFile) -> bool {
    is_image(m) && m.mime != "image/jpeg"
}

/// Decodes any supported image and encodes it as JPEG. Transparent pixels
/// are put on white (JPEG has no transparency); an animated GIF keeps its
/// first frame.
pub fn to_jpeg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = image::RgbImage::new(w, h);
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let on_white = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([on_white(p[0]), on_white(p[1]), on_white(p[2])]));
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn containers(pending: &Value) -> Vec<String> {
    pending["containers"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn profile_url(s: &Secrets) -> String {
    format!(
        "https://www.instagram.com/{}",
        s.get(USERNAME).and_then(Value::as_str).unwrap_or_default()
    )
}

/// Stores the long-lived token: `expiresAt` (when the core refreshes) a week
/// before the real expiry, `tokenExpiresAt` the real one.
fn write_token(s: &mut Secrets, t: &TokenSet, now: DateTime<Utc>) {
    let life = t.expires_in.unwrap_or(DEFAULT_LIFETIME_SECONDS);
    let real = now.timestamp() + life;
    s.insert(oauth::ACCESS_TOKEN.into(), json!(t.access_token));
    s.insert(TOKEN_EXPIRES_AT.into(), json!(real));
    s.insert(
        oauth::EXPIRES_AT.into(),
        json!(real - REFRESH_AHEAD_SECONDS.min(life / 2)),
    );
}

/// The permissions a sign-in reported, if it reported them.
fn granted_permissions(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Array(a) => Some(a.iter().filter_map(Value::as_str).map(String::from).collect()),
        Value::String(s) => Some(
            s.split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
        ),
        _ => None,
    }
}

/// Postiz `checkScopes` (instagram.standalone.provider.ts:194-219): every
/// requested permission must have been granted.
fn check_permissions(v: &Value, requested: &[String]) -> Result<(), ProviderError> {
    // Not reported: nothing to check.
    let Some(granted) = granted_permissions(v) else {
        return Ok(());
    };
    let missing: Vec<&str> = requested
        .iter()
        .map(String::as_str)
        .filter(|s| !granted.iter().any(|g| g == s))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(ProviderError::BadBody(format!(
            "Instagram did not grant {}. Sign in again and allow every permission Posta asks for",
            missing.join(" and ")
        )))
    }
}

/// The message in a Meta error body: `error.error_user_msg`,
/// `error.message`, or `error_message` (api.instagram.com).
fn meta_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for p in ["/error/error_user_msg", "/error/message", "/error_message"] {
            if let Some(s) = v.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return s.to_string();
            }
        }
    }
    platform_message(body)
}

/// Code exchange errors (an expired or reused code, a wrong secret).
fn classify_sign_in(body: &str, status: u16) -> Option<Classified> {
    (400..500).contains(&status).then(|| {
        Classified::BadBody(format!("Instagram refused the sign-in: {}", meta_message(body)))
    })
}

/// `ig_refresh_token` errors: the token is expired or revoked, so only a new
/// sign-in helps.
fn classify_refresh(body: &str, status: u16) -> Option<Classified> {
    (400..500).contains(&status).then(|| {
        Classified::Disconnect(format!(
            "Instagram refused to renew the sign-in ({}). Sign in again from Posta",
            meta_message(body)
        ))
    })
}

/// Postiz `handleErrors` (instagram.provider.ts:126-471), in the same order,
/// mapped onto Posta's classes. Differences: Postiz's `refresh-token` cases
/// that a refresh can't fix (revoked token, invalidated session, personal
/// account) are `Disconnect` here, with the same message; an expired session
/// (code 190, subcode 463) is `RefreshToken` instead of the "missing
/// permissions" text Postiz's `190,` rule gives it; the daily-limit text
/// (2207042) says 100 posts, the limit Meta documents for Instagram Login;
/// the `(#200)` text no longer mentions a Facebook Page; Facebook-only trial
/// reel and collaborator texts are kept as they are. Anything else in 4xx
/// (except 401 and 429) is `BadBody` with Meta's message.
pub fn classify(body: &str, status: u16) -> Option<Classified> {
    let has = |s: &str| body.contains(s);
    let lower = body.to_lowercase();
    let bad = |s: &str| Some(Classified::BadBody(s.into()));
    // Postiz: retry. The answer does not say whether the request was
    // carried out, so a publish is never sent again on it.
    if has("An unknown error occurred") {
        return Some(Classified::Unclear(
            "Instagram had an unknown error".into(),
        ));
    }
    if has("2207081") {
        return bad("This account doesn't support Trial Reels");
    }
    if has("2207078") {
        return bad("Instagram Trial Reel publish limit reached for this account, please try again later or publish the post as a regular Reel");
    }
    if has("REVOKED_ACCESS_TOKEN") || has("\"error_subcode\":33") {
        return Some(Classified::Disconnect(
            "Something is wrong with your connected Instagram user, please sign in again from Posta"
                .into(),
        ));
    }
    if lower.contains("the user is not an instagram business") {
        return Some(Classified::Disconnect(
            "Your Instagram account is not a professional account. Switch it to Business or Creator, then sign in again from Posta".into(),
        ));
    }
    if lower.contains("session has been invalidated") {
        return Some(Classified::Disconnect(
            "Your Instagram session has been invalidated, this can happen after a password change or a security check by Instagram. Sign in again from Posta".into(),
        ));
    }
    if has("2207050") {
        return bad("Instagram user is restricted");
    }
    if has("2207003") {
        return bad("Timeout downloading media, please try again");
    }
    if has("2207020") {
        return bad("Media expired, please upload again");
    }
    if has("2207032") {
        return bad("Failed to create media, please try again");
    }
    if has("2207053") {
        return bad("Instagram failed to upload the video. If it exceeds Instagram's limits (300MB, 1920px width, 25Mbps bitrate), export a smaller version and try again");
    }
    if has("2207052") {
        return Some(Classified::Retry("Media fetch failed, please try again".into()));
    }
    if has("2207057") {
        return bad("Invalid thumbnail offset for video");
    }
    if has("2207026") {
        return bad("Unsupported video format");
    }
    if has("2207023") {
        return bad("Unknown media type");
    }
    if has("2207006") {
        return bad("Media not found, please upload again");
    }
    if has("2207008") {
        return bad("Media builder expired, please try again");
    }
    if has("2207028") {
        return bad("Carousel validation failed");
    }
    if has("2207010") {
        return bad("Caption is too long");
    }
    if has("2207035") {
        return bad("Product tag positions not supported for videos");
    }
    if has("2207036") {
        return bad("Product tag positions required for photos");
    }
    if has("2207037") {
        return bad("Product tag validation failed");
    }
    if has("2207040") {
        return bad("Too many product tags");
    }
    if has("2207004") {
        return bad("Image is too large");
    }
    if has("2207005") {
        return bad("Unsupported image format");
    }
    if has("2207009") {
        return bad("Aspect ratio not supported, must be between 4:5 to 1.91:1");
    }
    if has("Page request limit reached") {
        return bad("Posting for today is limited, please try again tomorrow");
    }
    if has("2207042") {
        return bad("Instagram allows 100 posts in 24 hours through its API, and this account has reached that limit. Try again later");
    }
    if has("(#200)") {
        return bad("Instagram rejected the post due to missing permissions. Sign in again from Posta and allow every permission it asks for");
    }
    if has("Not enough permissions to post") {
        return bad("Not enough permissions to post");
    }
    if has("36003") {
        return bad("Aspect ratio not supported, must be between 4:5 to 1.91:1");
    }
    if has("You cannot access the app till you log in to") || has("Session key is malformed") {
        return Some(Classified::Disconnect(
            "Instagram requires you to log in at instagram.com and follow its instructions before posting can resume. After that, sign in again from Posta".into(),
        ));
    }
    if has("\"error_subcode\":463") || lower.contains("session has expired") {
        return Some(Classified::RefreshToken(
            "the Instagram sign-in expired".into(),
        ));
    }
    if has("190,") {
        return bad("The account is missing some permissions to perform this action, please sign in again and allow all permissions");
    }
    if has("36001") {
        return bad("Invalid Instagram image resolution max: 1920x1080px");
    }
    if has("2207051") {
        return bad("Instagram blocked your request");
    }
    if has("2207001") {
        return bad("Instagram detected that your post is spam, please try again with different content");
    }
    if has("1772107") {
        return bad("Instagram did not add the comment, the post itself was published. Please try again with different comment text");
    }
    if has("2207082") {
        return Some(Classified::Retry(
            "Instagram could not process this video. If you attached audio to a video that has no sound track, set the original video volume to 0 and try again".into(),
        ));
    }
    if has("2207085") {
        return bad("Instagram could not process the video, please check the video format, duration and resolution and try again");
    }
    if has("2207077") {
        return bad("Instagram Video download failed");
    }
    if has("too little or too many attachments") {
        return bad("Instagram carousel should have between 2 and 20 media attachments");
    }
    if has("2207027") {
        return Some(Classified::Retry(
            "Instagram media was not ready for publishing, please try again".into(),
        ));
    }
    if has("2207018") {
        return bad("One of the collaborators could not be tagged, please check the username is correct, the account is public, and that it allows collaborator invites");
    }
    if has("param collaborators is not allowed") {
        return bad("Collaborators are not allowed for carousel");
    }
    if (400..500).contains(&status) && status != 401 && status != 429 {
        return Some(Classified::BadBody(format!(
            "Instagram refused the request: {}",
            meta_message(body)
        )));
    }
    None
}
