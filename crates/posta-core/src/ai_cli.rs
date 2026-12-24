//! AI tools the person already has on this computer and is signed in to:
//! Claude Code (`claude`), Codex (`codex`) and Gemini CLI (`gemini`).
//!
//! Posta runs the person's own, unmodified program with their own sign-in,
//! the way they would in a terminal, and reads its answer. It never reads,
//! copies, stores or sends a sign-in: it does not open
//! `~/.claude/.credentials.json`, the Keychain, or the token fields of
//! `~/.codex/auth.json` or `~/.gemini/oauth_creds.json`. The only account
//! detail it reads from a file is the non-secret e-mail address in
//! `~/.claude.json` (`oauthAccount.emailAddress`), as a label when
//! `claude auth status` doesn't answer.
//!
//! Each request:
//! - runs in a new, empty temporary folder (deleted afterwards), outside any
//!   project, with the tool's own instructions file (`AGENTS.md`,
//!   `GEMINI.md`) holding Posta's instructions;
//! - with the tool's tools turned off where it has a switch for that
//!   (Claude Code `--tools ""`, Codex `-s read-only`), no MCP servers
//!   (`--strict-mcp-config`), and no saved session;
//! - with the text on standard input (Claude Code, Codex) or as one
//!   argument (Gemini CLI), never through a shell;
//! - with environment variables starting `CLAUDE`, `CODEX_SANDBOX` or
//!   `GEMINI_CLI` removed (so a Posta started from inside one of these
//!   tools doesn't confuse the child), and the login shell's `PATH`;
//! - for at most 4 minutes, and stopped (with its process group on Unix)
//!   when the request is dropped (Stop in the app).
//!
//! Only flags the installed copy lists in its `--help` are passed (read
//! once per program file, by path and modification time).
//!
//! Tests replace the programs with small scripts (`ProcessRunner`,
//! `tests/ai_cli.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::{TextModel, ai_msg};
use crate::messages::Msg;
use crate::{Error, Result};

/// How long one answer may take.
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(240);
/// How long a status or `--help` check may take.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
/// Reading the login shell's `PATH`.
#[cfg(not(windows))]
const SHELL_PATH_TIMEOUT: Duration = Duration::from_secs(4);
#[cfg(not(windows))]
const SHELL_PATH_CACHE: Duration = Duration::from_secs(60);
/// Longest text sent to a tool, like the other services.
pub const TOOL_MAX_INPUT_CHARS: usize = 60_000;

// ------------------------------------------------------------------ tools

/// One of the AI tools Posta can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CliTool {
    Claude,
    Codex,
    Gemini,
}

impl CliTool {
    pub const ALL: [CliTool; 3] = [CliTool::Claude, CliTool::Codex, CliTool::Gemini];

    pub fn name(self) -> &'static str {
        match self {
            CliTool::Claude => "Claude Code",
            CliTool::Codex => "Codex",
            CliTool::Gemini => "Gemini CLI",
        }
    }
    /// The company the text goes to through the tool.
    pub fn vendor(self) -> &'static str {
        match self {
            CliTool::Claude => "Anthropic",
            CliTool::Codex => "OpenAI",
            CliTool::Gemini => "Google",
        }
    }
    pub fn program(self) -> &'static str {
        match self {
            CliTool::Claude => "claude",
            CliTool::Codex => "codex",
            CliTool::Gemini => "gemini",
        }
    }
}

// ------------------------------------------------------------------ running programs

