//! Pinterest: pictures, carousels and videos on a board, ported from
//! Postiz's `pinterest.provider.ts`.
//!
//! One provider, registered twice. Pinterest refuses pins on its normal
//! address until it has approved the person's app ("Standard access"); an
//! app that waits for that ("Trial access") works only in Pinterest's test
//! area, which has its own address and its own sign-in, and no video.
//! `pinterest` and `pinterest-sandbox` differ in the address, the name and
//! the video rule, and share the saved app.
//!
//! Checked against Pinterest's API description 5.32.0 on 2026-12-22 (not
//! live yet):
//!
//! | Request | Use |
//! |---|---|
//! | `https://www.pinterest.com/oauth/` | browser sign-in, both sides |
//! | `POST /v5/oauth/token` (form, HTTP Basic) | code exchange and renewal |
//! | `GET /v5/user_account` | the signed-in account |
//! | `GET /v5/boards?page_size=250&bookmark=` | the boards, page by page |
//!
//! Differences from Postiz, on purpose: each renewal's new refresh token is
//! saved (Postiz keeps the first), every page of boards is read, the text
//! can have 800 characters (Pinterest's limit; Postiz stops at 500), and the
//! dominant colour is not asked for.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::tiktok::photo_dims;
use super::{
    AccountDetails, Connected, Editor, MediaFile, OutgoingPost, Provider, ProviderContext,
    ProviderEnv, ProviderError, Secrets,
};
use crate::messages::Msg;
use crate::oauth::{self, AppCredentials, OAuthSpec, Pkce, RedirectStyle, TokenAuth, TokenSet};
use crate::types::{
    ConnectionMethod, FieldKind, FieldSpec, ProviderInfo, SettingField, SettingKind, ToolSpec,
};

pub const ID: &str = "pinterest";
pub const SANDBOX_ID: &str = "pinterest-sandbox";
/// `PinCreate` in Pinterest's API description.
pub const MAX_TITLE: usize = 100;
pub const MAX_LENGTH: usize = 800;
pub const MAX_LINK: usize = 2048;
pub const MAX_ALT: usize = 500;
/// A carousel has 2 to 5 pictures.
pub const MAX_CAROUSEL: usize = 5;
pub const SCOPES: &[&str] = &[
    "boards:read",
    "boards:write",
    "pins:read",
    "pins:write",
    "user_accounts:read",
];
/// 5,000 boards.
const MAX_BOARD_PAGES: usize = 20;

pub struct Pinterest {
    http: HttpClient,
    /// With `/v5`.
    api: String,
    /// Pinterest's test area.
    sandbox: bool,
}

pub fn register(env: &ProviderEnv) -> Vec<Arc<dyn Provider>> {
    vec![
        Arc::new(Pinterest::new(env.http.clone())),
        Arc::new(Pinterest::sandbox(env.http.clone())),
    ]
}

impl Pinterest {
    /// For an app with Standard access.
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://api.pinterest.com/v5".into(),
            sandbox: false,
        }
    }

    /// Pinterest's test area, for an app with Trial access.
    pub fn sandbox(http: HttpClient) -> Self {
        Self {
            http,
            api: "https://api-sandbox.pinterest.com/v5".into(),
            sandbox: true,
        }
    }

    /// Another address, `/v5` included (tests).
    pub fn api(mut self, url: &str) -> Self {
        self.api = url.trim_end_matches('/').into();
        self
    }

    fn spec(&self) -> OAuthSpec {
        let mut s = OAuthSpec::new(
            "https://www.pinterest.com/oauth/",
            &format!("{}/oauth/token", self.api),
            SCOPES,
            Pkce::None,
            RedirectStyle::sign_in_page(),
        );
        s.scope_separator = ",".into();
        s.token_auth = TokenAuth::Basic;
        s
    }

    /// One read, answered as JSON.
    async fn read(
        &self,
        token: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, ProviderError> {
        let url = format!("{}/{path}", self.api);
        self.http
            .send_json(Effect::Safe, classify, |c| {
                c.get(&url).bearer_auth(token).query(query)
            })
            .await
    }

    /// The account's boards as the choices of a setting.
    async fn boards(&self, token: &str) -> Result<Value, ProviderError> {
        let mut boards = Vec::new();
        let mut bookmark = String::new();
        for _ in 0..MAX_BOARD_PAGES {
            let mut query = vec![("page_size", "250")];
            if !bookmark.is_empty() {
                query.push(("bookmark", &bookmark));
            }
            let v = self.read(token, "boards", &query).await?;
            for b in v["items"].as_array().into_iter().flatten() {
                boards.push(json!({ "value": b["id"], "label": b["name"] }));
            }
            match v["bookmark"].as_str() {
                Some(next) if !next.is_empty() => bookmark = next.into(),
                _ => break,
            }
        }
        Ok(Value::Array(boards))
    }
}

fn is_video(m: &MediaFile) -> bool {
    m.mime.starts_with("video/")
}

fn setting<'a>(settings: &'a Value, key: &str) -> &'a str {
    settings[key].as_str().unwrap_or_default().trim()
}

