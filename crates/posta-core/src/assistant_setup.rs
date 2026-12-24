//! Adding Posta's MCP server (`posta-mcp`) to the assistants on this
//! computer: Claude Code and Codex.
//!
//! Posta runs the assistant's own `mcp` commands and never writes its
//! config file. The one place that builds those commands is here;
//! `posta-mcp --print-config` prints the same ones.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use crate::ai_cli::{CliEnv, CliTool, Output, where_label};
use crate::messages::Msg;
use crate::{Posta, Result};

/// What an assistant is told to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSpec {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Why this copy of Posta has no server an assistant could keep using.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NoServer {
    /// `posta-mcp` isn't in this build.
    NotIncluded,
    /// Run from the disk image, or moved aside by macOS: the path won't last.
    MoveToApplications,
    /// An AppImage's inner path changes at every start.
    AppImage,
}

fn beside(app_exe: &Path) -> PathBuf {
    app_exe.with_file_name(format!("posta-mcp{}", std::env::consts::EXE_SUFFIX))
}

/// `posta-mcp` next to the running app.
pub fn server_path(app_exe: &Path, appimage: bool) -> std::result::Result<PathBuf, NoServer> {
    lasting(app_exe, beside(app_exe), appimage)
}

/// `program`, which ships next to the app, when its path will last.
pub(crate) fn lasting(
    app_exe: &Path,
    program: PathBuf,
    appimage: bool,
) -> std::result::Result<PathBuf, NoServer> {
    if appimage {
        return Err(NoServer::AppImage);
    }
    let shown = app_exe.to_string_lossy();
    if cfg!(target_os = "macos")
        && (shown.starts_with("/Volumes/") || shown.contains("/AppTranslocation/"))
    {
        return Err(NoServer::MoveToApplications);
    }
    if program.is_file() {
        Ok(program)
    } else {
        Err(NoServer::NotIncluded)
    }
}

/// The server's name: `posta`, or `posta-<workspace>` for one workspace
/// (lower case letters, digits and `-`), so several can be registered.
pub fn server_name(workspace: Option<&str>) -> String {
    let Some(w) = workspace else {
        return "posta".into();
    };
    let mut slug = String::new();
    for c in w.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "posta-workspace".into()
    } else {
        format!("posta-{slug}")
    }
}

pub fn server_spec(
    command: PathBuf,
    data_dir: Option<&str>,
    workspace: Option<&str>,
) -> ServerSpec {
    ServerSpec {
        name: server_name(workspace),
        command,
        args: workspace
            .map(|w| vec!["--workspace".into(), w.into()])
            .unwrap_or_default(),
        env: data_dir
            .map(|d| vec![("POSTA_DATA_DIR".into(), d.into())])
            .unwrap_or_default(),
    }
}

/// The arguments that add `s` to `tool`; `None` when Posta has no setup
/// for it.
pub fn add_args(tool: CliTool, s: &ServerSpec) -> Option<Vec<String>> {
    let env = s
        .env
        .iter()
        .flat_map(|(k, v)| ["--env".to_string(), format!("{k}={v}")]);
    let mut a: Vec<String> = vec!["mcp".into(), "add".into()];
    match tool {
        CliTool::Claude => {
            a.extend(["--scope".into(), "user".into()]);
            a.extend(env);
            // `--env` takes several values, so a name right after it would
            // be read as one more; `--transport stdio` separates them.
            a.extend(["--transport".into(), "stdio".into(), s.name.clone()]);
        }
        CliTool::Codex => {
            a.push(s.name.clone());
            a.extend(env);
        }
        CliTool::Gemini => return None,
    }
    a.push("--".into());
    a.push(s.command.to_string_lossy().into_owned());
    a.extend(s.args.iter().cloned());
    Some(a)
}