/// What a finished program left.
#[derive(Debug, Clone, Default)]
pub struct Output {
    /// `None` when it was ended by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// One program run: its path, arguments, standard input, folder and
/// environment.
#[derive(Debug, Clone)]
pub struct Run {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub cwd: Option<PathBuf>,
    /// The whole environment (nothing else is inherited).
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
}

/// Starts programs. The real one is [`SystemRunner`]; tests may wrap it.
#[async_trait]
pub trait ProcessRunner: Send + Sync {
    /// `Ok(None)`: it took longer than `run.timeout` and was stopped.
    async fn run(&self, run: Run) -> std::io::Result<Option<Output>>;
}

/// Runs programs with tokio: no shell, its own process group on Unix, and
/// stopped (with the group) when the request is dropped or times out.
pub struct SystemRunner;

#[async_trait]
impl ProcessRunner for SystemRunner {
    async fn run(&self, run: Run) -> std::io::Result<Option<Output>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut cmd = tokio::process::Command::new(&run.program);
        cmd.args(&run.args)
            .env_clear()
            .envs(run.env.iter().map(|(k, v)| (k, v)))
            .stdin(if run.stdin.is_some() {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &run.cwd {
            cmd.current_dir(cwd);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        #[cfg(windows)]
        {
            // No console window for a program started from the app.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn()?;
        let group = GroupGuard(child.id());
        let mut input = run.stdin.zip(child.stdin.take());
        let mut out = child.stdout.take();
        let mut err = child.stderr.take();
        let work = async {
            let mut o = Vec::new();
            let mut e = Vec::new();
            let read_o = async {
                if let Some(s) = out.as_mut() {
                    let _ = s.read_to_end(&mut o).await;
                }
            };
            let read_e = async {
                if let Some(s) = err.as_mut() {
                    let _ = s.read_to_end(&mut e).await;
                }
            };
            // Written while the output is read, within the time limit; a
            // program that exits without reading is fine.
            let write = async {
                if let Some((text, w)) = input.as_mut() {
                    let _ = w.write_all(text.as_bytes()).await;
                    let _ = w.shutdown().await;
                }
                input = None;
            };
            let ((), (), (), status) = tokio::join!(write, read_o, read_e, child.wait());
            (status, o, e)
        };
        match tokio::time::timeout(run.timeout, work).await {
            Ok((status, o, e)) => {
                std::mem::forget(group);
                Ok(Some(Output {
                    code: status?.code(),
                    stdout: String::from_utf8_lossy(&o).into_owned(),
                    stderr: String::from_utf8_lossy(&e).into_owned(),
                }))
            }
            // `group` is dropped here: the group is ended; `child` too.
            Err(_) => Ok(None),
        }
    }
}

/// Ends a program's process group when dropped (time-out or Stop), so
/// helpers it started go too. On other systems `kill_on_drop` ends the
/// program itself.
struct GroupGuard(#[allow(dead_code)] Option<u32>);

impl Drop for GroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // SAFETY: `kill` with a negative pid signals that process group;
            // it has no memory effects.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
    }
}

// ------------------------------------------------------------------ finding the programs

/// The login shell's `PATH` (the app, started from the Dock, has a short
/// one) and config folders: `$SHELL -ilc` once, 4 s at most, kept for a
/// minute. Not on Windows.
fn shell_vars() -> ShellVars {
    #[cfg(windows)]
    {
        ShellVars::default()
    }
    #[cfg(not(windows))]
    {
        type Cached = Mutex<Option<(std::time::Instant, ShellVars)>>;
        static CACHE: OnceLock<Cached> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some((at, p)) = &*cache.lock().unwrap_or_else(|e| e.into_inner())
            && at.elapsed() < SHELL_PATH_CACHE
        {
            return p.clone();
        }
        let found = read_shell_vars(None).unwrap_or_default();
        *cache.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((std::time::Instant::now(), found.clone()));
        found
    }
}

/// What the login shell sets that the app, started from the Dock, lacks.
#[derive(Debug, Clone, Default)]
struct ShellVars {
    path: Option<String>,
    /// [`CONFIG_VARS`] that are set.
    config: Vec<(String, String)>,
}

/// Where Claude Code and Codex keep their config, when not in the home
/// folder.
const CONFIG_VARS: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME"];

#[cfg(not(windows))]
fn parse_shell_vars(out: &str) -> ShellVars {
    let value = |name: &str| {
        let start = format!("POSTA_{name}=");
        out.lines()
            .rev()
            .find_map(|l| l.strip_prefix(start.as_str()))
            .map(str::to_string)
            .filter(|v| !v.is_empty())
    };
    ShellVars {
        path: value("PATH"),
        config: CONFIG_VARS
            .iter()
            .filter_map(|n| Some((n.to_string(), value(n)?)))
            .collect(),
    }
}

/// `start`: the `PATH` the shell starts from, instead of this program's.
#[cfg(not(windows))]
fn read_shell_vars(start: Option<&str>) -> Option<ShellVars> {
    use std::io::Read;
    let shell = std::env::var("SHELL").ok().filter(|s| s.starts_with('/'))?;
    let mut command = std::process::Command::new(shell);
    if let Some(path) = start {
        command.env("PATH", path);
    }
    let mut child = command
        .args([
            "-ilc",
            "printf '\\nPOSTA_PATH=%s\\nPOSTA_CLAUDE_CONFIG_DIR=%s\\nPOSTA_CODEX_HOME=%s\\n' \"$PATH\" \"$CLAUDE_CONFIG_DIR\" \"$CODEX_HOME\"",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // Read on a thread so a shell that never ends can be stopped.
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        let _ = tx.send(s);
    });
    let got = rx.recv_timeout(SHELL_PATH_TIMEOUT).ok();
    let _ = child.kill();
    let _ = child.wait();
    got.map(|out| parse_shell_vars(&out))
}

/// The `PATH` a tool runs with: the login shell's, then this program's.
pub fn child_path() -> String {
    let own = std::env::var("PATH").unwrap_or_default();
    let sep = if cfg!(windows) { ";" } else { ":" };
    match shell_vars().path {
        Some(p) if !own.is_empty() => format!("{p}{sep}{own}"),
        Some(p) => p,
        None => own,
    }
}

/// Folders searched besides `PATH`, where installers put these tools.
fn extra_dirs(home: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        if let Some(d) = std::env::var_os("APPDATA").map(PathBuf::from) {
            v.push(d.join("npm"));
        }
        if let Some(d) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            v.push(d.join("Programs").join("claude"));
            v.push(d.join("pnpm"));
            v.push(d.join("Volta").join("bin"));
        }
        if let Some(d) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            v.push(d.join("nodejs"));
        }
        for rel in [".local/bin", ".bun/bin", "scoop/shims", ".claude/local"] {
            v.push(home.join(rel));
        }
        return v;
    }
    for rel in [
        ".local/bin",
        ".claude/local",
        ".codex/bin",
        ".npm-global/bin",
        ".volta/bin",
        ".bun/bin",
        "Library/pnpm",
        ".local/share/pnpm",
        ".yarn/bin",
        "bin",
    ] {
        v.push(home.join(rel));
    }
    if let Ok(rd) = std::fs::read_dir(home.join(".nvm/versions/node")) {
        let mut nodes: Vec<PathBuf> = rd.flatten().map(|e| e.path().join("bin")).collect();
        nodes.sort();
        nodes.reverse();
        v.extend(nodes);
    }
    for abs in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        v.push(PathBuf::from(abs));
    }
    v
}

/// Copies inside apps (macOS): Codex inside ChatGPT.app or Codex.app, and
/// the newest Claude Code the Claude app keeps.
fn app_copies(tool: CliTool, home: &Path, apps: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = Vec::new();
    match tool {
        CliTool::Codex => {
            for dir in apps {
                for app in ["ChatGPT.app", "Codex.app"] {
                    let res = dir.join(app).join("Contents/Resources");
                    v.push(res.join("codex-cli/bin/codex"));
                    v.push(res.join("codex"));
                }
            }
        }
        CliTool::Claude => {
            let dir = home.join("Library/Application Support/Claude/claude-code");
            if let Some(newest) = newest_version_dir(&dir) {
                v.push(newest.join("claude"));
                v.push(newest.join("claude.app/Contents/MacOS/claude"));
            }
        }
        CliTool::Gemini => {}
    }
    v
}

/// The subfolder with the highest version number (`2.1.341`).
fn newest_version_dir(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| version_key(&e.file_name().to_string_lossy()).map(|k| (k, e.path())))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, p)| p)
}

/// `1.2.3-alpha.4` → `[1, 2, 3]` (the numbers before any `-`), for ordering.
pub fn version_key(s: &str) -> Option<Vec<u64>> {
    let s = s.trim().trim_start_matches('v');
    let core = s.split(['-', '+', ' ']).next()?;
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

/// The first version-looking word in `--version` output
/// (`codex-cli 0.174.0-alpha.17`, `2.1.341 (Claude Code)`).
pub fn parse_version(out: &str) -> Option<String> {
    out.split_whitespace()
        .map(|w| w.trim_start_matches('v'))
        .find(|w| version_key(w).is_some_and(|k| k.len() >= 2))
        .map(str::to_string)
}

pub(crate) fn is_program(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else {
        return false;
    };
    if !m.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    true
}

/// Names to try in a folder: `claude`, or on Windows `claude.exe`,
/// `claude.cmd`... from `PATHEXT`.
fn names(program: &str) -> Vec<String> {
    if cfg!(windows) {
        let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        exts.split(';')
            .filter(|e| !e.is_empty())
            .map(|e| format!("{program}{}", e.to_lowercase()))
            .collect()
    } else {
        vec![program.to_string()]
    }
}

/// Every copy of `tool` on this computer, deduplicated by real path, in
/// search order: `PATH` (the login shell's first), the usual install
/// folders, then copies inside apps.
pub fn candidates(tool: CliTool, path: &str, home: &Path, apps: &[PathBuf]) -> Vec<PathBuf> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    let mut dirs: Vec<PathBuf> = path
        .split(sep)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();
    dirs.extend(extra_dirs(home));
    let mut files: Vec<PathBuf> = Vec::new();
    for d in dirs {
        for n in names(tool.program()) {
            files.push(d.join(n));
        }
    }
    files.extend(app_copies(tool, home, apps));
    let mut seen = std::collections::HashSet::new();
    files
        .into_iter()
        .filter(|f| is_program(f))
        .filter(|f| seen.insert(std::fs::canonicalize(f).unwrap_or_else(|_| f.clone())))
        .collect()
}

