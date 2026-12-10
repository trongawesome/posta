//! The plan language (`docs/CONTRACT.md`, "Posta Relay"): what the core
//! hands to the relay instead of platform code. A plan is a list of HTTP
//! steps per post of a thread, each tagged with its effect, with values
//! taken from earlier answers by JSON pointer. The Worker
//! (`relay/worker.ts`) interprets it and knows nothing about platforms.
//!
//! Templates are strings with `{{name}}` placeholders:
//!
//! | Placeholder | Value |
//! |---|---|
//! | `secret.<name>` | a value of the plan's `secrets` |
//! | `auth.accessToken` | the access token (the lease's, or `secret.accessToken`) |
//! | `v.<var>` | a value extracted earlier in this segment |
//! | `s<i>.<var>` | a value extracted in segment `i` (an earlier post of the thread) |
//! | `postId` | Posta's id of this segment's post |
//! | `now` | the time of sending, RFC 3339 with milliseconds |
//!
//! In a JSON template a string that is exactly one placeholder becomes the
//! value with its JSON type; other strings are filled in as text.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The plan language version the core writes and the Worker reads.
pub const PLAN_VERSION: u32 = 1;

/// One post and its thread on one channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub v: u32,
    /// The thread's first post id (the key at the relay).
    pub plan_id: String,
    pub channel_id: String,
    pub publish_at: DateTime<Utc>,
    /// After this, nothing is sent (`late`).
    pub late_until: DateTime<Utc>,
    pub auth: Auth,
    pub segments: Vec<Segment>,
    /// Only the values the steps name.
    pub secrets: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<PlanMedia>,
}

/// How the access token is found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Auth {
    /// `secret.accessToken`, valid past the post's time.
    Static,
    /// The relay holds the channel's lease (rotating refresh tokens) and
    /// refreshes with `refresh` when the access token expires within five
    /// minutes.
    Lease { refresh: Request, map: TokenMap },
}

/// JSON pointers into a token answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenMap {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: String,
}

/// An object in the R2 bucket bound to the relay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanMedia {
    pub key: String,
    pub mime: String,
}

/// One post of the thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub post_id: String,
    /// Minutes after the previous segment was published (0 for the first).
    pub delay_minutes: u32,
    pub steps: Vec<Step>,
    pub release: ReleaseTemplate,
}

/// What is stored as the post's release once the segment is published.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReleaseTemplate {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub meta: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepEffect {
    /// Reads, sign-ins, uploads: safe to repeat.
    Safe,
    /// Creates something people see; never sent twice.
    Publish,
    /// Creates something; the platform recognises a repeat.
    PublishDedup,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub name: String,
    pub effect: StepEffect,
    pub request: Request,
    /// Statuses that count as success besides 2xx.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<u16>,
    /// `var` -> JSON pointer into the answer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extract: BTreeMap<String, String>,
    /// A success with this status ends the segment (the answer is the
    /// release: an earlier attempt's record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_if: Option<DoneIf>,
    /// A safe step whose failure (any answer that is not success, or no
    /// answer) just goes on to the next step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll: Option<Poll>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classify: Vec<ClassifyRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoneIf {
    pub status: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Poll {
    pub until: Match,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_if: Option<Match>,
    pub attempts: u32,
    pub wait_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub pointer: String,
    #[serde(rename = "in")]
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClassAs {
    Retry,
    Bad,
    Unclear,
    Disconnect,
    Refresh,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassifyRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(rename = "as")]
    pub class: ClassAs,
    /// The sentence stored for `bad` and `disconnect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    None,
    Json { value: Value },
    Form { fields: Vec<(String, String)> },
    Media { index: usize },
    Multipart { parts: Vec<Part> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

impl Request {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            url: url.into(),
            headers: Vec::new(),
            body: Body::None,
        }
    }
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
    pub fn bearer(self) -> Self {
        self.header("Authorization", "Bearer {{auth.accessToken}}")
    }
    pub fn json(mut self, value: Value) -> Self {
        self.body = Body::Json { value };
        self
    }
    pub fn form(mut self, fields: Vec<(String, String)>) -> Self {
        self.body = Body::Form { fields };
        self
    }
}

