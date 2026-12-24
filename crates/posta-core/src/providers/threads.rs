//! `threads`: Meta's Threads API, posting to the Threads profile that signs
//! in.
//!
//! Ported from Postiz `threads.provider.ts`
//! (`libraries/nestjs-libraries/src/integrations/social/`): sign-in,
//! refresh, containers, carousels, replies, `handleErrors`, and analytics
//! (`analytics`, `postAnalytics`, behind the optional sign-in choice
//! `analytics`), and the "auto plug" (`threads-autoPlugPost`, a reply once
//! a post passes a number of likes; `plugs.rs`, additions 0.16).
//!
//! Hosts, paths and parameters were checked against Meta's Threads pages on
//! 2026-12-10 (`threads/get-started/get-access-tokens-and-permissions`,
//! `get-started/long-lived-tokens`, `threads/posts`, `reference/publishing`,
//! `reference/user`, `retrieve-and-manage-replies/create-replies`,
//! `troubleshooting`). They use `threads.com` and `graph.threads.com` with
//! `v1.0`; Postiz still uses `www.threads.net` and `graph.threads.net`.
//! Meta's examples send `access_token` as a query parameter (GET) or as a
//! form field (POST); that is what Posta does, not a Bearer header, which the
//! Threads pages do not document.
//!
//! | Step | Request |
//! |---|---|
//! | Sign-in page | `GET https://threads.com/oauth/authorize?...&scope=a,b,c` |
//! | Code exchange | `POST https://graph.threads.com/oauth/access_token` (multipart form) |
//! | Long-lived token | `GET https://graph.threads.com/access_token?grant_type=th_exchange_token` |
//! | Account | `GET /v1.0/me?fields=id,username,name,threads_profile_picture_url` |
//! | Refresh | `GET https://graph.threads.com/refresh_access_token?grant_type=th_refresh_token` |
//! | Container | `POST /v1.0/{user-id}/threads` (form) |
//! | Container status | `GET /v1.0/{container-id}?fields=status,error_message` |
//! | Publish | `POST /v1.0/{user-id}/threads_publish` `creation_id` |
//! | Permalink | `GET /v1.0/{media-id}?fields=id,permalink` |
//! | Latest post / reply | `GET /v1.0/{user-id}/threads` or `/replies` `?fields=id,permalink&limit=1` |
//! | Account statistics | `GET /v1.0/{user-id}/threads_insights?metric=views,likes,replies,reposts,quotes&period=day&since=&until=` |
//! | Post statistics | `GET /v1.0/{media-id}/insights?metric=views,likes,replies,reposts,quotes` |
//!
//! Publishing is asynchronous, for text too (Postiz `postPending`):
//! `publish_with` / `comment_with` create the container (or the carousel's
//! children) and return `Pending`; `check_status` polls; `finalize` creates
//! the carousel parent (then polls again) or calls `threads_publish`. A
//! container is invisible until it is published, so creating one again
//! after a crash is harmless; a container found `PUBLISHED` completes the
//! post instead of publishing it again.
//!
//! Thread replies are Threads replies: each one is a container with
//! `reply_to_id` set to the previous post of the thread (Postiz `comment`,
//! `lastCommentId || postId`), published the same asynchronous way.
//!
//! Always registered. Threads is used with HTTPS redirects only
//! (docs/PLATFORM-RULES.md), so sign-in goes through Posta's sign-in page
//! ([`RedirectStyle::sign_in_page`]).

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient, platform_message};
use super::{
    AccountDetails, Connected, Editor, MediaFile, OutgoingPost, PendingCheck, Provider,
    ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, RemotePost, ReplyTo,
    Secrets, ValidationContext, VideoLimits, parse_time,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use super::insights;
use crate::analytics::{Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use crate::types::{
    FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo, ProviderInfo, ScopeOption,
    SettingField, SettingKind,
};

pub const ID: &str = "threads";
/// The Graph version in Meta's Threads examples (and Postiz).
pub const GRAPH_VERSION: &str = "v1.0";
/// "Text posts are limited to 500 characters" (Meta `threads/posts`;
/// Postiz `maxLength`).
pub const MAX_TEXT: usize = 500;
/// "Carousels are limited to 20 images, videos, or a mix of the two."
pub const MAX_ITEMS: usize = 20;
/// `alt_text`: "up to 1,000 characters" (`reference/publishing`).
pub const MAX_ALT: usize = 1000;
/// "The number of links is restricted to 5 or fewer" (`threads/posts`).
pub const MAX_LINKS: usize = 5;
/// Requested at sign-in; the same as docs/guides/threads.md step 6.
/// `threads_basic` is required for every call, `threads_content_publish`
/// for publishing, and `threads_manage_replies` "for creating replies with
/// the `reply_to_id` parameter" (`create-replies`), which thread replies
/// use. Postiz also asks for `threads_manage_insights` (analytics); Posta
/// asks for it only with the `analytics` choice ([`ANALYTICS_SCOPES`]).
pub const SCOPES: [&str; 3] = [
    "threads_basic",
    "threads_content_publish",
    "threads_manage_replies",
];
/// The sign-in choice that adds [`ANALYTICS_SCOPES`] (statistics).
pub const ANALYTICS_OPTION: &str = "analytics";
/// Postiz always asks for `threads_manage_insights` (threads.provider.ts:31-37);
/// here only with the `analytics` choice, so plain posting never needs it.
pub const ANALYTICS_SCOPES: &[&str] = &["threads_manage_insights"];
/// Postiz `analyticsDays` (threads.provider.ts:775-777).
pub const ANALYTICS_DAYS: &[u32] = &[7, 30];
/// The insights metrics Postiz asks for, account and post alike
/// (threads.provider.ts:793 and 894).
const INSIGHT_METRICS: &str = "views,likes,replies,reposts,quotes";

/// The stored `expiresAt` is this long before the real expiry, so the core's
/// refresh-before-expiry runs during the last week. Meta refreshes only
/// tokens "at least 24 hours old", which a week before day 60 always are.
pub const REFRESH_AHEAD_SECONDS: i64 = 7 * 24 * 3600;
/// Long-lived tokens last 60 days (used when Threads gives no `expires_in`).
pub const DEFAULT_LIFETIME_SECONDS: i64 = 60 * 24 * 3600;
/// Posts sent to Threads at once (Postiz `maxConcurrentJob = 20`).
pub const MAX_CONCURRENT: usize = 20;

/// Secret keys besides the standard OAuth ones.
const USER_ID: &str = "userId";
const USERNAME: &str = "username";
/// The real expiry of the long-lived token (Unix seconds).
const TOKEN_EXPIRES_AT: &str = "tokenExpiresAt";

pub struct Threads {
    http: HttpClient,
    /// `https://threads.com` (sign-in page).
    auth_base: String,
    /// `https://graph.threads.com` (tokens and the API).
    graph_base: String,
    redirect: RedirectStyle,
}

/// Always registered (see the module docs).
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Threads::new(env.http.clone())))
}