/// A short label for where a program is: `~/.local/bin`, `ChatGPT.app`.
pub fn where_label(path: &Path, home: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if let Some(i) = s.find(".app/") {
        let start = s[..i].rfind('/').map_or(0, |j| j + 1);
        return s[start..i + 4].to_string();
    }
    let dir = path.parent().unwrap_or(path);
    match dir.strip_prefix(home) {
        Ok(rel) => format!("~/{}", rel.to_string_lossy().replace('\\', "/")),
        Err(_) => dir.to_string_lossy().into_owned(),
    }
}

// ------------------------------------------------------------------ the child's surroundings

/// This program's environment without the variables that belong to a
/// running Claude Code, Codex sandbox or Gemini CLI, and with the full
/// `PATH`.
pub fn child_env(
    vars: impl IntoIterator<Item = (String, String)>,
    path: &str,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = vars
        .into_iter()
        .filter(|(k, _)| {
            let u = k.to_uppercase();
            !(u.starts_with("CLAUDE")
                || u.starts_with("CODEX_SANDBOX")
                || u.starts_with("GEMINI_CLI")
                || u == "PATH"
                || u == "NO_COLOR")
        })
        .collect();
    env.push(("PATH".into(), path.to_string()));
    env.push(("NO_COLOR".into(), "1".into()));
    env
}

/// A new, empty folder for one request, removed when dropped.
pub struct TempCwd(PathBuf);

impl TempCwd {
    pub fn new() -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("posta-ai-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        Ok(TempCwd(dir))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempCwd {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ------------------------------------------------------------------ command lines

pub type Flags = std::collections::HashSet<String>;

/// The flags a program's `--help` lists (`--tools`, `-p`...).
pub fn listed_flags(help: &str) -> Flags {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(?:^|[\s,\[(])(--?[A-Za-z][A-Za-z0-9-]*)").expect("flag pattern")
    });
    re.captures_iter(help).map(|c| c[1].to_string()).collect()
}

/// Claude Code's built-in tools, refused one by one when `--tools` is not
/// listed (older copies).
pub const CLAUDE_TOOLS: &[&str] = &[
    "Bash",
    "BashOutput",
    "KillShell",
    "Edit",
    "MultiEdit",
    "Write",
    "Read",
    "Glob",
    "Grep",
    "LS",
    "NotebookEdit",
    "NotebookRead",
    "WebFetch",
    "WebSearch",
    "Task",
    "Agent",
    "TodoWrite",
    "ExitPlanMode",
    "SlashCommand",
    "Skill",
    "PowerShell",
];

/// The command line for one Claude Code request, from the flags its
/// `--help` lists. The prompt goes on standard input ([`claude_stdin`]).
pub fn claude_args(flags: &Flags, system: &str, model: Option<&str>) -> Vec<String> {
    let has = |f: &str| flags.contains(f);
    let mut a: Vec<String> = vec!["-p".into()];
    if has("--input-format") && has("--output-format") {
        a.extend(
            [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
            ]
            .map(String::from),
        );
        if has("--verbose") {
            a.push("--verbose".into());
        }
    }
    if has("--tools") {
        a.push("--tools".into());
        a.push(String::new());
    } else if has("--disallowedTools") || has("--disallowed-tools") {
        a.push("--disallowedTools".into());
        a.extend(CLAUDE_TOOLS.iter().map(|t| t.to_string()));
    }
    for f in [
        "--strict-mcp-config",
        "--no-session-persistence",
        "--disable-slash-commands",
    ] {
        if has(f) {
            a.push(f.into());
        }
    }
    // The person's own hooks (session start, prompt submit, …) are for their
    // coding sessions: they would run on every call and can add text to the
    // prompt, so they are switched off for Posta's calls.
    if has("--settings") {
        a.push("--settings".into());
        a.push(r#"{"disableAllHooks":true}"#.into());
    }
    if has("--append-system-prompt") && !system.is_empty() {
        a.push("--append-system-prompt".into());
        a.push(system.into());
    }
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        a.push("--model".into());
        a.push(m.into());
    }
    if has("--effort") {
        a.push("--effort".into());
        a.push("low".into());
    }
    a
}

/// What Claude Code reads on standard input: one stream-json user line,
/// or the plain prompt when it doesn't take stream-json. The instructions
/// go in front when `--append-system-prompt` isn't listed.
pub fn claude_stdin(flags: &Flags, system: &str, prompt: &str) -> String {
    let text = if flags.contains("--append-system-prompt") || system.is_empty() {
        prompt.to_string()
    } else {
        format!("{system}\n\n{prompt}")
    };
    if flags.contains("--input-format") && flags.contains("--output-format") {
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
            .to_string()
            + "\n"
    } else {
        text
    }
}

/// The command line for one Codex request: the prompt on standard input,
/// the instructions in `AGENTS.md` in `cwd`, the answer written to
/// `cwd/last.txt`. Read-only sandbox; never a flag that skips approvals.
pub fn codex_args(flags: &Flags, cwd: &Path, model: Option<&str>) -> Vec<String> {
    let has = |f: &str| flags.contains(f);
    let mut a: Vec<String> = vec!["exec".into()];
    if has("--skip-git-repo-check") {
        a.push("--skip-git-repo-check".into());
    }
    a.extend(["-s", "read-only"].map(String::from));
    for f in ["--ephemeral", "--ignore-user-config", "--ignore-rules"] {
        if has(f) {
            a.push(f.into());
        }
    }
    if has("--color") {
        a.extend(["--color", "never"].map(String::from));
    }
    if has("--cd") {
        a.push("-C".into());
        a.push(cwd.to_string_lossy().into_owned());
    }
    a.push("-o".into());
    a.push(cwd.join("last.txt").to_string_lossy().into_owned());
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        a.push("-m".into());
        a.push(m.into());
    }
    a.extend(["-c", "model_reasoning_effort=\"low\"", "-"].map(String::from));
    a
}

/// The command line for one Gemini CLI request: the prompt is one
/// argument; the instructions are in `GEMINI.md` in its folder. No
/// `--yolo`; tools that change anything need approval, which a run
/// without a terminal can't give.
pub fn gemini_args(flags: &Flags, prompt: &str, model: Option<&str>) -> Vec<String> {
    let has = |f: &str| flags.contains(f);
    let mut a: Vec<String> = vec!["-p".into(), prompt.into()];
    if has("--output-format") {
        a.extend(["--output-format", "json"].map(String::from));
    }
    if has("--approval-mode") {
        a.extend(["--approval-mode", "default"].map(String::from));
    }
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        a.push("-m".into());
        a.push(m.into());
    }
    a
}

