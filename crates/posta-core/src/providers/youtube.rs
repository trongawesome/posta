//! `youtube`: one video per post, on a channel, with the person's own Google
//! app (docs/guides/youtube.md).
//!
//! Ported from Postiz's `youtube.provider.ts` (AGPL-3.0), which uploads at
//! the scheduled time. Posta uploads a scheduled public video early, as
//! private with a publish time, so it goes out with the computer off
//! (docs/superpowers/specs/2026-12-22-youtube-design.md). Requests, read in
//! Google's documentation on 2026-12-22, not run live:
//!
//! | Step | Request |
//! |---|---|
//! | sign-in | `GET accounts.google.com/o/oauth2/v2/auth` (any-port loopback, PKCE S256, offline), `POST oauth2.googleapis.com/token` |
//! | who am I | `GET /youtube/v3/channels?part=snippet&mine=true` |
//!
//! Google's refresh gives no new refresh token: the first one is kept. While
//! the Google app is in "Testing" it lasts 7 days.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::{
    AccountDetails, Connected, Editor, OutgoingPost, Provider, ProviderContext, ProviderEnv,
    ProviderError, Secrets, ValidationContext, VideoLimits,
};
use crate::messages::Msg;
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenSet};
use crate::types::{
    FieldKind, FieldSpec, PlatformScheduling, ProviderInfo, SettingField, SettingKind,
};

pub const ID: &str = "youtube";
/// Covers uploading, reading, changing and deleting. Postiz asks for eight.
pub const SCOPES: &[&str] = &["https://www.googleapis.com/auth/youtube.force-ssl"];
/// The longest description.
pub const MAX_LENGTH: usize = 5000;
pub const MAX_TITLE: usize = 100;
/// All tags together, as [`tags_len`] counts them.
pub const MAX_TAGS: usize = 500;

pub struct Youtube {
    http: HttpClient,
    api: String,
    upload: String,
    auth_url: String,
    token_url: String,
}

pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Youtube::new(env.http.clone())))
}

impl Youtube {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://www.googleapis.com".into(),
            upload: "https://www.googleapis.com/upload".into(),
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
        }
    }

    /// Where the API is (tests).
    pub fn api(mut self, url: &str) -> Self {
        self.api = url.trim_end_matches('/').into();
        self
    }

    /// Where uploads go (tests).
    pub fn upload(mut self, url: &str) -> Self {
        self.upload = url.trim_end_matches('/').into();
        self
    }

    /// Google's sign-in and token addresses (tests).
    pub fn oauth(mut self, auth_url: &str, token_url: &str) -> Self {
        self.auth_url = auth_url.into();
        self.token_url = token_url.into();
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut s = OAuthSpec::new(
            &self.auth_url,
            &self.token_url,
            SCOPES,
            Pkce::S256,
            RedirectStyle::LoopbackAny {
                host: "127.0.0.1".into(),
                path: "/callback".into(),
            },
        );
        // A refresh token comes only with these two.
        s.extra_auth_params = vec![
            ("access_type".into(), "offline".into()),
            ("prompt".into(), "consent".into()),
        ];
        s
    }

    /// One read, answered as JSON.
    async fn read(
        &self,
        token: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, ProviderError> {
        let url = format!("{}/youtube/v3/{path}", self.api);
        self.http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).bearer_auth(token).query(query)
            })
            .await
    }
}

/// The `reason` of a Google error, the part meant for programs.
fn reason(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    v["error"]["errors"][0]["reason"].as_str().map(String::from)
}

fn classify(body: &str, status: u16) -> Option<Classified> {
    let bad = |m: Msg| Some(Classified::BadBody(m.into()));
    match reason(body).as_deref() {
        Some("accessNotConfigured") => bad(Msg::YoutubeApiOff),
        Some("youtubeSignupRequired") => bad(Msg::YoutubeNoChannel),
        _ if status == 401 => Some(Classified::RefreshToken("the sign-in expired".into())),
        _ => None,
    }
}

