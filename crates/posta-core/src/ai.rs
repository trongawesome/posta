//! AI writing (addition 0.10): the writing assistant, the post generator,
//! "split into a thread" and image generation, with the person's own key.
//!
//! Postiz does these with its own OpenAI key on its server
//! (`libraries/nestjs-libraries/src/openai/openai.service.ts`:
//! `generatePosts`, `separatePosts`, `generateImage`) and CopilotKit in the
//! editor. Here the person brings a key, and nothing is sent anywhere until
//! they press one of the AI buttons. Differences, on purpose:
//!
//! * Two kinds of text provider: Anthropic's Messages API (the default,
//!   `claude-sonnet-5-5`) and any OpenAI-compatible chat endpoint (OpenAI,
//!   Ollama, LM Studio...). Images use an OpenAI-compatible images endpoint.
//! * Postiz's `separatePosts` trusts the model's split and asks it to shrink
//!   posts that are still too long. Here the split must keep the person's
//!   words exactly (checked word by word) and every post must fit the
//!   channels' limit as the core counts it; otherwise Posta splits the text
//!   itself at paragraph, sentence and word boundaries ([`split_to_fit`]).
//! * Postiz's generator runs a research agent and writes one or more posts in
//!   one format. Here it writes one draft per platform chosen, sized to that
//!   platform's limit, and the person picks what to keep.
//!
//! The key lives in the secret store (OS keychain) under [`AI_SECRET_KEY`];
//! the rest (provider, model, addresses) in the settings table under
//! [`AI_SETTINGS_KEY`]. No key or text is ever logged or put in an error.
//!
//! Each key is saved with the origin (scheme, host, port) of the address it
//! was saved for, and is sent only there: an empty key field keeps the saved
//! key for the same address, while another address needs the key typed
//! again (a service on this computer or network may go without). A key is
//! sent over `http://` only to this computer or the local network. Keys
//! saved before origins were recorded are bound to the saved address the
//! first time they are read.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::automation::fetch::{self, Reach, is_local_host};
use crate::providers::http::{HttpClient, HttpResponse, json_message};
use crate::types::Media;
use crate::{Error, Posta, Result, db};

/// Settings-table key of the AI settings (no secrets).
pub const AI_SETTINGS_KEY: &str = "ai_settings";
/// Secret-store entry holding the keys: `{anthropic, openai, image}`.
pub const AI_SECRET_KEY: &str = "ai-keys";
/// Anthropic's API, unless the settings give another address.
pub const DEFAULT_ANTHROPIC_URL: &str = "https://api.anthropic.com";
/// The `anthropic-version` header: the latest version in Anthropic's
/// versioning page (2026-12). The request uses nothing it changed.
pub const ANTHROPIC_VERSION: &str = "2026-10-21";
/// The model used until the person picks another.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";
/// A suggestion for the OpenAI-compatible address.
pub const DEFAULT_OPENAI_URL: &str = "https://api.openai.com/v1";
/// Anthropic models offered in the settings, best default first.
pub const ANTHROPIC_MODELS: [(&str, &str); 4] = [
    (
        "claude-sonnet-5-5",
        "Claude Sonnet 5.5: good writing, moderate cost",
    ),
    (
        "claude-opus-5-5",
        "Claude Opus 5.5: more careful writing, costs more",
    ),
    ("claude-haiku-5-5", "Claude Haiku 5.5: fastest and cheapest"),
    (
        "claude-fable-5-2",
        "Claude Fable 5.2: most capable, costs the most",
    ),
];
/// Output budget for one answer. Social posts are short; the rest is room
/// for the model's thinking, which counts against it.
const ANTHROPIC_MAX_TOKENS: u32 = 16_000;
/// Longest topic, text or prompt sent (characters).
const MAX_INPUT_CHARS: usize = 20_000;
/// Image sizes the generator offers.
pub const IMAGE_SIZES: [&str; 3] = ["1024x1024", "1024x1536", "1536x1024"];

// ------------------------------------------------------------------ types

/// Which kind of service answers text requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    /// Anthropic's Messages API (Claude).
    #[default]
    Anthropic,
    /// Any OpenAI-compatible `/chat/completions` endpoint.
    Openai,
    /// A model app on this computer (Ollama, LM Studio...; `ai_local`):
    /// an address on this computer, no key.
    Local,
    /// Apple's on-device model on a Mac (`ai_apple`).
    Apple,
    /// The person's own Claude Code, signed in (`ai_cli`).
    #[serde(rename = "claudeCode")]
    ClaudeCode,
    /// The person's own Codex, signed in (`ai_cli`).
    Codex,
    /// The person's own Gemini CLI (`ai_cli`).
    #[serde(rename = "geminiCli")]
    GeminiCli,
}

impl AiProvider {
    fn key_name(self) -> &'static str {
        match self {
            AiProvider::Anthropic => "anthropic",
            AiProvider::Openai => "openai",
            AiProvider::Local => "local",
            AiProvider::Apple => "apple",
            AiProvider::ClaudeCode => "claudeCode",
            AiProvider::Codex => "codex",
            AiProvider::GeminiCli => "geminiCli",
        }
    }

    /// The signed-in tool this choice runs, if it is one.
    pub fn tool(self) -> Option<crate::ai_cli::CliTool> {
        use crate::ai_cli::CliTool;
        match self {
            AiProvider::ClaudeCode => Some(CliTool::Claude),
            AiProvider::Codex => Some(CliTool::Codex),
            AiProvider::GeminiCli => Some(CliTool::Gemini),
            _ => None,
        }
    }

    /// Runs on this computer: nothing is sent anywhere, and no key is used.
    pub fn on_this_computer(self) -> bool {
        matches!(self, AiProvider::Local | AiProvider::Apple)
    }
}

/// A model to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiModelChoice {
    pub id: String,
    pub label: String,
}

/// The AI settings as the app shows them. Keys are never returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    pub provider: AiProvider,
    pub model: String,
    /// The OpenAI-compatible address; for Anthropic, only when not the
    /// standard one.
    pub base_url: Option<String>,
    /// A key is saved for `provider`.
    pub has_key: bool,
    /// The writing tools can be used: a key for Anthropic, an address for
    /// OpenAI-compatible services (a local model may need no key).
    pub ready: bool,
    /// The Anthropic models offered.
    pub models: Vec<AiModelChoice>,
    pub image: ImageAiSettings,
}

/// Image generation settings (OpenAI-compatible images endpoint).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAiSettings {
    pub base_url: Option<String>,
    pub model: Option<String>,
    /// Its own key is saved, or it uses the text key (same address).
    pub has_key: bool,
    /// An address and a model are saved.
    pub ready: bool,
}

/// What to save. An empty or absent `apiKey` keeps the saved key for that
/// provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingsInput {
    #[serde(default)]
    pub provider: AiProvider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

/// Image settings to save. An empty `apiKey` keeps the saved one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAiInput {
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
}

/// The answer to a test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTestResult {
    /// One sentence to show.
    pub message: String,
    pub model: String,
}

/// What the writing assistant does to the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RewriteAction {
    Improve,
    Shorten,
    Lengthen,
    /// Spelling and grammar only.
    Fix,
    /// Needs `tone`.
    Tone,
    /// Needs `language`.
    Translate,
}

/// Tones the assistant and the generator offer.
pub const TONES: [&str; 3] = ["friendly", "professional", "playful"];

/// A writing-assistant request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRewrite {
    /// The text to work on (plain text: the selection or the whole post).
    pub text: String,
    pub action: RewriteAction,
    #[serde(default)]
    pub tone: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    /// The tightest limit of the channels the text goes to.
    #[serde(default)]
    pub max_length: Option<usize>,
    /// Platform names, for the instruction ("for X and LinkedIn").
    #[serde(default)]
    pub platforms: Vec<String>,
    /// The text is a part of the post (a selection), not all of it.
    #[serde(default)]
    pub partial: bool,
}

/// A post-generator request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiGenerate {
    /// "Write a post about…"
    pub topic: String,
    #[serde(default)]
    pub tone: Option<String>,
    #[serde(default)]
    pub audience: Option<String>,
    /// One draft per platform among these channels; none: one general draft.
    #[serde(default)]
    pub channel_ids: Vec<String>,
}

/// One generated draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiDraft {
    /// Provider id (`x`, `linkedin`...), absent for a general draft.
    pub provider: Option<String>,
    /// Platform name to show.
    pub platform: String,
    /// The channels of that platform among those asked for.
    pub channel_ids: Vec<String>,
    /// The platform's limit, as the core counts.
    pub max_length: Option<usize>,
    pub text: String,
    /// Its length as the core counts it for that platform.
    pub count: usize,
}