// ------------------------------------------------------------------ reading answers

/// What a tool said.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Text(String),
    /// The tool reported an error, in its words.
    Error(String),
    /// Nothing Posta could read.
    Unreadable,
}

/// Claude Code's stream-json output: the last `type: "result"` line
/// (`result`, `is_error`); plain text when it wasn't asked for JSON.
pub fn read_claude(stdout: &str) -> Answer {
    let last = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .rfind(|v| v["type"] == "result");
    match last {
        Some(v) => {
            let text = v["result"].as_str().unwrap_or_default().trim().to_string();
            let failed = v["is_error"].as_bool().unwrap_or(false)
                || v["subtype"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("error"));
            if failed {
                Answer::Error(if text.is_empty() {
                    v["subtype"].as_str().unwrap_or("error").to_string()
                } else {
                    text
                })
            } else if text.is_empty() {
                Answer::Unreadable
            } else {
                Answer::Text(text)
            }
        }
        None => {
            let t = stdout.trim();
            if t.is_empty() || t.starts_with('{') {
                Answer::Unreadable
            } else {
                Answer::Text(t.to_string())
            }
        }
    }
}

/// Gemini CLI's `--output-format json`: `response`, or `error.message`.
pub fn read_gemini(stdout: &str) -> Answer {
    let t = stdout.trim();
    let Some(i) = t.find('{') else {
        return if t.is_empty() {
            Answer::Unreadable
        } else {
            Answer::Text(t.to_string())
        };
    };
    let Ok(v) = serde_json::from_str::<Value>(&t[i..]) else {
        return Answer::Unreadable;
    };
    if let Some(m) = v["error"]["message"].as_str().or(v["error"].as_str()) {
        return Answer::Error(m.to_string());
    }
    match v["response"].as_str().map(str::trim) {
        Some(r) if !r.is_empty() => Answer::Text(r.to_string()),
        _ => Answer::Unreadable,
    }
}

/// The lines of a tool's standard error worth showing: those that say
/// "error", else the last one.
fn error_lines(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let errs: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.to_lowercase().contains("error") || l.to_lowercase().contains("not logged"))
        .collect();
    if errs.is_empty() {
        lines.last().copied().unwrap_or_default().to_string()
    } else {
        errs.join(" ")
    }
}

/// The coded error for what a tool printed (its answer or standard error).
pub fn tool_error(tool: CliTool, words: &str) -> Error {
    let l = words.to_lowercase();
    let name = tool.name().to_string();
    const SIGNED_OUT: &[&str] = &[
        "not logged in",
        "please run /login",
        "login expired",
        "not signed in",
        "please log in",
        "please login",
        "run `codex login`",
        "codex login",
        "authentication required",
        "oauth token has expired",
        "invalid api key",
    ];
    if SIGNED_OUT.iter().any(|s| l.contains(s)) {
        return ai_msg(Msg::AiToolNotSignedIn { tool: name });
    }
    const LIMIT: &[&str] = &[
        "session limit",
        "weekly limit",
        "usage limit",
        "rate limit",
        "limit reached",
        "hit your limit",
        "quota",
        "resource_exhausted",
        "too many requests",
    ];
    if LIMIT.iter().any(|s| l.contains(s)) {
        return ai_msg(Msg::AiToolLimit { tool: name });
    }
    let short: String = crate::ai::scrub(words.trim(), "")
        .chars()
        .take(300)
        .collect();
    if short.is_empty() {
        return ai_msg(Msg::AiToolUnreadable { tool: name });
    }
    ai_msg(Msg::AiToolFailed {
        tool: name,
        error: short,
    })
}

// ------------------------------------------------------------------ status and usage

/// How much of the plan is used, when the tool says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolUsage {
    /// Percent used of the window closest to its limit.
    pub used_percent: f64,
    /// The window's length in minutes (300: five hours; 10080: a week).
    pub window_minutes: Option<u64>,
    /// When it resets (RFC 3339).
    pub resets_at: Option<String>,
}

/// A tool found on this computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundTool {
    pub tool: CliTool,
    pub name: String,
    /// Who the text goes to: Anthropic, OpenAI, Google.
    pub vendor: String,
    pub path: String,
    /// Where it was found, short: `~/.local/bin`, `ChatGPT.app`.
    pub place: String,
    pub version: Option<String>,
    /// `Some(true)` signed in, `Some(false)` not, `None` unknown.
    pub signed_in: Option<bool>,
    /// The account's e-mail address, when the tool says.
    pub account: Option<String>,
    /// The plan (`max`, `pro`, `plus`, `free`...), when the tool says.
    pub plan: Option<String>,
    pub usage: Option<ToolUsage>,
}

/// What [`CliEnv::detect`] found.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDetection {
    pub tools: Vec<FoundTool>,
    /// The tools not found, by name.
    pub missing: Vec<String>,
}

/// `claude auth status --json`: signed in, e-mail address, plan.
pub fn read_claude_status(
    code: Option<i32>,
    stdout: &str,
) -> (Option<bool>, Option<String>, Option<String>) {
    let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) else {
        return (None, None, None);
    };
    let signed_in = v["loggedIn"].as_bool().or(code.map(|c| c == 0));
    let account = v["email"].as_str().map(String::from);
    let plan = v["subscriptionType"]
        .as_str()
        .or(v["authMethod"]
            .as_str()
            .filter(|m| *m == "api_key" || *m == "apiKey"))
        .map(String::from);
    (signed_in, account, plan)
}

/// `codex login status`: exit 0 when signed in.
pub fn read_codex_status(code: Option<i32>, out: &str) -> Option<bool> {
    let l = out.to_lowercase();
    if l.contains("not logged in") {
        return Some(false);
    }
    match code {
        Some(0) => Some(true),
        Some(_) if l.contains("logged in") => Some(true),
        Some(_) => Some(false),
        None => None,
    }
}

