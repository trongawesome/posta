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
//! | `media.<i>.url` | a link to the plan's media `i`, served by the relay and valid for an hour from the run that sends it |
//! | `media.<i>.size`, `media.<i>.mime` | its size in bytes and its type |
//! | `media.<i>.lastByte` | its size minus one (a `Content-Range` of the whole file; version 3) |
//! | `media.<i>.publicUrl` | its address on the bucket's own public domain. The core fills it in at hand-over, once the file's key is known ([`fill_public_urls`]); the relay never sees it |
//! | `chunk.first`, `chunk.last` | the first and last byte of the chunk being sent (an `upload` step with `chunks`; version 4) |
//!
//! In a JSON template a string that is exactly one placeholder becomes the
//! value with its JSON type; other strings are filled in as text.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The plan language version of a plan without media (any relay reads it).
pub const PLAN_VERSION: u32 = 1;
/// The version of a plan with media or polling over several runs: only a
/// relay of version 2 or later reads it (addition 0.20).
pub const PLAN_VERSION_MEDIA: u32 = 2;
/// The version of a plan that pushes a file to an upload address taken
/// from an earlier answer (TikTok's `FILE_UPLOAD`): `upload` steps,
/// `media.<i>.lastByte`, a request address that is one `{{v.<var>}}`
/// (addition 0.21). Only a relay of version 3 or later reads it.
pub const PLAN_VERSION_UPLOAD: u32 = 3;
/// The version of a plan that pushes a file in chunks (`Step::chunks`,
/// `chunk.first`, `chunk.last`; addition 0.22). Only a relay of version 4
/// or later reads it.
pub const PLAN_VERSION_CHUNKS: u32 = 4;
/// The version of a plan that reads values from an answer's headers
/// (`Step::extract_headers`; LinkedIn names a new post only in
/// `x-restli-id`; addition 0.25). Only a relay of version 6 or later reads
/// it (version 5 added comment replies, not plans).
pub const PLAN_VERSION_HEADERS: u32 = 6;
/// The version of a plan that sends a part of a file whose bytes an
/// earlier answer named (`MediaRange`), waits before a step
/// (`Step::wait_seconds`), reads an ETag without its quotes
/// (`HeaderValue::unquote`) or percent-encodes a value (`{{v.x|uri}}`):
/// LinkedIn's image and video uploads (addition 0.26). Only a relay of
/// version 8 or later reads it (version 7 changed no plan).
pub const PLAN_VERSION_PARTS: u32 = 8;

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
    /// The relay's own address, for `media.<i>.url` (addition 0.20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_base: Option<String>,
}

/// How the access token is found.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Auth {
    /// `secret.accessToken`, valid past the post's time.
    #[default]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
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
#[serde(rename_all = "camelCase")]
pub struct ReleaseTemplate {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub meta: Value,
    /// The address used when `url` names a value an optional step did not
    /// find (addition 0.20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_fallback: Option<String>,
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
    /// Pushes a file to an upload a creating step earlier in the post
    /// opened (TikTok's `upload_url`). It creates nothing by itself and is
    /// tied to that step's id, so it is sent again after a crash, a 5xx or
    /// no answer (three runs at most); a refusal of the first send fails
    /// the post, and anything unclear is settled by the next step, which
    /// must poll the platform's status (version 3).
    Upload,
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
    /// An `upload` whose file goes in chunks, one request each (version 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunks: Option<Chunks>,
    /// `var` -> a header of a successful answer (version 6). Missing after a
    /// creating step: unknown, as for `extract`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extract_headers: BTreeMap<String, HeaderValue>,
    /// Seconds the step waits after the step before it (version 8): for a
    /// platform that processes a file it can't be asked about (LinkedIn's
    /// images, for a member token). Kept by the relay, so a crash waits too.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wait_seconds: u32,
}

