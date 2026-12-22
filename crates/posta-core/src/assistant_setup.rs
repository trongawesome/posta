//! Adding Posta's MCP server (`posta-mcp`) to the assistants on this
//! computer: Claude Code and Codex.
//!
//! Posta runs the assistant's own `mcp` commands and never writes its
//! config file. The one place that builds those commands is here;
//! `posta-mcp --print-config` prints the same ones.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::ai_cli::{CliEnv, CliTool, Output, where_label};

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

/// `posta-mcp` next to the running app.
pub fn server_path(app_exe: &Path, appimage: bool) -> Result<PathBuf, NoServer> {
    if appimage {
        return Err(NoServer::AppImage);
    }
    let shown = app_exe.to_string_lossy();
    if cfg!(target_os = "macos")
        && (shown.starts_with("/Volumes/") || shown.contains("/AppTranslocation/"))
    {
        return Err(NoServer::MoveToApplications);
    }
    let server = app_exe.with_file_name(format!("posta-mcp{}", std::env::consts::EXE_SUFFIX));
    if server.is_file() {
        Ok(server)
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
        Some((command, true)) if same_file(Path::new(&command), &spec.command) => SetupState::Added,
        Some((command, true)) if is_posta_server(&command) => SetupState::Moved { command },
        Some((command, true)) => SetupState::Foreign { command },
        None => unreadable(),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || real(a) == real(b)
}

fn is_posta_server(command: &str) -> bool {
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    file == "posta-mcp" || file.eq_ignore_ascii_case("posta-mcp.exe")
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