impl Step {
    pub fn new(name: &str, effect: StepEffect, request: Request) -> Self {
        Self {
            name: name.into(),
            effect,
            request,
            accept: Vec::new(),
            extract: BTreeMap::new(),
            done_if: None,
            optional: false,
            poll: None,
            classify: Vec::new(),
        }
    }
    pub fn extract(mut self, var: &str, pointer: &str) -> Self {
        self.extract.insert(var.into(), pointer.into());
        self
    }
    pub fn classify(mut self, rule: ClassifyRule) -> Self {
        self.classify.push(rule);
        self
    }
}

/// One post of the thread as the compiler sees it: the text already
/// converted for the platform (`text::for_provider`).
#[derive(Debug, Clone, PartialEq)]
pub struct RelayPost {
    pub post_id: String,
    pub content: String,
    pub media_count: usize,
    pub settings: Value,
    pub delay_minutes: u32,
}

/// What a provider's `relay_plan` gets.
#[derive(Debug, Clone)]
pub struct RelayInput<'a> {
    /// The thread's posts on this channel, first post first.
    pub posts: Vec<RelayPost>,
    pub secrets: &'a crate::providers::Secrets,
    pub publish_at: DateTime<Utc>,
    pub now: DateTime<Utc>,
}

/// What a provider's `relay_plan` returns; the core adds ids and times.
#[derive(Debug, Clone, PartialEq)]
pub struct RelayParts {
    pub auth: Auth,
    pub segments: Vec<Segment>,
    pub secrets: BTreeMap<String, String>,
}

/// `{{s<i>.<var>}}`: a value extracted in segment `i`.
pub fn seg_var(i: usize, var: &str) -> String {
    format!("{{{{s{i}.{var}}}}}")
}

/// Every placeholder name used in the plan (for the core's own check that
/// nothing unknown or missing is sent to the relay).
pub fn placeholders(plan: &Plan) -> Vec<String> {
    let text = serde_json::to_string(&plan.segments).unwrap_or_default()
        + &serde_json::to_string(&plan.auth).unwrap_or_default();
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while let Some(i) = rest.find("{{") {
        rest = &rest[i + 2..];
        if let Some(j) = rest.find("}}") {
            out.push(rest[..j].to_string());
            rest = &rest[j + 2..];
        }
    }
    out
}

/// Checks a plan before it leaves: every `secret.*` it names is present,
/// every `s<i>` refers to an earlier segment, effects are sane.
pub fn check(plan: &Plan) -> Result<(), String> {
    if plan.v != PLAN_VERSION {
        return Err(format!("plan version {} is not {PLAN_VERSION}", plan.v));
    }
    if plan.segments.is_empty() {
        return Err("a plan needs at least one post".into());
    }
    for name in placeholders(plan) {
        if let Some(s) = name.strip_prefix("secret.") {
            if !plan.secrets.contains_key(s) {
                return Err(format!("the plan names a secret it does not carry: {s}"));
            }
        } else if name == "auth.accessToken" {
            if matches!(plan.auth, Auth::Static) && !plan.secrets.contains_key("accessToken") {
                return Err("the plan needs an access token".into());
            }
        } else if !(name == "now"
            || name == "postId"
            || name == "auth.refreshToken"
            || name.starts_with("v.")
            || (name.starts_with('s') && name[1..].starts_with(|c: char| c.is_ascii_digit())))
        {
            return Err(format!("unknown placeholder {name}"));
        }
    }
    for (i, seg) in plan.segments.iter().enumerate() {
        let text = serde_json::to_string(seg).unwrap_or_default();
        for j in i..plan.segments.len() {
            if text.contains(&format!("{{{{s{j}.")) {
                return Err(format!("post {i} of the plan refers to a later post"));
            }
        }
        if !seg
            .steps
            .iter()
            .any(|s| s.effect != StepEffect::Safe)
        {
            return Err(format!("post {i} of the plan publishes nothing"));
        }
    }
    Ok(())
}