impl Threads {
    /// The real hosts, signing in through Posta's sign-in page (the core
    /// fills in its address).
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            auth_base: "https://threads.com".into(),
            graph_base: "https://graph.threads.com".into(),
            redirect: RedirectStyle::sign_in_page(),
        }
    }

    /// Sends every request to `base` instead (tests).
    pub fn with_base(mut self, base: &str) -> Self {
        let b = base.trim_end_matches('/').to_string();
        self.auth_base = b.clone();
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
            &format!("{}/oauth/access_token", self.graph_base),
            &SCOPES,
            Pkce::None,
            self.redirect.clone(),
        );
        // Postiz generateAuthUrl (threads.provider.ts:142) and Meta: "a
        // comma-separated list".
        spec.scope_separator = ",".into();
        spec.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Posta reads your profile's views, likes, replies, reposts and quotes, and those of each post. Add the threads_manage_insights permission to your Threads app first.".into(),
            scopes: ANALYTICS_SCOPES.iter().map(|s| s.to_string()).collect(),
            app: "Meta app".into(),
            steps: super::facebook::meta_use_case_steps(
                super::facebook::THREADS_USE_CASE,
                ANALYTICS_SCOPES,
            ),
            guide_anchor: "threads.md#optional-statistics".into(),
        });
        spec
    }

    /// One statistics read (no retries), `access_token` in the query as
    /// the other Threads calls.
    async fn stats_get(
        &self,
        token: &str,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, AnalyticsError> {
        let url = self.graph(path);
        let mut q: Vec<(&str, String)> = query.to_vec();
        q.push(("access_token", token.to_string()));
        insights::read(&self.http, "Threads", insights::meta_pre, classify, |c| {
            c.get(&url).query(&q)
        })
        .await
    }

    fn graph(&self, path: &str) -> String {
        format!("{}/{GRAPH_VERSION}/{path}", self.graph_base)
    }

    async fn get(&self, token: &str, path: &str, query: &[(&str, &str)]) -> Result<Value, ProviderError> {
        let url = self.graph(path);
        let mut q: Vec<(&str, &str)> = query.to_vec();
        q.push(("access_token", token));
        self.http
            .send_json(Effect::Safe, classify, |c| c.get(&url).query(&q))
            .await
    }

    /// A form POST with `access_token` as the last field (Meta's `curl -d`
    /// examples).
    async fn post_form(
        &self,
        effect: Effect,
        token: &str,
        path: &str,
        fields: &[(String, String)],
    ) -> Result<Value, ProviderError> {
        let url = self.graph(path);
        let body = form_body(fields, token);
        self.http
            .send_json(effect, classify, |c| {
                c.post(&url)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .body(body.clone())
            })
            .await
    }

    /// Creates one container and returns its id. A container is invisible
    /// until published, so this is safe to repeat (`Effect::Safe`).
    async fn create_container(
        &self,
        token: &str,
        user: &str,
        fields: Vec<(String, String)>,
    ) -> Result<String, ProviderError> {
        let v = self
            .post_form(Effect::Safe, token, &format!("{user}/threads"), &fields)
            .await?;
        id_of(&v["id"]).ok_or_else(|| {
            ProviderError::BadBody(format!(
                "Threads did not return a media container ({})",
                platform_message(&v.to_string())
            ))
        })
    }

    /// Postiz `createSingleMediaContent` (threads.provider.ts:267-302).
    async fn media_container(
        &self,
        ctx: &ProviderContext,
        token: &str,
        user: &str,
        m: &MediaFile,
        opts: MediaOpts<'_>,
    ) -> Result<String, ProviderError> {
        let url = ctx.public_url(m).await?;
        let video = is_video(m);
        let mut f = vec![
            kv("media_type", if video { "VIDEO" } else { "IMAGE" }),
            kv(if video { "video_url" } else { "image_url" }, &url),
        ];
        if opts.carousel_item {
            f.push(kv("is_carousel_item", "true"));
        } else {
            f.push(kv("text", opts.text));
            if let Some(r) = opts.reply_to {
                f.push(kv("reply_to_id", r));
            }
            // "Setting it on a carousel item errors" (reference/publishing).
            if opts.made_with_ai {
                f.push(kv("is_made_with_ai", "true"));
            }
        }
        // Documented on reference/publishing; Postiz does not send it.
        if let Some(alt) = m.alt.as_deref().filter(|a| !a.trim().is_empty()) {
            f.push(kv("alt_text", alt));
        }
        self.create_container(token, user, f).await
    }

    /// Creates the containers of one post or reply (Postiz `postPending`,
    /// threads.provider.ts:475-555, and `createThreadContent`).
    async fn start(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: Option<&str>,
    ) -> Result<PublishResult, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let user = user_id(secrets)?;
        let made_with_ai = flag(&post.settings["made_with_ai"]);
        let mut pending = json!({});
        if let Some(r) = reply_to {
            pending["replyTo"] = json!(r);
        }
        if post.media.len() > 1 {
            let mut children = Vec::new();
            for m in &post.media {
                let opts = MediaOpts {
                    carousel_item: true,
                    ..Default::default()
                };
                children.push(json!(self.media_container(ctx, &token, &user, m, opts).await?));
            }
            pending["step"] = json!("children");
            pending["childIds"] = json!(children);
            pending["text"] = json!(post.content);
            if made_with_ai {
                pending["madeWithAi"] = json!(true);
            }
            return Ok(PublishResult::Pending(pending));
        }
        let container = match post.media.first() {
            Some(m) => {
                let opts = MediaOpts {
                    carousel_item: false,
                    text: &post.content,
                    reply_to,
                    made_with_ai,
                };
                self.media_container(ctx, &token, &user, m, opts).await?
            }
            // Postiz createTextContent (threads.provider.ts:352-385).
            None => {
                let mut f = vec![kv("media_type", "TEXT"), kv("text", &post.content)];
                if let Some(r) = reply_to {
                    f.push(kv("reply_to_id", r));
                }
                if made_with_ai {
                    f.push(kv("is_made_with_ai", "true"));
                }
                self.create_container(&token, &user, f).await?
            }
        };
        pending["step"] = json!("container");
        pending["containerId"] = json!(container);
        Ok(PublishResult::Pending(pending))
    }

    /// One read-only container status check (Postiz `checkContainerStatus`,
    /// threads.provider.ts:196-222; status values from Meta's
    /// troubleshooting page).
    async fn container_status(&self, token: &str, id: &str) -> Result<String, ProviderError> {
        let v = self.get(token, id, &[("fields", "status,error_message")]).await?;
        let status = v["status"].as_str().unwrap_or_default().to_string();
        match status.as_str() {
            "ERROR" => Err(ProviderError::BadBody(container_error(
                v["error_message"].as_str().unwrap_or_default(),
            ))),
            "EXPIRED" => Err(ProviderError::BadBody(
                "Threads' copy of the post expired before it was published (containers last 24 hours). Schedule the post again".into(),
            )),
            "FINISHED" | "PUBLISHED" => Ok(status),
            _ => Ok("IN_PROGRESS".into()),
        }
    }

    /// The permalink of a live post; never fails (Postiz `threadPermalink`,
    /// threads.provider.ts:458-473). `permalink` is not listed on the
    /// reference pages checked; it comes from Postiz.
    async fn permalink(&self, token: &str, media_id: &str, secrets: &Secrets) -> String {
        match self.get(token, media_id, &[("fields", "id,permalink")]).await {
            Ok(v) => v["permalink"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| profile_url(secrets)),
            Err(_) => profile_url(secrets),
        }
    }

    /// A container found already published (a `threads_publish` that went
    /// through, then the app died before recording it). Postiz completes
    /// with the container id and the profile address; Posta looks up the
    /// profile's latest post (or reply) so the next reply of the thread
    /// answers the real post, and falls back to Postiz's answer.
    async fn published_release(
        &self,
        token: &str,
        secrets: &Secrets,
        container: &str,
        reply: bool,
    ) -> Release {
        let user = secrets.get(USER_ID).and_then(Value::as_str).unwrap_or_default();
        let edge = if reply { "replies" } else { "threads" };
        let latest = self
            .get(
                token,
                &format!("{user}/{edge}"),
                &[("fields", "id,permalink"), ("limit", "1")],
            )
            .await
            .ok()
            .and_then(|v| v["data"].get(0).cloned());
        match latest.as_ref().and_then(|d| id_of(&d["id"])) {
            Some(id) => Release {
                id,
                url: latest
                    .as_ref()
                    .and_then(|d| d["permalink"].as_str())
                    .map(String::from)
                    .unwrap_or_else(|| profile_url(secrets)),
                meta: Value::Null,
            },
            None => Release {
                id: container.into(),
                url: profile_url(secrets),
                meta: Value::Null,
            },
        }
    }
}

