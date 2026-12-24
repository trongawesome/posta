//! AI writing with Apple's on-device model (Apple Intelligence, the
//! Foundation Models framework) on a Mac.
//!
//! The framework is Swift-only, so a small helper program does the work:
//! `posta-apple-ai` (source `apps/desktop/src-tauri/apple-ai/main.swift`,
//! built by that crate's `build.rs` on macOS and bundled next to the app's
//! executable). Posta starts it for each request, writes one JSON line to
//! its stdin and reads one JSON line from its stdout:
//!
//! * `{"op":"status"}` → `{"available":true,"contextSize":4096}` or
//!   `{"available":false,"reason":"deviceNotEligible" | "appleIntelligenceNotEnabled" | "modelNotReady" | "osTooOld" | "unknown"}`
//! * `{"op":"respond","instructions":…,"prompt":…,"maxTokens":N}` →
//!   `{"text":…}` or `{"error":"tooLong" | "unsupportedLanguage" | "refused" | "busy" | "unavailable" | "failed","reason"?,"message"?}`
//!
//! The helper refuses a request whose instructions, prompt and answer
//! budget don't fit the model's context (4,096 tokens on macOS 26) instead
//! of cutting the text. Stopping a request kills the helper. Nothing leaves
//! the Mac.
//!
//! [`AppleBridge`] is the seam: tests use a fake, and on other systems the
//! bridge always says "not a Mac".

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::{TextModel, ai_msg};
use crate::messages::Msg;
use crate::{Error, Result};

/// The helper's file name, next to the app's executable.
pub const HELPER_NAME: &str = "posta-apple-ai";
/// Overrides where the helper is (tests, a CLI installed apart from the app).
pub const HELPER_ENV: &str = "POSTA_APPLE_AI_HELPER";
/// Longest wait for an answer.
pub const APPLE_ANSWER_TIMEOUT: Duration = Duration::from_secs(300);
/// Longest wait for the availability check.
const STATUS_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest text sent at all (characters); the helper checks the real fit.
pub const APPLE_MAX_INPUT_CHARS: usize = 12_000;

/// Why Apple's model can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppleUnavailable {
    /// Not a Mac: the choice isn't offered at all.
    NotMac,
    /// This copy of Posta has no helper (built without the framework).
    NotInBuild,
    /// macOS older than 26.
    OsTooOld,
    /// This Mac can't run Apple Intelligence.
    DeviceNotEligible,
    /// Turned off in System Settings.
    AppleIntelligenceNotEnabled,
    /// The model is still downloading or getting ready.
    ModelNotReady,
    /// The helper failed in a way it didn't explain.
    Unknown,
}

impl AppleUnavailable {
    fn from_wire(s: &str) -> Self {
        match s {
            "osTooOld" => Self::OsTooOld,
            "deviceNotEligible" => Self::DeviceNotEligible,
            "appleIntelligenceNotEnabled" => Self::AppleIntelligenceNotEnabled,
            "modelNotReady" => Self::ModelNotReady,
            "notInBuild" => Self::NotInBuild,
            _ => Self::Unknown,
        }
    }

    /// The sentence to show.
    pub fn msg(self) -> Msg {
        match self {
            Self::NotMac => Msg::AiAppleNotMac,
            Self::NotInBuild => Msg::AiAppleNotInBuild,
            Self::OsTooOld => Msg::AiAppleOsTooOld,
            Self::DeviceNotEligible => Msg::AiAppleNotEligible,
            Self::AppleIntelligenceNotEnabled => Msg::AiAppleTurnedOff,
            Self::ModelNotReady => Msg::AiAppleNotReady,
            Self::Unknown => Msg::AiAppleUnknown,
        }
    }
}

/// Whether Apple's model can be used here, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppleStatus {
    pub available: bool,
    pub reason: Option<AppleUnavailable>,
    /// The reason in a sentence (English; the app shows its own text from
    /// the code).
    pub message: Option<String>,
    /// Tokens the model reads and writes in one request.
    pub context_size: Option<u32>,
}

impl AppleStatus {
    pub fn available(context_size: Option<u32>) -> Self {
        Self {
            available: true,
            reason: None,
            message: None,
            context_size,
        }
    }
    pub fn unavailable(reason: AppleUnavailable) -> Self {
        Self {
            available: false,
            reason: Some(reason),
            message: Some(reason.msg().to_string()),
            context_size: None,
        }
    }
}

