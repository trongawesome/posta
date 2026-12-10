//! `facebook`: Facebook Pages through the Graph API, ported from Postiz's
//! `facebook.provider.ts` (reference/postiz-app/libraries/nestjs-libraries/
//! src/integrations/social/facebook.provider.ts).
//!
//! Sign-in: Facebook Login with the person's own app id and secret, through
//! Posta's HTTPS sign-in page (`docs/bounce/`) (Facebook refuses `http://` redirects once an app is
//! Live, docs/PLATFORM-RULES.md). The code is exchanged for a short-lived user
//! token, which is exchanged for a long-lived one, as Postiz does. The person
//! then picks a Page; the channel keeps that Page's access token.
//!
//! Publishing differs from Postiz on purpose: Postiz hands Facebook a media
//! URL to fetch, a desktop app has no public URL, so media is uploaded as
//! bytes: photos as multipart (`source`), the video through the Resumable
//! Upload API (`/{app-id}/uploads`, then `/{page-id}/videos` with
//! `fbuploader_video_file_chunk`).
//!
//! Endpoints and the Graph API version were checked against
//! developers.facebook.com on 2026-12-10 (Graph API changelog: v27.0 is the
//! latest, released 2026-11-04; Pages API posts guide; page/photos reference;
//! Video API publishing guide; object/comments reference; long-lived token
//! guide). Not tested against a live account.
//!
//! | Request | Used for |
//! |---|---|
//! | `GET  /oauth/access_token?client_id&redirect_uri&client_secret&code` | code -> short-lived user token |
//! | `GET  /oauth/access_token?grant_type=fb_exchange_token&...` | -> long-lived user token |
//! | `GET  /me/permissions` | check every requested permission was granted; the list is kept |
//! | `GET  /me?fields=id,name,picture` | the signed-in person |
//! | `GET  /me/accounts?fields=id,username,name,access_token,picture.type(large)&limit=100` | the Pages to choose from |
//! | `POST /{page-id}/photos` (multipart `source`, `published=false`) | photo upload, attached to a feed post |
//! | `POST /{page-id}/feed` (JSON) | text, link and photo posts |
//! | `POST /{app-id}/uploads`, `POST /upload:{session}` | resumable video upload |
//! | `POST graph-video /{page-id}/videos` (multipart) | publish the video |
//! | `POST /{object-id}/comments` | thread replies |

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::insights;
use crate::analytics::{
    Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsPoint, AnalyticsSupport,
};
use super::{
    AccountDetails, Connected, GRANTED_SCOPES, MediaFile, OutgoingPost, Provider,
    ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, ReplyTo, Secrets,
    ValidationContext, lacks_permission,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    AccountOption, FieldKind, FieldSpec, PlatformScheduling, ProviderInfo, ScopeOption,
    SettingField, SettingKind,
};

pub const ID: &str = "facebook";
/// Postiz pins v25.0; v27.0 is the current version on developers.facebook.com
/// (Graph API changelog, checked 2026-12-10).
pub const GRAPH_VERSION: &str = "v27.0";
/// Postiz `maxLength()`.
pub const MAX_LENGTH: usize = 63206;
/// Postiz stores the long-lived token as expiring in 59 days (Facebook says
/// "about 60 days"); the core refreshes ahead of `expiresAt`, and the refresh
/// asks for a reconnect.
pub const TOKEN_DAYS: i64 = 59;
/// page/photos reference: "Files can not exceed 10MB."
pub const MAX_PHOTO_BYTES: u64 = 10 * 1024 * 1024;
/// What publishing to a Page needs, always asked for and checked after
/// sign-in. `pages_show_list` lists the Pages (`/me/accounts`; Pages API
/// "Get Started" lists it with the others). `pages_manage_posts` and
/// `pages_read_engagement` publish.
pub const SCOPES: &[&str] = &[
    "pages_show_list",
    "pages_manage_posts",
    "pages_read_engagement",
];
/// The sign-in choice that adds [`COMMENT_SCOPES`].
pub const COMMENTS_OPTION: &str = "comments";
/// Asked for only with the `comments` choice. `pages_manage_engagement`
/// posts thread replies, which are comments on the Page post (Graph API
/// `/{object-id}/comments` reference, "Publishing": "The
/// `pages_manage_engagement` permission"). Meta refuses the whole sign-in
/// ("Invalid Scopes") when a requested permission is not added to the app,
/// and refuses `pages_manage_engagement` unless `pages_read_user_content` is
/// added too (live test, 2026-12-10), so both are optional.
pub const COMMENT_SCOPES: &[&str] = &["pages_manage_engagement", "pages_read_user_content"];
/// The permission a thread reply (a comment) needs.
pub const COMMENT_PERMISSION: &str = "pages_manage_engagement";
/// The sign-in choice that adds [`INSIGHTS_SCOPES`] (statistics).
pub const ANALYTICS_OPTION: &str = "analytics";
/// Asked for only with the `analytics` choice. Page and post insights need
/// `read_insights` with `pages_read_engagement` (always asked for); Postiz
/// always asks for it (facebook.provider.ts:79-86). Optional here because
/// Meta refuses the whole sign-in when a requested permission is not added
/// to the app.
pub const INSIGHTS_SCOPES: &[&str] = &["read_insights"];
/// Postiz `analyticsDays` (facebook.provider.ts:1243-1245).
pub const ANALYTICS_DAYS: &[u32] = &[7, 30, 90];
const PHOTO_TYPES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/bmp",
    "image/tiff",
];

