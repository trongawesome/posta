//! Signed-in AI tools (Claude Code, Codex, Gemini CLI) played by small
//! shell scripts: what Posta runs, in which folder and environment, what it
//! reads back, and each error a person can meet. Unix only (the scripts);
//! the command lines and parsing are also tested in `ai_cli::tests`.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use posta_core::ai_cli::{CliEnv, CliTool, SystemRunner};
use posta_core::*;

struct Tools {
    dir: tempfile::TempDir,
}

impl Tools {
    fn new() -> Self {
        let t = Tools {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(t.bin()).unwrap();
        std::fs::create_dir(t.home()).unwrap();
        t
    }
    fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }
    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }
    fn log(&self) -> PathBuf {
        self.dir.path().join("log")
    }
    fn script(&self, name: &str, body: &str) {
        let p = self.bin().join(name);
        let text = format!("#!/bin/sh\nLOG='{}'\n{}\n", self.log().display(), body);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn env(&self) -> CliEnv {
        let vars = vec![
            (
                "HOME".to_string(),
                self.home().to_string_lossy().into_owned(),
            ),
            ("CLAUDECODE".to_string(), "1".to_string()),
            ("CLAUDE_CODE_ENTRYPOINT".to_string(), "cli".to_string()),
            ("CODEX_SANDBOX".to_string(), "seatbelt".to_string()),
            ("GEMINI_CLI_NO_RELAUNCH".to_string(), "1".to_string()),
            ("KEEP_ME".to_string(), "yes".to_string()),
        ];
        // The scripts need sh's tools: the bin folder first, then the usual.
        let path = format!("{}:/usr/bin:/bin", self.bin().display());
        CliEnv::new(Arc::new(SystemRunner), self.home(), path, vars)
    }
    fn logged(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap_or_default()
    }
}

/// Claude Code: `--help` lists the current flags; `-p` logs its arguments,
/// folder, environment and input, then answers per `$MODE`.
const CLAUDE: &str = r#"
case "$1" in
  --version) echo "2.1.341 (Claude Code)"; exit 0;;
  --help) printf '  -p, --print\n  --input-format <f>\n  --output-format <f>\n  --verbose\n  --tools <t...>\n  --strict-mcp-config\n  --no-session-persistence\n  --append-system-prompt <p>\n  --model <m>\n  --effort <l>\n  --bare\n'; exit 0;;
  auth) echo '{"loggedIn":true,"authMethod":"claude.ai","email":"me@example.com","subscriptionType":"pro"}'; exit 0;;
esac
for a in "$@"; do printf 'ARG[%s]\n' "$a" >> "$LOG"; done
printf 'PWD[%s]\n' "$(pwd)" >> "$LOG"
printf 'FILES[%s]\n' "$(ls -A)" >> "$LOG"
env | grep -E '^(CLAUDE|CODEX_SANDBOX|GEMINI_CLI|KEEP_ME)' | sed 's/^/ENV[/;s/$/]/' >> "$LOG"
input=$(cat)
printf 'IN[%s]\n' "$input" >> "$LOG"
case "$input" in
  *control_request*) echo '{"type":"control_response","response":{"subtype":"success","request_id":"posta-usage","response":{"subscription_type":"pro","rate_limits":{"five_hour":{"utilization":71,"resets_at":"2026-12-10T20:00:00Z"},"seven_day":{"utilization":20}}}}}'; exit 0;;
esac
echo '{"type":"system","subtype":"init"}'
mode=$(cat "$(dirname "$LOG")/mode" 2>/dev/null)
case "$mode" in
  signedout) echo '{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}'; exit 1;;
  limit) echo '{"type":"result","subtype":"success","is_error":true,"result":"You'"'"'ve hit your session limit · resets 3pm"}'; exit 1;;
  garbage) echo 'nothing useful' >&2; exit 0;;
  slow) echo $$ > "$(dirname "$LOG")/pid"; exec sleep 30;;
  *) echo '{"type":"result","subtype":"success","is_error":false,"result":"Shorter"}';;
esac
"#;

const CODEX: &str = r#"
case "$1" in
  --version) echo "codex-cli 0.174.0"; exit 0;;
  login) echo "Logged in using ChatGPT"; exit 0;;
  exec) if [ "$2" = "--help" ]; then printf -- '--skip-git-repo-check\n-s, --sandbox\n--ephemeral\n--ignore-user-config\n--ignore-rules\n--color <C>\n-C, --cd <DIR>\n-o, --output-last-message <F>\n--dangerously-bypass-approvals-and-sandbox\n'; exit 0; fi;;
esac
out=""
prev=""
for a in "$@"; do printf 'ARG[%s]\n' "$a" >> "$LOG"; if [ "$prev" = "-o" ]; then out="$a"; fi; prev="$a"; done
printf 'AGENTS[%s]\n' "$(cat AGENTS.md)" >> "$LOG"
printf 'IN[%s]\n' "$(cat)" >> "$LOG"
echo "Shorter from Codex" > "$out"
"#;