/// The non-secret e-mail address in `~/.claude.json`, as a label only.
fn claude_json_email(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join(".claude.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v["oauthAccount"]["emailAddress"].as_str().map(String::from)
}

/// Claude Code's `get_usage` answer (a control request sent with no
/// message, so nothing is written): the fuller of the five-hour and
/// weekly windows.
pub fn read_claude_usage(stdout: &str) -> (Option<ToolUsage>, Option<String>) {
    let resp = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .find(|v| v["type"] == "control_response" && v["response"]["subtype"] == "success");
    let Some(r) = resp.map(|v| v["response"]["response"].clone()) else {
        return (None, None);
    };
    let plan = r["subscription_type"].as_str().map(String::from);
    let mut best: Option<ToolUsage> = None;
    for (key, minutes) in [("five_hour", 300u64), ("seven_day", 10_080)] {
        let w = &r["rate_limits"][key];
        let Some(u) = w["utilization"].as_f64() else {
            continue;
        };
        if best.as_ref().is_none_or(|b| u > b.used_percent) {
            best = Some(ToolUsage {
                used_percent: u,
                window_minutes: Some(minutes),
                resets_at: w["resets_at"].as_str().map(String::from),
            });
        }
    }
    (best, plan)
}

/// The newest `rate_limits` Codex wrote in its session files
/// (`$CODEX_HOME/sessions/<y>/<m>/<d>/*.jsonl`), and the plan.
pub fn read_codex_usage(codex_home: &Path) -> (Option<ToolUsage>, Option<String>) {
    let newest_dir = |p: &Path| -> Option<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        v.sort();
        v.pop()
    };
    let file = (|| {
        let y = newest_dir(&codex_home.join("sessions"))?;
        let m = newest_dir(&y)?;
        let d = newest_dir(&m)?;
        std::fs::read_dir(d)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
    })();
    let Some(text) = file.and_then(|f| std::fs::read_to_string(f).ok()) else {
        return (None, None);
    };
    let Some(limits) = text
        .lines()
        .rev()
        .filter(|l| l.contains("\"rate_limits\""))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| {
            let r = &v["payload"]["rate_limits"];
            r.is_object().then(|| r.clone())
        })
    else {
        return (None, None);
    };
    let plan = limits["plan_type"].as_str().map(String::from);
    let mut best: Option<ToolUsage> = None;
    for key in ["primary", "secondary"] {
        let w = &limits[key];
        let Some(u) = w["used_percent"].as_f64() else {
            continue;
        };
        if best.as_ref().is_none_or(|b| u > b.used_percent) {
            best = Some(ToolUsage {
                used_percent: u,
                window_minutes: w["window_minutes"].as_u64(),
                resets_at: w["resets_at"]
                    .as_i64()
                    .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
                    .map(|t| t.to_rfc3339()),
            });
        }
    }
    (best, plan)
}

// ------------------------------------------------------------------ the environment

/// Where tools are looked for and how they are run. [`CliEnv::system`] is
/// this computer; tests point it at a folder of scripts.
pub struct CliEnv {
    pub runner: Arc<dyn ProcessRunner>,
    pub home: PathBuf,
    /// Searched for the programs, and given to them.
    pub path: String,
    /// Folders with apps (`/Applications`, `~/Applications`).
    pub apps: Vec<PathBuf>,
    /// Where the `posta` command may go, best first (`terminal_command`).
    /// Only the person's own folder unless this is the real computer.
    pub bins: Vec<PathBuf>,
    /// The environment the tools start from (before [`child_env`]).
    pub vars: Vec<(String, String)>,
    pub timeout: Duration,
    /// This computer (looked up again on each scan), not a test's.
    system: bool,
    /// The Codex copy the last scan picked (highest version).
    chosen_codex: Mutex<Option<PathBuf>>,
}

impl CliEnv {
    /// Tools in `path` (and the usual folders under `home`), run by
    /// `runner` with `vars` as their environment.
    pub fn new(
        runner: Arc<dyn ProcessRunner>,
        home: PathBuf,
        path: String,
        vars: Vec<(String, String)>,
    ) -> Self {
        CliEnv {
            runner,
            bins: vec![home.join(".local/bin")],
            home,
            path,
            apps: Vec::new(),
            vars,
            timeout: TOOL_TIMEOUT,
            system: false,
            chosen_codex: Mutex::new(None),
        }
    }

    pub fn is_system(&self) -> bool {
        self.system
    }

    pub fn system() -> Self {
        let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        let apps = if cfg!(target_os = "macos") {
            vec![PathBuf::from("/Applications"), home.join("Applications")]
        } else {
            Vec::new()
        };
        // `/usr/local/bin` is in every new Mac's `PATH`; the others are
        // used only when the person's own `PATH` has them.
        let mut bins = vec![
            PathBuf::from("/usr/local/bin"),
            home.join(".local/bin"),
            home.join("bin"),
        ];
        if cfg!(target_os = "macos") {
            bins.push("/opt/homebrew/bin".into());
        }
        CliEnv {
            runner: Arc::new(SystemRunner),
            path: child_path(),
            apps,
            bins,
            vars: std::env::vars().collect(),
            home,
            timeout: TOOL_TIMEOUT,
            system: true,
            chosen_codex: Mutex::new(None),
        }
    }

    fn env(&self) -> Vec<(String, String)> {
        child_env(self.vars.clone(), &self.path)
    }

    async fn run(
        &self,
        program: &Path,
        args: Vec<String>,
        stdin: Option<String>,
        cwd: &Path,
        timeout: Duration,
    ) -> std::io::Result<Option<Output>> {
        self.runner
            .run(Run {
                program: program.to_path_buf(),
                args,
                stdin,
                cwd: Some(cwd.to_path_buf()),
                env: self.env(),
                timeout,
            })
            .await
    }

    /// A quick command (`--help`, `--version`, a status) in an empty folder.
    async fn check(&self, program: &Path, args: &[&str], stdin: Option<String>) -> Option<Output> {
        let cwd = TempCwd::new().ok()?;
        self.run(
            program,
            args.iter().map(|s| s.to_string()).collect(),
            stdin,
            cwd.path(),
            CHECK_TIMEOUT,
        )
        .await
        .ok()
        .flatten()
    }

    /// The config folders the person chose, from this program's environment
    /// or the login shell's. Ordinary requests don't get them.
    pub(crate) fn config_vars(&self) -> Vec<(String, String)> {
        let shell = if self.system {
            shell_vars().config
        } else {
            Vec::new()
        };
        CONFIG_VARS
            .iter()
            .filter_map(|n| {
                self.vars
                    .iter()
                    .chain(&shell)
                    .find(|(k, v)| k == n && !v.is_empty())
                    .cloned()
            })
            .collect()
    }

    /// Runs one of the tool's own setup commands (`mcp ...`) in an empty
    /// folder, on the config the person uses.
    pub async fn run_setup(
        &self,
        program: &Path,
        args: Vec<String>,
        stdin: Option<String>,
    ) -> std::io::Result<Option<Output>> {
        self.run_setup_for(program, args, stdin, CHECK_TIMEOUT)
            .await
    }