/// Quotes a string for a POSIX shell (single quotes, only when needed).
pub fn shell_quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:=@%,".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// The command that adds `spec` to `tool`, quoted for a terminal.
pub fn shell_command(tool: CliTool, spec: &ServerSpec) -> Option<String> {
    let args = add_args(tool, spec)?;
    Some(
        std::iter::once(tool.program().to_string())
            .chain(args.iter().map(|a| shell_quote(a)))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// The `mcpServers` JSON that Cursor, Claude Desktop and `.mcp.json` take.
pub fn server_json(spec: &ServerSpec) -> String {
    let mut server =
        json!({ "type": "stdio", "command": spec.command.to_string_lossy(), "args": spec.args });
    if !spec.env.is_empty() {
        let env: serde_json::Map<String, Value> = spec
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone().into()))
            .collect();
        server["env"] = env.into();
    }
    let root = json!({ "mcpServers": { spec.name.as_str(): server } });
    serde_json::to_string_pretty(&root).expect("json always serializes")
}

/// What an assistant has under the name `posta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum SetupState {
    /// The assistant isn't on this computer.
    NotFound,
    NotAdded,
    Added,
    /// Another copy of Posta, often one that has moved.
    Moved {
        command: String,
    },
    /// Something that isn't Posta's, or that Posta doesn't manage.
    Foreign {
        command: String,
    },
    /// The assistant's answer made no sense: never taken as "not added".
    Unreadable {
        message: String,
    },
}

/// One assistant, for the settings screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantSetup {
    pub tool: CliTool,
    pub name: String,
    /// Where it was found: `~/.local/bin`, `ChatGPT.app`.
    pub place: Option<String>,
    pub setup: SetupState,
}

/// Asks `tool` what it has under `spec`'s name.
pub async fn read_state(env: &CliEnv, tool: CliTool, spec: &ServerSpec) -> AssistantSetup {
    let found = env.find(tool).await.map(|(path, _)| path);
    let setup = match &found {
        Some(program) => read_entry(env, tool, program, spec).await,
        None => SetupState::NotFound,
    };
    AssistantSetup {
        tool,
        name: tool.name().into(),
        place: found.map(|p| where_label(&p, env.home())),
        setup,
    }
}

async fn read_entry(env: &CliEnv, tool: CliTool, program: &Path, spec: &ServerSpec) -> SetupState {
    let mut args = vec!["mcp".to_string(), "get".into(), spec.name.clone()];
    if tool == CliTool::Codex {
        args.push("--json".into());
    }
    match env.run_setup(program, args, None).await {
        Ok(Some(out)) => parse_entry(tool, &out, spec),
        Ok(None) => SetupState::Unreadable {
            message: format!("{} took too long to answer", tool.name()),
        },
        Err(e) => SetupState::Unreadable {
            message: e.to_string(),
        },
    }
}

/// What a tool said, its errors first, short enough to show.
fn tool_words(tool: CliTool, out: &Output) -> String {
    let text = [out.stderr.trim(), out.stdout.trim()]
        .into_iter()
        .find(|t| !t.is_empty())
        .unwrap_or_default();
    if text.is_empty() {
        format!("{} gave no answer", tool.name())
    } else {
        text.chars().take(300).collect()
    }
}

fn parse_entry(tool: CliTool, out: &Output, spec: &ServerSpec) -> SetupState {
    let unreadable = || SetupState::Unreadable {
        message: tool_words(tool, out),
    };
    if out.code == Some(1)
        && format!("{}\n{}", out.stdout, out.stderr).contains("No MCP server named")
    {
        return SetupState::NotAdded;
    }
    if out.code != Some(0) {
        return unreadable();
    }
    // (what it starts or where it is, whether it is the person's own entry)
    let entry = match tool {
        CliTool::Claude => {
            let line = |label: &str| {
                out.stdout
                    .lines()
                    .find_map(|l| l.trim().strip_prefix(label))
                    .map(|v| v.trim().to_string())
            };
            line("Command:").or_else(|| line("URL:")).map(|c| {
                let user = line("Scope:").is_some_and(|s| s.starts_with("User config"));
                (c, user)
            })
        }
        _ => serde_json::from_str::<Value>(&out.stdout)
            .ok()
            .and_then(|v| {
                let t = &v["transport"];
                let c = t["command"].as_str().or_else(|| t["url"].as_str())?;
                Some((c.to_string(), true))
            }),
    };
    match entry {
        Some((command, _)) if command.is_empty() => unreadable(),
        Some((command, false)) => SetupState::Foreign { command },
        Some((command, true))
            if same_file(Path::new(&command), &spec.command) && spec.command.is_file() =>
        {
            SetupState::Added
        }
        Some((command, true)) if is_posta_server(&command) => SetupState::Moved { command },
        Some((command, true)) => SetupState::Foreign { command },
        None => unreadable(),
    }
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || real(a) == real(b)
}