/// A "split into a thread" request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSplit {
    pub text: String,
    /// Every post must fit each of these channels (as the core counts).
    #[serde(default)]
    pub channel_ids: Vec<String>,
    /// Used when no channel is given, or when it is tighter.
    #[serde(default)]
    pub max_length: Option<usize>,
}

/// A thread made by [`Posta::ai_split`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiThread {
    pub posts: Vec<String>,
    /// The limit used (the tightest).
    pub max_length: usize,
    /// Posta split some or all of it itself, because the AI's split changed
    /// the wording or had a post over the limit.
    pub adjusted: bool,
}

/// An image request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiImageRequest {
    pub prompt: String,
    /// One of [`IMAGE_SIZES`]; default square.
    #[serde(default)]
    pub size: Option<String>,
}

/// Saved in the settings table: everything but the keys.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredAi {
    #[serde(default)]
    provider: AiProvider,
    #[serde(default)]
    model: Option<String>,
    /// Per provider, so switching back keeps the other's model and address.
    #[serde(default)]
    openai_model: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    openai_base_url: Option<String>,
    #[serde(default)]
    image_base_url: Option<String>,
    #[serde(default)]
    image_model: Option<String>,
    /// The model app on this computer: its address and model.
    #[serde(default)]
    local_base_url: Option<String>,
    #[serde(default)]
    local_model: Option<String>,
    /// The model picked for each signed-in tool (none: the tool's default).
    #[serde(default)]
    tool_models: BTreeMap<String, String>,
}

impl StoredAi {
    fn model_for(&self, p: AiProvider) -> Option<String> {
        match p {
            AiProvider::Anthropic => self.model.clone(),
            AiProvider::Openai => self.openai_model.clone(),
            AiProvider::Local => self.local_model.clone(),
            AiProvider::Apple => Some(crate::ai_apple::APPLE_MODEL_NAME.into()),
            AiProvider::ClaudeCode | AiProvider::Codex | AiProvider::GeminiCli => {
                self.tool_models.get(p.key_name()).cloned()
            }
        }
    }
    fn base_for(&self, p: AiProvider) -> Option<String> {
        match p {
            AiProvider::Anthropic => self.base_url.clone(),
            AiProvider::Openai => self.openai_base_url.clone(),
            AiProvider::Local => self.local_base_url.clone(),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ errors

/// A coded message as an AI error (its code is the message's code).
pub(crate) fn ai_msg(m: crate::messages::Msg) -> Error {
    Error::Ai {
        code: m.code(),
        message: m.to_string(),
    }
}

/// An AI error with a stable code (`ai_*`) and a sentence to show.
pub(crate) fn ai_err(code: &'static str, message: impl Into<String>) -> Error {
    Error::Ai {
        code,
        message: message.into(),
    }
}

/// Removes the key, and anything that looks like an API key, from a message
/// a service wrote (OpenAI echoes part of a wrong key).
pub fn scrub(message: &str, key: &str) -> String {
    let mut m = message.to_string();
    let key = key.trim();
    if key.len() >= 4 {
        m = m.replace(key, "[key hidden]");
    }
    // `sk-…`, `sk-ant-…`, masked forms such as `sk-abc***xyz`, and long
    // opaque tokens.
    let re = Regex::new(r"(?i)\b(sk|key|api)[-_][A-Za-z0-9_\-*.]{4,}|[A-Za-z0-9_\-]{32,}")
        .expect("valid regex");
    let m = re.replace_all(&m, "[key hidden]").into_owned();
    let m = m.trim();
    let short: String = m.chars().take(300).collect();
    if short.len() < m.len() {
        format!("{short}…")
    } else {
        short
    }
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_else(|| "the address in Settings".into())
}

/// The service's own error message, cleaned.
fn service_message(body: &str, key: &str) -> String {
    let m = json_message(body).unwrap_or_else(|| body.chars().take(300).collect());
    let m = scrub(&m, key);
    if m.is_empty() { "no details".into() } else { m }
}

fn error_type(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/type")
                .or_else(|| v.pointer("/error/code"))
                .or_else(|| v.pointer("/type"))
                .and_then(Value::as_str)
                .map(String::from)
        })
        .unwrap_or_default()
}

/// A failed answer (`status` not 2xx) in plain words. `who` names the
/// service ("Anthropic", or the host of an OpenAI-compatible address).
pub(crate) fn status_error(
    who: &str,
    model: &str,
    status: u16,
    resp: &HttpResponse,
    key: &str,
) -> Error {
    let body = resp.text();
    let kind = error_type(&body);
    let detail = service_message(&body, key);
    let lower = detail.to_lowercase();
    let no_credit = status == 402
        || kind == "billing_error"
        || kind == "insufficient_quota"
        || lower.contains("credit balance")
        || lower.contains("insufficient_quota")
        || lower.contains("exceeded your current quota");
    if no_credit {
        return ai_err(
            "ai_no_credit",
            format!(
                "{who} says this account has no credit left. Add credit or a payment method in your {who} account, then try again."
            ),
        );
    }
    let model_missing = status == 404
        || kind == "not_found_error"
        || kind == "model_not_found"
        || (lower.contains("model")
            && (lower.contains("not found") || lower.contains("does not exist")));
    match status {
        401 => ai_err(
            "ai_wrong_key",
            format!(
                "{who} didn’t accept the API key. Check that you pasted the whole key, or make a new one, then save it in Settings → AI."
            ),
        ),
        403 => ai_err(
            "ai_not_allowed",
            format!("{who} refused: this key isn’t allowed to do that ({detail})."),
        ),
        _ if model_missing => ai_err(
            "ai_model_not_found",
            format!(
                "{who} doesn’t know the model “{model}”, or this key can’t use it. Pick another model in Settings → AI."
            ),
        ),
        429 => {
            let wait = resp
                .header("retry-after")
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|s| format!(" Try again in about {s} seconds."))
                .unwrap_or_else(|| " Wait a minute and try again.".into());
            ai_err(
                "ai_rate_limited",
                format!("{who} is limiting requests from this key right now.{wait}"),
            )
        }
        503 | 529 => ai_err(
            "ai_busy",
            format!("{who} is too busy right now. Try again in a moment."),
        ),
        500..=599 => ai_err(
            "ai_failed",
            format!("{who} had a problem (HTTP {status}). Try again in a moment."),
        ),
        _ => ai_err("ai_failed", format!("{who} refused the request: {detail}")),
    }
}

fn offline(who: &str) -> Error {
    ai_err(
        "ai_offline",
        format!(
            "Couldn’t reach {who}. Check your internet connection (or that the service is running) and try again."
        ),
    )
}

fn bad_answer(who: &str) -> Error {
    ai_err(
        "ai_bad_answer",
        format!("{who} sent an answer Posta couldn’t read. Try again, or pick another model."),
    )
}

// ------------------------------------------------------------------ providers

/// Something that answers a text request.
#[async_trait]
pub trait TextModel: Send + Sync {
    /// The service's name for messages ("Anthropic", a host name).
    fn service(&self) -> String;
    fn model(&self) -> &str;
    /// One answer to `user`, following `system`. The answer's text only.
    async fn complete(&self, system: &str, user: &str) -> Result<String>;
}

/// Anthropic's Messages API: `POST {base}/v1/messages` with `x-api-key` and
/// `anthropic-version`, body `{model, max_tokens, system, messages}`.
pub struct AnthropicModel {
    http: HttpClient,
    base_url: String,
    key: String,
    model: String,
}

impl AnthropicModel {
    pub fn new(http: HttpClient, base_url: &str, key: &str, model: &str) -> Self {
        Self {
            http,
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
            model: model.trim().to_string(),
        }
    }

    /// The request body (public for tests).
    pub fn body(&self, system: &str, user: &str) -> Value {
        let mut b = json!({
            "model": self.model,
            "max_tokens": ANTHROPIC_MAX_TOKENS,
            "system": system,
            "messages": [{"role": "user", "content": user}],
        });
        // Short writing needs little thinking; the offered models all take
        // `effort`. Other model ids get the plain request.
        if ANTHROPIC_MODELS.iter().any(|(id, _)| *id == self.model) {
            b["output_config"] = json!({"effort": "low"});
        }
        b
    }
}

#[async_trait]
impl TextModel for AnthropicModel {
    fn service(&self) -> String {
        if self.base_url == DEFAULT_ANTHROPIC_URL {
            "Anthropic".into()
        } else {
            format!("Anthropic ({})", host_of(&self.base_url))
        }
    }
    fn model(&self) -> &str {
        &self.model
    }