    /// [`Self::run_setup`] with its own time limit.
    pub(crate) async fn run_setup_for(
        &self,
        program: &Path,
        args: Vec<String>,
        stdin: Option<String>,
        timeout: Duration,
    ) -> std::io::Result<Option<Output>> {
        let cwd = TempCwd::new()?;
        let config = self.config_vars();
        let mut env = self.env();
        env.retain(|(k, _)| !config.iter().any(|(c, _)| c == k));
        env.extend(config);
        self.runner
            .run(Run {
                program: program.to_path_buf(),
                args,
                stdin,
                cwd: Some(cwd.path().to_path_buf()),
                env,
                timeout,
            })
            .await
    }

    /// The `PATH` a new terminal has: the login shell's, read now rather
    /// than remembered, without this program's own. `None` when the shell
    /// didn't say.
    #[cfg(not(windows))]
    pub(crate) async fn terminal_path(&self) -> Option<String> {
        if !self.system {
            return Some(self.path.clone()).filter(|p| !p.is_empty());
        }
        // What the system starts a terminal with. This program's own `PATH`
        // can have folders that only the terminal it runs in searches.
        let start = if cfg!(target_os = "macos") {
            "/usr/bin:/bin:/usr/sbin:/sbin"
        } else {
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        };
        tokio::task::spawn_blocking(move || read_shell_vars(Some(start)))
            .await
            .ok()
            .flatten()?
            .path
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The flags `program [sub] --help` lists, read once per program file.
    pub async fn flags(&self, program: &Path, sub: &[&str]) -> Flags {
        type Key = (PathBuf, Option<SystemTime>, String);
        static CACHE: OnceLock<Mutex<HashMap<Key, Flags>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let mtime = std::fs::metadata(program).and_then(|m| m.modified()).ok();
        let key = (program.to_path_buf(), mtime, sub.join(" "));
        if let Some(f) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return f.clone();
        }
        let mut args: Vec<&str> = sub.to_vec();
        args.push("--help");
        let Some(out) = self.check(program, &args, None).await else {
            return Flags::new();
        };
        let flags = listed_flags(&format!("{}\n{}", out.stdout, out.stderr));
        if !flags.is_empty() {
            cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, flags.clone());
        }
        flags
    }

    pub async fn version(&self, program: &Path) -> Option<String> {
        let out = self.check(program, &["--version"], None).await?;
        parse_version(&out.stdout).or_else(|| parse_version(&out.stderr))
    }

    /// The copy of `tool` to use, and its version: the first found, or for
    /// Codex the highest version (the one inside ChatGPT.app is often
    /// newer than an old npm install).
    pub async fn find(&self, tool: CliTool) -> Option<(PathBuf, Option<String>)> {
        let all = candidates(tool, &self.path, &self.home, &self.apps);
        if tool != CliTool::Codex {
            let first = all.into_iter().next()?;
            let v = self.version(&first).await;
            return Some((first, v));
        }
        let mut best: Option<(PathBuf, Option<String>)> = None;
        for p in all {
            let v = self.version(&p).await;
            let better = match (&best, &v) {
                (None, _) => true,
                (Some((_, Some(b))), Some(n)) => version_key(n) > version_key(b),
                (Some((_, None)), Some(_)) => true,
                _ => false,
            };
            if better {
                best = Some((p, v));
            }
        }
        *self.chosen_codex.lock().unwrap_or_else(|e| e.into_inner()) =
            best.as_ref().map(|(p, _)| p.clone());
        best
    }

    /// Everything about one tool for the settings screen. Never shows or
    /// keeps a sign-in; reads the account's e-mail address and plan only
    /// as the tool prints them.
    pub async fn describe(&self, tool: CliTool) -> Option<FoundTool> {
        let (path, version) = self.find(tool).await?;
        let mut found = FoundTool {
            tool,
            name: tool.name().into(),
            vendor: tool.vendor().into(),
            place: where_label(&path, &self.home),
            path: path.to_string_lossy().into_owned(),
            version,
            signed_in: None,
            account: None,
            plan: None,
            usage: None,
        };
        match tool {
            CliTool::Claude => {
                if let Some(o) = self.check(&path, &["auth", "status", "--json"], None).await {
                    let (s, a, p) = read_claude_status(o.code, &o.stdout);
                    found.signed_in = s;
                    found.account = a;
                    found.plan = p;
                }
                if found.account.is_none() && found.signed_in != Some(false) {
                    found.account = claude_json_email(&self.home);
                }
                if found.signed_in == Some(true) {
                    let flags = self.flags(&path, &[]).await;
                    if flags.contains("--input-format") {
                        let probe = json!({"type": "control_request", "request_id": "posta-usage", "request": {"subtype": "get_usage"}})
                            .to_string()
                            + "\n";
                        let mut args = claude_args(&flags, "", None);
                        args.retain(|a| a != "--effort" && a != "low");
                        if let Some(o) = self.check_args(&path, args, Some(probe)).await {
                            let (u, p) = read_claude_usage(&o.stdout);
                            found.usage = u;
                            if found.plan.is_none() {
                                found.plan = p;
                            }
                        }
                    }
                }
            }
            CliTool::Codex => {
                if let Some(o) = self.check(&path, &["login", "status"], None).await {
                    found.signed_in =
                        read_codex_status(o.code, &format!("{}\n{}", o.stdout, o.stderr));
                }
                let codex_home = self
                    .vars
                    .iter()
                    .find(|(k, _)| k == "CODEX_HOME")
                    .map(|(_, v)| PathBuf::from(v))
                    .unwrap_or_else(|| self.home.join(".codex"));
                let (u, p) = read_codex_usage(&codex_home);
                found.usage = u;
                found.plan = p;
            }
            CliTool::Gemini => {}
        }
        Some(found)
    }

    async fn check_args(
        &self,
        program: &Path,
        args: Vec<String>,
        stdin: Option<String>,
    ) -> Option<Output> {
        let cwd = TempCwd::new().ok()?;
        self.run(program, args, stdin, cwd.path(), CHECK_TIMEOUT)
            .await
            .ok()
            .flatten()
    }

    /// The tools on this computer, in order (Claude Code, Codex, Gemini CLI).
    pub async fn detect(&self) -> ToolDetection {
        let (c, x, g) = tokio::join!(
            self.describe(CliTool::Claude),
            self.describe(CliTool::Codex),
            self.describe(CliTool::Gemini)
        );
        let mut d = ToolDetection::default();
        for (tool, f) in [
            (CliTool::Claude, c),
            (CliTool::Codex, x),
            (CliTool::Gemini, g),
        ] {
            match f {
                Some(f) => d.tools.push(f),
                None => d.missing.push(tool.name().into()),
            }
        }
        d
    }

    /// One answer from `tool` (instructions, then the text).
    pub async fn ask(
        &self,
        tool: CliTool,
        model: Option<&str>,
        system: &str,
        prompt: &str,
    ) -> Result<String> {
        let name = tool.name().to_string();
        let found = match self.find_fast(tool) {
            Some(f) => Some(f),
            None if tool == CliTool::Codex => self.find(tool).await,
            None => None,
        };
        let (path, _) = found.ok_or_else(|| ai_msg(Msg::AiToolNotFound { tool: name.clone() }))?;
        let cwd = TempCwd::new()?;
        let (args, stdin) = match tool {
            CliTool::Claude => {
                let flags = self.flags(&path, &[]).await;
                (
                    claude_args(&flags, system, model),
                    Some(claude_stdin(&flags, system, prompt)),
                )
            }
            CliTool::Codex => {
                let flags = self.flags(&path, &["exec"]).await;
                std::fs::write(cwd.path().join("AGENTS.md"), system)?;
                (
                    codex_args(&flags, cwd.path(), model),
                    Some(prompt.to_string()),
                )
            }
            CliTool::Gemini => {
                let flags = self.flags(&path, &[]).await;
                std::fs::write(cwd.path().join("GEMINI.md"), system)?;
                (gemini_args(&flags, prompt, model), None)
            }
        };
        let out = match self.run(&path, args, stdin, cwd.path(), self.timeout).await {
            Ok(Some(o)) => o,
            Ok(None) => return Err(ai_msg(Msg::AiToolTimeout { tool: name })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ai_msg(Msg::AiToolNotFound { tool: name }));
            }
            Err(e) => {
                return Err(ai_msg(Msg::AiToolFailed {
                    tool: name,
                    error: e.to_string(),
                }));
            }
        };
        let answer = match tool {
            CliTool::Claude => read_claude(&out.stdout),
            CliTool::Gemini => read_gemini(&out.stdout),
            CliTool::Codex => {
                let text = std::fs::read_to_string(cwd.path().join("last.txt")).unwrap_or_default();
                let text = text.trim();
                if !text.is_empty() && out.code == Some(0) {
                    Answer::Text(text.to_string())
                } else {
                    Answer::Unreadable
                }
            }
        };
        match answer {
            Answer::Text(t) => Ok(t),
            Answer::Error(w) => Err(tool_error(tool, &w)),
            Answer::Unreadable => {
                let err = error_lines(&out.stderr);
                if out.code != Some(0) && !err.is_empty() {
                    Err(tool_error(tool, &err))
                } else {
                    Err(ai_msg(Msg::AiToolUnreadable { tool: name }))
                }
            }
        }
    }

    /// The program for a request: the first copy found, or for Codex the
    /// one the last scan chose (no version checks on every request).
    fn find_fast(&self, tool: CliTool) -> Option<(PathBuf, Option<String>)> {
        if tool == CliTool::Codex
            && let Some(p) = self
                .chosen_codex
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .filter(|p| is_program(p))
        {
            return Some((p, None));
        }
        if tool == CliTool::Codex {
            // Several copies are common: pick by version (`find`).
            return None;
        }
        candidates(tool, &self.path, &self.home, &self.apps)
            .into_iter()
            .next()
            .map(|p| (p, None))
    }
}