/// Options of one media container.
#[derive(Default)]
struct MediaOpts<'a> {
    carousel_item: bool,
    text: &'a str,
    reply_to: Option<&'a str>,
    made_with_ai: bool,
}

#[async_trait]
impl Provider for Threads {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "Threads".into(),
            // docs/guides/threads.md, "Copy these into Posta".
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, Some("Threads app ID")),
                FieldSpec::new(
                    "client_secret",
                    "Client secret",
                    FieldKind::Password,
                    Some("Threads app secret"),
                ),
            ],
            max_length: MAX_TEXT,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    /// No search: Postiz's Threads `mention` is commented out
    /// (threads.provider.ts:947-971).
    fn mention_hint(&self) -> Option<String> {
        Some("Posta can't search Threads accounts. Type the @username; it goes out as you wrote it.".into())
    }

    fn max_concurrent(&self) -> usize {
        MAX_CONCURRENT
    }

    fn editor(&self) -> Editor {
        // Postiz `editor = 'normal'`.
        Editor::Normal
    }

    /// Meta: "Emojis count as their UTF-8 byte length toward the limit"; any
    /// other character counts once. Which characters Meta treats as emoji
    /// is not documented: see [`threads_length`].
    fn text_length(&self, text: &str) -> usize {
        threads_length(text)
    }

    fn oauth(&self) -> Option<OAuthSpec> {
        Some(self.spec())
    }

    /// Text posts need no bucket; photos and videos are fetched by Threads
    /// from a public address.
    fn needs_media_host(&self) -> bool {
        false
    }

    fn needs_media_host_for(&self, _ctx: &ValidationContext, post: &OutgoingPost) -> bool {
        !post.media.is_empty()
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        // Postiz ThreadsDto.made_with_ai.
        vec![
            SettingField::new("made_with_ai", "Made with AI", SettingKind::Checkbox)
                .hint("Threads shows the \"AI info\" label")
                .default_value(json!(false)),
        ]
    }

    /// "File Size: 1 GB maximum", "300 seconds (5 minutes) maximum"
    /// (developers.facebook.com/docs/threads/overview, 2026-12-22).
    fn video_limits(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> VideoLimits {
        VideoLimits {
            bytes: Some(1_000_000_000),
            minutes: Some(5),
        }
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        // Length (MAX_TEXT, counted by `text_length`) is checked by the core.
        if post.media.is_empty() && post.content.trim().is_empty() {
            return Err(crate::messages::Msg::ThreadsNeedsText.into());
        }
        if post.media.len() > MAX_ITEMS {
            return Err(crate::messages::Msg::ThreadsTooManyItems {
                max: MAX_ITEMS,
                count: post.media.len(),
            }
            .into());
        }
        for m in &post.media {
            if !is_image(m) && !is_video(m) {
                return Err(crate::messages::Msg::ThreadsFileType {
                    mime: m.mime.clone(),
                }
                .into());
            }
            if m.alt.as_deref().is_some_and(|a| a.chars().count() > MAX_ALT) {
                return Err(crate::messages::Msg::AltTooLong { max: MAX_ALT }.into());
            }
        }
        let links = count_links(&post.content);
        if links > MAX_LINKS {
            return Err(crate::messages::Msg::ThreadsTooManyLinks {
                max: MAX_LINKS,
                count: links,
            }
            .into());
        }
        Ok(())
    }

    /// Each post of the thread: its containers (safe: invisible until
    /// published), their status polled over several runs, then
    /// `threads_publish` (`publish_dedup`: Meta documents that publishing
    /// the same `creation_id` again returns the existing post instead of a
    /// second one; the relay still never repeats it after an unclear
    /// answer), then the permalink (optional). Replies answer the previous
    /// post with `reply_to_id`.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::{
            Match, RelayParts, ReleaseTemplate, Request, Segment, Step, StepEffect, media_url,
            poll_runs, seg_var,
        };
        input.media_allowed()?;
        let user = user_id(input.secrets).map_err(|e| e.to_string())?;
        let token = oauth::access_token(input.secrets).map_err(|e| e.to_string())?;
        let profile = profile_url(input.secrets);
        let mut parts = RelayParts::default();
        parts.secrets.insert("accessToken".into(), token.to_string());
        let form = |fields: Vec<(String, String)>| {
            let mut f = fields;
            f.push(kv("access_token", "{{auth.accessToken}}"));
            Request::new("POST", self.graph(&format!("{user}/threads"))).form(f)
        };
        let wait_for = |name: &str, var: &str, runs: u32| {
            Step::new(
                name,
                StepEffect::Safe,
                Request::new(
                    "GET",
                    self.graph(&format!(
                        "{{{{v.{var}}}}}?fields=status,error_message&access_token={{{{auth.accessToken}}}}"
                    )),
                ),
            )
            .poll(poll_runs(
                Match::any_of("/status", &["FINISHED", "PUBLISHED"]),
                Some(Match::any_of("/status", &["ERROR", "EXPIRED"])),
                runs,
            ))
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
                        ..Default::default()
                    })
                    .collect(),
                settings: p.settings.clone(),
            };
            self.validate(&outgoing, i > 0)?;
            let made_with_ai = flag(&input.posts[0].settings["made_with_ai"])
                || flag(&p.settings["made_with_ai"]);
            let reply_to = (i > 0).then(|| seg_var(i - 1, "mediaId"));
            let top = |mut f: Vec<(String, String)>| {
                f.push(kv("text", &p.content));
                if let Some(r) = &reply_to {
                    f.push(kv("reply_to_id", r));
                }
                if made_with_ai {
                    f.push(kv("is_made_with_ai", "true"));
                }
                f
            };
            let mut steps = Vec::new();
            let item = |parts: &mut RelayParts, k: usize, carousel: bool| {
                let m = &p.media[k];
                let video = is_video(&outgoing.media[k]);
                let idx = parts.use_media(i, k, crate::relay::plan::MediaConvert::None);
                let mut f = vec![
                    kv("media_type", if video { "VIDEO" } else { "IMAGE" }),
                    kv(if video { "video_url" } else { "image_url" }, &media_url(idx)),
                ];
                if carousel {
                    f.push(kv("is_carousel_item", "true"));
                }
                (f, video, m.alt.clone())
            };
            let runs_for = |video: bool| if video { 30 } else { 5 };
            if p.media.len() > 1 {
                let mut children = Vec::new();
                for k in 0..p.media.len() {
                    let (mut f, video, alt) = item(&mut parts, k, true);
                    if let Some(alt) = alt.filter(|a| !a.trim().is_empty()) {
                        f.push(kv("alt_text", &alt));
                    }
                    let var = format!("c{k}");
                    steps.push(
                        Step::new(&format!("container {k}"), StepEffect::Safe, form(f))
                            .extract(&var, "/id"),
                    );
                    steps.push(wait_for(&format!("container {k} ready"), &var, runs_for(video)));
                    wait = wait.max(runs_for(video));
                    children.push(format!("{{{{v.{var}}}}}"));
                }
                let f = top(vec![
                    kv("media_type", "CAROUSEL"),
                    kv("children", &children.join(",")),
                ]);
                steps.push(Step::new("carousel", StepEffect::Safe, form(f)).extract("creation", "/id"));
                steps.push(wait_for("carousel ready", "creation", 5));
                wait += 5;
            } else if !p.media.is_empty() {
                let (f, video, alt) = item(&mut parts, 0, false);
                let mut f = top(f);
                if let Some(alt) = alt.filter(|a| !a.trim().is_empty()) {
                    f.push(kv("alt_text", &alt));
                }
                steps.push(Step::new("container", StepEffect::Safe, form(f)).extract("creation", "/id"));
                steps.push(wait_for("container ready", "creation", runs_for(video)));
                wait = wait.max(runs_for(video));
            } else {
                let f = top(vec![kv("media_type", "TEXT")]);
                steps.push(Step::new("container", StepEffect::Safe, form(f)).extract("creation", "/id"));
                steps.push(wait_for("container ready", "creation", 5));
                wait = wait.max(5);
            }
            steps.push(
                Step::new(
                    "publish",
                    StepEffect::PublishDedup,
                    Request::new("POST", self.graph(&format!("{user}/threads_publish"))).form(vec![
                        kv("creation_id", "{{v.creation}}"),
                        kv("access_token", "{{auth.accessToken}}"),
                    ]),
                )
                .extract("mediaId", "/id"),
            );
            steps.push(
                Step::new(
                    "permalink",
                    StepEffect::Safe,
                    Request::new(
                        "GET",
                        self.graph(
                            "{{v.mediaId}}?fields=id,permalink&access_token={{auth.accessToken}}",
                        ),
                    ),
                )
                .extract("permalink", "/permalink")
                .optional(),
            );
            parts.segments.push(Segment {
                post_id: p.post_id.clone(),
                delay_minutes: if i == 0 { 0 } else { p.delay_minutes },
                steps,
                release: ReleaseTemplate {
                    id: "{{v.mediaId}}".into(),
                    url: "{{v.permalink}}".into(),
                    meta: Value::Null,
                    url_fallback: Some(profile.clone()),
                },
            });
        }
        parts.wait_minutes = wait * 2 * input.posts.len() as u32;
        Ok(parts)
    }

    async fn exchange_code(
        &self,
        _ctx: &ProviderContext,
        _spec: &OAuthSpec,
        app: &AppCredentials,
        code: &str,
        _code_verifier: Option<&str>,
        redirect_uri: &str,
    ) -> Result<TokenSet, ProviderError> {
        let id = app.client_id().to_string();
        let secret = app.client_secret().unwrap_or_default().to_string();
        let code = code.to_string();
        let redirect = redirect_uri.to_string();
        // Short-lived token: Meta documents `POST /oauth/access_token` with
        // `curl -F` fields (a multipart form). Postiz sends the same fields
        // in a GET query (threads.provider.ts:153-168).
        let url = format!("{}/oauth/access_token", self.graph_base);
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
        let short_token = short["access_token"].as_str().ok_or_else(|| {
            ProviderError::BadBody(format!(
                "Threads did not return a sign-in token ({})",
                platform_message(&short.to_string())
            ))
        })?;
        // Long-lived token (Meta long-lived-tokens; Postiz
        // threads.provider.ts:170-177).
        let url = format!("{}/access_token", self.graph_base);
        let long: Value = self
            .http
            .send_json(Effect::Safe, classify_sign_in, |c| {
                c.get(&url).query(&[
                    ("grant_type", "th_exchange_token"),
                    ("client_secret", secret.as_str()),
                    ("access_token", short_token),
                ])
            })
            .await?;
        TokenSet::from_json(long)
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        // Postiz fetchUserInfo (threads.provider.ts:252-265) plus `name`
        // (reference/user).
        let me = self
            .get(
                &tokens.access_token,
                "me",
                &[("fields", "id,username,name,threads_profile_picture_url")],
            )
            .await?;
        let id = id_of(&me["id"]).ok_or_else(|| {
            ProviderError::BadBody("Threads did not say which account signed in".into())
        })?;
        let username = me["username"].as_str().unwrap_or_default().to_string();
        let mut secrets = Secrets::new();
        write_token(&mut secrets, &tokens, ctx.now());
        secrets.insert(USER_ID.into(), json!(id));
        secrets.insert(USERNAME.into(), json!(username));
        Ok(Connected {
            account: AccountDetails {
                external_id: id,
                name: me["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&username)
                    .to_string(),
                username: Some(username.clone()).filter(|s| !s.is_empty()),
                avatar_url: me["threads_profile_picture_url"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from),
            },
            secrets,
        })
    }

    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        // Meta: the token must "not have expired" to be refreshed.
        if let Some(at) = secrets.get(TOKEN_EXPIRES_AT).and_then(Value::as_i64)
            && at <= ctx.now().timestamp()
        {
            return Err(ProviderError::Disconnected(
                "the Threads sign-in expired after 60 days without a refresh. Sign in again from Posta"
                    .into(),
            ));
        }
        // Meta long-lived-tokens; Postiz threads.provider.ts:106-126.
        let url = format!("{}/refresh_access_token", self.graph_base);
        let v: Value = self
            .http
            .send_json(Effect::Safe, classify_refresh, |c| {
                c.get(&url)
                    .query(&[("grant_type", "th_refresh_token"), ("access_token", token.as_str())])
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
        self.start(ctx, secrets, post, None).await
    }

    async fn comment_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<PublishResult, ProviderError> {
        if let Err(m) = self.validate(post, true) {
            return Err(ProviderError::BadBody(m));
        }
        // Postiz comment (threads.provider.ts:731-773): a reply to the
        // previous post of the thread.
        self.start(ctx, secrets, post, Some(&reply_to.parent.id)).await
    }

    async fn check_status(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        // Postiz checkPostStatus (threads.provider.ts:557-601).
        let token = oauth::access_token(secrets)?.to_string();
        if pending["step"] == "children" {
            for c in strings(&pending["childIds"]) {
                if self.container_status(&token, &c).await? == "IN_PROGRESS" {
                    return Ok(PendingCheck::Pending(pending.clone()));
                }
            }
            return Ok(PendingCheck::Ready(pending.clone()));
        }
        let container = container_id(pending)?;
        match self.container_status(&token, &container).await?.as_str() {
            "IN_PROGRESS" => Ok(PendingCheck::Pending(pending.clone())),
            // A finalize that published but died before reporting: the post
            // is live, never publish it again.
            "PUBLISHED" => Ok(PendingCheck::Completed(
                self.published_release(&token, secrets, &container, pending["replyTo"].is_string())
                    .await,
            )),
            _ => Ok(PendingCheck::Ready(pending.clone())),
        }
    }

    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        // Postiz finalizePost (threads.provider.ts:603-655).
        let token = oauth::access_token(secrets)?.to_string();
        let user = user_id(secrets)?;
        if pending["step"] == "children" {
            let mut f = vec![
                kv("media_type", "CAROUSEL"),
                kv("children", &strings(&pending["childIds"]).join(",")),
                kv("text", pending["text"].as_str().unwrap_or_default()),
            ];
            if let Some(r) = pending["replyTo"].as_str() {
                f.push(kv("reply_to_id", r));
            }
            if pending["madeWithAi"] == true {
                f.push(kv("is_made_with_ai", "true"));
            }
            let id = self.create_container(&token, &user, f).await?;
            let mut next = json!({ "step": "container", "containerId": id });
            if let Some(r) = pending["replyTo"].as_str() {
                next["replyTo"] = json!(r);
            }
            return Ok(PendingCheck::Pending(next));
        }
        let container = container_id(pending)?;
        let v = self
            .post_form(
                Effect::Publish,
                &token,
                &format!("{user}/threads_publish"),
                &[kv("creation_id", &container)],
            )
            .await?;
        let id = id_of(&v["id"]).ok_or_else(|| {
            ProviderError::Unknown("Threads accepted the post but returned no id".into())
        })?;
        Ok(PendingCheck::Completed(Release {
            url: self.permalink(&token, &id, secrets).await,
            id,
            meta: Value::Null,
        }))
    }

    // ----------------------------------------------------------- plugs

    /// Postiz `threads-autoPlugPost` (`@Plug`, threads.provider.ts:813-879):
    /// likes from the post's insights (the statistics request, which needs
    /// `threads_manage_insights`, the sign-in choice "analytics"), then a
    /// reply with `reply_to_id` (the thread-reply path). Postiz has no
    /// auto-repost and no `@PostPlug` for Threads.
    fn plugs(&self) -> crate::plugs::PlugCaps {
        crate::plugs::PlugCaps {
            like_reply: true,
            ..Default::default()
        }
    }

    // ------------------------------------------------------- analytics

    /// Postiz `analyticsDays` and `analyticsPreviousPeriod = true`
    /// (threads.provider.ts:40-41, 775-777): user insights accept a
    /// `since`/`until` window, so the period before loads too.
    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: true,
            posts: true,
            permissions: ANALYTICS_SCOPES.iter().map(|s| s.to_string()).collect(),
            option: Some(ANALYTICS_OPTION.into()),
        })
    }

    /// Postiz `analytics` (threads.provider.ts:779-810): the profile's
    /// insights over the window. Views come per day (`values`); likes,
    /// replies, reposts and quotes as one total of the period
    /// (`total_value`), dated the window's last day. An earlier window ends
    /// the day before the current one starts, as in Postiz.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let user = user_id(secrets)?;
        let back = if offset > 0 { offset + 1 } else { 0 };
        let end = ctx.now() - chrono::Duration::days(back as i64);
        let until = end
            .date_naive()
            .and_hms_opt(23, 59, 59)
            .map(|d| d.and_utc().timestamp())
            .unwrap_or_else(|| end.timestamp());
        let since = (end - chrono::Duration::days(days as i64)).timestamp();
        let v = self
            .stats_get(
                &token,
                &format!("{user}/threads_insights"),
                &[
                    ("metric", INSIGHT_METRICS.into()),
                    ("period", "day".into()),
                    ("since", since.to_string()),
                    ("until", until.to_string()),
                ],
            )
            .await?;
        let end_day = insights::ymd(end);
        Ok(v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let name = d["name"].as_str().filter(|n| !n.is_empty())?;
                let data = if !d["total_value"].is_null() {
                    vec![crate::analytics::AnalyticsPoint {
                        date: end_day.clone(),
                        value: insights::number(&d["total_value"]["value"]),
                    }]
                } else {
                    d["values"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| crate::analytics::AnalyticsPoint {
                            date: insights::end_day(p),
                            value: insights::number(&p["value"]),
                        })
                        .collect()
                };
                // lodash `capitalize`: first letter upper, the rest lower.
                let label = crate::error::sentence(&name.to_lowercase());
                Some(AnalyticsMetric::new(&label, Aggregation::Sum, data))
            })
            .collect())
    }

    /// Postiz `postAnalytics` (threads.provider.ts:882-945): the post's
    /// lifetime insights; each value is `values[0]` or `total_value`.
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let token = oauth::access_token(secrets)?.to_string();
        let v = self
            .stats_get(
                &token,
                &format!("{}/insights", release.id),
                &[("metric", INSIGHT_METRICS.into())],
            )
            .await?;
        let today = insights::ymd(ctx.now());
        Ok(v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let label = match m["name"].as_str()? {
                    "views" => "Views",
                    "likes" => "Likes",
                    "replies" => "Replies",
                    "reposts" => "Reposts",
                    "quotes" => "Quotes",
                    _ => return None,
                };
                let value = if !m["values"][0]["value"].is_null() {
                    &m["values"][0]["value"]
                } else if !m["total_value"]["value"].is_null() {
                    &m["total_value"]["value"]
                } else {
                    return None;
                };
                Some(AnalyticsMetric::single(
                    label,
                    Aggregation::Sum,
                    &today,
                    insights::number(value),
                ))
            })
            .collect())
    }

    /// The profile's latest posts (addition 0.18), with `threads_basic`,
    /// which every Threads sign-in asks for. Threads can't change a post
    /// after it is published, so `live_edit` keeps the refusal.
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            ..Default::default()
        }
    }

    /// `GET /{user}/threads` with the post's text, time, address and media.
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let user = secrets
            .get(USER_ID)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderError::Disconnected(
                    "the stored Threads sign-in has no account id; reconnect the channel".into(),
                )
            })?
            .to_string();
        let limit = limit.clamp(1, 100).to_string();
        let v = self
            .get(
                &token,
                &format!("{user}/threads"),
                &[
                    (
                        "fields",
                        "id,text,timestamp,permalink,media_type,media_url,thumbnail_url",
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
            .filter(|t| t["media_type"].as_str() != Some("REPOST_FACADE"))
            .filter_map(|t| {
                let id = t["id"].as_str()?;
                let thumb = t["thumbnail_url"]
                    .as_str()
                    .or_else(|| {
                        (t["media_type"].as_str() == Some("IMAGE"))
                            .then(|| t["media_url"].as_str())
                            .flatten()
                    })
                    .map(String::from);
                Some(RemotePost {
                    id: id.into(),
                    url: t["permalink"].as_str().unwrap_or_default().into(),
                    text: t["text"].as_str().unwrap_or_default().into(),
                    created_at: parse_time(&t["timestamp"]),
                    media_thumb: thumb,
                    meta: Value::Null,
                })
            })
            .collect())
    }

    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: false,
            reason: Some(
                "Threads doesn't let apps change a post after it is published".into(),
            ),
            replies: false,
        }
    }
}

