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
//! | `POST /{page-id}/feed` with `text_format_preset_id` | background (0.15) |
//! | `POST /{post-id}` `{is_ai_generated: true}` | AI label on a live post (0.15) |
//! | `GET /{video-id}?fields=status`, `?fields=post_id` | AI label on a video's Page post (0.15) |
//! | `POST /{page-id}/photo_stories?photo_id` | photo story (0.15) |
//! | `POST /{page-id}/video_stories?upload_phase=start`, `POST {upload_url}` (`file_url` header), `?upload_phase=finish&video_id` | video story (0.15) |
//!
//! Additions 0.15 follow Postiz line by line (facebook.provider.ts 620-840
//! stories, 911-1018 AI label, 1094-1181 background); not run against a
//! live Page.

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
    AccountDetails, Connected, GRANTED_SCOPES, MediaFile, OutgoingPost, PendingCheck, Provider,
    ProviderContext, ProviderEnv, ProviderError, PublishResult, Release, RemotePost, ReplyTo,
    Secrets, ValidationContext, lacks_permission, parse_time,
};
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    AccountOption, FieldKind, FieldSpec, LiveEditInfo, PlatformPostsInfo, PlatformScheduling,
    ProviderInfo, ScopeOption, SettingField, SettingKind,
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
/// The Page use case, as a Meta app's dashboard names it.
const PAGE_USE_CASE: &str = "Manage everything on your Page";
/// The Instagram use case (both Instagram methods).
pub(crate) const INSTAGRAM_USE_CASE: &str = "Manage messaging and content on Instagram";
/// The Threads use case.
pub(crate) const THREADS_USE_CASE: &str = "Access the Threads API";

/// The steps for adding permissions to one use case of a Meta app
/// (`ScopeOption.steps`), worded by what to look for: Meta renames its
/// dashboard pages often. `use_case` is the use case's name as the
/// dashboard shows it.
pub(crate) fn meta_use_case_steps(use_case: &str, permissions: &[&str]) -> Vec<String> {
    let names = match permissions {
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    let (add, check) = if permissions.len() > 1 {
        (
            format!("Find {names} in that list and click Add next to each one."),
            "Check that the list now shows them as added.",
        )
    } else {
        (
            format!("Find {names} in that list and click Add next to it."),
            "Check that the list now shows it as added.",
        )
    };
    vec![
        "On developers.facebook.com, open the app you use with Posta.".into(),
        format!(
            "Open the use case named “{use_case}” (look in the left menu, or under Use cases on the dashboard)."
        ),
        "Open its list of permissions: look for Permissions and features, or a Customize button.".into(),
        add,
        check.into(),
    ]
}

/// Every permission a sign-in choice of `spec` can add.
pub(crate) fn optional_scope_names(spec: &OAuthSpec) -> Vec<String> {
    spec.optional_scopes
        .iter()
        .flat_map(|o| o.scopes.iter().cloned())
        .collect()
}

/// Postiz `analyticsDays` (facebook.provider.ts:1243-1245).
pub const ANALYTICS_DAYS: &[u32] = &[7, 30, 90];
const PHOTO_TYPES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/bmp",
    "image/tiff",
];

/// Postiz `FACEBOOK_PRESET_MAX_CHARS` (dtos/posts/providers-settings/
/// facebook.dto.ts:12): a background only applies to text-only posts of up
/// to this many characters.
pub const PRESET_MAX_CHARS: usize = 130;
/// How long the AI label edit may take before it is given up (Postiz
/// `AI_DISCLOSURE_TIMEOUT`, facebook.provider.ts:59).
const AI_LABEL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long an AI-labelled video may take to be ready before it is
/// completed without the label (Postiz `AI_VIDEO_WAIT`,
/// facebook.provider.ts:61), in milliseconds.
const AI_VIDEO_WAIT_MS: i64 = 7 * 60 * 1000;