/// A value read from an answer's header (version 6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeaderValue {
    /// The header's name (letters, digits and `-`).
    pub header: String,
    /// Kept percent-encoded like `encodeURIComponent`, for use in an
    /// address.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uri: bool,
    /// Without surrounding quotes and a weak `W/` mark: an ETag as a part
    /// id (LinkedIn's `uploadedPartIds`, version 8).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unquote: bool,
}

/// A file sent in chunks (version 4): `count` chunks of `size` bytes, the
/// last one carrying the rest (`count` = the file's size / `size`, rounded
/// down, as TikTok's `total_chunk_count`). Each chunk is one request with a
/// range of the bucket object; the relay keeps which chunk is next, so it
/// goes on from there after a crash or at a later run. Chunks start only
/// while `within_seconds` from the step that opened the upload have not
/// passed (TikTok's upload address lasts an hour).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunks {
    pub size: u64,
    pub count: u64,
    pub within_seconds: u32,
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
    /// Runs the step may be asked at (safe steps only, at most 30): when
    /// `attempts` in one run are not enough, the plan waits for a later run
    /// at least `run_wait_seconds` (60 or more) on; nothing is held between
    /// runs. 0 or 1: this run only (addition 0.20).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runs: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub run_wait_seconds: u32,
    /// A JSON pointer to the platform's reason, added to the message when
    /// `fail_if` matches (TikTok's `fail_reason`). Older relays ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_detail: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub pointer: String,
    #[serde(rename = "in", default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<Value>,
    /// Any value but null matches (addition 0.20).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub present: bool,
}

impl Match {
    pub fn any_of(pointer: &str, values: &[&str]) -> Self {
        Self {
            pointer: pointer.into(),
            values: values.iter().map(|v| Value::from(*v)).collect(),
            present: false,
        }
    }
}

/// Polling a status over several cron runs, about once a minute: `runs`
/// runs of `attempts` asks `wait_seconds` apart.
pub fn poll_runs(until: Match, fail_if: Option<Match>, runs: u32) -> Poll {
    Poll {
        until,
        fail_if,
        attempts: 2,
        wait_seconds: 5,
        runs,
        run_wait_seconds: 60,
        fail_detail: None,
    }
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
    Json {
        value: Value,
    },
    Form {
        fields: Vec<(String, String)>,
    },
    Media {
        index: usize,
        /// Only these bytes of the file (version 8).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<MediaRange>,
    },
    Multipart {
        parts: Vec<Part>,
    },
}

/// The bytes `first` to `last` of a file, both included, as templates an
/// earlier answer fills in (LinkedIn's `uploadInstructions`, version 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaRange {
    pub first: String,
    pub last: String,
}

impl Body {
    /// The whole of media `index`.
    pub fn media(index: usize) -> Self {
        Body::Media { index, range: None }
    }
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
            chunks: None,
            extract_headers: BTreeMap::new(),
            wait_seconds: 0,
        }
    }
    /// Reads `var` from the answer's `header` (version 6); `uri` keeps it
    /// percent-encoded for an address.
    pub fn extract_header(mut self, var: &str, header: &str, uri: bool) -> Self {
        self.extract_headers.insert(
            var.into(),
            HeaderValue {
                header: header.into(),
                uri,
                unquote: false,
            },
        );
        self
    }
    /// Reads `var` from the answer's ETag without its quotes (version 8).
    pub fn extract_etag(mut self, var: &str) -> Self {
        self.extract_headers.insert(
            var.into(),
            HeaderValue {
                header: "etag".into(),
                uri: false,
                unquote: true,
            },
        );
        self
    }
    /// Sent no sooner than `seconds` after the step before it (version 8).
    pub fn wait(mut self, seconds: u32) -> Self {
        self.wait_seconds = seconds;
        self
    }
    pub fn extract(mut self, var: &str, pointer: &str) -> Self {
        self.extract.insert(var.into(), pointer.into());
        self
    }
    pub fn classify(mut self, rule: ClassifyRule) -> Self {
        self.classify.push(rule);
        self
    }
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
    pub fn poll(mut self, poll: Poll) -> Self {
        self.poll = Some(poll);
        self
    }
}