const GEMINI: &str = r#"
case "$1" in
  --version) echo "0.30.0"; exit 0;;
  --help) printf -- '-p, --prompt\n-o, --output-format\n-m, --model\n--approval-mode\n--yolo\n'; exit 0;;
esac
for a in "$@"; do printf 'ARG[%s]\n' "$a" >> "$LOG"; done
printf 'GEMINI[%s]\n' "$(cat GEMINI.md)" >> "$LOG"
echo 'Loaded cached credentials.'
echo '{"response":"Shorter from Gemini","stats":{}}'
"#;

fn rewrite(text: &str) -> AiRewrite {
    AiRewrite {
        text: text.into(),
        action: RewriteAction::Shorten,
        tone: None,
        language: None,
        max_length: Some(280),
        platforms: vec!["X".into()],
        partial: false,
    }
}

async fn use_tool(e: &common::Env, provider: AiProvider, model: Option<&str>) {
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider,
            model: model.map(String::from),
            ..Default::default()
        })
        .await
        .unwrap();
}

fn args(log: &str) -> Vec<String> {
    log.lines()
        .filter_map(|l| l.strip_prefix("ARG[").and_then(|l| l.strip_suffix(']')))
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn claude_code_writes_with_its_own_sign_in() {
    let t = Tools::new();
    t.script("claude", CLAUDE);
    let e = common::env();
    e.posta.set_cli_env(t.env());
    use_tool(&e, AiProvider::ClaudeCode, Some("sonnet")).await;
    let s = e.posta.ai_settings().await.unwrap();
    assert!(s.ready && !s.has_key);
    assert_eq!(
        e.posta
            .ai_rewrite(rewrite("A longer text; $(rm -rf ~) `x`"))
            .await
            .unwrap(),
        "Shorter"
    );
    let log = t.logged();
    let a = args(&log);
    assert_eq!(a[0], "-p");
    assert!(a.windows(2).any(|w| w == ["--tools", ""]), "{a:?}");
    assert!(a.contains(&"--strict-mcp-config".to_string()));
    assert!(a.contains(&"--no-session-persistence".to_string()));
    assert!(a.windows(2).any(|w| w == ["--model", "sonnet"]));
    assert!(!a.contains(&"--bare".to_string()));
    // The text went on standard input as one stream-json line, untouched.
    let input = log.lines().find_map(|l| l.strip_prefix("IN[")).unwrap();
    assert!(input.contains("\"type\":\"user\""));
    assert!(input.contains("$(rm -rf ~) `x`"));
    // An empty folder of its own, gone afterwards; the tools' own variables removed.
    let pwd = log
        .lines()
        .find_map(|l| l.strip_prefix("PWD[").and_then(|l| l.strip_suffix(']')))
        .unwrap();
    assert!(pwd.contains("posta-ai-"), "{pwd}");
    assert!(!Path::new(pwd).exists());
    assert!(log.contains("FILES[]"));
    assert!(log.contains("ENV[KEEP_ME=yes]"));
    assert!(
        !log.contains("ENV[CLAUDE")
            && !log.contains("ENV[CODEX_SANDBOX")
            && !log.contains("ENV[GEMINI_CLI"),
        "{log}"
    );

    let r = e.posta.test_ai(None).await.unwrap();
    assert!(r.message.contains("Claude Code"), "{}", r.message);
}

#[tokio::test]
async fn claude_code_errors_are_named() {
    let t = Tools::new();
    t.script("claude", CLAUDE);
    let e = common::env();
    e.posta.set_cli_env(t.env());
    use_tool(&e, AiProvider::ClaudeCode, None).await;
    for (mode, code) in [
        ("signedout", "ai_tool_not_signed_in"),
        ("limit", "ai_tool_limit"),
        ("garbage", "ai_tool_unreadable"),
    ] {
        std::fs::write(t.dir.path().join("mode"), mode).unwrap();
        let err = e.posta.ai_rewrite(rewrite("hi")).await.unwrap_err();
        assert_eq!(err.code(), code, "{mode}: {err}");
        assert_eq!(messages::recognise(&err.to_string()).unwrap().code, code);
    }
}

#[tokio::test]
async fn a_slow_tool_is_stopped_with_its_process_group() {
    let t = Tools::new();
    t.script("claude", CLAUDE);
    std::fs::write(t.dir.path().join("mode"), "slow").unwrap();
    let mut env = t.env();
    env.timeout = Duration::from_millis(1500);
    let e = common::env();
    e.posta.set_cli_env(env);
    use_tool(&e, AiProvider::ClaudeCode, None).await;
    let err = e.posta.ai_rewrite(rewrite("hi")).await.unwrap_err();
    assert_eq!(err.code(), "ai_tool_timeout");
    let pid: i32 = std::fs::read_to_string(t.dir.path().join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // The group was sent SIGKILL before the error came back; reaping can
    // take a moment.
    let mut gone = false;
    for _ in 0..200 {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        if !alive {
            gone = true;
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(gone, "the tool still runs");
}

#[tokio::test]
async fn codex_runs_read_only_with_its_instructions_file() {
    let t = Tools::new();
    t.script("codex", CODEX);
    let e = common::env();
    e.posta.set_cli_env(t.env());
    use_tool(&e, AiProvider::Codex, None).await;
    assert_eq!(
        e.posta.ai_rewrite(rewrite("A longer text")).await.unwrap(),
        "Shorter from Codex"
    );
    let log = t.logged();
    let a = args(&log);
    assert_eq!(a[0], "exec");
    assert!(a.windows(2).any(|w| w == ["-s", "read-only"]));
    assert!(
        a.contains(&"--ephemeral".to_string()) && a.contains(&"--ignore-user-config".to_string())
    );
    assert!(!a.iter().any(|x| x.contains("dangerously")));
    assert_eq!(a.last().unwrap(), "-");
    assert!(
        log.contains("AGENTS[") && log.contains("social media"),
        "{log}"
    );
    assert!(log.contains("IN[") && log.contains("A longer text"));
}

#[tokio::test]
async fn gemini_cli_takes_the_prompt_as_one_argument() {
    let t = Tools::new();
    t.script("gemini", GEMINI);
    let e = common::env();
    e.posta.set_cli_env(t.env());
    use_tool(&e, AiProvider::GeminiCli, Some("gemini-2.5-flash")).await;
    assert_eq!(
        e.posta
            .ai_rewrite(rewrite("Line one\nLine \"two\"; echo hi"))
            .await
            .unwrap(),
        "Shorter from Gemini"
    );
    let log = t.logged();
    assert!(log.contains("echo hi"));
    assert!(!log.contains("ARG[--yolo]"));
    assert!(log.contains("ARG[--approval-mode]") && log.contains("ARG[default]"));
    assert!(log.contains("GEMINI[") && log.contains("social media"));
}

#[tokio::test]
async fn detection_lists_tools_accounts_and_usage() {
    let t = Tools::new();
    t.script("claude", CLAUDE);
    t.script("codex", CODEX);
    let day = t.home().join(".codex/sessions/2026/12/10");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(
        day.join("r.jsonl"),
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":30.0,\"window_minutes\":300,\"resets_at\":1799332331},\"plan_type\":\"plus\"}}}\n",
    )
    .unwrap();
    let e = common::env();
    e.posta.set_cli_env(t.env());
    let d = e.posta.detect_ai_tools().await;
    assert_eq!(d.missing, ["Gemini CLI"]);
    let c = &d.tools[0];
    assert_eq!(
        (c.tool, c.signed_in, c.account.as_deref(), c.plan.as_deref()),
        (
            CliTool::Claude,
            Some(true),
            Some("me@example.com"),
            Some("pro")
        )
    );
    assert_eq!(c.version.as_deref(), Some("2.1.341"));
    assert_eq!(c.usage.as_ref().unwrap().used_percent, 71.0);
    // The usage probe sent no message.
    let log = t.logged();
    let inputs: Vec<&str> = log.lines().filter(|l| l.starts_with("IN[")).collect();
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].contains("get_usage") && !inputs[0].contains("\"user\""));
    let x = &d.tools[1];
    assert_eq!(
        (x.tool, x.signed_in, x.plan.as_deref()),
        (CliTool::Codex, Some(true), Some("plus"))
    );
    assert_eq!(x.usage.as_ref().unwrap().window_minutes, Some(300));
}

#[tokio::test]
async fn a_missing_tool_says_so_and_model_names_are_not_flags() {
    let t = Tools::new();
    let e = common::env();
    e.posta.set_cli_env(t.env());
    use_tool(&e, AiProvider::Codex, None).await;
    let err = e.posta.ai_rewrite(rewrite("hi")).await.unwrap_err();
    assert_eq!(err.code(), "ai_tool_not_found");
    for bad in ["--dangerously-bypass-approvals-and-sandbox", "a b"] {
        let err = e
            .posta
            .set_ai_settings(AiSettingsInput {
                provider: AiProvider::Codex,
                model: Some(bad.into()),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid", "{bad}");
    }
    // A key typed by mistake is not kept.
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::ClaudeCode,
            api_key: Some("sk-ant-not-kept-1234".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let secrets = std::fs::read_to_string(e.dir.path().join("secrets.json")).unwrap_or_default();
    assert!(!secrets.contains("not-kept"));
}