/// Talks to Apple's model.
#[async_trait]
pub trait AppleBridge: Send + Sync {
    async fn status(&self) -> AppleStatus;
    /// One answer, or an `Error::Ai` with an `ai_apple_*` code.
    async fn respond(&self, instructions: &str, prompt: &str, max_tokens: u32) -> Result<String>;
}

/// Output budget for one answer: about the input's length (a thread split
/// repeats it), at least 512 and at most 2,048 tokens.
pub fn apple_max_tokens(user: &str) -> u32 {
    ((user.len() / 3) as u32 + 256).clamp(512, 2048)
}

/// The helper next to a program: the program itself, not the link that
/// `posta` is often started through (`terminal_command`).
fn beside(exe: &std::path::Path) -> PathBuf {
    let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    real.with_file_name(HELPER_NAME)
}

/// The real bridge: the helper program.
pub struct HelperBridge {
    path: Option<PathBuf>,
}

impl HelperBridge {
    /// The helper named by [`HELPER_ENV`], else the one next to this
    /// program.
    pub fn locate() -> Self {
        let path = std::env::var_os(HELPER_ENV)
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok().map(|exe| beside(&exe)))
            .filter(|p| p.is_file());
        Self { path }
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    /// Runs the helper with one request and returns its one answer.
    async fn ask(&self, request: &Value, timeout: Duration) -> std::result::Result<Value, Ask> {
        let Some(path) = &self.path else {
            return Err(Ask::Missing);
        };
        run_helper(path, request, timeout).await
    }
}

// Only the Mac build starts the helper; elsewhere it is always `Missing`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum Ask {
    Missing,
    Failed,
    TimedOut,
}

#[cfg(target_os = "macos")]
async fn run_helper(
    path: &std::path::Path,
    request: &Value,
    timeout: Duration,
) -> std::result::Result<Value, Ask> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut child = tokio::process::Command::new(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Stopping the request (dropping this future) ends the helper.
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Ask::Missing)?;
    let mut stdin = child.stdin.take().ok_or(Ask::Failed)?;
    let mut stdout = child.stdout.take().ok_or(Ask::Failed)?;
    let line = format!("{request}\n");
    let work = async move {
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|_| Ask::Failed)?;
        drop(stdin);
        let mut out = Vec::new();
        stdout
            .read_to_end(&mut out)
            .await
            .map_err(|_| Ask::Failed)?;
        let _ = child.wait().await;
        let text = String::from_utf8_lossy(&out);
        let last = text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        serde_json::from_str::<Value>(last).map_err(|_| Ask::Failed)
    };
    match tokio::time::timeout(timeout, work).await {
        Ok(r) => r,
        Err(_) => Err(Ask::TimedOut),
    }
}

#[cfg(not(target_os = "macos"))]
async fn run_helper(
    _path: &std::path::Path,
    _request: &Value,
    _timeout: Duration,
) -> std::result::Result<Value, Ask> {
    Err(Ask::Missing)
}

/// Reads a helper's `respond` answer.
pub fn read_answer(v: &Value) -> Result<String> {
    if let Some(t) = v.get("text").and_then(Value::as_str) {
        let t = t.trim();
        if t.is_empty() {
            return Err(ai_msg(Msg::AiAppleFailed {
                error: "an empty answer".into(),
            }));
        }
        return Ok(t.to_string());
    }
    let message = v
        .get("message")
        .and_then(Value::as_str)
        .map(|m| crate::ai::scrub(m, ""))
        .unwrap_or_else(|| "no details".into());
    Err(match v.get("error").and_then(Value::as_str).unwrap_or("") {
        "tooLong" => ai_msg(Msg::AiAppleTooLong),
        "unsupportedLanguage" => ai_msg(Msg::AiAppleUnsupportedLanguage),
        "refused" => ai_msg(Msg::AiAppleRefused),
        "busy" => ai_msg(Msg::AiAppleBusy),
        "unavailable" => {
            let r = v.get("reason").and_then(Value::as_str).unwrap_or("");
            unavailable_error(AppleUnavailable::from_wire(r))
        }
        _ => ai_msg(Msg::AiAppleFailed { error: message }),
    })
}

/// The error for using Apple's model while it can't be used.
pub fn unavailable_error(reason: AppleUnavailable) -> Error {
    ai_msg(reason.msg())
}