/// One media file of a post as the compiler sees it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelayMedia {
    pub mime: String,
    pub size: u64,
    pub alt: Option<String>,
    /// For a video: the frame chosen as its cover, in milliseconds.
    pub thumbnail_ms: Option<u64>,
    /// For a video: the type of the picture chosen as its cover, when one
    /// was chosen and its file is still there (a local send then sends it
    /// as Instagram's `cover_url`).
    pub cover: Option<String>,
}

/// One post of the thread as the compiler sees it: the text already
/// converted for the platform (`text::for_provider`).
#[derive(Debug, Clone, PartialEq)]
pub struct RelayPost {
    pub post_id: String,
    pub content: String,
    pub media: Vec<RelayMedia>,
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
    /// Whether the relay can serve and send media: `Err` says why not (no
    /// R2 bucket bound to it, or a relay older than version 2).
    pub media: std::result::Result<(), String>,
    /// Bluesky handles resolved to DIDs at hand-over (lower-case handle ->
    /// DID). A handle that could not be resolved is missing.
    pub handles: BTreeMap<String, String>,
    /// The bucket's public address when it is on the person's own domain
    /// (not r2.dev), for `media.<i>.publicUrl`: TikTok pulls photos only
    /// from a domain verified with it.
    pub public_media: Option<String>,
}

impl RelayInput<'_> {
    /// `Err` with the reason when a post has media and the relay can't
    /// send it.
    pub fn media_allowed(&self) -> std::result::Result<(), String> {
        if self.posts.iter().any(|p| !p.media.is_empty()) {
            self.media.clone()?;
        }
        Ok(())
    }
}

/// How a file is changed before it goes to the bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaConvert {
    /// As it is.
    None,
    /// To JPEG (Instagram takes JPEG images only).
    Jpeg,
    /// Made smaller (as JPEG) when over Bluesky's blob limit, as a local
    /// publish does.
    BlueskyShrink,
    /// Upright JPEG, at most 1080 px on the shorter side (TikTok photos),
    /// as a local publish does.
    TiktokPhoto,
    /// What LinkedIn takes (`linkedin::prepare_image`): GIF, PNG and JPEG
    /// as they are unless too large, anything else as JPEG.
    LinkedinImage,
}

/// One file the plan sends: media `item` of post `post`, or the picture
/// chosen as that item's cover (`cover`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaUse {
    pub post: usize,
    pub item: usize,
    pub convert: MediaConvert,
    /// The cover picture of the item (a video's `cover_url`), not the item.
    pub cover: bool,
}

/// What a provider's `relay_plan` returns; the core adds ids and times.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelayParts {
    pub auth: Auth,
    pub segments: Vec<Segment>,
    pub secrets: BTreeMap<String, String>,
    /// The files the plan sends, in the order of `media.<i>`: the core
    /// uploads them to the bucket at hand-over.
    pub media: Vec<MediaUse>,
    /// How long after the post's time the plan may still be waiting on the
    /// platform (polling): a sign-in must last that long too.
    pub wait_minutes: u32,
}

impl RelayParts {
    /// The index of a file in `media.<i>`, added if new.
    pub fn use_media(&mut self, post: usize, item: usize, convert: MediaConvert) -> usize {
        self.add_media(MediaUse {
            post,
            item,
            convert,
            cover: false,
        })
    }

    /// The index of the picture chosen as the cover of media `item` of post
    /// `post` in `media.<i>`, added if new.
    pub fn use_cover(&mut self, post: usize, item: usize, convert: MediaConvert) -> usize {
        self.add_media(MediaUse {
            post,
            item,
            convert,
            cover: true,
        })
    }

    fn add_media(&mut self, u: MediaUse) -> usize {
        if let Some(i) = self.media.iter().position(|x| *x == u) {
            return i;
        }
        self.media.push(u);
        self.media.len() - 1
    }
}