fn is_posta_server(command: &str) -> bool {
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    file == "posta-mcp" || file.eq_ignore_ascii_case("posta-mcp.exe")
}

/// Everything the settings screen shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupReport {
    pub server: Option<String>,
    pub no_server: Option<NoServer>,
    pub tools: Vec<AssistantSetup>,
    pub manual: Vec<ManualSetup>,
}

/// What to copy to set an assistant up by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualSetup {
    /// `claude`, `codex`, `cursor` or `claudeDesktop`.
    pub client: String,
    pub text: String,
}

/// One change at a time: two quick clicks must not cross.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn data_dir() -> Option<String> {
    std::env::var("POSTA_DATA_DIR")
        .ok()
        .filter(|s| !s.is_empty())
}

fn this_server(app_exe: &Path) -> std::result::Result<PathBuf, NoServer> {
    server_path(app_exe, std::env::var_os("APPIMAGE").is_some())
}

/// The entry Claude Code keeps for the person under `name`, to put back if
/// a change fails. The only place Posta opens the file, and it only reads.
fn kept_by_claude(env: &CliEnv, name: &str) -> Option<Value> {
    let dir = env
        .config_vars()
        .into_iter()
        .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
        .map_or_else(|| env.home().to_path_buf(), |(_, v)| v.into());
    let text = std::fs::read_to_string(dir.join(".claude.json")).ok()?;
    let mut all: Value = serde_json::from_str(&text).ok()?;
    let entry = all.get_mut("mcpServers")?.get_mut(name)?.take();
    entry.is_object().then_some(entry)
}

/// Runs a setup command and gives what the tool said when it failed.
async fn change(
    env: &CliEnv,
    tool: CliTool,
    program: &Path,
    args: Vec<String>,
    stdin: Option<String>,
) -> std::result::Result<(), String> {
    match env.run_setup(program, args, stdin).await {
        Ok(Some(out)) if out.code == Some(0) => Ok(()),
        Ok(Some(out)) => Err(tool_words(tool, &out)),
        Ok(None) => Err(format!("{} took too long to answer", tool.name())),
        Err(e) => Err(e.to_string()),
    }
}

fn remove_args(tool: CliTool, name: &str) -> Vec<String> {
    let mut a = vec!["mcp".to_string(), "remove".into()];
    if tool == CliTool::Claude {
        a.extend(["--scope".into(), "user".into()]);
    }
    a.push(name.into());
    a
}

impl Posta {
    /// What Claude Code and Codex have now, and what to copy for the rest.
    pub async fn assistant_setup_status(&self, app_exe: &Path) -> Result<SetupReport> {
        let env = self.cli_env();
        let found = this_server(app_exe);
        let spec = server_spec(beside(app_exe), data_dir().as_deref(), None);
        let (claude, codex) = tokio::join!(
            read_state(&env, CliTool::Claude, &spec),
            read_state(&env, CliTool::Codex, &spec)
        );
        // An AppImage's own copy can't be pointed at: the person uses the
        // one from the separate download, on their PATH.
        let by_hand = match found {
            Ok(_) => Some(spec),
            Err(NoServer::AppImage) => Some(ServerSpec {
                command: "posta-mcp".into(),
                ..spec
            }),
            Err(_) => None,
        };
        let manual = by_hand.map_or_else(Vec::new, |s| {
            let json = server_json(&s);
            [
                ("claude", shell_command(CliTool::Claude, &s)),
                ("codex", shell_command(CliTool::Codex, &s)),
                ("cursor", Some(json.clone())),
                ("claudeDesktop", Some(json)),
            ]
            .into_iter()
            .filter_map(|(client, text)| {
                Some(ManualSetup {
                    client: client.into(),
                    text: text?,
                })
            })
            .collect()
        });
        Ok(SetupReport {
            server: found
                .as_ref()
                .ok()
                .map(|p| p.to_string_lossy().into_owned()),
            no_server: found.err(),
            tools: vec![claude, codex],
            manual,
        })
    }

