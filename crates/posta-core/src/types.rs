//! Public data types. All serialize as camelCase JSON; ids are UUID strings
//! and times are RFC 3339 UTC.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type Fields = Map<String, Value>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub provider: String,
    /// The name to show: the local one (`customName`) when set, else the
    /// platform's.
    pub name: String,
    pub username: Option<String>,
    /// The picture to show: the local one when set (a `data:` URL), else
    /// the platform's.
    pub avatar_url: Option<String>,
    pub disabled: bool,
    pub needs_reconnect: bool,
    pub created_at: DateTime<Utc>,
    // Additions 0.5 (channel organization, `channel_org.rs`).
    /// The name the platform gave, refreshed on reconnect.
    #[serde(default)]
    pub platform_name: String,
    /// The local name, if the channel was renamed in Posta.
    #[serde(default)]
    pub custom_name: Option<String>,
    /// The platform's picture, refreshed on reconnect.
    #[serde(default)]
    pub platform_avatar_url: Option<String>,
    /// Whether `avatarUrl` is a picture set in Posta.
    #[serde(default)]
    pub custom_picture: bool,
    /// The customer group the channel is in.
    #[serde(default)]
    pub customer_id: Option<String>,
    /// Preferred posting times, minutes after midnight in the user's time
    /// zone, ascending.
    #[serde(default)]
    pub time_slots: Vec<u16>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    #[default]
    Fields,
    Oauth,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Password,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FieldSpec {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
    pub hint: Option<String>,
    /// Value to pre-fill (for example Bluesky's service URL). Addition.
    #[serde(default)]
    pub default_value: Option<String>,
    /// Whether the field must be filled. Addition; defaults to true.
    #[serde(default = "yes")]
    pub required: bool,
}

fn yes() -> bool {
    true
}

impl FieldSpec {
    pub fn new(key: &str, label: &str, kind: FieldKind, hint: Option<&str>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            kind,
            hint: hint.map(Into::into),
            default_value: None,
            required: true,
        }
    }

    /// Sets the value the form starts with.
    pub fn with_default(mut self, value: &str) -> Self {
        self.default_value = Some(value.into());
        self
    }

    /// Marks the field as optional.
    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }
}