    async fn complete(&self, system: &str, user: &str) -> Result<String> {
        let who = self.service();
        let url = format!("{}/v1/messages", self.base_url);
        let body = self.body(system, user);
        let resp = self
            .http
            .send_once(|c| {
                c.post(&url)
                    .header("x-api-key", &self.key)
                    .header("anthropic-version", ANTHROPIC_VERSION)
                    .header("content-type", "application/json")
                    .json(&body)
            })
            .await
            .map_err(|_| offline(&who))?;
        if !(200..300).contains(&resp.status) {
            return Err(status_error(
                &who,
                &self.model,
                resp.status,
                &resp,
                &self.key,
            ));
        }
        let v: Value = resp.json().map_err(|_| bad_answer(&who))?;
        if v.get("stop_reason").and_then(Value::as_str) == Some("refusal") {
            return Err(ai_err(
                "ai_refused",
                "The AI declined to write this. Try different wording.",
            ));
        }
        let blocks = v
            .get("content")
            .and_then(Value::as_array)
            .ok_or_else(|| bad_answer(&who))?;
        // Thinking blocks come first on current models; only text counts.
        let text: String = blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        if text.trim().is_empty() {
            return Err(bad_answer(&who));
        }
        Ok(text)
    }
}

/// An OpenAI-compatible chat endpoint: `POST {base}/chat/completions` with
/// `Authorization: Bearer <key>` (left out when there is no key, for local
/// models).
pub struct OpenAiModel {
    http: HttpClient,
    base_url: String,
    key: String,
    model: String,
}

impl OpenAiModel {
    pub fn new(http: HttpClient, base_url: &str, key: &str, model: &str) -> Self {
        Self {
            http,
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
            model: model.trim().to_string(),
        }
    }
}

#[async_trait]
impl TextModel for OpenAiModel {
    fn service(&self) -> String {
        host_of(&self.base_url)
    }
    fn model(&self) -> &str {
        &self.model
    }

    async fn complete(&self, system: &str, user: &str) -> Result<String> {
        let who = self.service();
        let url = format!("{}/chat/completions", self.base_url);
        let body = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        });
        let resp = self
            .http
            .send_once(|c| {
                let r = c.post(&url).json(&body);
                if self.key.is_empty() {
                    r
                } else {
                    r.bearer_auth(&self.key)
                }
            })
            .await
            .map_err(|_| offline(&who))?;
        if !(200..300).contains(&resp.status) {
            return Err(status_error(
                &who,
                &self.model,
                resp.status,
                &resp,
                &self.key,
            ));
        }
        let v: Value = resp.json().map_err(|_| bad_answer(&who))?;
        let choice = v.pointer("/choices/0").ok_or_else(|| bad_answer(&who))?;
        if choice.get("finish_reason").and_then(Value::as_str) == Some("content_filter") {
            return Err(ai_err(
                "ai_refused",
                "The AI declined to write this. Try different wording.",
            ));
        }
        let text = choice
            .pointer("/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| bad_answer(&who))?;
        if text.trim().is_empty() {
            return Err(bad_answer(&who));
        }
        Ok(text.to_string())
    }
}

/// An OpenAI-compatible images endpoint: `POST {base}/images/generations`
/// `{model, prompt, n: 1, size}`; the answer's `data[0].b64_json` (or `url`,
/// which is then downloaded).
pub struct ImageModel {
    http: HttpClient,
    base_url: String,
    key: String,
    model: String,
    max_download: u64,
}

/// Largest picture downloaded from an image service's `url` answer.
pub const MAX_AI_IMAGE_BYTES: u64 = 50 * 1024 * 1024;

/// Where a picture named in an image service's answer may be downloaded
/// from: anywhere when the service itself is on this computer or network
/// (the person chose it), else public internet addresses only (the answer
/// is the service's to write, not the person's).
pub fn image_download_reach(base_url: &str) -> Reach {
    let local = reqwest::Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(is_local_host))
        .unwrap_or(false);
    if local { Reach::Any } else { Reach::PublicOnly }
}

impl ImageModel {
    pub fn new(http: HttpClient, base_url: &str, key: &str, model: &str) -> Self {
        Self {
            http,
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
            model: model.trim().to_string(),
            max_download: MAX_AI_IMAGE_BYTES,
        }
    }

    /// Sets the largest picture downloaded from a `url` answer (tests).
    pub fn with_download_limit(mut self, bytes: u64) -> Self {
        self.max_download = bytes;
        self
    }

    /// The image file's bytes.
    pub async fn generate(&self, prompt: &str, size: &str) -> Result<Vec<u8>> {
        let who = host_of(&self.base_url);
        let url = format!("{}/images/generations", self.base_url);
        let body = json!({"model": self.model, "prompt": prompt, "n": 1, "size": size});
        let resp = self
            .http
            .send_once(|c| {
                let r = c.post(&url).json(&body);
                if self.key.is_empty() {
                    r
                } else {
                    r.bearer_auth(&self.key)
                }
            })
            .await
            .map_err(|_| offline(&who))?;
        if !(200..300).contains(&resp.status) {
            return Err(status_error(
                &who,
                &self.model,
                resp.status,
                &resp,
                &self.key,
            ));
        }
        let v: Value = resp.json().map_err(|_| bad_answer(&who))?;
        let item = v.pointer("/data/0").ok_or_else(|| bad_answer(&who))?;
        if let Some(b64) = item.get("b64_json").and_then(Value::as_str) {
            use base64::Engine;
            return base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|_| bad_answer(&who));
        }
        let link = item
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| bad_answer(&who))?
            .to_string();
        // Through the automation fetcher: http(s) only, checked addresses on
        // every hop, and at most `max_download` bytes read.
        let got = fetch::request(
            reqwest::Method::GET,
            &link,
            &[("Accept", "image/*".into())],
            None,
            &fetch::Limits {
                max_bytes: self.max_download,
                timeout: std::time::Duration::from_secs(120),
                reach: image_download_reach(&self.base_url),
                follow_redirects: true,
            },
        )
        .await
        .map_err(|e| {
            ai_err(
                "ai_failed",
                format!("{who} made the image but Posta couldn’t download it: {e}"),
            )
        })?;
        if !(200..300).contains(&got.status) || got.body.is_empty() {
            return Err(ai_err(
                "ai_failed",
                format!("{who} made the image but Posta couldn’t download it. Try again."),
            ));
        }
        Ok(got.body)
    }

    /// Checks the address and key without making an image: `GET {base}/models`.
    pub async fn check(&self) -> Result<()> {
        let who = host_of(&self.base_url);
        let url = format!("{}/models", self.base_url);
        let resp = self
            .http
            .send_once(|c| {
                let r = c.get(&url);
                if self.key.is_empty() {
                    r
                } else {
                    r.bearer_auth(&self.key)
                }
            })
            .await
            .map_err(|_| offline(&who))?;
        if !(200..300).contains(&resp.status) {
            return Err(status_error(
                &who,
                &self.model,
                resp.status,
                &resp,
                &self.key,
            ));
        }
        // When the service lists its models, the chosen one should be there.
        if let Ok(v) = resp.json::<Value>()
            && let Some(list) = v.get("data").and_then(Value::as_array)
            && !list.is_empty()
            && !list
                .iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some(self.model.as_str()))
        {
            return Err(ai_err(
                "ai_model_not_found",
                format!(
                    "{who} doesn’t list the model “{}”. Check the model name in Settings → AI.",
                    self.model
                ),
            ));
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ prompts

const PLAIN: &str = "Write plain text for a social media post: no Markdown, no headings, no surrounding quotes, and no introduction or notes about what you did. Keep links, @mentions, #hashtags and emojis unless told otherwise.";

fn limit_line(max: Option<usize>, platforms: &[String]) -> String {
    match max {
        Some(n) if n > 0 => {
            let on = if platforms.is_empty() {
                String::new()
            } else {
                format!(" (the limit on {})", join_names(platforms))
            };
            format!(" The result must be at most {n} characters{on}.")
        }
        _ => String::new(),
    }
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn check_tone(tone: Option<&str>) -> Result<Option<String>> {
    match tone.map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(None),
        Some(t) if TONES.contains(&t.to_lowercase().as_str()) => Ok(Some(t.to_lowercase())),
        Some(t) => Err(Error::Invalid(format!(
            "unknown tone “{t}”. Choose friendly, professional or playful"
        ))),
    }
}

fn check_text(text: &str, what: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(Error::Invalid(format!(
            "there is no {what} to send to the AI"
        )));
    }
    if text.chars().count() > MAX_INPUT_CHARS {
        return Err(Error::Invalid(format!(
            "the {what} is too long for the AI (at most {MAX_INPUT_CHARS} characters)"
        )));
    }
    Ok(())
}