    /// Adds Posta to `tool`, or points an old entry at this copy. An entry
    /// that isn't Posta's is changed only with `replace`. "Added" comes
    /// from asking the tool again, never from its exit code.
    pub async fn assistant_setup_add(
        &self,
        app_exe: &Path,
        tool: CliTool,
        replace: bool,
    ) -> Result<AssistantSetup> {
        let _one = CHANGING.lock().await;
        let env = self.cli_env();
        let server = this_server(app_exe).map_err(|why| match why {
            NoServer::NotIncluded => Msg::McpNotIncluded,
            NoServer::MoveToApplications => Msg::McpMoveApp,
            NoServer::AppImage => Msg::McpAppImage,
        })?;
        change(&env, tool, &server, vec!["--version".into()], None)
            .await
            .map_err(|error| Msg::McpServerBroken { error })?;

        let name = || tool.name().to_string();
        let spec = server_spec(server, data_dir().as_deref(), None);
        let add = add_args(tool, &spec).ok_or(Msg::McpToolNotFound { tool: name() })?;
        let (program, _) = env
            .find(tool)
            .await
            .ok_or(Msg::McpToolNotFound { tool: name() })?;
        let before = read_entry(&env, tool, &program, &spec).await;
        let old = match &before {
            SetupState::Added => return Ok(read_state(&env, tool, &spec).await),
            SetupState::NotFound => return Err(Msg::McpToolNotFound { tool: name() }.into()),
            SetupState::Unreadable { message } => {
                return Err(Msg::McpUnreadable {
                    tool: name(),
                    error: message.clone(),
                }
                .into());
            }
            SetupState::Foreign { command } if !replace => {
                return Err(Msg::McpNotOurs {
                    tool: name(),
                    command: command.clone(),
                }
                .into());
            }
            SetupState::NotAdded => None,
            SetupState::Moved { command } | SetupState::Foreign { command } => Some(command),
        };

        // Codex replaces an entry in one step. Claude Code refuses a name
        // it has, so the old entry goes first, kept to be put back.
        let mut kept = None;
        let mut said = Ok(());
        if let Some(command) = old
            && tool == CliTool::Claude
        {
            let entry = kept_by_claude(&env, &spec.name)
                .filter(|e| e["command"] == command.as_str() || e["url"] == command.as_str())
                .ok_or(Msg::McpCannotKeep { tool: name() })?;
            kept = Some((command, entry));
            said = change(&env, tool, &program, remove_args(tool, &spec.name), None).await;
        }
        if said.is_ok() {
            said = change(&env, tool, &program, add, None).await;
        }
        let after = read_state(&env, tool, &spec).await;
        if after.setup == SetupState::Added {
            return Ok(after);
        }
        let error = said.err().unwrap_or_else(|| match &after.setup {
            SetupState::Unreadable { message } => message.clone(),
            _ => format!("{} still has no entry for this copy of Posta", tool.name()),
        });
        if let Some((command, entry)) = kept
            && after.setup != before
        {
            // On standard input: an entry can hold keys, and arguments
            // show in the process list.
            let args = ["mcp", "add-json", "--scope", "user", &spec.name, "-"];
            let args = args.map(String::from).to_vec();
            let _ = change(&env, tool, &program, args, Some(entry.to_string())).await;
            if read_entry(&env, tool, &program, &spec).await != before {
                return Err(Msg::McpEntryLost {
                    tool: name(),
                    command: command.clone(),
                    error,
                }
                .into());
            }
        }
        Err(Msg::McpFailed {
            tool: name(),
            error,
        }
        .into())
    }