// ------------------------------------------------------------------ as a text model

/// A tool answering text requests (see [`TextModel`]).
pub struct CliModel {
    tool: CliTool,
    model: String,
    env: Arc<CliEnv>,
}

impl CliModel {
    pub fn new(tool: CliTool, model: Option<String>, env: Arc<CliEnv>) -> Self {
        CliModel {
            tool,
            model: model.unwrap_or_default(),
            env,
        }
    }
}

#[async_trait]
impl TextModel for CliModel {
    fn service(&self) -> String {
        self.tool.name().into()
    }
    fn model(&self) -> &str {
        &self.model
    }
    async fn complete(&self, system: &str, user: &str) -> Result<String> {
        let model = Some(self.model.as_str()).filter(|m| !m.is_empty());
        self.env.ask(self.tool, model, system, user).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(s: &str) -> Flags {
        listed_flags(s)
    }

    const CLAUDE_HELP: &str = "  -p, --print   Print response\n  --input-format <format>\n  --output-format <format>\n  --verbose\n  --tools <tools...>\n  --strict-mcp-config\n  --no-session-persistence\n  --append-system-prompt <prompt>\n  --model <model>\n  --effort <level>\n  --bare   Minimal mode\n";

    #[test]
    fn claude_gets_only_the_flags_it_lists() {
        let f = flags(CLAUDE_HELP);
        let a = claude_args(&f, "Be brief.", Some("sonnet"));
        assert_eq!(
            a,
            [
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--tools",
                "",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--append-system-prompt",
                "Be brief.",
                "--model",
                "sonnet",
                "--effort",
                "low"
            ]
        );
        assert!(
            !a.contains(&"--bare".to_string()),
            "--bare would drop the subscription sign-in"
        );
        let line: Value =
            serde_json::from_str(claude_stdin(&f, "Be brief.", "Hello").trim()).unwrap();
        assert_eq!(line["type"], "user");
        assert_eq!(line["message"]["content"][0]["text"], "Hello");

        // An older copy: no --tools, no stream-json, no system prompt flag.
        let old = flags("  -p, --print\n  --disallowedTools <tools...>\n  --model <model>\n");
        let a = claude_args(&old, "Be brief.", None);
        assert_eq!(a[..2], ["-p", "--disallowedTools"]);
        assert!(a.contains(&"Bash".to_string()) && a.contains(&"WebFetch".to_string()));
        assert_eq!(
            claude_stdin(&old, "Be brief.", "Hello"),
            "Be brief.\n\nHello"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn the_login_shell_gives_path_and_config_folders() {
        // A profile may print before the answer.
        let v = parse_shell_vars(
            "Welcome!\nPOSTA_PATH=/a:/b\nPOSTA_CLAUDE_CONFIG_DIR=/my cfg\nPOSTA_CODEX_HOME=\n",
        );
        assert_eq!(v.path.as_deref(), Some("/a:/b"));
        assert_eq!(
            v.config,
            [("CLAUDE_CONFIG_DIR".to_string(), "/my cfg".to_string())]
        );
    }

    #[test]
    fn codex_and_gemini_command_lines() {
        let cwd = Path::new("/tmp/posta-ai-x");
        let f = flags(
            "--skip-git-repo-check\n-s, --sandbox\n--ephemeral\n--ignore-user-config\n--ignore-rules\n--color <COLOR>\n-C, --cd <DIR>\n-o, --output-last-message <FILE>\n--dangerously-bypass-approvals-and-sandbox\n",
        );
        let a = codex_args(&f, cwd, Some("gpt-5"));
        assert_eq!(a[0], "exec");
        assert!(a.windows(2).any(|w| w == ["-s", "read-only"]));
        for x in [
            "--ephemeral",
            "--ignore-user-config",
            "--ignore-rules",
            "--skip-git-repo-check",
        ] {
            assert!(a.contains(&x.to_string()), "{x}");
        }
        assert!(
            !a.iter()
                .any(|x| x.contains("dangerously") || x.contains("bypass"))
        );
        assert!(
            a.windows(2)
                .any(|w| w[0] == "-o" && w[1].ends_with("last.txt"))
        );
        assert!(a.windows(2).any(|w| w == ["-m", "gpt-5"]));
        assert_eq!(a.last().unwrap(), "-");

        let g = gemini_args(
            &flags("-p, --prompt\n-o, --output-format\n--approval-mode\n-m, --model\n--yolo\n"),
            "Hi; rm -rf /",
            None,
        );
        assert_eq!(g[..2], ["-p", "Hi; rm -rf /"]);
        assert!(g.windows(2).any(|w| w == ["--output-format", "json"]));
        assert!(!g.contains(&"--yolo".to_string()));
    }

    #[test]
    fn answers_are_read() {
        let out = "{\"type\":\"system\",\"subtype\":\"init\"}\n{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"utilization\":0.4}}\n{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\" ok \"}\n";
        assert_eq!(read_claude(out), Answer::Text("ok".into()));
        let out = "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Not logged in · Please run /login\"}\n";
        let Answer::Error(w) = read_claude(out) else {
            panic!()
        };
        assert_eq!(
            tool_error(CliTool::Claude, &w).code(),
            "ai_tool_not_signed_in"
        );
        assert_eq!(read_claude("garbage {"), Answer::Text("garbage {".into()));
        assert_eq!(read_claude("{\"type\":\"system\"}"), Answer::Unreadable);
        assert_eq!(
            read_gemini("{\"response\":\"Hi\",\"stats\":{}}"),
            Answer::Text("Hi".into())
        );
        assert_eq!(
            read_gemini(
                "Loaded cached credentials.\n{\"error\":{\"type\":\"x\",\"message\":\"Quota exceeded\"}}"
            ),
            Answer::Error("Quota exceeded".into())
        );
        assert_eq!(
            tool_error(CliTool::Gemini, "Quota exceeded").code(),
            "ai_tool_limit"
        );
        assert_eq!(
            tool_error(
                CliTool::Claude,
                "You've hit your session limit · resets 3pm"
            )
            .code(),
            "ai_tool_limit"
        );
        assert_eq!(
            tool_error(CliTool::Claude, "You've hit your weekly limit").code(),
            "ai_tool_limit"
        );
        assert_eq!(
            tool_error(CliTool::Claude, "Login expired · Please run /login").code(),
            "ai_tool_not_signed_in"
        );
        assert_eq!(tool_error(CliTool::Codex, "boom").code(), "ai_tool_failed");
        assert_eq!(
            tool_error(CliTool::Codex, "  ").code(),
            "ai_tool_unreadable"
        );
    }

    #[test]
    fn status_and_usage_are_read() {
        let (s, a, p) = read_claude_status(
            Some(0),
            r#"{"loggedIn":true,"authMethod":"claude.ai","email":"a@b.c","subscriptionType":"max"}"#,
        );
        assert_eq!(
            (s, a.as_deref(), p.as_deref()),
            (Some(true), Some("a@b.c"), Some("max"))
        );
        assert_eq!(
            read_claude_status(Some(1), r#"{"loggedIn":false}"#).0,
            Some(false)
        );
        assert_eq!(
            read_claude_status(Some(1), "error: unknown command").0,
            None
        );
        assert_eq!(
            read_codex_status(Some(0), "Logged in using ChatGPT"),
            Some(true)
        );
        assert_eq!(read_codex_status(Some(1), "Not logged in"), Some(false));

        let probe = r#"{"type":"control_response","response":{"subtype":"success","request_id":"posta-usage","response":{"subscription_type":"max","rate_limits":{"five_hour":{"utilization":12,"resets_at":"2026-12-10T20:00:00Z"},"seven_day":{"utilization":46,"resets_at":"2026-12-17T07:00:00Z"}}}}}"#;
        let (u, plan) = read_claude_usage(probe);
        let u = u.unwrap();
        assert_eq!((u.used_percent, u.window_minutes), (46.0, Some(10_080)));
        assert_eq!(plan.as_deref(), Some("max"));
        assert_eq!(read_claude_usage("{}").0, None);
    }

    #[test]
    fn codex_usage_comes_from_its_newest_session_file() {
        let home = std::env::temp_dir().join(format!("posta-codex-{}", uuid::Uuid::new_v4()));
        let day = home.join("sessions/2026/12/10");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(home.join("sessions/2026/11/30")).unwrap();
        std::fs::write(
            day.join("rollout-1.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{}}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":30.0,\"window_minutes\":43200,\"resets_at\":1799332331},\"secondary\":null,\"plan_type\":\"free\"}}}\n",
        )
        .unwrap();
        let (u, plan) = read_codex_usage(&home);
        let u = u.unwrap();
        assert_eq!((u.used_percent, u.window_minutes), (30.0, Some(43_200)));
        assert!(u.resets_at.unwrap().starts_with("2027-"));
        assert_eq!(plan.as_deref(), Some("free"));
        assert_eq!(read_codex_usage(&home.join("nothing")).0, None);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn versions_places_and_environment() {
        assert_eq!(
            parse_version("codex-cli 0.174.0-alpha.17").as_deref(),
            Some("0.174.0-alpha.17")
        );
        assert_eq!(
            parse_version("2.1.341 (Claude Code)").as_deref(),
            Some("2.1.341")
        );
        assert!(version_key("0.174.0-alpha.17") > version_key("0.98.3"));
        let home = Path::new("/Users/me");
        assert_eq!(
            where_label(Path::new("/Users/me/.local/bin/claude"), home),
            "~/.local/bin"
        );
        assert_eq!(
            where_label(
                Path::new("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex"),
                home
            ),
            "ChatGPT.app"
        );
        let env = child_env(
            [
                ("CLAUDECODE", "1"),
                ("CLAUDE_CODE_ENTRYPOINT", "cli"),
                ("CODEX_SANDBOX", "seatbelt"),
                ("CODEX_SANDBOX_NETWORK_DISABLED", "1"),
                ("GEMINI_CLI_IDE", "1"),
                ("CODEX_HOME", "/x"),
                ("HOME", "/Users/me"),
                ("PATH", "/usr/bin"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string())),
            "/a:/b",
        );
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["CODEX_HOME", "HOME", "PATH", "NO_COLOR"]);
        assert_eq!(env[2].1, "/a:/b");
    }
}