#[async_trait]
impl AppleBridge for HelperBridge {
    async fn status(&self) -> AppleStatus {
        if !cfg!(target_os = "macos") {
            return AppleStatus::unavailable(AppleUnavailable::NotMac);
        }
        match self.ask(&json!({"op": "status"}), STATUS_TIMEOUT).await {
            Err(Ask::Missing) => AppleStatus::unavailable(AppleUnavailable::NotInBuild),
            Err(_) => AppleStatus::unavailable(AppleUnavailable::Unknown),
            Ok(v) if v.get("available").and_then(Value::as_bool) == Some(true) => {
                AppleStatus::available(
                    v.get("contextSize")
                        .and_then(Value::as_u64)
                        .filter(|n| *n > 0)
                        .map(|n| n as u32),
                )
            }
            Ok(v) => AppleStatus::unavailable(AppleUnavailable::from_wire(
                v.get("reason").and_then(Value::as_str).unwrap_or(""),
            )),
        }
    }

    async fn respond(&self, instructions: &str, prompt: &str, max_tokens: u32) -> Result<String> {
        if !cfg!(target_os = "macos") {
            return Err(unavailable_error(AppleUnavailable::NotMac));
        }
        let req = json!({
            "op": "respond",
            "instructions": instructions,
            "prompt": prompt,
            "maxTokens": max_tokens,
        });
        match self.ask(&req, APPLE_ANSWER_TIMEOUT).await {
            Ok(v) => read_answer(&v),
            Err(Ask::Missing) => Err(unavailable_error(AppleUnavailable::NotInBuild)),
            Err(Ask::TimedOut) => Err(ai_msg(Msg::AiAppleTimeout)),
            Err(Ask::Failed) => Err(ai_msg(Msg::AiAppleFailed {
                error: "the helper stopped".into(),
            })),
        }
    }
}

/// Apple's on-device model as a [`TextModel`].
pub struct AppleModel {
    bridge: Arc<dyn AppleBridge>,
}

impl AppleModel {
    pub fn new(bridge: Arc<dyn AppleBridge>) -> Self {
        Self { bridge }
    }
}

/// The model's name in messages and test results.
pub const APPLE_MODEL_NAME: &str = "Apple Intelligence";

#[async_trait]
impl TextModel for AppleModel {
    fn service(&self) -> String {
        "this Mac".into()
    }
    fn model(&self) -> &str {
        APPLE_MODEL_NAME
    }

    async fn complete(&self, system: &str, user: &str) -> Result<String> {
        // A clear refusal for long text, never a cut: the helper checks the
        // exact fit; this catches what can't fit anyway.
        if system.chars().count() + user.chars().count() > APPLE_MAX_INPUT_CHARS {
            return Err(ai_msg(Msg::AiAppleTooLong));
        }
        self.bridge
            .respond(system, user, apple_max_tokens(user))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_answers_are_read() {
        assert_eq!(read_answer(&json!({"text": " Hi "})).unwrap(), "Hi");
        let code = |v: Value| read_answer(&v).unwrap_err().code();
        assert_eq!(code(json!({"error": "tooLong"})), "ai_apple_too_long");
        assert_eq!(
            code(json!({"error": "unsupportedLanguage"})),
            "ai_apple_unsupported_language"
        );
        assert_eq!(code(json!({"error": "refused"})), "ai_apple_refused");
        assert_eq!(
            code(json!({"error": "unavailable", "reason": "modelNotReady"})),
            "ai_apple_not_ready"
        );
        assert_eq!(
            code(json!({"error": "unavailable", "reason": "appleIntelligenceNotEnabled"})),
            "ai_apple_turned_off"
        );
        assert_eq!(
            code(json!({"error": "failed", "message": "boom"})),
            "ai_apple_failed"
        );
        assert_eq!(code(json!({"text": "  "})), "ai_apple_failed");
    }

    #[cfg(unix)]
    #[test]
    fn the_helper_is_found_through_a_link_to_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().canonicalize().unwrap().join("app");
        std::fs::create_dir(&app).unwrap();
        std::fs::write(app.join("posta"), "").unwrap();
        let link = dir.path().join("posta");
        std::os::unix::fs::symlink(app.join("posta"), &link).unwrap();
        assert_eq!(beside(&link), app.join(HELPER_NAME));
    }

    #[test]
    fn budgets() {
        assert_eq!(apple_max_tokens("hi"), 512);
        assert_eq!(apple_max_tokens(&"a".repeat(3000)), 1256);
        assert_eq!(apple_max_tokens(&"a".repeat(30_000)), 2048);
    }
}