    /// Removes Posta's own entry; anything else under the name stays.
    pub async fn assistant_setup_remove(
        &self,
        app_exe: &Path,
        tool: CliTool,
    ) -> Result<AssistantSetup> {
        let _one = CHANGING.lock().await;
        let env = self.cli_env();
        let name = || tool.name().to_string();
        let spec = server_spec(beside(app_exe), data_dir().as_deref(), None);
        let (program, _) = env
            .find(tool)
            .await
            .ok_or(Msg::McpToolNotFound { tool: name() })?;
        match read_entry(&env, tool, &program, &spec).await {
            SetupState::Added | SetupState::Moved { .. } => {}
            SetupState::NotAdded | SetupState::NotFound => {
                return Ok(read_state(&env, tool, &spec).await);
            }
            SetupState::Foreign { command } => {
                return Err(Msg::McpNotOurs {
                    tool: name(),
                    command,
                }
                .into());
            }
            SetupState::Unreadable { message } => {
                return Err(Msg::McpUnreadable {
                    tool: name(),
                    error: message,
                }
                .into());
            }
        }
        let said = change(&env, tool, &program, remove_args(tool, &spec.name), None).await;
        let after = read_state(&env, tool, &spec).await;
        if after.setup == SetupState::NotAdded {
            return Ok(after);
        }
        Err(Msg::McpFailed {
            tool: name(),
            error: said
                .err()
                .unwrap_or_else(|| format!("{} still has the entry", tool.name())),
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(data_dir: Option<&str>) -> ServerSpec {
        server_spec("/x y/posta-mcp".into(), data_dir, None)
    }

    #[test]
    fn claude_add_args() {
        assert_eq!(
            add_args(CliTool::Claude, &spec(None)).unwrap(),
            [
                "mcp",
                "add",
                "--scope",
                "user",
                "--transport",
                "stdio",
                "posta",
                "--",
                "/x y/posta-mcp"
            ]
        );
        assert_eq!(
            add_args(CliTool::Claude, &spec(Some("/data"))).unwrap(),
            [
                "mcp",
                "add",
                "--scope",
                "user",
                "--env",
                "POSTA_DATA_DIR=/data",
                "--transport",
                "stdio",
                "posta",
                "--",
                "/x y/posta-mcp"
            ]
        );
    }

    #[test]
    fn codex_add_args() {
        assert_eq!(
            add_args(CliTool::Codex, &spec(None)).unwrap(),
            ["mcp", "add", "posta", "--", "/x y/posta-mcp"]
        );
        assert_eq!(
            add_args(CliTool::Codex, &spec(Some("/data"))).unwrap(),
            [
                "mcp",
                "add",
                "posta",
                "--env",
                "POSTA_DATA_DIR=/data",
                "--",
                "/x y/posta-mcp"
            ]
        );
    }

    #[test]
    fn a_workspace_gets_its_own_server() {
        let s = server_spec("/x/posta-mcp".into(), None, Some("Client A"));
        assert_eq!(
            add_args(CliTool::Codex, &s).unwrap(),
            [
                "mcp",
                "add",
                "posta-client-a",
                "--",
                "/x/posta-mcp",
                "--workspace",
                "Client A"
            ]
        );
        assert_eq!(server_name(None), "posta");
        assert_eq!(server_name(Some("  Café & Co. ")), "posta-caf-co");
        assert_eq!(server_name(Some("🌿")), "posta-workspace");
    }

    #[test]
    fn gemini_has_no_setup() {
        assert_eq!(add_args(CliTool::Gemini, &spec(None)), None);
    }

    #[test]
    fn server_is_next_to_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Posta");
        assert_eq!(server_path(&app, false), Err(NoServer::NotIncluded));
        let server = dir
            .path()
            .join(format!("posta-mcp{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&server, "").unwrap();
        assert_eq!(server_path(&app, false), Ok(server));
        assert_eq!(server_path(&app, true), Err(NoServer::AppImage));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_path_that_wont_last_is_refused() {
        for p in [
            "/Volumes/Posta/Posta.app/Contents/MacOS/Posta",
            "/private/var/folders/ab/T/AppTranslocation/1F-2/d/Posta.app/Contents/MacOS/Posta",
        ] {
            assert_eq!(
                server_path(Path::new(p), false),
                Err(NoServer::MoveToApplications),
                "{p}"
            );
        }
    }
}