/// What a platform is and what it needs. For `oauth` providers, `fields` are
/// the app credentials the user pastes (client id, client secret).
///
/// The fields after `supports_media` are additions. A provider leaves them at
/// their default (`..Default::default()`); [`crate::Posta::providers`] fills
/// them from the provider's trait methods.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub auth_kind: AuthKind,
    pub fields: Vec<FieldSpec>,
    pub max_length: usize,
    pub supports_threads: bool,
    pub supports_media: bool,
    /// How post text is converted before sending: `normal`, `markdown`,
    /// `html` or `none` (Postiz's `editor`).
    #[serde(default)]
    pub editor: String,
    /// Per-post settings the composer shows for this platform.
    #[serde(default)]
    pub settings_fields: Vec<SettingField>,
    /// Dynamic lists the composer can ask for (`run_provider_tool`).
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    /// The platform can hold a scheduled post itself (`sendFrom: platform`).
    #[serde(default)]
    pub platform_scheduling: Option<PlatformScheduling>,
    /// Media must be at a public address (a storage bucket is needed).
    #[serde(default)]
    pub needs_media_host: bool,
    /// After sign-in the user picks which account(s) to add (pages).
    #[serde(default)]
    pub account_selection: bool,
    /// Sign-in details for `oauth` providers.
    #[serde(default)]
    pub oauth: Option<OAuthInfo>,
    /// Removing a channel asks the platform to end Posta's access
    /// (`Provider::revoke`). When false, the person has to remove Posta in
    /// the platform's own settings. Addition (0.3).
    #[serde(default)]
    pub revokes_access: bool,
    /// How the platform counts characters, in words (`Provider::length_rule`).
    /// Addition (0.3).
    #[serde(default)]
    pub counted_as: String,
    /// Set when this provider is one of several ways to connect the same
    /// platform (Instagram through Facebook Login or through Instagram
    /// Login). The UI shows one entry per `group` and offers the methods,
    /// lowest `rank` first (`Provider::connection_method`). Addition (0.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_method: Option<ConnectionMethod>,
    /// The provider whose saved app credentials sign-in falls back to when
    /// none are saved for this one (`Provider::shares_app_with`). Addition
    /// (0.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shares_app_with: Option<String>,
    /// Statistics this platform offers (`Provider::analytics`): the ranges
    /// in days, whether the previous period is compared, per-post
    /// statistics, and the permissions and sign-in choice they need.
    /// Absent: none. Addition (0.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analytics: Option<crate::analytics::AnalyticsSupport>,
    /// The composer can search accounts to mention on this platform
    /// (`Posta::search_mentions`, `Provider::searches_mentions`). Addition
    /// (0.6).
    #[serde(default)]
    pub mention_search: bool,
    /// One plain sentence about mentions on this platform, shown when the
    /// person types `@` (LinkedIn: why it can't search). Addition (0.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_hint: Option<String>,
    /// How a mention is written in the text sent (`Provider::mention_format`):
    /// `handle` (`@id`), `linkedin` (`@[Name](urn:li:organization:id)`) or
    /// `discord`; absent: the mention's text (`@Name`). Addition (0.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_format: Option<String>,
    /// Whether Posta can list the account's recent posts on this platform
    /// (`Provider::platform_posts`), to connect a post published outside
    /// Posta. Addition (0.18).
    #[serde(default)]
    pub platform_posts: PlatformPostsInfo,
    /// Whether Posta can change the text of a post that is already live
    /// (`Provider::live_edit`). Addition (0.18).
    #[serde(default)]
    pub live_edit: LiveEditInfo,
    /// Set when the person signs in on a server they name (Mastodon):
    /// `Posta::begin_server_connect` registers Posta on that server and
    /// opens its sign-in page. The pasted `fields` stay available as the
    /// other way. Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_sign_in: Option<ServerSignInInfo>,
    /// Posts can repeat (`Provider::repeats`; not on YouTube).
    #[serde(default)]
    pub repeats: bool,
    /// A scheduled post the platform already holds can still be edited, moved
    /// and deleted from here (`Provider::manages_held`; YouTube).
    #[serde(default)]
    pub manages_held: bool,
}

/// Listing an account's recent posts on a platform
/// (`Provider::platform_posts`). Addition (0.18).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlatformPostsInfo {
    pub available: bool,
    /// Why not, in words a person understands (when not available).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Permissions the listing needs besides what posting needs.
    #[serde(default)]
    pub permissions: Vec<String>,
    /// The sign-in choice that adds `permissions` (an optional scope key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// Set when every listing costs the person money (X bills reads): the
    /// listing then runs only when the person asks for it, after this note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_note: Option<String>,
}

/// Changing the text of a live post (`Provider::live_edit`). Addition
/// (0.18).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct LiveEditInfo {
    pub available: bool,
    /// Why not, in words a person understands (when not available).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Thread replies can be changed too (otherwise only the first post).
    #[serde(default)]
    pub replies: bool,
}

/// Sign-in on the person's own server (`ProviderInfo.serverSignIn`).
/// Addition (0.18).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServerSignInInfo {
    /// The permissions asked for, as the platform names them
    /// (`write:statuses`).
    pub scopes: Vec<String>,
    /// Where the server sends the browser back (registered with the server
    /// by Posta itself; nothing for the person to copy).
    pub redirect_uri: String,
    /// An example address for the form (`mastodon.social`).
    pub example: String,
}

/// An account that can be mentioned (`Posta::search_mentions`). Addition
/// (0.6).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct MentionCandidate {
    /// What the platform needs to write the mention: the handle on X and
    /// Bluesky (Postiz's `id`). Goes into `data-mention-id`.
    pub id: String,
    /// The display name. Goes into `data-mention-label` and the span text.
    pub label: String,
    /// The handle to show under the name (`@name`), when the platform has
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