/// The system and user messages for a writing-assistant request.
pub fn rewrite_prompt(r: &AiRewrite) -> Result<(String, String)> {
    check_text(&r.text, "text")?;
    let task = match r.action {
        RewriteAction::Improve => {
            "Improve this text: make it clearer and more engaging, keeping its meaning, facts and voice.".to_string()
        }
        RewriteAction::Shorten => "Make this text shorter, keeping its main point and voice.".into(),
        RewriteAction::Lengthen => {
            "Make this text a little longer and richer, keeping its voice. Don’t invent facts, numbers, quotes or links.".into()
        }
        RewriteAction::Fix => {
            "Fix spelling, grammar and punctuation only. Change nothing else: same words, same order, same line breaks.".into()
        }
        RewriteAction::Tone => {
            let tone = check_tone(r.tone.as_deref())?
                .ok_or_else(|| Error::Invalid("choose a tone".into()))?;
            format!("Rewrite this text in a {tone} tone, keeping its meaning and facts.")
        }
        RewriteAction::Translate => {
            let lang = r
                .language
                .as_deref()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .ok_or_else(|| Error::Invalid("choose a language to translate into".into()))?;
            if lang.chars().count() > 60 {
                return Err(Error::Invalid("the language name is too long".into()));
            }
            format!("Translate this text into {lang}. Keep the meaning, tone and line breaks.")
        }
    };
    let part = if r.partial {
        " The text is one part of a longer post: return only the rewritten part."
    } else {
        ""
    };
    let keep_lang = if r.action == RewriteAction::Translate {
        ""
    } else {
        " Answer in the same language as the text."
    };
    // A selection is a part of the post; the limit is for the whole post.
    let limit = if r.partial || r.action == RewriteAction::Fix {
        String::new()
    } else {
        limit_line(r.max_length, &r.platforms)
    };
    let system = format!(
        "You help a person edit a social media post. {PLAIN}{keep_lang}{part}{limit} Reply with the new text only."
    );
    let user = format!("{task}\n\nText:\n{}", r.text.trim());
    Ok((system, user))
}

/// The system and user messages for one generated draft.
pub fn generate_prompt(
    g: &AiGenerate,
    platform: Option<&str>,
    max: Option<usize>,
) -> Result<(String, String)> {
    check_text(&g.topic, "topic")?;
    let tone = check_tone(g.tone.as_deref())?;
    let platforms: Vec<String> = platform.map(|p| vec![p.to_string()]).unwrap_or_default();
    let system = format!(
        "You write social media posts for a person to publish. {PLAIN} Don’t invent facts, numbers, quotes or links the person didn’t give.{} Reply with the post only.",
        limit_line(max, &platforms)
    );
    let mut user = match platform {
        Some(p) => format!("Write a post for {p} about: {}", g.topic.trim()),
        None => format!("Write a social media post about: {}", g.topic.trim()),
    };
    if let Some(t) = tone {
        user.push_str(&format!("\nTone: {t}"));
    }
    if let Some(a) = g
        .audience
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        user.push_str(&format!("\nAudience: {a}"));
    }
    Ok((system, user))
}

/// The system and user messages for splitting `text` into posts of at most
/// `max` characters.
pub fn split_prompt(text: &str, max: usize) -> (String, String) {
    let system = format!(
        "You split a long social media post into a thread of shorter posts. Keep the exact wording, order and line breaks: don’t add, remove, reword or number anything. Every post must be at most {max} characters. Split where the meaning allows, between paragraphs or sentences. Reply with JSON only, in this form: {{\"posts\": [\"first post\", \"second post\"]}}"
    );
    (system, text.trim().to_string())
}

/// Tidies a model's answer: code fences, wrapping quotes, outer spaces.
pub fn clean_answer(s: &str) -> String {
    let mut t = s.trim();
    if t.starts_with("```") {
        t = t.trim_start_matches('`');
        // A language tag on the fence line.
        if let Some(nl) = t.find('\n') {
            let first = &t[..nl];
            if !first.trim().contains(' ') {
                t = &t[nl + 1..];
            }
        }
        t = t.trim_end().trim_end_matches('`').trim();
    }
    for (a, b) in [("\"", "\""), ("“", "”"), ("'", "'")] {
        if t.len() > 2
            && t.starts_with(a)
            && t.ends_with(b)
            && !t[a.len()..t.len() - b.len()].contains(a)
        {
            t = &t[a.len()..t.len() - b.len()];
        }
    }
    t.trim().to_string()
}