/// Postiz `FACEBOOK_PRESETS` (dtos/posts/providers-settings/facebook.dto.ts:
/// 26-100), in the same order and with the same names. Facebook publishes
/// no list of `text_format_preset_id` values; Postiz took these from
/// Publer's documented list.
pub const PRESETS: &[(&str, &str)] = &[
    ("106018623298955", "Solid purple"),
    ("365653833956649", "Pink tropical plants"),
    ("618093735238824", "Brown illustration"),
    ("191761991491375", "3D hearts"),
    ("2193627793985415", "3D heart-eyes emojis"),
    ("200521337465306", "3D flame emojis"),
    ("1821844087883360", "Walking yellow illustration"),
    ("177465482945164", "Light purple 3D cube pattern"),
    ("160419724814650", "Orange with pink illustration"),
    ("248623902401250", "3D smiling emoji"),
    ("240401816771706", "3D rose emojis"),
    ("1868855943417360", "3D crying-laughter emoji"),
    ("255989551804163", "Eye pink illustration"),
    ("1792915444087912", "Illustration"),
    ("1654916007940525", "Light grey illustration"),
    ("1679248482160767", "Light blue illustration"),
    ("518948401838663", "Pink heart pattern on pink"),
    ("423339708139719", "Illustration"),
    ("204187940028597", "Solid red"),
    ("621731364695726", "Solid red"),
    ("518596398537417", "Red illustration"),
    ("134273813910336", "Tree red illustration"),
    ("217321755510854", "Pink and purple hearts on pink"),
    ("323371698179784", "Sunset red illustration"),
    ("901751159967576", "Gradient, dark orange-red"),
    ("552118025129095", "Brown illustration"),
    ("263789377694911", "Apple red illustration"),
    ("606643333067842", "Tulip light-orange illustration"),
    ("458988134561491", "Cat dark-orange illustration"),
    ("548109108916650", "Unicorn red illustration"),
    ("175493843120364", "Pink and yellow gradient"),
    ("338976169966519", "Stairs beige illustration"),
    ("206513879997925", "Spiral beige illustration"),
    ("168373304017982", "Cube beige illustration"),
    ("1271157196337260", "Solid red"),
    ("174496469882866", "Lemon yellow illustration"),
    ("862667370603267", "Egg light-yellow illustration"),
    ("127541261450947", "Ball green illustration"),
    ("218067308976029", "Light grey illustration"),
    ("688479024672716", "Gradient, teal light-green"),
    ("238863426886624", "Cat light-blue illustration"),
    ("301029513638534", "Solid teal"),
    ("154977255088164", "Solid teal"),
    ("1941912679424590", "Gradient, grey dark-grey"),
    ("396343990807392", "Flower teal illustration"),
    ("143093446467972", "Blue clouds on dark blue"),
    ("161409924510923", "Rocket ship makes heart in sky"),
    ("145893972683590", "Solid dark purple"),
    ("217761075370932", "Solid blue"),
    ("931584293685988", "Wave blue illustration"),
    ("148862695775447", "Pink and purple hearts on purple"),
    ("100114277230063", "Deep sea blue illustration"),
    ("558836317844129", "Spiral purple illustration"),
    ("172497526576609", "Watermelon light-purple illustration"),
    ("433967226963128", "Solid purple"),
    ("197865920864520", "Donut light-purple illustration"),
    ("643122496026756", "Pink illustration"),
    ("762009070855346", "Balloon light-grey illustration"),
    ("228164237768720", "Grey heart pattern on black"),
    ("146487026137131", "Rain black illustration"),
    ("221828835275596", "Glasses light-grey illustration"),
    ("1903718606535395", "Solid red"),
    ("1881421442117417", "Solid black"),
    ("249307305544279", "Gradient, red-blue"),
    ("1777259169190672", "Gradient, purple-magenta"),
    ("303063890126415", "Yellow/orange/pink gradient"),
    ("122708641613922", "Gradient, dark-grey-black"),
    ("319468561816672", "Dark blue illustration"),
    ("121945541697934", "Pink illustration"),
    ("288211338285858", "Blue illustration"),
    ("446330032368780", "Gradient, red"),
    ("219266485227663", "Solid magenta"),
    ("1289741387813798", "Solid dark red"),
    ("1365883126823705", "Solid blue"),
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
            label: "Comments: post and reply".into(),
            hint: "Lets Posta post follow-up comments from the Page under your posts, such as the replies in a thread. Add pages_manage_engagement and pages_read_user_content to your app first, or Facebook refuses the sign-in.".into(),
            scopes: COMMENT_SCOPES.iter().map(|s| s.to_string()).collect(),
            app: "Meta app".into(),
            steps: meta_use_case_steps(PAGE_USE_CASE, COMMENT_SCOPES),
            guide_anchor: "facebook.md#optional-comments".into(),
        });
        spec.optional_scopes.push(ScopeOption {
            key: ANALYTICS_OPTION.into(),
            label: "Also read statistics (Analytics)".into(),
            hint: "Posta reads the Page's views, engagement and follows, and each post's statistics. Add read_insights to your app first, or Facebook refuses the sign-in.".into(),
            scopes: INSIGHTS_SCOPES.iter().map(|s| s.to_string()).collect(),
            app: "Meta app".into(),
            steps: meta_use_case_steps(PAGE_USE_CASE, INSIGHTS_SCOPES),
            guide_anchor: "facebook.md#optional-statistics".into(),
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
            body["attached_media"] = Value::Array(photos.clone());
        }
        if let Some(link) = setting(post, "url") {
            body["link"] = json!(link);
        }
        schedule_fields(&mut body, scheduled);
        // Postiz postNonStory (facebook.provider.ts:1094-1103): a background
        // only on a text-only post of at most 130 characters; otherwise it is
        // left out without a word.
        let preset = setting(post, "text_format_preset_id").filter(|_| {
            photos.is_empty() && post.content.chars().count() <= PRESET_MAX_CHARS
        });
        let url = self.graph(&format!("/{page}/feed"));
        let send = |body: Value| {
            let url = url.clone();
            async move {
                self.http
                    .send_json::<Value, _>(Effect::Publish, classify, |c| {
                        c.post(&url)
                            .query(&[("access_token", token), ("fields", "id,permalink_url")])
                            .json(&body)
                    })
                    .await
            }
        };
        let v = match preset {
            None => send(body).await?,
            Some(preset) => {
                let mut with = body.clone();
                with["text_format_preset_id"] = json!(preset);
                match send(with).await {
                    Ok(v) => v,
                    // Postiz (facebook.provider.ts:1128-1181): Facebook keeps
                    // no list of backgrounds and retires them, so a refusal
                    // (4xx) that names the background is tried once more
                    // without it. Never on a sign-in problem, never on an
                    // answer that leaves the outcome unknown (a 5xx or
                    // Facebook's generic error: `Unknown`, not `BadBody`).
                    Err(ProviderError::BadBody(m)) if is_preset_rejection(&m) => {
                        tracing::warn!(
                            "Facebook refused background {preset}; publishing as plain text: {m}"
                        );
                        send(body).await?
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        release(&v, |id| format!("https://www.facebook.com/{id}"))
    }

    /// Postiz `markAsAiGenerated` (facebook.provider.ts:911-936): the feed
    /// publish has no AI parameter, so the label is an edit of the live post
    /// (`POST /v27.0/{post-id}` `{is_ai_generated: true}`). The post is live,
    /// so a refusal or a stall only loses the label.
    async fn mark_ai(&self, post_id: &str, token: &str) {
        let url = self.graph(&format!("/{post_id}"));
        let call = self.http.send_json::<Value, _>(Effect::Safe, classify, |c| {
            c.post(&url)
                .query(&[("access_token", token)])
                .json(&json!({ "is_ai_generated": true }))
        });
        match tokio::time::timeout(AI_LABEL_TIMEOUT, call).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => tracing::warn!("Facebook did not add the AI label to {post_id}: {e}"),
            Err(_) => tracing::warn!("Facebook did not add the AI label to {post_id} in time"),
        }
    }

    /// Postiz `markVideoAsAiGenerated` (facebook.provider.ts:994-1018): the
    /// label only shows when the edit goes to the video's Page post
    /// (`{page}_{post_id}`), read from the video. Never fails.
    async fn mark_video_ai(&self, page: &str, video_id: &str, token: &str) {
        let url = self.graph(&format!("/{video_id}"));
        let query = [("fields", "post_id"), ("access_token", token)];
        let read = self.get(&url, &query);
        match tokio::time::timeout(AI_LABEL_TIMEOUT, read).await {
            Ok(Ok(v)) => match v["post_id"].as_str().filter(|s| !s.is_empty()) {
                Some(post) => self.mark_ai(&format!("{page}_{post}"), token).await,
                None => tracing::warn!("Facebook returned no post id for video {video_id}"),
            },
            Ok(Err(e)) => tracing::warn!("Facebook did not add the AI label to {video_id}: {e}"),
            Err(_) => tracing::warn!("Facebook did not add the AI label to {video_id} in time"),
        }
    }

    /// Postiz `postPending` for stories (facebook.provider.ts:620-693): only
    /// the uploads happen here; each story is published on its own in
    /// `finalize`. Photos are uploaded unpublished as for a feed post (as
    /// bytes, see [`Self::upload_photo`]). Videos start a video story and
    /// hand Facebook the file's address in a `file_url` header, as Postiz
    /// does, so they need a storage bucket.
    async fn upload_story(
        &self,
        ctx: &ProviderContext,
        page: &str,
        token: &str,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        let mut items = Vec::new();
        for m in &post.media {
            if is_video(m) {
                let file_url = ctx.public_url(m).await?;
                let start = self.graph(&format!("/{page}/video_stories"));
                let v: Value = self
                    .http
                    .send_json(Effect::Safe, classify, |c| {
                        c.post(&start)
                            .query(&[("upload_phase", "start"), ("access_token", token)])
                    })
                    .await?;
                let (Some(video_id), Some(upload_url)) =
                    (v["video_id"].as_str(), v["upload_url"].as_str())
                else {
                    return Err(ProviderError::BadBody(
                        "Facebook did not start the video story".into(),
                    ));
                };
                self.http
                    .send(Effect::Safe, classify, |c| {
                        c.post(upload_url)
                            .header("Authorization", format!("OAuth {token}"))
                            .header("file_url", file_url.as_str())
                    })
                    .await?;
                items.push(json!({ "kind": "video", "mediaId": video_id }));
            } else {
                let id = self.upload_photo(ctx, page, token, m, false).await?;
                items.push(json!({ "kind": "photo", "mediaId": id }));
            }
        }
        Ok(PublishResult::Pending(json!({
            "postType": "story",
            "items": items,
            "publishedCount": 0,
            "lastPostId": "",
            "madeWithAi": flag(post, "made_with_ai"),
            "attempting": null,
            "confirmed": false,
        })))
    }

    /// The status read of Postiz `checkAiVideoStatus`: `Some(true)` ready,
    /// `Some(false)` still processing, `None` failed (the label is dropped).
    async fn video_ready_status(
        &self,
        video_id: &str,
        token: &str,
    ) -> Result<Option<bool>, ProviderError> {
        let v = self
            .get(
                &self.graph(&format!("/{video_id}")),
                &[("fields", "status"), ("access_token", token)],
            )
            .await?;
        Ok(match v["status"]["video_status"].as_str() {
            Some("ready") => Some(true),
            Some("error") => None,
            _ => Some(false),
        })
    }

    /// Postiz `fbVideoStatus` (facebook.provider.ts:592-617): one read of a
    /// video's processing; `true` once it is uploaded or ready.
    async fn video_ready(&self, video_id: &str, token: &str) -> Result<bool, ProviderError> {
        let v = self
            .get(
                &self.graph(&format!("/{video_id}")),
                &[("fields", "status"), ("access_token", token)],
            )
            .await?;
        match v["status"]["video_status"].as_str().unwrap_or("in_progress") {
            "error" => Err(ProviderError::BadBody("Facebook could not process the video".into())),
            s => Ok(s == "upload_complete" || s == "ready"),
        }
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
    // Seen live: `/me/accounts` can leave out Pages the sign-in covers. With
    // Facebook Login for Business it came back empty (2026-12-10); with six
    // Pages ticked in the dialog it listed three, leaving out the ones held
    // through a business portfolio (2026-12-17). The token's own description
    // (`debug_token` `granular_scopes`) names every Page it covers, and each
    // can be read by id, so the missing ones are added. Any failure here
    // leaves the list as Facebook gave it.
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
    // Postiz: retry. Facebook's generic error does not say whether the
    // request was carried out, so a publish is never sent again on it.
    if has("Sorry, something went wrong") {
        return Some(Classified::Unclear(
            "Facebook answered with its generic error (\"Sorry, something went wrong\")".into(),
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

/// A checkbox setting (Postiz `assetBoolean`: `true` or `"true"`).
fn flag_of(settings: &Value, key: &str) -> bool {
    match settings.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

fn flag(post: &OutgoingPost, key: &str) -> bool {
    flag_of(&post.settings, key)
}

/// Postiz: `https://www.facebook.com/reel/{id}` for a video.
fn reel(video: &str) -> Release {
    Release {
        id: video.into(),
        url: format!("https://www.facebook.com/reel/{video}"),
        meta: Value::Null,
    }
}

fn is_story(settings: &Value) -> bool {
    settings.get("post_type").and_then(Value::as_str) == Some("story")
}

/// Postiz `isPresetRejection` (facebook.provider.ts:1139-1150), narrowed: only
/// a refusal (`BadBody`, which a 5xx never is: that is `Unknown`) whose
/// message names the background field. Postiz also retries on Facebook's
/// generic "unknown error", but that answer does not say whether the post
/// was created, so sending it again could publish it twice. Sign-in
/// problems are excluded: most are a reconnect, not `BadBody`, and a 401
/// keeps [`classify`]'s own "refused the request" text.
fn is_preset_rejection(message: &str) -> bool {
    let m = message.to_lowercase();
    if m.contains("access token") || m.contains("refused the request") || m.contains("revoked") {
        return false;
    }
    m.contains("text_format_preset_id")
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
        return Err(crate::messages::Msg::FacebookPhotoType {
            mime: m.mime.clone(),
        }
        .into());
    }
    if let Ok(meta) = std::fs::metadata(&m.path)
        && meta.len() > MAX_PHOTO_BYTES
    {
        return Err(crate::messages::Msg::FacebookPhotoTooBig.into());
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

    /// Stories can't be scheduled on Facebook, and the AI label is an edit
    /// of the live post, so both are sent from this computer at their time.
    fn platform_scheduling_for(&self, settings: &Value) -> Option<PlatformScheduling> {
        if is_story(settings) || flag_of(settings, "made_with_ai") {
            return None;
        }
        self.platform_scheduling()
    }

    /// A video story hands Facebook the file's address (Postiz
    /// `postPending`), so it needs a storage bucket. Everything else is
    /// uploaded as bytes.
    fn needs_media_host_for(&self, _ctx: &ValidationContext, post: &OutgoingPost) -> bool {
        is_story(&post.settings) && post.media.iter().any(is_video)
    }

    /// Postiz `FacebookDto` (dtos/posts/providers-settings/facebook.dto.ts):
    /// `post_type`, `url`, `title`, `text_format_preset_id`, `made_with_ai`.
    fn settings_fields(&self) -> Vec<SettingField> {
        let mut background =
            SettingField::new("text_format_preset_id", "Background", SettingKind::Select)
                .hint("Text-only posts of up to 130 characters. Facebook keeps no official list, so the names are approximate. If Facebook refuses a background, the post goes out as plain text.");
        for (id, name) in PRESETS {
            background = background.option(id, name);
        }
        vec![
            SettingField::new("post_type", "Post as", SettingKind::Select)
                .option("post", "Post")
                .option("story", "Story")
                .default_value(json!("post"))
                .hint("A story needs at least one photo or video, and each one becomes its own story. Stories are sent from this computer at their time. A video story needs a storage bucket."),
            SettingField::new("url", "Link", SettingKind::Text).hint(
                "Posts only. Shown as a preview card; Facebook ignores it on posts with photos",
            ),
            SettingField::new("title", "Video title", SettingKind::Text)
                .hint("Used only for video posts"),
            background,
            SettingField::new("made_with_ai", "Made with AI", SettingKind::Checkbox)
                .default_value(json!(false))
                .hint("Facebook shows an AI info label on the post or story. Labelled posts are sent from this computer at their time."),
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
        if ctx.is_reply && is_story(&ctx.root_settings) {
            return Err(crate::messages::Msg::FacebookStoryNoReplies.into());
        }
        if ctx.is_reply && lacks_permission(ctx, COMMENT_PERMISSION) {
            return Err(crate::messages::Msg::RepliesNeedCommentPermission.into());
        }
        self.validate(post, ctx.is_reply)
    }

    fn validate(&self, post: &OutgoingPost, is_reply: bool) -> Result<(), String> {
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err(crate::messages::Msg::PostEmpty.into());
        }
        let videos: Vec<&MediaFile> = post.media.iter().filter(|m| is_video(m)).collect();
        // Postiz checkValidity (facebook.provider.ts:94-106).
        if !is_reply && is_story(&post.settings) {
            if post.media.is_empty() {
                return Err(crate::messages::Msg::FacebookStoryNeedsMedia.into());
            }
            if videos.iter().any(|v| v.mime != "video/mp4") {
                return Err(crate::messages::Msg::FacebookVideoMp4.into());
            }
            for m in post.media.iter().filter(|m| !is_video(m)) {
                check_photo(m)?;
            }
            return Ok(());
        }
        if is_reply {
            if !videos.is_empty() {
                return Err(crate::messages::Msg::FacebookCommentNoVideo.into());
            }
            if post.media.len() > 1 {
                return Err(crate::messages::Msg::FacebookCommentOnePhoto.into());
            }
        } else if !videos.is_empty() {
            if post.media.len() > 1 {
                return Err(crate::messages::Msg::FacebookVideoOrPhotos.into());
            }
            if videos[0].mime != "video/mp4" {
                return Err(crate::messages::Msg::FacebookVideoMp4.into());
            }
        }
        for m in post.media.iter().filter(|m| !is_video(m)) {
            check_photo(m)?;
        }
        if let Some(link) = setting(post, "url")
            && !(link.starts_with("https://") || link.starts_with("http://"))
        {
            return Err(crate::messages::Msg::FacebookLinkScheme.into());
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
        // A permission of a sign-in choice that was not granted does not
        // stop the sign-in: the channel is connected without that choice
        // (the core reports it, `ConnectOutcome.declined`).
        let optional = optional_scope_names(&self.spec());
        let missing: Vec<&str> = requested
            .iter()
            .map(String::as_str)
            .filter(|s| !granted.iter().any(|g| g == s) && !optional.iter().any(|o| o == s))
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
    /// `/me/permissions` with the person's token kept at sign-in (a Page
    /// token can't list them).
    async fn granted_now(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Option<Vec<String>>, ProviderError> {
        let Some(token) = secrets.get("userAccessToken").and_then(Value::as_str) else {
            return Ok(None);
        };
        Ok(Some(granted_permissions(&self.http, &self.hosts, token).await?))
    }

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
        if is_story(&post.settings) {
            return self.upload_story(ctx, &page, &token, post).await;
        }
        // A post the platform holds can't be edited yet: no label then.
        let ai = flag(post, "made_with_ai") && ctx.scheduled_for().is_none();
        if post.media.first().is_some_and(is_video) {
            let release = self.publish_video(ctx, secrets, &page, &token, post).await?;
            if ai {
                // Postiz postNonStory (facebook.provider.ts:1055-1068): wait
                // for the video, then label its Page post.
                return Ok(PublishResult::Pending(json!({
                    "postType": "video",
                    "videoId": release.id,
                    "started": ctx.now().timestamp_millis(),
                })));
            }
            return Ok(PublishResult::Done(release));
        }
        let release = self.publish_feed(ctx, &page, &token, post).await?;
        if ai {
            self.mark_ai(&release.id, &token).await;
        }
        Ok(PublishResult::Done(release))
    }

    /// Postiz `checkPostStatus` (facebook.provider.ts:695-747).
    async fn check_status(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        if pending["postType"] == "video" {
            // Postiz checkAiVideoStatus (facebook.provider.ts:942-990): the
            // video is live, so this never fails the post.
            let video = pending["videoId"].as_str().unwrap_or_default();
            let read = self.video_ready_status(video, &token);
            match tokio::time::timeout(AI_LABEL_TIMEOUT, read).await {
                Ok(Ok(Some(true))) => return Ok(PendingCheck::Ready(pending.clone())),
                Ok(Ok(None)) => return Ok(PendingCheck::Completed(reel(video))),
                _ => {}
            }
            let started = pending["started"].as_i64().unwrap_or(0);
            if ctx.now().timestamp_millis() - started > AI_VIDEO_WAIT_MS {
                tracing::warn!("Facebook video {video} was not ready in time for the AI label");
                return Ok(PendingCheck::Completed(reel(video)));
            }
            return Ok(PendingCheck::Pending(pending.clone()));
        }
        // A confirmed publish that never reported back: Facebook can't be
        // asked whether that story went out, so it is never published again.
        let armed = !pending["attempting"].is_null();
        if armed && pending["confirmed"] == true {
            return Err(ProviderError::Unknown(
                "Facebook may have already published part of the story. Check your Page before posting it again".into(),
            ));
        }
        let done = pending["publishedCount"].as_u64().unwrap_or(0) as usize;
        let items = pending["items"].as_array().cloned().unwrap_or_default();
        for item in items.iter().skip(done) {
            if item["kind"] == "video"
                && !self
                    .video_ready(item["mediaId"].as_str().unwrap_or_default(), &token)
                    .await?
            {
                return Ok(PendingCheck::Pending(pending.clone()));
            }
        }
        let mut data = pending.clone();
        if armed {
            // Witness the armed publish before `finalize` runs it.
            data["confirmed"] = json!(true);
        }
        Ok(PendingCheck::Ready(data))
    }

    /// Postiz `finalizePost` (facebook.provider.ts:749-840): one story per
    /// call, after an arm -> confirm -> publish handshake, so a run that dies
    /// mid-publish never publishes a story twice.
    async fn finalize(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        pending: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let token = oauth::access_token(secrets)?.to_string();
        let page = page_of(secrets)?;
        if pending["postType"] == "video" {
            let video = pending["videoId"].as_str().unwrap_or_default();
            self.mark_video_ai(&page, video, &token).await;
            return Ok(PendingCheck::Completed(reel(video)));
        }
        let mut data = pending.clone();
        let done = pending["publishedCount"].as_u64().unwrap_or(0) as usize;
        if pending["attempting"].is_null() || pending["confirmed"] != true {
            data["attempting"] = json!(done);
            data["confirmed"] = json!(false);
            return Ok(PendingCheck::Pending(data));
        }
        let items = pending["items"].as_array().cloned().unwrap_or_default();
        let item = items
            .get(done)
            .ok_or_else(|| ProviderError::BadBody("the story has nothing left to publish".into()))?;
        let media = item["mediaId"].as_str().unwrap_or_default();
        let video = item["kind"] == "video";
        let mut query: Vec<(&str, &str)> = if video {
            vec![("upload_phase", "finish"), ("video_id", media)]
        } else {
            vec![("photo_id", media)]
        };
        if pending["madeWithAi"] == true {
            query.push(("is_ai_generated", "true"));
        }
        query.push(("access_token", &token));
        let url = self.graph(&format!(
            "/{page}/{}",
            if video { "video_stories" } else { "photo_stories" }
        ));
        let v: Value = self
            .http
            .send_json(Effect::Publish, classify, |c| c.post(&url).query(&query))
            .await?;
        let story = v["post_id"].as_str().unwrap_or_default().to_string();
        if done + 1 < items.len() {
            data["publishedCount"] = json!(done + 1);
            data["lastPostId"] = json!(story);
            data["attempting"] = Value::Null;
            data["confirmed"] = json!(false);
            return Ok(PendingCheck::Pending(data));
        }
        Ok(PendingCheck::Completed(Release {
            url: format!("https://www.facebook.com/stories/{story}"),
            id: story,
            meta: Value::Null,
        }))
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

    /// The Page's latest posts (addition 0.18), with `pages_read_engagement`,
    /// which every Facebook sign-in already asks for.
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            ..Default::default()
        }
    }

    /// `GET /{page}/published_posts` with the Page token.
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let page = page_of(secrets)?;
        let token = oauth::access_token(secrets)?.to_string();
        let url = self.graph(&format!("/{page}/published_posts"));
        let limit = limit.clamp(1, 100).to_string();
        let v = graph_get(
            &self.http,
            classify,
            &url,
            &[
                ("fields", "id,message,created_time,permalink_url,full_picture"),
                ("limit", limit.as_str()),
                ("access_token", token.as_str()),
            ],
        )
        .await?;
        Ok(v["data"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|p| {
                let id = p["id"].as_str()?;
                Some(RemotePost {
                    id: id.into(),
                    url: p["permalink_url"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| format!("https://www.facebook.com/{id}")),
                    text: p["message"].as_str().unwrap_or_default().into(),
                    created_at: parse_time(&p["created_time"]),
                    media_thumb: p["full_picture"].as_str().map(String::from),
                    meta: Value::Null,
                })
            })
            .collect())
    }

    /// A Page feed post's text can be changed (Graph API "Page Post":
    /// update with `message`, `pages_manage_posts`). Not stories, videos
    /// or reels, and not comments.
    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: true,
            reason: None,
            replies: false,
        }
    }

    /// `POST /{page-post-id}` with `message`, sent once.
    async fn edit_live(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
        post: &OutgoingPost,
    ) -> Result<(), ProviderError> {
        let page = page_of(secrets)?;
        if is_story(&post.settings) || !release.id.starts_with(&format!("{page}_")) {
            return Err(ProviderError::BadBody(
                crate::messages::Msg::FacebookEditPostsOnly.into(),
            ));
        }
        let token = oauth::access_token(secrets)?.to_string();
        let url = self.graph(&format!("/{}", release.id));
        let body = json!({ "message": post.content });
        self.http
            .send(Effect::Edit, classify, |c| {
                c.post(&url)
                    .query(&[("access_token", token.as_str())])
                    .json(&body)
            })
            .await?;
        Ok(())
    }
}