/// The answer to a mention search. Addition (0.6).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct MentionSearch {
    /// At most [`crate::MAX_MENTION_RESULTS`] accounts: accounts found
    /// before on this platform whose name or handle contains the query,
    /// then what the platform returned now.
    pub items: Vec<MentionCandidate>,
    /// Set when the platform could not be asked (rate limit, expired
    /// sign-in, a network problem): one plain sentence. `items` then holds
    /// only accounts found before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// One way to connect a platform that can be connected in more than one way.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionMethod {
    /// The platform these methods belong to (a provider id, for example
    /// `instagram`). Every method of a platform has the same group.
    pub group: String,
    /// Short name of the method, for example "Through Facebook".
    pub label: String,
    /// One or two plain sentences: when to pick this method.
    pub description: String,
    /// Order among the group's methods, lowest first.
    pub rank: u32,
}

/// What the user needs to know to create their developer app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct OAuthInfo {
    /// The redirect (callback) URL to register in the platform's developer
    /// portal, exactly as the platform expects it. For "any port" loopback
    /// it carries the wildcard port (`http://127.0.0.1:*/callback/`). For a
    /// platform that signs in through Posta's sign-in page it is that page's
    /// address, or empty when it is turned off (see `sign_in_page_missing`).
    pub redirect_uri: String,
    /// `true` when any port on the loopback address is accepted.
    pub any_port: bool,
    pub scopes: Vec<String>,
    /// The platform refuses `http://` redirects, so sign-in goes through
    /// Posta's HTTPS sign-in page (`docs/bounce/`).
    #[serde(default)]
    pub uses_sign_in_page: bool,
    /// Set when the platform needs Posta's sign-in page and no address for it
    /// is configured: connecting is not possible yet. The text says so in
    /// plain words; the UI shows it instead of a Connect button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_page_missing: Option<String>,
    /// Permissions the person may add at sign-in, each behind a choice on
    /// the setup screen (`begin_connect_with(.., options)`), because the
    /// platform refuses the whole sign-in when the developer app lacks one
    /// of them. Addition (0.4).
    #[serde(default)]
    pub optional_scopes: Vec<ScopeOption>,
}

/// A choice on the setup screen that asks for more permissions at sign-in
/// (`OAuthInfo.optionalScopes`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScopeOption {
    /// What `begin_connect_with` takes, for example `comments`.
    pub key: String,
    /// The choice, in words (`Comments: post and reply`).
    pub label: String,
    /// What it needs from the person, in words (one sentence; kept for
    /// fronts that show only a line).
    pub hint: String,
    /// The permissions added to the sign-in when chosen.
    pub scopes: Vec<String>,
    /// Where the steps are done, as the person knows it (`Meta app`,
    /// `TikTok app`). Addition (0.19).
    #[serde(default)]
    pub app: String,
    /// What to do in the developer app before turning the choice on, one
    /// step each, worded by what to look for on the platform's screens
    /// (dashboards change). The permission names appear as they are in
    /// `scopes`. Addition (0.19).
    #[serde(default)]
    pub steps: Vec<String>,
    /// The section of the setup guide that explains the choice:
    /// `<file>#<anchor>` under `docs/guides/`, for example
    /// `facebook.md#optional-statistics`. Empty when there is none.
    /// Addition (0.19).
    #[serde(default)]
    pub guide_anchor: String,
}

/// A sign-in choice the person turned on whose permissions the platform
/// did not grant: the channel is connected without it
/// (`ConnectOutcome.declined`). Addition (0.19).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeclinedOption {
    /// The choice's key (`analytics`).
    pub key: String,
    /// The choice, in words.
    pub label: String,
    /// Its permissions that were not granted.
    pub permissions: Vec<String>,
    /// What is off and how to turn it on later (`option_not_granted`).
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_coded: Option<crate::messages::Coded>,
}

/// Lead times a platform accepts for a post it holds (Facebook: 10 minutes to
/// 30 days).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlatformScheduling {
    pub min_lead_minutes: i64,
    pub max_lead_minutes: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    #[default]
    Text,
    Textarea,
    Number,
    Select,
    Checkbox,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

/// One per-post setting the composer renders (Postiz's provider DTOs).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SettingField {
    pub key: String,
    pub label: String,
    pub kind: SettingKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub hint: Option<String>,
    /// Fixed choices for `select`.
    #[serde(default)]
    pub options: Vec<SelectOption>,
    /// The name of a provider tool that returns the choices
    /// (`[{value, label}]`), for lists that depend on the account.
    #[serde(default)]
    pub options_tool: Option<String>,
    #[serde(default)]
    pub default_value: Option<Value>,
    /// Longest text allowed (characters), for `text` and `textarea`.
    #[serde(default)]
    pub max_length: Option<usize>,
}