/// Postiz `reactionNames` (facebook.provider.ts:40-47).
const REACTION_NAMES: &[(&str, &str)] = &[
    ("like", "Like"),
    ("love", "Love"),
    ("haha", "Haha"),
    ("wow", "Wow"),
    ("sorry", "Sad"),
    ("anger", "Angry"),
];
/// Postiz `clickNames` (facebook.provider.ts:50-55).
const CLICK_NAMES: &[(&str, &str)] = &[
    ("link clicks", "Link clicks"),
    ("photo view", "Photo views"),
    ("video play", "Video plays"),
    ("other clicks", "Other clicks"),
];

/// Where the requests go. Tests point all three at local servers.
#[derive(Debug, Clone)]
pub struct Hosts {
    /// `https://www.facebook.com` (the sign-in dialog).
    pub www: String,
    /// `https://graph.facebook.com`.
    pub graph: String,
    /// `https://graph-video.facebook.com` (video publishing).
    pub graph_video: String,
}

impl Default for Hosts {
    fn default() -> Self {
        Self {
            www: "https://www.facebook.com".into(),
            graph: "https://graph.facebook.com".into(),
            graph_video: "https://graph-video.facebook.com".into(),
        }
    }
}

pub struct Facebook {
    http: HttpClient,
    hosts: Hosts,
    bounce_url: String,
}

/// Always registered. Sign-in goes through Posta's sign-in page, whose
/// address the core fills in (`ProviderInfo.oauth.signInPageMissing` and
/// `Error::SignInPageMissing` when it is turned off).
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Facebook::new(env.http.clone(), Hosts::default(), "")))
}