/// The posts in a split answer (`{"posts": [...]}` or a bare array), if it
/// can be read.
pub fn parse_posts(answer: &str) -> Option<Vec<String>> {
    let a = clean_answer(answer);
    let read = |s: &str| -> Option<Vec<String>> {
        let v: Value = serde_json::from_str(s).ok()?;
        let arr = v.get("posts").unwrap_or(&v).as_array()?;
        let posts: Vec<String> = arr
            .iter()
            .filter_map(|p| match p {
                Value::String(s) => Some(s.clone()),
                Value::Object(o) => o.get("post").and_then(Value::as_str).map(String::from),
                _ => None,
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        (!posts.is_empty()).then_some(posts)
    };
    if let Some(p) = read(&a) {
        return Some(p);
    }
    let (s, e) = (a.find('{')?, a.rfind('}')?);
    if s < e {
        return read(&a[s..=e]);
    }
    None
}

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

// ------------------------------------------------------------------ splitting

/// Splits `text` into posts that each fit: `fits(index, post)` says whether
/// a post at that place in the thread is short enough. Greedy: as much as
/// fits in each post, breaking between paragraphs, then lines, then
/// sentences, then words, then characters. Words are never changed.
pub fn split_to_fit(text: &str, fits: &dyn Fn(usize, &str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let text = text.trim();
    if text.is_empty() {
        return out;
    }
    pack(text, 0, fits, &mut out);
    out.retain(|p| !p.trim().is_empty());
    out
}

const LEVELS: usize = 5;

fn pieces(text: &str, level: usize) -> (Vec<String>, &'static str) {
    match level {
        0 => (
            text.split("\n\n")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            "\n\n",
        ),
        1 => (
            text.split('\n')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            "\n",
        ),
        2 => {
            // After . ! ? (and closing quotes or brackets) followed by space.
            let mut v = Vec::new();
            let mut cur = String::new();
            let chars: Vec<char> = text.chars().collect();
            for (i, c) in chars.iter().enumerate() {
                cur.push(*c);
                let end = matches!(c, '.' | '!' | '?' | '…');
                if end && chars.get(i + 1).is_some_and(|n| n.is_whitespace()) {
                    v.push(cur.trim().to_string());
                    cur.clear();
                }
            }
            if !cur.trim().is_empty() {
                v.push(cur.trim().to_string());
            }
            (v, " ")
        }
        3 => (text.split_whitespace().map(String::from).collect(), " "),
        _ => (text.chars().map(String::from).collect(), ""),
    }
}

/// Adds `text` to `out` (the last post may still grow), as posts that fit.
fn pack(text: &str, level: usize, fits: &dyn Fn(usize, &str) -> bool, out: &mut Vec<String>) {
    let (parts, sep) = pieces(text, level);
    // The post being filled: the last one in `out`, if it was started at
    // this call.
    let mut open = false;
    for part in parts {
        if open {
            let idx = out.len() - 1;
            let cand = format!("{}{sep}{part}", out[idx]);
            if fits(idx, &cand) {
                out[idx] = cand;
                continue;
            }
        }
        if fits(out.len(), &part) {
            out.push(part);
            open = true;
        } else if level + 1 < LEVELS {
            pack(&part, level + 1, fits, out);
            open = true;
        } else {
            // One character over the limit (limit 0): keep it as it is.
            out.push(part);
            open = false;
        }
    }
}

// ------------------------------------------------------------------ keys

/// Where a saved key may go: `scheme://host:port` of the address it was
/// saved for, kept next to the key as `<name>.origin`.
fn origin(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url.trim()).ok()?;
    Some(format!(
        "{}://{}:{}",
        u.scheme(),
        u.host_str()?.to_ascii_lowercase(),
        u.port_or_known_default()?
    ))
}

fn origin_name(key_name: &str) -> String {
    format!("{key_name}.origin")
}

/// Whether `url`'s host is this computer or the local network.
fn is_local_url(url: &str) -> bool {
    reqwest::Url::parse(url.trim())
        .ok()
        .and_then(|u| u.host_str().map(is_local_host))
        .unwrap_or(false)
}

/// A saved key, as it relates to an address.
enum SavedKey {
    /// None is saved.
    None,
    /// Saved for this address's origin.
    Here(String),
    /// Saved for another address.
    Elsewhere,
}

fn saved_key(keys: &BTreeMap<String, String>, name: &str, url: &str) -> SavedKey {
    let Some(k) = keys.get(name) else {
        return SavedKey::None;
    };
    match (keys.get(&origin_name(name)), origin(url)) {
        (Some(saved), Some(here)) if *saved == here => SavedKey::Here(k.clone()),
        _ => SavedKey::Elsewhere,
    }
}

fn key_again() -> Error {
    Error::Invalid(
        "Enter the key again: the address changed. Posta sends a saved key only to the address it was saved for."
            .into(),
    )
}

/// The key to send to `url`: the one typed, else the one saved for this
/// address. A key saved for another address is never sent: it must be
/// typed again, unless the address is on this computer or network (a local
/// model, which may need no key).
fn pick_key(
    keys: &BTreeMap<String, String>,
    name: &str,
    url: &str,
    typed: Option<&str>,
) -> Result<Option<String>> {
    if let Some(k) = typed.map(str::trim).filter(|k| !k.is_empty()) {
        return Ok(Some(k.to_string()));
    }
    match saved_key(keys, name, url) {
        SavedKey::Here(k) => Ok(Some(k)),
        SavedKey::None => Ok(None),
        SavedKey::Elsewhere if is_local_url(url) => Ok(None),
        SavedKey::Elsewhere => Err(key_again()),
    }
}

/// The saved key for the image service at `base`: its own key when saved
/// for this address, else the text (OpenAI-compatible) key when that was
/// saved for this address. An image key saved for another address must be
/// typed again (unless `base` is local, as in [`pick_key`]).
fn image_key(keys: &BTreeMap<String, String>, base: &str) -> Result<Option<String>> {
    match saved_key(keys, "image", base) {
        SavedKey::Here(k) => return Ok(Some(k)),
        SavedKey::None => {}
        SavedKey::Elsewhere => {
            if let SavedKey::Here(k) = saved_key(keys, AiProvider::Openai.key_name(), base) {
                return Ok(Some(k));
            }
            return pick_key(keys, "image", base, None);
        }
    }
    match saved_key(keys, AiProvider::Openai.key_name(), base) {
        SavedKey::Here(k) => Ok(Some(k)),
        _ => Ok(None),
    }
}

/// A key goes over `https://`, or over `http://` only to this computer or
/// the local network.
fn check_key_transport(url: &str, key: Option<&str>) -> Result<()> {
    if key.is_some_and(|k| !k.is_empty())
        && reqwest::Url::parse(url.trim()).is_ok_and(|u| u.scheme() == "http")
        && !is_local_url(url)
    {
        return Err(Error::Invalid(
            "Posta sends a key only over https://. Use the service’s https:// address (http:// is for a service on this computer or network)."
                .into(),
        ));
    }
    Ok(())
}

impl AiProvider {
    /// The address requests go to, from the saved or typed base address.
    /// `None` for the choices on this computer, which never get a key.
    fn address(self, base: Option<&str>) -> Option<String> {
        match self {
            AiProvider::Anthropic => Some(base.unwrap_or(DEFAULT_ANTHROPIC_URL).to_string()),
            AiProvider::Openai => base.map(String::from),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ Posta

impl Posta {
    /// The saved keys and their origins. A key saved before origins were
    /// recorded is bound, on this first read, to the address saved now.
    fn bound_ai_keys(&self) -> Result<BTreeMap<String, String>> {
        let mut keys = self.ai_keys()?;
        let s = self.stored_ai()?;
        let addresses = [
            (
                AiProvider::Anthropic.key_name(),
                AiProvider::Anthropic.address(s.base_url.as_deref()),
            ),
            (
                AiProvider::Openai.key_name(),
                AiProvider::Openai.address(s.openai_base_url.as_deref()),
            ),
            ("image", s.image_base_url.clone()),
        ];
        let mut changed = false;
        for (name, address) in addresses {
            if keys.contains_key(name)
                && !keys.contains_key(&origin_name(name))
                && let Some(o) = address.as_deref().and_then(origin)
            {
                keys.insert(origin_name(name), o);
                changed = true;
            }
        }
        if changed {
            self.save_ai_keys(&keys)?;
        }
        Ok(keys)
    }

    /// Saves `key` as `name`, bound to `url`'s origin.
    fn save_bound_key(
        &self,
        keys: &mut BTreeMap<String, String>,
        name: &str,
        url: &str,
        key: &str,
    ) -> Result<()> {
        let o =
            origin(url).ok_or_else(|| Error::Invalid(format!("“{url}” isn’t a web address")))?;
        keys.insert(name.into(), key.to_string());
        keys.insert(origin_name(name), o);
        self.save_ai_keys(keys)
    }

    fn stored_ai(&self) -> Result<StoredAi> {
        Ok(self
            .db(|c| db::get_setting(c, AI_SETTINGS_KEY))?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    fn save_stored_ai(&self, s: &StoredAi) -> Result<()> {
        let v = serde_json::to_string(s)?;
        self.db(|c| db::set_setting(c, AI_SETTINGS_KEY, &v))?;
        self.changed();
        Ok(())
    }

    fn ai_keys(&self) -> Result<BTreeMap<String, String>> {
        Ok(self
            .inner
            .secrets
            .get(AI_SECRET_KEY)?
            .map(|m| {
                m.into_iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                    .filter(|(_, v)| !v.is_empty())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn save_ai_keys(&self, keys: &BTreeMap<String, String>) -> Result<()> {
        if keys.is_empty() {
            return self.inner.secrets.delete(AI_SECRET_KEY);
        }
        let map = keys
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        self.inner.secrets.set(AI_SECRET_KEY, &map)
    }

    /// The AI settings, without keys.
    pub async fn ai_settings(&self) -> Result<AiSettings> {
        let keys = self.bound_ai_keys()?;
        let s = self.stored_ai()?;
        let p = s.provider;
        let base_url = s.base_for(p);
        // A key counts only for the address it was saved for.
        let has_key = p
            .address(base_url.as_deref())
            .is_some_and(|a| matches!(saved_key(&keys, p.key_name(), &a), SavedKey::Here(_)));
        let model = s.model_for(p).unwrap_or_else(|| match p {
            AiProvider::Anthropic => DEFAULT_MODEL.into(),
            _ => String::new(),
        });
        let ready = match p {
            AiProvider::Anthropic => has_key,
            AiProvider::Openai | AiProvider::Local => base_url.is_some() && !model.is_empty(),
            // Found (or not) when used: the tool says.
            _ => true,
        };
        let image_has_key = s
            .image_base_url
            .as_deref()
            .is_some_and(|b| image_key(&keys, b).is_ok_and(|k| k.is_some()));
        Ok(AiSettings {
            provider: p,
            model,
            base_url,
            has_key,
            ready,
            models: ANTHROPIC_MODELS
                .iter()
                .map(|(id, label)| AiModelChoice {
                    id: (*id).into(),
                    label: (*label).into(),
                })
                .collect(),
            image: ImageAiSettings {
                ready: s.image_base_url.is_some() && s.image_model.is_some(),
                base_url: s.image_base_url,
                model: s.image_model,
                has_key: image_has_key,
            },
        })
    }

    /// Checks and saves the text settings; a key goes in the secret store.
    /// Does not contact the service (see [`Posta::test_ai`]).
    ///
    /// A key is saved for its address (scheme, host and port). Saving
    /// another address with no key typed is refused while a key is saved
    /// for the old one ("Enter the key again"), except for a service on
    /// this computer or network, which may need none; the old key is then
    /// kept for the old address and never sent to the new one.
    pub async fn set_ai_settings(&self, input: AiSettingsInput) -> Result<AiSettings> {
        let (model, base) = check_input(&input)?;
        let mut keys = self.bound_ai_keys()?;
        let name = input.provider.key_name();
        if let Some(address) = input.provider.address(base.as_deref()) {
            let key = pick_key(&keys, name, &address, input.api_key.as_deref())?;
            check_key_transport(&address, key.as_deref())?;
            if let Some(k) = input
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                self.save_bound_key(&mut keys, name, &address, k)?;
            }
        }
        let mut s = self.stored_ai()?;
        s.provider = input.provider;
        match input.provider {
            AiProvider::Anthropic => {
                s.model = Some(model);
                s.base_url = base;
            }
            AiProvider::Openai => {
                s.openai_model = Some(model);
                s.openai_base_url = base;
            }
            AiProvider::Local => {
                s.local_model = Some(model);
                s.local_base_url = base;
            }
            AiProvider::Apple => {}
            AiProvider::ClaudeCode | AiProvider::Codex | AiProvider::GeminiCli => {
                // Blank: the tool's own default model.
                if model.is_empty() {
                    s.tool_models.remove(input.provider.key_name());
                } else {
                    s.tool_models
                        .insert(input.provider.key_name().into(), model);
                }
            }
        }
        self.save_stored_ai(&s)?;
        self.ai_settings().await
    }

    /// Forgets all AI settings and keys (text and images).
    pub async fn clear_ai_settings(&self) -> Result<()> {
        self.inner.secrets.delete(AI_SECRET_KEY)?;
        self.db(|c| db::delete_setting(c, AI_SETTINGS_KEY))?;
        self.changed();
        Ok(())
    }

    /// Saves the image settings (OpenAI-compatible images endpoint).
    pub async fn set_image_ai_settings(&self, input: ImageAiInput) -> Result<AiSettings> {
        let base = check_url(&input.base_url)?;
        let model = input.model.trim();
        if model.is_empty() {
            return Err(Error::Invalid("fill in the image model name".into()));
        }
        let mut keys = self.bound_ai_keys()?;
        let typed = input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());
        let key = match typed {
            Some(k) => Some(k.to_string()),
            None => image_key(&keys, &base)?,
        };
        check_key_transport(&base, key.as_deref())?;
        if let Some(k) = typed {
            self.save_bound_key(&mut keys, "image", &base, k)?;
        }
        let mut s = self.stored_ai()?;
        s.image_base_url = Some(base);
        s.image_model = Some(model.into());
        self.save_stored_ai(&s)?;
        self.ai_settings().await
    }

    /// Forgets the image settings and the image key.
    pub async fn clear_image_ai_settings(&self) -> Result<AiSettings> {
        let mut s = self.stored_ai()?;
        s.image_base_url = None;
        s.image_model = None;
        let mut keys = self.ai_keys()?;
        keys.remove("image");
        keys.remove(&origin_name("image"));
        self.save_ai_keys(&keys)?;
        self.save_stored_ai(&s)?;
        self.ai_settings().await
    }

    /// The text model to use: from `input` (a test before saving; an empty
    /// key uses the saved one) or the saved settings.
    /// A saved key is used only for the address it was saved for.
    fn text_model(&self, input: Option<&AiSettingsInput>) -> Result<Arc<dyn TextModel>> {
        let keys = self.bound_ai_keys()?;
        let s = self.stored_ai()?;
        let (provider, model, base, typed) = match input {
            Some(i) => {
                let (model, base) = check_input(i)?;
                (i.provider, model, base, i.api_key.as_deref())
            }
            None => {
                let p = s.provider;
                let model = s.model_for(p).unwrap_or_else(|| match p {
                    AiProvider::Anthropic => DEFAULT_MODEL.into(),
                    _ => String::new(),
                });
                (p, model, s.base_for(p), None)
            }
        };
        let key = match provider.address(base.as_deref()) {
            Some(address) => {
                let key = pick_key(&keys, provider.key_name(), &address, typed)?;
                check_key_transport(&address, key.as_deref())?;
                key
            }
            None => None,
        };
        let http = self.inner.http.clone();
        match provider {
            AiProvider::Anthropic => {
                let key = key.ok_or_else(|| {
                    ai_err(
                        "ai_no_key",
                        "Add your Anthropic API key in Settings → AI to use the AI tools.",
                    )
                })?;
                let base = base.unwrap_or_else(|| DEFAULT_ANTHROPIC_URL.into());
                Ok(Arc::new(AnthropicModel::new(http, &base, &key, &model)))
            }
            AiProvider::Openai => {
                let base = base.ok_or_else(|| {
                    ai_err(
                        "ai_no_key",
                        "Set up the AI service’s address in Settings → AI to use the AI tools.",
                    )
                })?;
                if model.is_empty() {
                    return Err(ai_err(
                        "ai_no_key",
                        "Fill in the model name in Settings → AI to use the AI tools.",
                    ));
                }
                Ok(Arc::new(OpenAiModel::new(
                    http,
                    &base,
                    key.as_deref().unwrap_or(""),
                    &model,
                )))
            }
            AiProvider::Local => {
                let base = base.ok_or_else(|| ai_msg(crate::messages::Msg::AiLocalNoModel))?;
                if model.is_empty() {
                    return Err(ai_msg(crate::messages::Msg::AiLocalNoModel));
                }
                Ok(Arc::new(crate::ai_local::LocalModel::new(&base, &model)?))
            }
            AiProvider::Apple => Ok(Arc::new(crate::ai_apple::AppleModel::new(
                self.apple_bridge(),
            ))),
            AiProvider::ClaudeCode | AiProvider::Codex | AiProvider::GeminiCli => {
                let tool = provider.tool().expect("a tool");
                Ok(Arc::new(crate::ai_cli::CliModel::new(
                    tool,
                    Some(model).filter(|m| !m.is_empty()),
                    self.cli_env(),
                )))
            }
        }
    }

    /// Where signed-in tools are found and run: this computer, or a test's
    /// folder of scripts.
    pub(crate) fn cli_env(&self) -> Arc<crate::ai_cli::CliEnv> {
        let mut slot = self.inner.cli_env.lock().unwrap_or_else(|e| e.into_inner());
        slot.get_or_insert_with(|| Arc::new(crate::ai_cli::CliEnv::system()))
            .clone()
    }

    /// Replaces where signed-in tools are found and run (tests).
    pub fn set_cli_env(&self, env: crate::ai_cli::CliEnv) {
        *self.inner.cli_env.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(env));
    }

    /// The signed-in AI tools on this computer (Claude Code, Codex, Gemini
    /// CLI): where, which version, signed in or not, the plan and how much
    /// of it is used when the tool says. Reads no sign-in. Looks again
    /// for the login shell's `PATH` (kept a minute).
    pub async fn detect_ai_tools(&self) -> crate::ai_cli::ToolDetection {
        let fresh = {
            let mut slot = self.inner.cli_env.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|e| e.is_system()) {
                *slot = None;
            }
            drop(slot);
            self.cli_env()
        };
        fresh.detect().await
    }

    /// The bridge to Apple's model: the helper program, or a test's fake.
    pub(crate) fn apple_bridge(&self) -> Arc<dyn crate::ai_apple::AppleBridge> {
        let slot = self
            .inner
            .apple_bridge
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match &*slot {
            Some(b) => b.clone(),
            None => Arc::new(crate::ai_apple::HelperBridge::locate()),
        }
    }

    /// Replaces the Apple Intelligence helper (tests).
    pub fn set_apple_bridge(&self, bridge: Arc<dyn crate::ai_apple::AppleBridge>) {
        *self
            .inner
            .apple_bridge
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(bridge);
    }

    /// Looks for model apps on this computer (Ollama, LM Studio, Jan,
    /// llama.cpp) on their usual ports; `127.0.0.1` and `::1` only, a short
    /// `GET` each, no text sent. See [`crate::ai_local::detect`].
    pub async fn detect_local_ai(&self) -> crate::ai_local::LocalDetection {
        crate::ai_local::detect().await
    }

    /// Whether Apple's on-device model can be used here, and why not.
    pub async fn apple_ai_status(&self) -> crate::ai_apple::AppleStatus {
        self.apple_bridge().status().await
    }

    /// Sends a tiny request to check the settings (`input`) or the saved
    /// ones. Costs a few tokens.
    pub async fn test_ai(&self, input: Option<AiSettingsInput>) -> Result<AiTestResult> {
        let provider = match &input {
            Some(i) => i.provider,
            None => self.stored_ai()?.provider,
        };
        if provider == AiProvider::Apple {
            let st = self.apple_ai_status().await;
            if let Some(r) = st.reason.filter(|_| !st.available) {
                return Err(crate::ai_apple::unavailable_error(r));
            }
        }
        let m = self.text_model(input.as_ref())?;
        m.complete("Reply with the single word OK.", "Test").await?;
        match provider {
            AiProvider::Local => {
                return Ok(AiTestResult {
                    message: crate::messages::Msg::AiLocalWorks {
                        model: m.model().to_string(),
                        app: m.service(),
                    }
                    .to_string(),
                    model: m.model().to_string(),
                });
            }
            AiProvider::Apple => {
                return Ok(AiTestResult {
                    message: crate::messages::Msg::AiAppleWorks.to_string(),
                    model: m.model().to_string(),
                });
            }
            AiProvider::ClaudeCode | AiProvider::Codex | AiProvider::GeminiCli => {
                return Ok(AiTestResult {
                    message: crate::messages::Msg::AiToolWorks { tool: m.service() }.to_string(),
                    model: m.model().to_string(),
                });
            }
            _ => {}
        }
        let name = ANTHROPIC_MODELS
            .iter()
            .find(|(id, _)| *id == m.model())
            .map(|(_, l)| l.split(':').next().unwrap_or(l).to_string())
            .unwrap_or_else(|| m.model().to_string());
        Ok(AiTestResult {
            message: format!("It works: {} answered through {}.", name, m.service()),
            model: m.model().to_string(),
        })
    }

    /// One answer from the AI chosen in Settings → AI, for the assistant
    /// (`posta-agent`), which writes its own instructions and conversation.
    pub async fn ai_complete(&self, system: &str, user: &str) -> Result<String> {
        let m = self.text_model(None)?;
        m.complete(system, user).await
    }

    /// Which AI answers: the service's name and the model, for the
    /// assistant's header ("Claude Code", "sonnet").
    pub fn ai_label(&self) -> Result<(String, String)> {
        let m = self.text_model(None)?;
        Ok((m.service(), m.model().to_string()))
    }

    /// The writing assistant: the text rewritten as asked. Changes nothing
    /// in Posta; the app shows the answer next to the original.
    pub async fn ai_rewrite(&self, r: AiRewrite) -> Result<String> {
        let (system, user) = rewrite_prompt(&r)?;
        let m = self.text_model(None)?;
        let answer = clean_answer(&m.complete(&system, &user).await?);
        if answer.is_empty() {
            return Err(bad_answer(&m.service()));
        }
        Ok(answer)
    }

    /// One draft per platform among `channel_ids` (or one general draft),
    /// each written for that platform's limit. A draft over its limit is
    /// asked to be shortened once.
    pub async fn ai_generate(&self, g: AiGenerate) -> Result<Vec<AiDraft>> {
        // Checks the request before anything is sent.
        generate_prompt(&g, None, None)?;
        let m = self.text_model(None)?;
        // Platforms in the order their channels were given.
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for id in &g.channel_ids {
            let ch = self.get_channel(id).await?;
            match groups.iter_mut().find(|(p, _)| *p == ch.provider) {
                Some((_, ids)) => ids.push(ch.id),
                None => groups.push((ch.provider, vec![ch.id])),
            }
        }
        let mut jobs = tokio::task::JoinSet::new();
        if groups.is_empty() {
            let (system, user) = generate_prompt(&g, None, None)?;
            let m = m.clone();
            jobs.spawn(async move {
                let text = clean_answer(&m.complete(&system, &user).await?);
                let count = text.chars().count();
                Ok::<_, Error>((
                    0usize,
                    AiDraft {
                        provider: None,
                        platform: "Any platform".into(),
                        channel_ids: vec![],
                        max_length: None,
                        text,
                        count,
                    },
                ))
            });
        }
        for (i, (provider, ids)) in groups.into_iter().enumerate() {
            let p = self.provider(&provider)?;
            let name = p.info().name;
            let counter = self.counter(&ids)?;
            let max = counter.max(0);
            let (system, user) = generate_prompt(&g, Some(&name), max)?;
            let m = m.clone();
            jobs.spawn(async move {
                let mut text = clean_answer(&m.complete(&system, &user).await?);
                if let Some(n) = max
                    && !counter.fits(0, &text)
                {
                    let (sys, usr) = rewrite_prompt(&AiRewrite {
                        text: text.clone(),
                        action: RewriteAction::Shorten,
                        tone: None,
                        language: None,
                        max_length: Some(n),
                        platforms: vec![name.clone()],
                        partial: false,
                    })?;
                    let shorter = clean_answer(&m.complete(&sys, &usr).await?);
                    if !shorter.is_empty() {
                        text = shorter;
                    }
                }
                let count = counter.count(0, &text);
                Ok((
                    i,
                    AiDraft {
                        provider: Some(provider),
                        platform: name,
                        channel_ids: ids,
                        max_length: max,
                        text,
                        count,
                    },
                ))
            });
        }
        let mut drafts: Vec<(usize, AiDraft)> = Vec::new();
        while let Some(res) = jobs.join_next().await {
            let r = res.map_err(|e| ai_err("ai_failed", format!("The AI request stopped: {e}")))?;
            drafts.push(r?);
        }
        drafts.sort_by_key(|(i, _)| *i);
        Ok(drafts.into_iter().map(|(_, d)| d).collect())
    }

    /// Splits `text` into a thread whose posts each fit the channels' limit
    /// (and `max_length`). The AI picks where to split; if it changed any
    /// words or left a post too long, Posta splits that part itself.
    pub async fn ai_split(&self, s: AiSplit) -> Result<AiThread> {
        check_text(&s.text, "text")?;
        let counter = self.counter(&s.channel_ids)?.with_cap(s.max_length);
        let max = [counter.max(0), counter.max(1)]
            .into_iter()
            .flatten()
            .min()
            .ok_or_else(|| {
                Error::Invalid(
                    "these channels have no length limit, so there is nothing to split".into(),
                )
            })?;
        let fits = |i: usize, t: &str| counter.fits(i, t);
        if fits(0, s.text.trim()) {
            return Err(Error::Invalid(format!(
                "the text already fits in one post (at most {max} characters)"
            )));
        }
        let m = self.text_model(None)?;
        let (system, user) = split_prompt(&s.text, max);
        let answer = m.complete(&system, &user).await?;
        let mut adjusted = false;
        let proposed = match parse_posts(&answer) {
            Some(p) if words(&p.join(" ")) == words(&s.text) => p,
            _ => {
                adjusted = true;
                vec![s.text.trim().to_string()]
            }
        };
        let mut posts: Vec<String> = Vec::new();
        for p in proposed {
            if fits(posts.len(), &p) {
                posts.push(p);
            } else {
                // Splits this part itself, numbering on from the posts so far.
                let base = posts.len();
                let parts = split_to_fit(&p, &|i, t| fits(base + i, t));
                if !(parts.len() == 1 && parts[0] == p) {
                    adjusted = true;
                }
                posts.extend(parts);
            }
        }
        Ok(AiThread {
            posts,
            max_length: max,
            adjusted,
        })
    }

    /// Makes an image and adds it to the media library.
    pub async fn ai_image(&self, r: AiImageRequest) -> Result<Media> {
        check_text(&r.prompt, "description")?;
        let size = r.size.as_deref().unwrap_or(IMAGE_SIZES[0]);
        if !IMAGE_SIZES.contains(&size) {
            return Err(Error::Invalid(format!("unknown image size “{size}”")));
        }
        let model = self.image_model()?;
        let bytes = model.generate(r.prompt.trim(), size).await?;
        let kind = infer::get(&bytes).filter(|k| k.mime_type().starts_with("image/"));
        let Some(kind) = kind else {
            return Err(ai_err(
                "ai_bad_answer",
                "The image service sent something that isn’t a picture. Try again.",
            ));
        };
        let tmp = self
            .inner
            .media_dir
            .join(format!("ai-{}.{}", Uuid::new_v4(), kind.extension()));
        std::fs::write(&tmp, &bytes)?;
        let res = self.import_media(&tmp).await;
        let _ = std::fs::remove_file(&tmp);
        res
    }

    /// Checks the image settings (`input`, or the saved ones) without making
    /// an image.
    pub async fn test_image_ai(&self, input: Option<ImageAiInput>) -> Result<AiTestResult> {
        let model = match input {
            Some(i) => {
                let base = check_url(&i.base_url)?;
                if i.model.trim().is_empty() {
                    return Err(Error::Invalid("fill in the image model name".into()));
                }
                let key = match i
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                {
                    Some(k) => Some(k.to_string()),
                    None => image_key(&self.bound_ai_keys()?, &base)?,
                };
                check_key_transport(&base, key.as_deref())?;
                ImageModel::new(
                    self.inner.http.clone(),
                    &base,
                    key.as_deref().unwrap_or(""),
                    &i.model,
                )
            }
            None => self.image_model()?,
        };
        model.check().await?;
        Ok(AiTestResult {
            message: format!(
                "It works: {} accepted the key and offers “{}”.",
                host_of(&model.base_url),
                model.model
            ),
            model: model.model.clone(),
        })
    }

    fn image_model(&self) -> Result<ImageModel> {
        let keys = self.bound_ai_keys()?;
        let s = self.stored_ai()?;
        let (Some(base), Some(model)) = (s.image_base_url.clone(), s.image_model.clone()) else {
            return Err(ai_err(
                "ai_no_key",
                "Set up image generation in Settings → AI to make pictures.",
            ));
        };
        let key = image_key(&keys, &base)?;
        check_key_transport(&base, key.as_deref())?;
        Ok(ImageModel::new(
            self.inner.http.clone(),
            &base,
            key.as_deref().unwrap_or(""),
            &model,
        ))
    }

    /// Counts text for `channel_ids` the way the core validates it.
    fn counter(&self, channel_ids: &[String]) -> Result<Counter> {
        let mut rules = Vec::new();
        for id in channel_ids {
            let ch = self.db(|c| {
                c.query_row(
                    "SELECT provider FROM channels WHERE id = ?1",
                    rusqlite::params![id],
                    |r| r.get::<_, String>(0),
                )
                .map_err(|_| Error::NotFound(format!("channel {id}")))
            })?;
            let p = self.provider(&ch)?;
            let ctx = self.validation_ctx(id, &Value::Object(Default::default()))?;
            rules.push((p, ctx));
        }
        Ok(Counter { rules, cap: None })
    }
}

/// Counts and limits for a set of channels, as `character_count` does.
struct Counter {
    rules: Vec<(
        Arc<dyn crate::Provider>,
        crate::providers::ValidationContext,
    )>,
    cap: Option<usize>,
}

impl Counter {
    fn with_cap(mut self, cap: Option<usize>) -> Self {
        self.cap = cap.filter(|n| *n > 0);
        self
    }
    fn measure(&self, index: usize, text: &str) -> Vec<crate::CharacterCount> {
        let settings = Value::Object(Default::default());
        self.rules
            .iter()
            .map(|(p, ctx)| crate::extras::count_with(p.as_ref(), ctx, text, &settings, index > 0))
            .collect()
    }
    /// The tightest limit for a post at `index` (0 = first), if any.
    fn max(&self, index: usize) -> Option<usize> {
        let sample = self.measure(index, "");
        sample
            .iter()
            .map(|c| c.max)
            .filter(|m| *m > 0)
            .chain(self.cap)
            .min()
    }
    /// The longest count over the channels (code points without channels).
    fn count(&self, index: usize, text: &str) -> usize {
        if self.rules.is_empty() {
            return text.chars().count();
        }
        self.measure(index, text)
            .iter()
            .map(|c| c.count)
            .max()
            .unwrap_or(0)
    }
    fn fits(&self, index: usize, text: &str) -> bool {
        let by_channel = self
            .measure(index, text)
            .iter()
            .all(|c| c.max == 0 || c.count <= c.max);
        let by_cap = self.cap.is_none_or(|n| text.chars().count() <= n);
        by_channel && by_cap
    }
}

/// Model and address of `input`, checked.
fn check_input(input: &AiSettingsInput) -> Result<(String, Option<String>)> {
    let model = input
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(String::from);
    let base = input
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty());
    match input.provider {
        AiProvider::Anthropic => {
            let model = model.unwrap_or_else(|| DEFAULT_MODEL.into());
            let base = match base {
                Some(b) => {
                    let b = check_url(b)?;
                    (b != DEFAULT_ANTHROPIC_URL).then_some(b)
                }
                None => None,
            };
            Ok((model, base))
        }
        AiProvider::Openai => {
            let base =
                check_url(base.ok_or_else(|| {
                    Error::Invalid("fill in the address of the AI service".into())
                })?)?;
            let model = model.ok_or_else(|| Error::Invalid("fill in the model name".into()))?;
            Ok((model, Some(base)))
        }
        AiProvider::Local => {
            let base =
                crate::ai_local::loopback_base(base.unwrap_or(crate::ai_local::DEFAULT_LOCAL_URL))?;
            let model = model.ok_or_else(|| Error::from(crate::messages::Msg::AiLocalNoModel))?;
            Ok((model, Some(base)))
        }
        AiProvider::Apple => Ok((crate::ai_apple::APPLE_MODEL_NAME.into(), None)),
        // A model name for the tool, or blank for its default. Never a path:
        // the program is the one found on this computer.
        AiProvider::ClaudeCode | AiProvider::Codex | AiProvider::GeminiCli => {
            let model = model.unwrap_or_default();
            if model.starts_with('-') || model.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(Error::Invalid(format!("“{model}” isn’t a model name")));
            }
            Ok((model, None))
        }
    }
}

/// An http(s) address without a trailing slash.
fn check_url(s: &str) -> Result<String> {
    let s = s.trim().trim_end_matches('/');
    match reqwest::Url::parse(s) {
        Ok(u) if (u.scheme() == "https" || u.scheme() == "http") && u.host_str().is_some() => {
            Ok(s.to_string())
        }
        _ => Err(Error::Invalid(format!(
            "“{s}” isn’t a web address. It should start with https:// (or http:// for a service on this computer)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_chars(max: usize) -> impl Fn(usize, &str) -> bool {
        move |_, t: &str| t.chars().count() <= max
    }

    #[test]
    fn split_keeps_words_and_fits() {
        let text = "First paragraph is here. It has two sentences.\n\nSecond paragraph is a bit longer than the first one, and it goes on.\n\nThird.";
        for max in [20, 35, 60, 80, 500] {
            let parts = split_to_fit(text, &by_chars(max));
            assert!(
                parts.iter().all(|p| p.chars().count() <= max),
                "{max}: {parts:?}"
            );
            assert_eq!(words(&parts.join(" ")), words(text), "{max}");
        }
        assert_eq!(split_to_fit(text, &by_chars(500)).len(), 1);
        // Paragraph breaks are preferred.
        let p = split_to_fit(text, &by_chars(80));
        assert_eq!(p[0], "First paragraph is here. It has two sentences.");
    }

    #[test]
    fn split_breaks_long_words() {
        let parts = split_to_fit("abcdefghijklmnopqrstuvwxyz", &by_chars(10));
        assert_eq!(parts, vec!["abcdefghij", "klmnopqrst", "uvwxyz"]);
    }

    #[test]
    fn split_uses_the_index() {
        // The first post may be 10, replies 20.
        let fits = |i: usize, t: &str| t.chars().count() <= if i == 0 { 10 } else { 20 };
        let parts = split_to_fit("one two three four five six seven eight nine", &fits);
        assert!(parts[0].chars().count() <= 10);
        assert!(parts[1..].iter().all(|p| p.chars().count() <= 20));
    }

    #[test]
    fn answers_are_cleaned_and_parsed() {
        assert_eq!(clean_answer("  \"Hello there\"  "), "Hello there");
        assert_eq!(clean_answer("```\nHi\n```"), "Hi");
        assert_eq!(
            parse_posts("```json\n{\"posts\": [\"a\", \"b\"]}\n```").unwrap(),
            vec!["a", "b"]
        );
        assert_eq!(
            parse_posts("Sure! {\"posts\": [\"a\"]} Done").unwrap(),
            vec!["a"]
        );
        assert_eq!(parse_posts("[{\"post\": \"x\"}]").unwrap(), vec!["x"]);
        assert!(parse_posts("no json here").is_none());
    }

    #[test]
    fn scrub_hides_keys() {
        let key = "sk-ant-api03-SECRETSECRETSECRET";
        let m = scrub(&format!("Incorrect API key provided: {key}. Fine."), key);
        assert!(!m.contains("SECRET"), "{m}");
        let m = scrub(
            "Incorrect API key provided: sk-abc12***********wxyz.",
            "other",
        );
        assert!(!m.contains("sk-abc12"), "{m}");
        assert!(m.contains("Incorrect API key provided"));
    }

    #[test]
    fn prompts_carry_the_limit() {
        let r = AiRewrite {
            text: "Hello".into(),
            action: RewriteAction::Tone,
            tone: Some("Playful".into()),
            language: None,
            max_length: Some(280),
            platforms: vec!["X".into(), "Bluesky".into()],
            partial: false,
        };
        let (system, user) = rewrite_prompt(&r).unwrap();
        assert!(system.contains("at most 280 characters (the limit on X and Bluesky)"));
        assert!(user.contains("playful tone"));
        let bad = AiRewrite {
            tone: Some("angry".into()),
            ..r.clone()
        };
        assert!(rewrite_prompt(&bad).is_err());
        let tr = AiRewrite {
            action: RewriteAction::Translate,
            language: None,
            ..r
        };
        assert!(rewrite_prompt(&tr).is_err());
    }
}