// ------------------------------------------------------------------ helpers

/// `application/x-www-form-urlencoded` fields, then `access_token`.
fn form_body(fields: &[(String, String)], token: &str) -> String {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in fields {
        ser.append_pair(k, v);
    }
    ser.append_pair("access_token", token);
    ser.finish()
}

fn kv(k: &str, v: &str) -> (String, String) {
    (k.to_string(), v.to_string())
}

fn is_image(m: &MediaFile) -> bool {
    // "JPEG and PNG image types are the officially supported formats."
    matches!(m.mime.as_str(), "image/jpeg" | "image/png")
}

fn is_video(m: &MediaFile) -> bool {
    // "MOV or MP4 (MPEG-4 Part 14)".
    matches!(m.mime.as_str(), "video/mp4" | "video/quicktime")
}

/// Postiz `assetBoolean`: `true` or `"true"`.
fn flag(v: &Value) -> bool {
    matches!(v, Value::Bool(true)) || v.as_str() == Some("true")
}

/// An id that Meta may send as a string or a number.
fn id_of(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(id_of).collect())
        .unwrap_or_default()
}

fn container_id(pending: &Value) -> Result<String, ProviderError> {
    pending["containerId"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| ProviderError::BadBody("the post has no Threads container".into()))
}

fn user_id(s: &Secrets) -> Result<String, ProviderError> {
    s.get(USER_ID)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| ProviderError::Disconnected("the stored Threads sign-in has no account".into()))
}