impl SettingField {
    pub fn new(key: &str, label: &str, kind: SettingKind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            kind,
            ..Default::default()
        }
    }
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
    pub fn hint(mut self, h: &str) -> Self {
        self.hint = Some(h.into());
        self
    }
    pub fn option(mut self, value: &str, label: &str) -> Self {
        self.options.push(SelectOption {
            value: value.into(),
            label: label.into(),
        });
        self
    }
    pub fn options_tool(mut self, tool: &str) -> Self {
        self.options_tool = Some(tool.into());
        self
    }
    pub fn default_value(mut self, v: Value) -> Self {
        self.default_value = Some(v);
        self
    }
    pub fn max_length(mut self, n: usize) -> Self {
        self.max_length = Some(n);
        self
    }
}

/// A provider function the UI can call for dynamic data (Postiz's
/// integration functions, such as Pinterest boards).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
}

impl ToolSpec {
    pub fn new(name: &str, description: &str) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PostStatus {
    Draft,
    Scheduled,
    Publishing,
    Published,
    Failed,
    NeedsReview,
}

impl PostStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Scheduled => "scheduled",
            Self::Publishing => "publishing",
            Self::Published => "published",
            Self::Failed => "failed",
            Self::NeedsReview => "needs_review",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => Self::Draft,
            "scheduled" => Self::Scheduled,
            "publishing" => Self::Publishing,
            "published" => Self::Published,
            "failed" => Self::Failed,
            "needs_review" => Self::NeedsReview,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SendFrom {
    ThisComputer,
    Platform,
    Cloud,
    /// The person's own relay (addition 0.19).
    Relay,
}

impl SendFrom {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThisComputer => "this_computer",
            Self::Platform => "platform",
            Self::Cloud => "cloud",
            Self::Relay => "relay",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "platform" => Self::Platform,
            "cloud" => Self::Cloud,
            "relay" => Self::Relay,
            _ => Self::ThisComputer,
        }
    }
}

/// A media item attached to a post (a snapshot of the media library entry).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaRef {
    pub id: String,
    pub path: String,
    pub mime: String,
    pub alt: Option<String>,
    /// Video cover chosen from the library (an image's media id). Addition
    /// (0.13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_id: Option<String>,
    /// Video cover as a frame, in milliseconds from the start. Addition
    /// (0.13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Post {
    pub id: String,
    pub group_id: String,
    pub channel_id: String,
    pub parent_id: Option<String>,
    pub content: String,
    pub media: Vec<MediaRef>,
    pub settings: Value,
    pub status: PostStatus,
    pub publish_at: Option<DateTime<Utc>>,
    pub published_at: Option<DateTime<Utc>>,
    pub release_url: Option<String>,
    pub error: Option<String>,
    /// `error` as a coded message for the app's translation
    /// ([`crate::messages`]); absent when it has no code. Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_coded: Option<crate::messages::Coded>,
    pub send_from: SendFrom,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// For a thread reply: minutes to wait after the previous post of the
    /// thread is published. 0 for first posts. Addition (0.3).
    #[serde(default)]
    pub delay_minutes: u32,
    /// The recurring series this post is an occurrence of. Addition (0.5).
    #[serde(default)]
    pub series_id: Option<String>,
    /// The post this one was republished or duplicated from. Addition (0.5).
    #[serde(default)]
    pub source_post_id: Option<String>,
    /// `republish` or `duplicate`, with `source_post_id`. Addition (0.5).
    #[serde(default)]
    pub source_kind: Option<String>,
    /// Tag names of the post's group, sorted. Addition (0.5).
    #[serde(default)]
    pub tags: Vec<String>,
    /// With `sendFrom: relay`: `handing` (sent to the relay, not yet
    /// confirmed), `held` (the relay confirmed it holds it) or `taking`
    /// (being taken back). Addition (0.19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_state: Option<String>,
    /// Why a scheduled post is not sent by the relay (or what the relay
    /// said), for the person. Addition (0.19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_note: Option<String>,
    /// How far the upload is, while the post is being uploaded in pieces.
    /// Such a post can still be edited and deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<UploadView>,
    /// Something the person should know about a sent post that isn't an
    /// error (a refused thumbnail).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// `note` as a coded message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_coded: Option<crate::messages::Coded>,
}