impl Facebook {
    /// `bounce_url` is the HTTPS page Facebook redirects to; empty means
    /// Posta's sign-in page as configured in the core.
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
        format!("{}/{GRAPH_VERSION}{path}", self.hosts.graph)
    }

    fn spec(&self) -> OAuthSpec {
        let mut spec = login_spec(&self.hosts, &self.bounce_url, SCOPES);
        spec.optional_scopes.push(ScopeOption {
            key: COMMENTS_OPTION.into(),
            label: "Also post thread replies as comments".into(),
            hint: "Thread replies become comments from the Page. Add pages_manage_engagement and pages_read_user_content to your app first, or Facebook refuses the sign-in.".into(),
            scopes: COMMENT_SCOPES.iter().map(|s| s.to_string()).collect(),
        });
        spec.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Posta reads the Page's views, engagement and follows, and each post's statistics. Add read_insights to your app first, or Facebook refuses the sign-in.".into(),
            scopes: INSIGHTS_SCOPES.iter().map(|s| s.to_string()).collect(),
        });
        spec
    }

    /// One insights read with the Page token (no retries).
    async fn insights(
        &self,
        path: &str,
        token: &str,
        query: &[(&str, String)],
    ) -> Result<Value, AnalyticsError> {
        let url = self.graph(path);
        insights::read(&self.http, "Facebook", insights::meta_pre, classify, |c| {
            c.get(&url).query(query).query(&[("access_token", token)])
        })
        .await
    }

    /// Postiz `postAnalytics` for a feed post (facebook.provider.ts:1331-1405).
    async fn feed_post_insights(
        &self,
        token: &str,
        post_id: &str,
        today: &str,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = self
            .insights(
                &format!("/{post_id}/insights"),
                token,
                &[(
                    "metric",
                    "post_total_media_view_unique,post_reactions_by_type_total,post_clicks,post_clicks_by_type".into(),
                )],
            )
            .await?;
        let mut out = Vec::new();
        for m in v["data"].as_array().cloned().unwrap_or_default() {
            let value = &m["values"][0]["value"];
            if value.is_null() {
                continue;
            }
            let single = |label: &str| {
                AnalyticsMetric::single(label, Aggregation::Sum, today, insights::number(value))
            };
            let metric = match m["name"].as_str().unwrap_or_default() {
                "post_total_media_view_unique" => single("Impressions"),
                "post_clicks" => single("Clicks"),
                "post_clicks_by_type" if value.is_object() => {
                    let mut c = single("Clicks by Type");
                    c.breakdowns =
                        insights::to_breakdown("Click type", &insights::pairs(value), CLICK_NAMES);
                    c
                }
                "post_reactions_by_type_total" if value.is_object() => {
                    let mut c = single("Reactions");
                    c.breakdowns =
                        insights::to_breakdown("Reaction", &insights::pairs(value), REACTION_NAMES);
                    c
                }
                _ => continue,
            };
            out.push(metric);
        }
        Ok(out)
    }

    /// Postiz `videoPostAnalytics` (facebook.provider.ts:1407-1520): videos
    /// and reels have no `insights` edge, only `video_insights`; a node
    /// without it (a story) has no statistics.
    async fn video_insights(
        &self,
        token: &str,
        video_id: &str,
        today: &str,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = match self
            .insights(
                &format!("/{video_id}/video_insights"),
                token,
                &[(
                    "metric",
                    "total_video_views,total_video_reactions_by_type_total,fb_reels_total_plays,post_video_likes_by_reaction_type,post_video_social_actions".into(),
                )],
            )
            .await
        {
            Ok(v) => v,
            // 1440-1450: the expected answer for a node without the edge.
            Err(AnalyticsError::Provider(ProviderError::BadBody(m)))
                if m.to_lowercase().contains("nonexisting field") =>
            {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for m in v["data"].as_array().cloned().unwrap_or_default() {
            let value = &m["values"][0]["value"];
            if value.is_null() {
                continue;
            }
            let single = |label: &str| {
                AnalyticsMetric::single(label, Aggregation::Sum, today, insights::number(value))
            };
            let metric = match m["name"].as_str().unwrap_or_default() {
                "total_video_views" => single("Views"),
                "fb_reels_total_plays" => single("Plays"),
                "total_video_reactions_by_type_total" | "post_video_likes_by_reaction_type"
                    if value.is_object() =>
                {
                    let mut c = single("Reactions");
                    c.breakdowns =
                        insights::to_breakdown("Reaction", &insights::pairs(value), REACTION_NAMES);
                    c
                }
                "post_video_social_actions" if value.is_object() => {
                    let mut c = single("Engagement");
                    c.breakdowns = insights::to_breakdown("Action", &insights::pairs(value), &[]);
                    c
                }
                _ => continue,
            };
            out.push(metric);
        }
        Ok(out)
    }

    async fn get(&self, url: &str, query: &[(&str, &str)]) -> Result<Value, ProviderError> {
        graph_get(&self.http, classify, url, query).await
    }

    /// Every Page in `/me/accounts` (see [`pages`]).
    async fn pages(&self, user_token: &str) -> Result<Vec<Value>, ProviderError> {
        pages(
            &self.http,
            &self.hosts,
            user_token,
            "id,username,name,access_token,picture.type(large)",
        )
        .await
    }

    /// Uploads one photo unpublished (Postiz `postNonStory`, which posts
    /// `{url, published: false}` as JSON; here the bytes go as multipart).
    /// A photo for a scheduled post must be `temporary` (page/photos ref).
    async fn upload_photo(
        &self,
        ctx: &ProviderContext,
        page: &str,
        token: &str,
        m: &MediaFile,
        scheduled: bool,
    ) -> Result<String, ProviderError> {
        let bytes = ctx.media_bytes(m).await?;
        let name = file_name(m);
        let url = self.graph(&format!("/{page}/photos"));
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                let mut form = reqwest::multipart::Form::new()
                    .text("published", "false")
                    .part("source", file_part(&bytes, &name, &m.mime));
                if scheduled {
                    form = form.text("temporary", "true");
                }
                c.post(&url)
                    .query(&[("access_token", token)])
                    .multipart(form)
            })
            .await?;
        v["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| ProviderError::BadBody("Facebook did not accept the photo".into()))
    }

    async fn publish_feed(
        &self,
        ctx: &ProviderContext,
        page: &str,
        token: &str,
        post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        let scheduled = ctx.scheduled_for();
        let mut photos = Vec::new();
        for m in &post.media {
            let id = self
                .upload_photo(ctx, page, token, m, scheduled.is_some())
                .await?;
            photos.push(json!({ "media_fbid": id }));
        }
        // Postiz postNonStory `publishFeed`: attached_media, link, message,
        // published.
        let mut body = json!({ "message": post.content });
        if !photos.is_empty() {
            body["attached_media"] = Value::Array(photos);
        }
        if let Some(link) = setting(post, "url") {
            body["link"] = json!(link);
        }
        schedule_fields(&mut body, scheduled);
        let url = self.graph(&format!("/{page}/feed"));
        let v: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| {
                c.post(&url)
                    .query(&[("access_token", token), ("fields", "id,permalink_url")])
                    .json(&body)
            })
            .await?;
        release(&v, |id| format!("https://www.facebook.com/{id}"))
    }

    /// Resumable Upload API (Video API publishing guide): start a session on
    /// the app, send the bytes, then publish the handle on the Page.
    async fn publish_video(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        page: &str,
        token: &str,
        post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        let m = &post.media[0];
        let app_id = AppCredentials::from_secrets(secrets)
            .map(|a| a.client_id().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Disconnected(
                    "the stored Facebook sign-in has no app id; reconnect the channel".into(),
                )
            })?;
        // The guide starts the session with the user token; fall back to the
        // Page token for channels that have none.
        let user_token = secrets
            .get("userAccessToken")
            .and_then(Value::as_str)
            .unwrap_or(token)
            .to_string();
        let bytes = ctx.media_bytes(m).await?;
        let length = bytes.len().to_string();
        let name = file_name(m);

        let start_url = self.graph(&format!("/{app_id}/uploads"));
        let session: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.post(&start_url).query(&[
                    ("file_name", name.as_str()),
                    ("file_length", length.as_str()),
                    ("file_type", m.mime.as_str()),
                    ("access_token", user_token.as_str()),
                ])
            })
            .await?;
        let session_id = session["id"].as_str().ok_or_else(|| {
            ProviderError::BadBody("Facebook did not start the video upload".into())
        })?;

        let upload_url = self.graph(&format!("/{session_id}"));
        let uploaded: Value = self
            .http
            .send_json(Effect::Safe, classify, |c| {
                c.post(&upload_url)
                    .header("Authorization", format!("OAuth {user_token}"))
                    .header("file_offset", "0")
                    .body(bytes.clone())
            })
            .await?;
        let handle = uploaded["h"]
            .as_str()
            .ok_or_else(|| {
                ProviderError::BadBody("Facebook did not accept the video upload".into())
            })?
            .to_string();

        // Postiz posts `{file_url, description, title?, published: true}` to
        // `/{page}/videos` (facebook.provider.ts postNonStory).
        let mut fields: Vec<(&str, String)> = vec![
            ("access_token", token.to_string()),
            ("description", post.content.clone()),
            ("fbuploader_video_file_chunk", handle),
        ];
        if let Some(title) = setting(post, "title") {
            fields.push(("title", title));
        }
        match ctx.scheduled_for() {
            // Unverified for the resumable flow: `published` and
            // `scheduled_publish_time` are documented on page/videos but the
            // Video API publishing guide's example does not show them.
            Some(at) => {
                fields.push(("published", "false".into()));
                fields.push(("scheduled_publish_time", at.timestamp().to_string()));
            }
            None => fields.push(("published", "true".into())),
        }
        let url = format!(
            "{}/{GRAPH_VERSION}/{page}/videos",
            self.hosts.graph_video
        );
        let v: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| {
                let mut form = reqwest::multipart::Form::new();
                for (k, val) in &fields {
                    form = form.text(k.to_string(), val.clone());
                }
                c.post(&url).multipart(form)
            })
            .await?;
        // Postiz: releaseURL `https://www.facebook.com/reel/{id}`.
        let id = v["id"].as_str().ok_or_else(|| {
            ProviderError::Unknown("Facebook accepted the video but returned no id".into())
        })?;
        Ok(Release {
            id: id.into(),
            url: format!("https://www.facebook.com/reel/{id}"),
            meta: Value::Null,
        })
    }
}