fn profile_url(s: &Secrets) -> String {
    format!(
        "https://www.threads.com/@{}",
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

/// The length Threads counts: one per character, and an emoji's UTF-8 byte
/// length for emoji (Meta, `threads/posts`). Meta does not say which
/// characters it treats as emoji. Here: characters outside the Basic
/// Multilingual Plane (most emoji, 4 bytes), the symbol and dingbat blocks
/// U+2300-U+23FF, U+2600-U+27BF and U+2B00-U+2BFF, and the emoji joiners
/// U+200D, U+20E3 and U+FE0F (3 bytes each). Not verified against Threads.
pub fn threads_length(text: &str) -> usize {
    text.chars()
        .map(|c| {
            let n = c as u32;
            let emoji = n >= 0x1_0000
                || (0x2300..=0x23FF).contains(&n)
                || (0x2600..=0x27BF).contains(&n)
                || (0x2B00..=0x2BFF).contains(&n)
                || matches!(n, 0x200D | 0x20E3 | 0xFE0F);
            if emoji { c.len_utf8() } else { 1 }
        })
        .sum()
}

/// Distinct `http://` / `https://` addresses in the text. Meta counts
/// "unique URLs in `text`"; links written without a scheme are not counted
/// here.
fn count_links(text: &str) -> usize {
    text.split(|c: char| c.is_whitespace())
        .filter_map(|w| {
            let i = w.find("http://").or_else(|| w.find("https://"))?;
            Some(
                w[i..]
                    .trim_end_matches(['.', ',', ')', '!', '?', ';', ':', '"', '\''])
                    .to_string(),
            )
        })
        .collect::<HashSet<_>>()
        .len()
}

/// The sentence for a container in `ERROR` (Postiz threads.provider.ts:206-
/// 214; the `error_message` values are listed on Meta's troubleshooting
/// page).
fn container_error(code: &str) -> String {
    match code {
        "FAILED_DOWNLOADING_VIDEO" => "Threads could not download the video from the storage bucket. Check that the bucket address is public, then try again".into(),
        "FAILED_PROCESSING_AUDIO" => "Threads could not process the video's sound. Export the video again with AAC audio and try again".into(),
        "FAILED_PROCESSING_VIDEO" => "Threads could not process the video. Check its format (MP4 or MOV, H.264 or HEVC) and try again".into(),
        "INVALID_ASPEC_RATIO" | "INVALID_ASPECT_RATIO" => "Threads does not accept the video's aspect ratio".into(),
        "INVALID_BIT_RATE" => "Threads does not accept the video's bit rate. Export a smaller version and try again".into(),
        "INVALID_DURATION" => "Threads takes videos of at most 5 minutes".into(),
        "INVALID_FRAME_RATE" => "Threads does not accept the video's frame rate".into(),
        "INVALID_AUDIO_CHANNELS" | "INVALID_AUDIO_CHANNEL_LAYOUT" => "Threads does not accept the video's audio channels (use mono or stereo)".into(),
        "" | "UNKNOWN" => "Threads could not process the media, please check the media format and try again".into(),
        other => format!("Threads could not process the media ({other})"),
    }
}

/// Code exchange errors (an expired or reused code, a wrong secret).
fn classify_sign_in(body: &str, status: u16) -> Option<Classified> {
    (400..500).contains(&status).then(|| {
        Classified::BadBody(format!("Threads refused the sign-in: {}", platform_message(body)))
    })
}

/// `th_refresh_token` errors: the token is expired or revoked, so only a new
/// sign-in helps.
fn classify_refresh(body: &str, status: u16) -> Option<Classified> {
    (400..500).contains(&status).then(|| {
        Classified::Disconnect(format!(
            "Threads refused to renew the sign-in ({}). Sign in again from Posta",
            platform_message(body)
        ))
    })
}

/// Postiz `handleErrors` (threads.provider.ts:49-104), in the same order,
/// mapped onto Posta's classes, plus Meta's documented link-limit code
/// (`THREADS_API__LINK_LIMIT_EXCEEDED`, `threads/posts`). Anything else in
/// 4xx (except 401 and 429) is `BadBody` with Meta's message.
pub fn classify(body: &str, status: u16) -> Option<Classified> {
    let has = |s: &str| body.contains(s);
    let bad = |s: &str| Some(Classified::BadBody(s.into()));
    if has("Error validating access token") {
        return Some(Classified::RefreshToken("Threads access token expired".into()));
    }
    if has("2207051") {
        return bad("Error from Meta: We restrict certain activity to protect our community");
    }
    if has("4279013") {
        return bad("User restricted");
    }
    if has("4279047") {
        return bad("Threads rejected the link in this post as an invalid link attachment, please check the link and try again");
    }
    if has("The media could not be fetched from this URI") {
        // Postiz: "...make sure it's being uploaded to Postiz first".
        return bad("Threads could not fetch the media from the storage bucket. Check that the bucket address is public, then try again");
    }
    if has("4279009") {
        return Some(Classified::Retry(
            "Threads could not find the media container yet, please try again in a few seconds".into(),
        ));
    }
    if has("text must be at most 500 characters") {
        return bad("Post text exceeds 500 characters limit");
    }
    if has("THREADS_API__LINK_LIMIT_EXCEEDED") {
        return bad("Threads allows at most 5 links in one post");
    }
    if (400..500).contains(&status) && status != 401 && status != 429 {
        return Some(Classified::BadBody(format!(
            "Threads refused the request: {}",
            platform_message(body)
        )));
    }
    None
}