impl Post {
    /// The post as a change starts from it: one that is being uploaded counts
    /// as scheduled (the change stops the upload). `None`: it can't be changed.
    pub fn to_change(mut self) -> Option<Post> {
        match self.status {
            PostStatus::Published => return None,
            PostStatus::Publishing if self.upload.is_none() => return None,
            PostStatus::Publishing => self.status = PostStatus::Scheduled,
            _ => {}
        }
        Some(self)
    }
}

/// Bytes of a post's upload.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UploadView {
    pub sent: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub id: String,
    pub path: String,
    pub mime: String,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub alt: Option<String>,
    pub created_at: DateTime<Utc>,
    /// The file's name when it was imported; `None` for files imported
    /// before 0.9. Addition (0.9).
    #[serde(default)]
    pub name: Option<String>,
    /// For a video: an image from the library to use as its cover.
    /// Addition (0.13).
    #[serde(default)]
    pub thumbnail_id: Option<String>,
    /// For a video: the frame to use as its cover, in milliseconds.
    /// Addition (0.13).
    #[serde(default)]
    pub thumbnail_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelOverride {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub settings: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadItem {
    pub content: String,
    /// Media library ids.
    #[serde(default)]
    pub media: Vec<String>,
    /// Wait this many minutes after the previous post in the thread was
    /// published. Extension to the contract; defaults to 0.
    #[serde(default)]
    pub delay_minutes: Option<u32>,
}

/// One reply of a saved thread, for `Posta::save_thread`. With `id`, an
/// existing reply of that thread (edited and moved to this place); without,
/// a new reply. Addition (0.3).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEdit {
    #[serde(default)]
    pub id: Option<String>,
    pub content: String,
    /// Media library ids.
    #[serde(default)]
    pub media: Vec<String>,
    /// Wait this many minutes after the previous post is published (default 0).
    #[serde(default)]
    pub delay_minutes: Option<u32>,
}

/// A text's length as a platform counts it (`Posta::character_count`).
/// Addition (0.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CharacterCount {
    pub count: usize,
    /// The limit for this post; 0 means no limit.
    pub max: usize,
    /// How the platform counts, in words.
    pub counted_as: String,
}

/// One problem `validate_post_all` found. Addition (0.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostProblem {
    /// The error code `create_post` would fail with (`invalid`,
    /// `media_host_required`, `not_found`, ...).
    pub code: String,
    pub message: String,
    /// `message` as a coded message for the app's translation
    /// ([`crate::messages`]); absent when it has no code. Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coded: Option<crate::messages::Coded>,
    /// Which post: 0 for the first post, n for the n-th thread reply; absent
    /// when it concerns the channel's post as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_index: Option<usize>,
}

/// Every problem of one channel's post (`validate_post_all`). Addition (0.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCheck {
    pub channel_id: String,
    pub problems: Vec<PostProblem>,
}

/// A post's thread on its channel and the same post on the group's other
/// channels (`Posta::post_family`). Addition (0.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostFamily {
    /// The whole thread on the post's channel, first post first.
    pub thread: Vec<Post>,
    /// The first posts of the same group on other channels.
    pub siblings: Vec<Post>,
}

/// Filters and paging for `Posta::query_posts`. Addition (0.3).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostQuery {
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
    #[serde(default)]
    pub status: Option<PostStatus>,
    #[serde(default)]
    pub channel_id: Option<String>,
    /// Leave thread replies out.
    #[serde(default)]
    pub roots_only: bool,
    /// Only posts with this tag (by name, any case). Addition (0.5).
    #[serde(default)]
    pub tag: Option<String>,
    /// Words to find, case ignored: each word must be in the post's text
    /// (or the text of another post in its thread), its channel's name or
    /// one of its tags. Blank: no filter. Addition (0.9).
    #[serde(default)]
    pub search: Option<String>,
    /// Only posts that need a decision: failed, needs review, or scheduled
    /// and late (due before now minus the late window, not held by the
    /// platform). Combined with `status` if both are given. Addition (0.9).
    #[serde(default)]
    pub needs_attention: bool,
    /// Latest time first (default: earliest first). Addition (0.9).
    #[serde(default)]
    pub newest_first: bool,
    /// Most items to return; `None` for all.
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: usize,
}