/// `{{media.<i>.url}}`.
pub fn media_url(i: usize) -> String {
    format!("{{{{media.{i}.url}}}}")
}

/// `{{media.<i>.publicUrl}}`: filled in by the core at hand-over.
pub fn media_public_url(i: usize) -> String {
    format!("{{{{media.{i}.publicUrl}}}}")
}

/// Replaces every `{{media.<i>.publicUrl}}` with the file's address under
/// `base` (the bucket's public domain), once the plan's keys are set.
/// `Err` when the plan names one and there is no address to give.
pub fn fill_public_urls(plan: &mut Plan, base: Option<&str>) -> Result<(), String> {
    let text = serde_json::to_string(&plan.segments).map_err(|e| e.to_string())?;
    if !text.contains(".publicUrl}}") {
        return Ok(());
    }
    let base = base
        .map(|b| b.trim_end_matches('/'))
        .filter(|b| !b.is_empty())
        .ok_or_else(|| String::from("the storage bucket has no public address any more"))?;
    let mut out = text;
    for (i, m) in plan.media.iter().enumerate() {
        out = out.replace(
            &format!("{{{{media.{i}.publicUrl}}}}"),
            &format!("{base}/{}", m.key),
        );
    }
    if out.contains(".publicUrl}}") {
        return Err("the plan names media it does not carry".into());
    }
    plan.segments = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    Ok(())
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

/// Whether a request address is exactly one `{{v.<var>}}` (a value taken
/// from an earlier answer).
fn is_var_url(url: &str) -> bool {
    url.strip_prefix("{{v.")
        .and_then(|r| r.strip_suffix("}}"))
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// The plan language version a plan needs: 2 when it uses anything added
/// in 0.20 (media, polling over runs, `present`, a fallback address), 3
/// when it pushes a file to an upload address (0.21), 4 when it pushes one
/// in chunks (0.22), 6 when a step reads an answer's header (0.25).
pub fn needed_version(plan: &Plan) -> u32 {
    let steps = || plan.segments.iter().flat_map(|s| &s.steps);
    if steps().any(|s| {
        s.wait_seconds > 0
            || s.extract_headers.values().any(|h| h.unquote)
            || matches!(s.request.body, Body::Media { range: Some(_), .. })
    }) || placeholders(plan).iter().any(|n| n.ends_with("|uri"))
    {
        return PLAN_VERSION_PARTS;
    }
    if plan
        .segments
        .iter()
        .flat_map(|s| &s.steps)
        .any(|s| !s.extract_headers.is_empty())
    {
        return PLAN_VERSION_HEADERS;
    }
    let chunked = plan
        .segments
        .iter()
        .flat_map(|s| &s.steps)
        .any(|s| s.chunks.is_some())
        || placeholders(plan).iter().any(|n| n.starts_with("chunk."));
    if chunked {
        return PLAN_VERSION_CHUNKS;
    }
    let upload = plan
        .segments
        .iter()
        .flat_map(|s| &s.steps)
        .any(|s| s.effect == StepEffect::Upload || is_var_url(&s.request.url))
        || placeholders(plan).iter().any(|n| n.ends_with(".lastByte"));
    if upload {
        return PLAN_VERSION_UPLOAD;
    }
    let new = !plan.media.is_empty()
        || plan.media_base.is_some()
        || plan.segments.iter().flat_map(|s| &s.steps).any(|s| {
            s.poll
                .as_ref()
                .is_some_and(|p| p.runs > 1 || p.until.present)
        })
        || plan
            .segments
            .iter()
            .any(|s| s.release.url_fallback.is_some());
    if new {
        PLAN_VERSION_MEDIA
    } else {
        PLAN_VERSION
    }
}

/// Checks a plan before it leaves: every `secret.*` it names is present,
/// every `s<i>` refers to an earlier segment, effects are sane.
pub fn check(plan: &Plan) -> Result<(), String> {
    let want = needed_version(plan);
    if plan.v != want {
        return Err(format!("plan version {} is not {want}", plan.v));
    }
    if plan.segments.is_empty() {
        return Err("a plan needs at least one post".into());
    }
    if !plan.media.is_empty() && plan.media_base.is_none() {
        return Err("a plan with media needs the relay's address".into());
    }
    for step in plan.segments.iter().flat_map(|s| &s.steps) {
        let bad_header = step.extract_headers.values().any(|h| {
            h.header.is_empty()
                || !h
                    .header
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
        if bad_header || (!step.extract_headers.is_empty() && step.effect == StepEffect::Upload) {
            return Err(format!("step {} reads a header it can't", step.name));
        }
        if step.wait_seconds > 3600 {
            return Err(format!("step {} waits too long", step.name));
        }
        if matches!(step.request.body, Body::Media { range: Some(_), .. }) && step.chunks.is_some()
        {
            return Err(format!(
                "step {} sends a part of a file in chunks",
                step.name
            ));
        }
        if let Some(p) = &step.poll
            && (p.runs > 30 || (p.runs > 1 && step.effect != StepEffect::Safe))
        {
            return Err(format!("step {} polls over too many runs", step.name));
        }
    }
    for seg in &plan.segments {
        for (i, step) in seg.steps.iter().enumerate() {
            if step.effect != StepEffect::Upload {
                continue;
            }
            let opened = seg.steps[..i]
                .iter()
                .any(|s| matches!(s.effect, StepEffect::Publish | StepEffect::PublishDedup));
            let settled = seg.steps.get(i + 1).is_some_and(|n| n.poll.is_some());
            if !opened || !settled || step.poll.is_some() || step.optional {
                return Err(format!(
                    "upload {} must come after the step that opened it and before a polled status",
                    step.name
                ));
            }
        }
        for step in &seg.steps {
            let text = serde_json::to_string(&step.request).unwrap_or_default();
            let Some(c) = &step.chunks else {
                if text.contains("{{chunk.") {
                    return Err(format!(
                        "step {} names a chunk but is not sent in chunks",
                        step.name
                    ));
                }
                continue;
            };
            let size = match step.request.body {
                Body::Media { index, range: None } => plan.media.get(index).and_then(|m| m.size),
                _ => None,
            };
            let fits = step.effect == StepEffect::Upload
                && c.size > 0
                && c.count > 0
                && size.is_some_and(|s| s / c.size == c.count)
                // Longer than the time one chunk may take at the relay (300 s).
                && c.within_seconds > 300;
            if !fits {
                return Err(format!(
                    "the chunks of {} do not match its file and upload",
                    step.name
                ));
            }
        }
    }
    for name in placeholders(plan) {
        // `|uri` only on a value taken from an answer.
        let name = match name.strip_suffix("|uri") {
            Some(n) if n.starts_with("v.") || n.starts_with('s') => n.to_string(),
            Some(_) => return Err(format!("only a taken value can be encoded: {name}")),
            None => name.clone(),
        };
        if let Some(rest) = name.strip_prefix("media.") {
            let ok = rest.split_once('.').is_some_and(|(i, what)| {
                i.parse::<usize>().is_ok_and(|i| i < plan.media.len())
                    && matches!(what, "url" | "publicUrl" | "size" | "mime" | "lastByte")
            });
            if !ok {
                return Err(format!("the plan names media it does not carry: {name}"));
            }
        } else if let Some(s) = name.strip_prefix("secret.") {
            if !plan.secrets.contains_key(s) {
                return Err(format!("the plan names a secret it does not carry: {s}"));
            }
        } else if name == "auth.accessToken" {
            if matches!(plan.auth, Auth::Static) && !plan.secrets.contains_key("accessToken") {
                return Err("the plan needs an access token".into());
            }
        } else if !(name == "now"
            || name == "postId"
            || name == "chunk.first"
            || name == "chunk.last"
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
        if !seg.steps.iter().any(|s| s.effect != StepEffect::Safe) {
            return Err(format!("post {i} of the plan publishes nothing"));
        }
    }
    Ok(())
}