// ------------------------------------------- Facebook Login, shared with
// `instagram-facebook` (Postiz's `instagram` provider signs in the same way).

/// The Facebook Login dialog through Posta's sign-in page. Postiz joins
/// scopes with "," and asks again for declined permissions with
/// `auth_type=rerequest` (facebook.provider.ts and instagram.provider.ts
/// generateAuthUrl).
pub(crate) fn login_spec(hosts: &Hosts, bounce_url: &str, scopes: &[&str]) -> OAuthSpec {
    let mut spec = OAuthSpec::new(
        &format!("{}/{GRAPH_VERSION}/dialog/oauth", hosts.www),
        &format!("{}/{GRAPH_VERSION}/oauth/access_token", hosts.graph),
        scopes,
        Pkce::None,
        RedirectStyle::Bounce {
            url: bounce_url.into(),
            path: "/callback".into(),
        },
    );
    spec.scope_separator = ",".into();
    spec.extra_auth_params
        .push(("auth_type".into(), "rerequest".into()));
    spec
}

pub(crate) async fn graph_get(
    http: &HttpClient,
    classify: fn(&str, u16) -> Option<Classified>,
    url: &str,
    query: &[(&str, &str)],
) -> Result<Value, ProviderError> {
    http.send_json(Effect::Safe, classify, |c| c.get(url).query(query))
        .await
}