/// One page of a list, with the number of matching items. Addition (0.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
}

/// What removing a channel did on the platform's side. Addition (0.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRemoval {
    /// The platform has a documented way to end Posta's access and Posta
    /// tried it.
    pub revoke_supported: bool,
    /// The platform confirmed it ended Posta's access.
    pub revoked: bool,
    /// Why revoking failed, when it was tried and failed. The channel is
    /// removed from Posta either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke_error: Option<String>,
    /// Scheduled posts the platform already held: it still publishes them.
    #[serde(default)]
    pub still_held: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PostMode {
    #[default]
    Draft,
    Schedule,
    Now,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewPost {
    pub channel_ids: Vec<String>,
    pub content: String,
    #[serde(default)]
    pub per_channel: HashMap<String, ChannelOverride>,
    #[serde(default)]
    pub thread: Vec<ThreadItem>,
    /// Media library ids for the root post.
    #[serde(default)]
    pub media: Vec<String>,
    #[serde(default)]
    pub publish_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub mode: PostMode,
}

/// Changes for `update_post`. Missing fields are left unchanged.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostPatch {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub settings: Option<Value>,
    /// Media library ids; replaces the post's media.
    #[serde(default)]
    pub media: Option<Vec<String>>,
    #[serde(default)]
    pub publish_at: Option<DateTime<Utc>>,
    /// Only `draft` or `scheduled` may be set by hand.
    #[serde(default)]
    pub status: Option<PostStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerStatus {
    pub running: bool,
    pub next_post_at: Option<DateTime<Utc>>,
    pub late_count: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LateAction {
    Send,
    Skip,
}

/// Result of `begin_connect`: open `authUrl` in the browser, then call
/// `finish_connect(sessionId)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectStart {
    pub session_id: String,
    pub auth_url: String,
    /// The redirect URL used for this sign-in.
    pub redirect_uri: String,
}

/// An account the signed-in user can add (a Facebook Page, an Instagram
/// business account, a LinkedIn page).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountOption {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// Result of `finish_connect`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "status")]
// Channel grew in 0.5 (local name, picture, slots, group); boxing it would
// change the public shape for one short-lived value.
#[allow(clippy::large_enum_variant)]
pub enum ConnectOutcome {
    /// The channel was created (or reconnected).
    Connected {
        channel: Channel,
        /// Sign-in choices whose permissions were not granted; the channel
        /// works without them. Omitted when empty. Addition (0.19).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        declined: Vec<DeclinedOption>,
    },
    /// Pick one or more accounts, then call `choose_accounts`.
    #[serde(rename = "chooseAccount")]
    ChooseAccount {
        #[serde(rename = "sessionId")]
        session_id: String,
        accounts: Vec<AccountOption>,
        /// As for `Connected`: the channels made from this sign-in lack
        /// these choices. Addition (0.19).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        declined: Vec<DeclinedOption>,
    },
}

/// Whether app credentials are saved for an `oauth` provider (secrets are
/// never returned).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppCredentialStatus {
    pub provider: String,
    pub configured: bool,
    /// Saved non-secret values (the client id), to pre-fill the form.
    pub fields: Fields,
    /// When nothing is saved for this provider but its
    /// `ProviderInfo.sharesAppWith` provider has app credentials saved: that
    /// provider's name. Sign-in then uses those credentials for any field
    /// left empty, and `fields` holds their non-secret values. Addition (0.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_from: Option<String>,
}