fn check_pictures(pictures: &[MediaFile]) -> Result<(), Msg> {
    if pictures.len() > MAX_CAROUSEL {
        return Err(Msg::PinterestTooManyPictures {
            max: MAX_CAROUSEL,
            count: pictures.len(),
        });
    }
    if pictures.iter().any(|m| m.mime == "image/gif") {
        return Err(Msg::PinterestNoGif);
    }
    // A picture that can't be read is left to Pinterest.
    let size = |m: &MediaFile| photo_dims(m).map(|(w, h)| format!("{w}x{h}"));
    if let Some(first) = pictures.first().and_then(size) {
        for (i, m) in pictures.iter().enumerate() {
            if let Some(other) = size(m)
                && other != first
            {
                return Err(Msg::PinterestSizes {
                    first,
                    n: i + 1,
                    other,
                });
            }
        }
    }
    Ok(())
}

fn classify(body: &str, _status: u16) -> Option<Classified> {
    if body.contains("PINNER_DATA_ACCESS_DENIED") {
        return Some(Classified::BadBody(Msg::PinterestNeedsBusiness.into()));
    }
    None
}

#[async_trait]
impl Provider for Pinterest {
    fn info(&self) -> ProviderInfo {
        let (id, name) = match self.sandbox {
            false => (ID, "Pinterest"),
            true => (SANDBOX_ID, "Pinterest test area"),
        };
        ProviderInfo {
            id: id.into(),
            name: name.into(),
            fields: vec![
                FieldSpec::new("client_id", "App ID", FieldKind::Text, None),
                FieldSpec::new("client_secret", "App secret key", FieldKind::Password, None),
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

    fn connection_method(&self) -> Option<ConnectionMethod> {
        let (label, description, rank) = match self.sandbox {
            false => (
                "My app has Standard access",
                "Pinterest has approved your app. Pins are public.",
                1,
            ),
            true => (
                "My app has Trial access",
                "For a new app that Pinterest hasn't approved yet. Pins go to Pinterest's test area, where only you see them. Pictures only, no video.",
                2,
            ),
        };
        Some(ConnectionMethod {
            group: ID.into(),
            label: label.into(),
            description: description.into(),
            rank,
        })
    }

    fn shares_app_with(&self) -> Option<&'static str> {
        self.sandbox.then_some(ID)
    }

    fn editor(&self) -> Editor {
        Editor::Normal
    }

    fn settings_fields(&self) -> Vec<SettingField> {
        vec![
            SettingField::new("board", "Board", SettingKind::Select)
                .required()
                .options_tool("boards"),
            SettingField::new("title", "Title", SettingKind::Text).max_length(MAX_TITLE),
            SettingField::new("link", "Link", SettingKind::Text)
                .max_length(MAX_LINK)
                .hint("The page that opens when someone clicks the pin"),
        ]
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec::new("boards", "The account's boards")]
    }

    async fn run_tool(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        name: &str,
        _args: &Value,
    ) -> Result<Value, ProviderError> {
        match name {
            "boards" => self.boards(oauth::access_token(secrets)?).await,
            _ => Err(ProviderError::BadBody(format!("unknown tool `{name}`"))),
        }
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        // Pinterest names a board only by its number (Postiz `PinterestSettingsDto`).
        if !setting(&post.settings, "board")
            .bytes()
            .all(|b| b.is_ascii_digit())
        {
            return Err(Msg::PinterestBoardNumber.into());
        }
        let link = setting(&post.settings, "link");
        let is_web = |u: reqwest::Url| ["http", "https"].contains(&u.scheme());
        if !link.is_empty() && !reqwest::Url::parse(link).is_ok_and(is_web) {
            return Err(Msg::PinterestLink.into());
        }
        let videos = post.media.iter().filter(|m| is_video(m)).count();
        match (videos, post.media.len()) {
            (_, 0) => Err(Msg::PinterestNeedsMedia.into()),
            (0, _) => check_pictures(&post.media).map_err(Into::into),
            _ if self.sandbox => Err(Msg::PinterestNoTestVideo.into()),
            (1, 1) => Ok(()),
            (n, all) if n == all => Err(Msg::PinterestOneVideo.into()),
            _ => Err(Msg::PinterestPicturesOrVideo.into()),
        }
    }

    async fn oauth_connect(
        &self,
        ctx: &ProviderContext,
        _app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let v = self.read(&tokens.access_token, "user_account", &[]).await?;
        let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        let id = text("id").ok_or_else(|| {
            ProviderError::BadBody("Pinterest did not say whose account this is".into())
        })?;
        // The same account through another method is taken for the same
        // channel (`Posta::save_connected`). Not here: a pin scheduled for
        // the test area must never become a public one.
        let external_id = match self.sandbox {
            false => id,
            true => format!("sandbox:{id}"),
        };
        Ok(Connected {
            account: AccountDetails {
                external_id,
                name: text("username").unwrap_or_default(),
                username: text("username"),
                avatar_url: text("profile_image"),
            },
            secrets: tokens.into_secrets(ctx.now()),
        })
    }

    async fn refresh_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
    ) -> Result<Secrets, ProviderError> {
        oauth::refresh_secrets(ctx.http(), &self.spec(), secrets, ctx.now()).await
    }
}