/// The post's tags: one text field, separated by commas.
pub fn tags_of(settings: &Value) -> Vec<String> {
    settings["tags"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// The tags' length as Google counts it: a comma between tags, and quotes
/// around a tag with a space.
pub fn tags_len(tags: &[String]) -> usize {
    let each = |t: &String| t.chars().count() + if t.contains(' ') { 2 } else { 0 };
    tags.iter().map(each).sum::<usize>() + tags.len().saturating_sub(1)
}

fn title(settings: &Value) -> &str {
    settings["title"].as_str().unwrap_or_default().trim()
}

/// `public`, `unlisted` or `private`.
fn privacy(settings: &Value) -> &str {
    match settings["privacy"].as_str() {
        Some(p) if !p.is_empty() => p,
        _ => "public",
    }
}

#[async_trait]
impl Provider for Youtube {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: ID.into(),
            name: "YouTube".into(),
            fields: vec![
                FieldSpec::new("client_id", "Client ID", FieldKind::Text, None),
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

    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new("title", "Title", SettingKind::Text)
                .required()
                .max_length(MAX_TITLE),
            SettingField::new("privacy", "Who can watch", SettingKind::Select)
                .option("public", "Public")
                .option("unlisted", "Unlisted")
                .option("private", "Private")
                .default_value(json!("public")),
            // A legal declaration, so there is no default.
            SettingField::new("madeForKids", "Made for kids", SettingKind::Select)
                .required()
                .option("no", "No")
                .option("yes", "Yes")
                .hint("YouTube asks this for every video. Say yes when children are the audience."),
            SettingField::new("tags", "Tags", SettingKind::Text).hint("Separate tags with commas"),
            SettingField::new(
                "ai",
                "Altered or AI content that looks real",
                SettingKind::Checkbox,
            )
            .default_value(json!(false)),
        ]
    }

    /// YouTube holds a public video until its time. The 15 minutes leave
    /// room for the upload.
    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        Some(PlatformScheduling {
            min_lead_minutes: 15,
            max_lead_minutes: 365 * 24 * 60,
        })
    }

    /// Only a private video can carry a publish time, and it becomes public:
    /// unlisted and private videos are sent by this computer.
    fn platform_scheduling_for(&self, settings: &Value) -> Option<PlatformScheduling> {
        (privacy(settings) == "public")
            .then(|| self.platform_scheduling())
            .flatten()
    }

    /// Later repeats would not be on YouTube with the computer off, and each
    /// would upload the same video again.
    fn repeats(&self) -> bool {
        false
    }

    /// "12 hours" and "256 GB" (more than Posta takes in).
    fn video_limits(&self, _ctx: &ValidationContext, _post: &OutgoingPost) -> VideoLimits {
        VideoLimits {
            bytes: None,
            minutes: Some(720),
        }
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        let [video] = post.media.as_slice() else {
            return Err(Msg::YoutubeNeedsVideo.into());
        };
        if video.mime != "video/mp4" {
            return Err(Msg::YoutubeNeedsVideo.into());
        }
        if title(&post.settings).contains(['<', '>']) {
            return Err(Msg::YoutubeTitleCharacters.into());
        }
        if post.content.contains(['<', '>']) {
            return Err(Msg::YoutubeTextCharacters.into());
        }
        let count = tags_len(&tags_of(&post.settings));
        if count > MAX_TAGS {
            return Err(Msg::YoutubeTagsTooLong { count }.into());
        }
        if let Some(cover) = &video.thumbnail
            && !["image/jpeg", "image/png"].contains(&cover.mime.as_str())
        {
            return Err(Msg::YoutubeCoverType.into());
        }
        Ok(())
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let query = [("part", "snippet"), ("mine", "true")];
        let v = self.read(&tokens.access_token, "channels", &query).await?;
        let channel = &v["items"][0];
        let Some(id) = channel["id"].as_str() else {
            return Err(ProviderError::BadBody(Msg::YoutubeNoChannel.into()));
        };
        let s = &channel["snippet"];
        let text = |v: &Value| v.as_str().map(String::from);
        Ok(Connected {
            account: AccountDetails {
                external_id: id.into(),
                name: text(&s["title"]).unwrap_or_default(),
                username: text(&s["customUrl"]),
                avatar_url: text(&s["thumbnails"]["medium"]["url"])
                    .or_else(|| text(&s["thumbnails"]["default"]["url"])),
            },
            secrets: tokens.into_secrets(ctx.now()),
        })
    }

    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        oauth::refresh_secrets(ctx.http(), &self.spec(), secrets, ctx.now())
            .await
            .map_err(|e| match e {
                ProviderError::Disconnected(_) => {
                    ProviderError::Disconnected(Msg::YoutubeSignInEnded.into())
                }
                e => e,
            })
    }
}