/// S3-compatible bucket for media the platforms fetch by URL (Cloudflare R2,
/// AWS S3, MinIO...).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BucketConfig {
    /// `https://<account>.r2.cloudflarestorage.com` for R2. Empty for AWS
    /// (`https://s3.<region>.amazonaws.com`).
    #[serde(default)]
    pub endpoint: String,
    /// `auto` for R2.
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    /// Write-only: never returned by `media_bucket()`.
    #[serde(default)]
    pub secret_access_key: String,
    /// Public base URL of the bucket (an R2 custom domain or `r2.dev` URL).
    /// Without it Posta hands out presigned links valid for 15 minutes.
    #[serde(default)]
    pub public_base_url: Option<String>,
    /// `bucket.endpoint/key` instead of `endpoint/bucket/key`. Defaults to
    /// path style when an endpoint is given, virtual-host style for AWS.
    #[serde(default)]
    pub virtual_host_style: Option<bool>,
}

// ------------------------------------------------------------ additions 0.5

/// How a recurring post repeats. Times keep the first occurrence's
/// wall-clock time in the computer's timezone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Repeat {
    /// Every `every` days (1 to 365). Postiz offers 1 to 6, 7 and 14.
    Days { every: u32 },
    /// Every week on these weekdays, 0 = Monday ... 6 = Sunday.
    Weekly { weekdays: Vec<u8> },
    /// Every month on the first occurrence's day (the last day of shorter
    /// months).
    Monthly,
}

/// A recurring post.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    pub id: String,
    pub repeat: Repeat,
    /// The post each occurrence is made from (`publishAt` and `mode` unused).
    pub post: NewPost,
    pub tags: Vec<String>,
    /// The first occurrence; later ones keep its time of day.
    pub starts_at: DateTime<Utc>,
    /// The newest occurrence created so far.
    pub last_at: DateTime<Utc>,
    /// The next times after `last_at` (up to five), while it repeats.
    pub upcoming: Vec<DateTime<Utc>>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What `create_series` made.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SeriesCreated {
    pub series: Series,
    /// The first occurrence: one root post per channel, then its replies.
    pub posts: Vec<Post>,
}

/// A change to a whole series.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SeriesPatch {
    /// The new post for occurrences not sent yet. Its `publishAt`, when
    /// given, is the new time of the next occurrence.
    #[serde(default)]
    pub post: Option<NewPost>,
    #[serde(default)]
    pub repeat: Option<Repeat>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
}

/// What a series change or stop did.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SeriesChange {
    pub series: Series,
    /// Occurrences not sent yet that were replaced or removed.
    pub replaced: usize,
    /// Occurrences already handed to the platform: they will still be
    /// published there unless the user deletes them on the platform.
    pub on_platform: Vec<Post>,
    /// Occurrences edited on their own, left as they were.
    pub kept_edited: Vec<Post>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: String,
    /// Post groups carrying this tag.
    pub posts: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TagInput {
    /// Omit to create.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    /// `#rrggbb`; a palette color when omitted.
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: String,
    pub name: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TemplateInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub id: String,
    pub name: String,
    pub content: String,
    /// `None` for a signature for every channel.
    pub channel_id: Option<String>,
    /// Added to new posts by itself (at most one per scope).
    pub auto_add: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignatureInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub content: String,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub auto_add: bool,
}

/// A saved starting point for a post: channels, text, per-channel text and
/// settings, thread, media, tags.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostSet {
    pub id: String,
    pub name: String,
    pub post: SetPost,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SetPost {
    #[serde(default)]
    pub channel_ids: Vec<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub per_channel: HashMap<String, ChannelOverride>,
    #[serde(default)]
    pub thread: Vec<ThreadItem>,
    #[serde(default)]
    pub media: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostSetInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub post: SetPost,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum CopyKind {
    /// From a published or failed post: post it again.
    Republish,
    /// From any post.
    #[default]
    Duplicate,
}

impl CopyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CopyKind::Republish => "republish",
            CopyKind::Duplicate => "duplicate",
        }
    }
}

/// How `copy_post` copies.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CopyPost {
    #[serde(default)]
    pub kind: CopyKind,
    /// `draft` (default), `schedule` (needs `publishAt`) or `now`.
    #[serde(default)]
    pub mode: PostMode,
    #[serde(default)]
    pub publish_at: Option<DateTime<Utc>>,
    /// Copy the post on every channel of its group, not only this one.
    #[serde(default)]
    pub all_channels: bool,
}