/// Postiz `authenticate` (facebook.provider.ts; instagram.provider.ts:521-543):
/// the code for a short-lived user token, then that for a long-lived one
/// (`fb_exchange_token`), stored as valid for 59 days.
pub(crate) async fn exchange_long_lived(
    http: &HttpClient,
    spec: &OAuthSpec,
    app: &AppCredentials,
    code: &str,
    redirect_uri: &str,
) -> Result<TokenSet, ProviderError> {
    let secret = app.client_secret().ok_or_else(|| {
        ProviderError::BadBody("Enter the App secret of your Facebook app".into())
    })?;
    let short = graph_get(
        http,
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
    let short = TokenSet::from_json(short)?;
    let long = graph_get(
        http,
        classify,
        &spec.token_url,
        &[
            ("grant_type", "fb_exchange_token"),
            ("client_id", app.client_id()),
            ("client_secret", secret),
            ("fb_exchange_token", &short.access_token),
        ],
    )
    .await?;
    let mut long = TokenSet::from_json(long)?;
    long.refresh_token = None;
    long.expires_in = Some(TOKEN_DAYS * 24 * 3600);
    Ok(long)
}

/// The permissions the person granted (`GET /me/permissions`, status
/// `granted`), as Postiz reads them before `checkScopes`.
pub(crate) async fn granted_permissions(
    http: &HttpClient,
    hosts: &Hosts,
    token: &str,
) -> Result<Vec<String>, ProviderError> {
    let perms = graph_get(
        http,
        classify,
        &format!("{}/{GRAPH_VERSION}/me/permissions", hosts.graph),
        &[("access_token", token)],
    )
    .await?;
    Ok(perms["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|p| p["status"] == "granted")
                .filter_map(|p| p["permission"].as_str())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default())
}

/// Every Page in `/me/accounts` with `fields`, following `paging.next`.
/// Pages listed without an `access_token` were not granted to the app
/// (Postiz marks them `not_granted`); they are kept so `select_account` can
/// say so.
pub(crate) async fn pages(
    http: &HttpClient,
    hosts: &Hosts,
    user_token: &str,
    fields: &str,
) -> Result<Vec<Value>, ProviderError> {
    let mut out: Vec<Value> = Vec::new();
    let first = format!("{}/{GRAPH_VERSION}/me/accounts", hosts.graph);
    let mut v = graph_get(
        http,
        classify,
        &first,
        &[
            ("fields", fields),
            ("limit", "100"),
            ("access_token", user_token),
        ],
    )
    .await?;
    for _ in 0..50 {
        for p in v["data"].as_array().cloned().unwrap_or_default() {
            if !out.iter().any(|o| o["id"] == p["id"]) {
                out.push(p);
            }
        }
        match v["paging"]["next"].as_str() {
            // `next` is a full URL with the token and fields already in it.
            Some(next) => v = graph_get(http, classify, next, &[]).await?,
            None => break,
        }
    }
    // Seen live (2026-12-10): with Facebook Login for Business,
    // `/me/accounts` can come back empty although the sign-in covers a Page.
    // The token's own description (`debug_token` `granular_scopes`) still
    // names the Pages it covers, and each can be read by id. Any failure
    // here leaves the list as Facebook gave it.
    if !out.is_empty() {
        return Ok(out);
    }
    let debug = graph_get(
        http,
        classify,
        &format!("{}/{GRAPH_VERSION}/debug_token", hosts.graph),
        &[("input_token", user_token), ("access_token", user_token)],
    )
    .await
    .unwrap_or(Value::Null);
    let covered: Vec<String> = debug["data"]["granular_scopes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| g["scope"] == "pages_show_list")
        .flat_map(|g| g["target_ids"].as_array().cloned().unwrap_or_default())
        .filter_map(|id| id.as_str().map(String::from))
        .collect();
    for id in covered {
        if out.iter().any(|o| o["id"] == id.as_str()) {
            continue;
        }
        let page = graph_get(
            http,
            classify,
            &format!("{}/{GRAPH_VERSION}/{id}", hosts.graph),
            &[("fields", fields), ("access_token", user_token)],
        )
        .await
        .unwrap_or(Value::Null);
        if page["id"].is_string() {
            out.push(page);
        }
    }
    Ok(out)
}

/// Postiz `handleErrors` (facebook.provider.ts), in the same order, mapped to
/// Posta's classes:
///
/// * Postiz `refresh-token` -> `Disconnect`: Facebook tokens can't be
///   refreshed (Postiz `refreshToken` returns empty tokens), so the outcome is
///   the same as RefreshToken + failed refresh, and the message survives.
/// * `bad-body` -> `BadBody`, `retry` -> `Retry`.
///
/// Additions: a 4xx Facebook did not classify keeps Facebook's own
/// `error.message` (Posta's generic `platform_message` does not read
/// Facebook's nested `{error: {message}}`).
pub fn classify(body: &str, status: u16) -> Option<Classified> {
    let has = |s: &str| body.contains(s);
    let subcode = |n: u32| {
        regex::Regex::new(&format!(r#""error_subcode":\s*{n}\b"#))
            .map(|r| r.is_match(body))
            .unwrap_or(false)
    };
    let reconnect = |m: &str| Some(Classified::Disconnect(m.into()));
    let bad = |m: &str| Some(Classified::BadBody(m.into()));

    if has("Error validating access token") {
        return reconnect(
            "Facebook no longer accepts this sign-in. Reconnect the Facebook Page channel",
        );
    }
    if has("REVOKED_ACCESS_TOKEN") {
        return reconnect(
            "Access to Facebook was revoked. Reconnect the Facebook Page channel",
        );
    }
    if has("Unpublished posts must be posted to a page as the page itself") {
        return reconnect(
            "Posta is not allowed to publish as this Page. Reconnect the channel and select the Page on Facebook's screen",
        );
    }
    if has("(#200)") {
        return bad(
            "Facebook rejected the post due to missing permissions. Make sure your Facebook account has full content access to the Page, then reconnect the channel",
        );
    }
    if has("1366046") {
        return bad("Photos should be smaller than 4 MB and saved as JPG or PNG");
    }
    if has("1390008") {
        return Some(Classified::Retry(
            "Facebook says you are posting too fast; Posta will try again shortly".into(),
        ));
    }
    if has("1346003") {
        return bad("Facebook flagged the content as abusive");
    }
    if has("1404006") {
        return bad(
            "Facebook requires a security check before posting. Log in at facebook.com, complete it, then try again",
        );
    }
    if has("2069019") {
        return bad("Facebook could not read the media file");
    }
    if has("1404102") {
        return bad("Facebook says the content violates its Community Standards");
    }
    if has("1404078") {
        return reconnect(
            "Facebook needs you to authorize publishing on this Page again. Reconnect the channel",
        );
    }
    if has("1366051") {
        return bad("These photos were already posted");
    }
    if has("1609008") {
        return bad("Facebook does not allow posting facebook.com links");
    }
    if has("2061006") {
        return bad("A link in the post is not a valid web address");
    }
    if has("1349125") {
        return bad("Facebook says the content format is invalid");
    }
    if has("1404112") {
        return bad(
            "For security reasons Facebook has limited your account for a few days",
        );
    }
    if has("Name parameter too long") {
        return bad("The post is too long for Facebook");
    }
    if has("1363047") || has("1609010") {
        return bad("Facebook's service was temporarily unavailable. Try again later");
    }
    if has("4854002") {
        return bad(
            "Confirm your identity before you can publish as this Page. Open the Facebook app on your phone and follow the instructions",
        );
    }
    if has("(#100) No permission to publish the video") {
        return bad("Facebook says there is no permission to publish the video");
    }
    if subcode(459) {
        return bad(
            "Facebook is asking you to resolve a security check. Log in at facebook.com, complete it, then try again",
        );
    }
    if subcode(492) {
        return bad(
            "Your Facebook user no longer has a role on this Page. Ask a Page admin to grant you a role, then reconnect the channel",
        );
    }
    if has("must be granted before impersonating") {
        return reconnect(
            "Facebook Page permissions are missing. Reconnect the channel and allow every permission",
        );
    }
    if subcode(33) && has("does not exist") {
        return bad(
            "The Facebook Page or post this was targeting no longer exists. Reconnect the channel and schedule again",
        );
    }
    if has("Sorry, something went wrong") {
        return Some(Classified::Retry(
            "Facebook is temporarily unavailable".into(),
        ));
    }
    // Postiz matches the bare text "490" anywhere in the body, which also
    // hits ids and timestamps; only the subcode is matched here.
    if subcode(490) {
        return reconnect("The Facebook sign-in expired. Reconnect the Facebook Page channel");
    }
    if status == 401 {
        return bad("Facebook refused the request with an unknown error. Try again later");
    }
    // Anything else follows the shared rules; `http::platform_message` reads
    // Facebook's nested `{"error": {"message"}}`.
    None
}

fn schedule_fields(body: &mut Value, at: Option<DateTime<Utc>>) {
    match at {
        // Pages API posts guide: `published=false` with
        // `scheduled_publish_time`, 10 minutes to 30 days ahead.
        Some(at) => {
            body["published"] = json!(false);
            body["scheduled_publish_time"] = json!(at.timestamp());
        }
        None => body["published"] = json!(true),
    }
}

fn release(v: &Value, fallback: impl Fn(&str) -> String) -> Result<Release, ProviderError> {
    let id = v["id"].as_str().ok_or_else(|| {
        ProviderError::Unknown("Facebook accepted the post but returned no id".into())
    })?;
    Ok(Release {
        id: id.into(),
        url: v["permalink_url"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| fallback(id)),
        meta: Value::Null,
    })
}

fn setting(post: &OutgoingPost, key: &str) -> Option<String> {
    post.settings
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn file_name(m: &MediaFile) -> String {
    m.path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("media")
        .to_string()
}

fn file_part(bytes: &[u8], name: &str, mime: &str) -> reqwest::multipart::Part {
    let part = reqwest::multipart::Part::bytes(bytes.to_vec()).file_name(name.to_string());
    part.mime_str(mime)
        .unwrap_or_else(|_| reqwest::multipart::Part::bytes(bytes.to_vec()).file_name(name.to_string()))
}

fn is_video(m: &MediaFile) -> bool {
    m.mime.starts_with("video/")
}

fn page_of(s: &Secrets) -> Result<String, ProviderError> {
    s.get("pageId")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            ProviderError::Disconnected(
                "the stored Facebook sign-in has no Page; reconnect the channel".into(),
            )
        })
}

fn check_photo(m: &MediaFile) -> Result<(), String> {
    if !PHOTO_TYPES.contains(&m.mime.as_str()) {
        return Err(format!(
            "Facebook accepts JPEG, PNG, GIF, BMP and TIFF photos, not {}",
            m.mime
        ));
    }
    if let Ok(meta) = std::fs::metadata(&m.path)
        && meta.len() > MAX_PHOTO_BYTES
    {
        return Err("Facebook photos can be at most 10 MB".into());
    }
    Ok(())
}

#[async_trait]
impl Provider for Facebook {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "Facebook Page".into(),
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, Some("App ID")),
                FieldSpec::new(
                    "client_secret",
                    "Client secret",
                    FieldKind::Password,
                    Some("App secret"),
                ),
            ],
            max_length: MAX_LENGTH,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    /// Postiz runs up to 500 Facebook jobs at once; a desktop app sends a few.
    fn max_concurrent(&self) -> usize {
        4
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        Some(PlatformScheduling {
            min_lead_minutes: 10,
            max_lead_minutes: 30 * 24 * 60,
        })
    }

    /// Postiz `FacebookDto`: `url` and `title`. Not ported: `post_type`
    /// (stories), `text_format_preset_id`, `made_with_ai`.
    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new("url", "Link", SettingKind::Text).hint(
                "Shown as a preview card; Facebook ignores it on posts with photos",
            ),
            SettingField::new("title", "Video title", SettingKind::Text)
                .hint("Used only for video posts"),
        ]
    }

    /// Characters (Postiz `maxLength`); the core checks the limit.
    fn length_rule(&self) -> String {
        "Unicode characters (code points)".into()
    }

    fn text_length(&self, text: &str) -> usize {
        text.chars().count()
    }

    /// Replies are comments: a channel known to lack the comment permission
    /// can't take them (channels with nothing recorded let Facebook decide).
    fn validate_with(&self, ctx: &ValidationContext, post: &OutgoingPost) -> Result<(), String> {
        if ctx.is_reply && lacks_permission(ctx, COMMENT_PERMISSION) {
            return Err("thread replies are posted as comments, and this channel was connected without permission to comment. Reconnect it in Channels with \"Also post thread replies as comments\" turned on, or remove the replies".into());
        }
        self.validate(post, ctx.is_reply)
    }

    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err("the post is empty".into());
        }
        let videos: Vec<&MediaFile> = post.media.iter().filter(|m| is_video(m)).collect();
        if is_reply {
            if !videos.is_empty() {
                return Err("Facebook comments can't contain a video".into());
            }
            if post.media.len() > 1 {
                return Err("a Facebook comment can have at most one photo".into());
            }
        } else if !videos.is_empty() {
            if post.media.len() > 1 {
                return Err("a Facebook post can have one video, or photos, but not both".into());
            }
            if videos[0].mime != "video/mp4" {
                return Err("Facebook videos must be MP4 files".into());
            }
        }
        for m in post.media.iter().filter(|m| !is_video(m)) {
            check_photo(m)?;
        }
        if let Some(link) = setting(post, "url")
            && !(link.starts_with("https://") || link.starts_with("http://"))
        {
            return Err("the link must start with http:// or https://".into());
        }
        Ok(())
    }

    /// Postiz `authenticate`: the code for a short-lived token, then that for
    /// a long-lived one (fb_exchange_token), stored as valid for 59 days.
    async fn exchange_code(
        &self,
        _ctx: &ProviderContext,
        spec: &OAuthSpec,
        app: &AppCredentials,
        code: &str,
        _code_verifier: Option<&str>,
        redirect_uri: &str,
    ) -> Result<TokenSet, ProviderError> {
        let mut long = exchange_long_lived(&self.http, spec, app, code, redirect_uri).await?;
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
        // Postiz `checkScopes(this.scopes, permissions)`.
        let granted = granted_permissions(&self.http, &self.hosts, &token).await?;
        let requested: Vec<String> = match &tokens.scope {
            Some(s) => s
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
            None => SCOPES.iter().map(|s| s.to_string()).collect(),
        };
        let missing: Vec<&str> = requested
            .iter()
            .map(String::as_str)
            .filter(|s| !granted.iter().any(|g| g == s))
            .collect();
        if !missing.is_empty() {
            return Err(ProviderError::BadBody(format!(
                "Facebook did not grant {}. Add the permission to your app if needed, then connect again and approve every permission",
                missing.join(", ")
            )));
        }
        let granted_list: Vec<Value> = granted.iter().map(|g| json!(g)).collect();
        let me = self
            .get(
                &self.graph("/me"),
                &[("fields", "id,name,picture"), ("access_token", &token)],
            )
            .await?;
        let mut secrets = tokens.into_secrets(ctx.now());
        secrets.insert("userAccessToken".into(), json!(token));
        // Kept with the channel (select_account copies these secrets), so a
        // thread can be refused before posting when comments weren't granted.
        secrets.insert(GRANTED_SCOPES.into(), Value::Array(granted_list));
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

    async fn list_accounts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Vec<AccountOption>, ProviderError> {
        Ok(self
            .pages(oauth::access_token(secrets)?)
            .await?
            .iter()
            .map(|p| AccountOption {
                id: p["id"].as_str().unwrap_or_default().into(),
                name: p["name"].as_str().unwrap_or_default().into(),
                username: p["username"].as_str().map(String::from),
                avatar_url: p["picture"]["data"]["url"].as_str().map(String::from),
            })
            .collect())
    }

    /// Postiz `fetchPageInformation`: the chosen Page's own token.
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
            .find(|p| p["id"].as_str() == Some(account_id))
            .ok_or_else(|| {
                ProviderError::BadBody("that Page is not in your Facebook accounts".into())
            })?;
        let Some(page_token) = page["access_token"].as_str() else {
            return Err(ProviderError::BadBody(
                "Your Facebook user has no permission to manage this Page. Ask a Page admin for full content access, then reconnect the channel".into(),
            ));
        };
        let mut s = secrets.clone();
        s.insert(oauth::ACCESS_TOKEN.into(), json!(page_token));
        s.insert("userAccessToken".into(), json!(user_token));
        s.insert("pageId".into(), json!(account_id));
        Ok(Connected {
            account: AccountDetails {
                external_id: account_id.into(),
                name: page["name"].as_str().unwrap_or_default().into(),
                username: page["username"].as_str().map(String::from),
                avatar_url: page["picture"]["data"]["url"].as_str().map(String::from),
            },
            secrets: s,
        })
    }

    /// Postiz `analyticsDays` and `analyticsPreviousPeriod`
    /// (facebook.provider.ts:77-78, 1243-1245).
    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: true,
            posts: true,
            permissions: INSIGHTS_SCOPES.iter().map(|s| s.to_string()).collect(),
            option: Some(ANALYTICS_OPTION.into()),
        })
    }

    /// Postiz `analytics` (facebook.provider.ts:1247-1309): Page insights per
    /// day. The window is `days` long and ends today, or, with an `offset`,
    /// the day before the later window starts.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let page = page_of(secrets)?;
        let back = if offset > 0 { offset + 1 } else { 0 };
        let end = ctx.now() - chrono::Duration::days(back as i64);
        let until = end
            .date_naive()
            .and_hms_opt(23, 59, 59)
            .map(|d| d.and_utc().timestamp())
            .unwrap_or_default();
        let since = (end - chrono::Duration::days(days as i64)).timestamp();
        // page_impressions_unique and friends were retired on 2026-06-15;
        // the Media Views metrics replace them (1259-1265).
        let v = self
            .insights(
                &format!("/{page}/insights"),
                &token,
                &[
                    (
                        "metric",
                        "page_total_media_view_unique,page_media_view,page_post_engagements,page_daily_follows".into(),
                    ),
                    ("period", "day".into()),
                    ("since", since.to_string()),
                    ("until", until.to_string()),
                ],
            )
            .await?;
        Ok(v["data"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|d| {
                let name = d["name"].as_str().unwrap_or_default();
                // 1290-1306.
                let label = match name {
                    "page_total_media_view_unique" => "Page Impressions",
                    "page_post_engagements" => "Posts Engagement",
                    "page_daily_follows" => "Page followers",
                    _ => "Media views",
                };
                // Daily unique viewers double count when days are added.
                let agg = if name == "page_total_media_view_unique" {
                    Aggregation::Average
                } else {
                    Aggregation::Sum
                };
                let points = d["values"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|v| AnalyticsPoint {
                                date: insights::end_day(v),
                                value: insights::number(&v["value"]),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                AnalyticsMetric::new(label, agg, points)
            })
            .collect())
    }

    /// Postiz `postAnalytics` (facebook.provider.ts:1311-1330): the id's
    /// shape says what it is. Feed posts are `{page}_{post}`; videos and
    /// reels are a bare id.
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let today = insights::ymd(ctx.now());
        if release.id.contains('_') {
            self.feed_post_insights(&token, &release.id, &today).await
        } else {
            self.video_insights(&token, &release.id, &today).await
        }
    }

    /// Postiz `refreshToken` returns empty tokens: Facebook sign-ins can't be
    /// renewed without the person, so the channel needs a reconnect.
    async fn refresh_with(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        Err(ProviderError::Disconnected(
            "Facebook sign-ins last about 60 days and can't be renewed automatically. Reconnect the Facebook Page channel".into(),
        ))
    }

    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let page = page_of(secrets)?;
        let release = if post.media.first().is_some_and(is_video) {
            self.publish_video(ctx, secrets, &page, &token, post).await?
        } else {
            self.publish_feed(ctx, &page, &token, post).await?
        };
        Ok(PublishResult::Done(release))
    }

    /// Postiz `comment`: a comment on the previous post of the thread, with
    /// `fields=id,permalink_url`. Postiz sends the photo as `attachment_url`;
    /// here it goes as multipart `source` (object/comments reference).
    async fn comment_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let url = self.graph(&format!("/{}/comments", reply_to.parent.id));
        let query = [("access_token", token.as_str()), ("fields", "id,permalink_url")];
        let v: Value = match post.media.first() {
            None => {
                let body = json!({ "message": post.content });
                self.http
                    .send_json(Effect::Publish, classify, |c| {
                        c.post(&url).query(&query).json(&body)
                    })
                    .await?
            }
            Some(m) => {
                let bytes = ctx.media_bytes(m).await?;
                let name = file_name(m);
                self.http
                    .send_json(Effect::Publish, classify, |c| {
                        let form = reqwest::multipart::Form::new()
                            .text("message", post.content.clone())
                            .part("source", file_part(&bytes, &name, &m.mime));
                        c.post(&url).query(&query).multipart(form)
                    })
                    .await?
            }
        };
        let parent = reply_to.parent.url.clone();
        Ok(PublishResult::Done(release(&v, |_| parent.clone())?))
    }
}
