//! Adding Posta to Claude Code and Codex, played by small shell scripts
//! that answer as the real ones did on 2026-12-22 (Claude Code 2.1.354,
//! Codex 0.176.0). Unix only (the scripts). Never touches a real setup.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use posta_core::ai_cli::{CliEnv, CliTool, SystemRunner};
use posta_core::assistant_setup::{ServerSpec, SetupState, read_state, server_spec};

const BOTH: [CliTool; 2] = [CliTool::Claude, CliTool::Codex];

struct Tools {
    dir: tempfile::TempDir,
}

impl Tools {
    fn new() -> Self {
        let t = Tools {
            dir: tempfile::tempdir().unwrap(),
        };
        for d in ["bin", "home", "app"] {
            std::fs::create_dir(t.path(d)).unwrap();
        }
        t.program("app/posta-mcp", "echo 'posta-mcp 0.1.0'");
        t
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn program(&self, rel: &str, body: &str) {
        let p = self.path(rel);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    /// A tool whose `mcp get` prints `out` and exits with `code`.
    fn answers(&self, tool: CliTool, out: &str, code: i32) {
        std::fs::write(self.path("answer"), out).unwrap();
        self.program(
            &format!("bin/{}", tool.program()),
            &format!(
                "case \"$1\" in --version) echo 1.0.0; exit 0;; esac\necho \"$*\" >> '{log}'\necho \"CLAUDE_CONFIG_DIR=$CLAUDE_CONFIG_DIR CODEX_HOME=$CODEX_HOME\" >> '{log}'\ncat '{answer}'\nexit {code}",
                log = self.path("log").display(),
                answer = self.path("answer").display(),
            ),
        );
    }
    fn env(&self, extra: &[(&str, &str)]) -> CliEnv {
        let mut vars = vec![(
            "HOME".to_string(),
            self.path("home").to_string_lossy().into_owned(),
        )];
        vars.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let path = format!("{}:/usr/bin:/bin", self.path("bin").display());
        CliEnv::new(Arc::new(SystemRunner), self.path("home"), path, vars)
    }
    fn server(&self) -> ServerSpec {
        server_spec(self.path("app/posta-mcp"), None, None)
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.path("log")).unwrap_or_default()
    }
    async fn state(&self, tool: CliTool) -> SetupState {
        read_state(&self.env(&[]), tool, &self.server()).await.setup
    }
}

/// What `mcp get` prints for an entry that starts `command`.
fn entry(tool: CliTool, command: &Path) -> String {
    let c = command.display();
    match tool {
        CliTool::Claude => format!(
            "posta:\n  Scope: User config (available in all your projects)\n  Status: - Not checked (folder not trusted; run `claude` here)\n  Type: stdio\n  Command: {c}\n\nTo remove this server, run: claude mcp remove posta -s user\n"
        ),
        _ => format!(
            r#"{{"name":"posta","enabled":true,"disabled_reason":null,"transport":{{"type":"stdio","command":"{c}","args":[],"env":null,"env_vars":[],"cwd":null}}}}"#
        ),
    }
}

fn none(tool: CliTool) -> &'static str {
    match tool {
        CliTool::Claude => "No MCP server named \"posta\". Run `claude mcp add` to add one.\n",
        _ => "Error: No MCP server named 'posta' found.\n",
    }
}

#[tokio::test]
async fn a_missing_tool_is_not_found() {
    let t = Tools::new();
    // Claude Code only: a real Codex may be installed system-wide.
    let s = read_state(&t.env(&[]), CliTool::Claude, &t.server()).await;
    assert_eq!(s.setup, SetupState::NotFound);
    assert_eq!((s.name.as_str(), s.place), ("Claude Code", None));
}

#[tokio::test]
async fn no_entry_is_not_added() {
    for tool in BOTH {
        let t = Tools::new();
        t.answers(tool, none(tool), 1);
        assert_eq!(t.state(tool).await, SetupState::NotAdded, "{tool:?}");
    }
}

#[tokio::test]
async fn our_entry_is_added() {
    for tool in BOTH {
        let t = Tools::new();
        t.answers(tool, &entry(tool, &t.path("app/posta-mcp")), 0);
        assert_eq!(t.state(tool).await, SetupState::Added, "{tool:?}");
        let want = match tool {
            CliTool::Claude => "mcp get posta\n",
            _ => "mcp get posta --json\n",
        };
        assert!(t.log().starts_with(want), "{}", t.log());
    }
}

#[tokio::test]
async fn an_old_path_is_moved() {
    for tool in BOTH {
        let t = Tools::new();
        t.answers(tool, &entry(tool, Path::new("/old place/posta-mcp")), 0);
        let command = "/old place/posta-mcp".to_string();
        assert_eq!(
            t.state(tool).await,
            SetupState::Moved { command },
            "{tool:?}"
        );
    }
}

#[tokio::test]
async fn another_program_is_foreign() {
    for tool in BOTH {
        let t = Tools::new();
        t.answers(tool, &entry(tool, Path::new("/usr/bin/node")), 0);
        let command = "/usr/bin/node".to_string();
        assert_eq!(
            t.state(tool).await,
            SetupState::Foreign { command },
            "{tool:?}"
        );
    }
}

#[tokio::test]
async fn a_web_server_is_foreign() {
    let command = "https://posta.example/mcp".to_string();
    let t = Tools::new();
    t.answers(
        CliTool::Claude,
        "posta:\n  Scope: User config (available in all your projects)\n  Type: http\n  URL: https://posta.example/mcp\n",
        0,
    );
    let foreign = SetupState::Foreign { command };
    assert_eq!(t.state(CliTool::Claude).await, foreign);
    let t = Tools::new();
    t.answers(
        CliTool::Codex,
        r#"{"name":"posta","transport":{"type":"streamable_http","url":"https://posta.example/mcp"}}"#,
        0,
    );
    assert_eq!(t.state(CliTool::Codex).await, foreign);
}

#[tokio::test]
async fn an_entry_outside_the_user_scope_is_foreign() {
    let t = Tools::new();
    let ours = t.path("app/posta-mcp");
    let text = entry(CliTool::Claude, &ours).replace("User config", "Managed config");
    t.answers(CliTool::Claude, &text, 0);
    let command = ours.to_string_lossy().into_owned();
    assert_eq!(
        t.state(CliTool::Claude).await,
        SetupState::Foreign { command }
    );
}

#[tokio::test]
async fn output_we_cannot_read_is_never_not_added() {
    for tool in BOTH {
        for (out, code) in [("hello\n", 0), ("something broke\n", 2), ("", 1)] {
            let t = Tools::new();
            t.answers(tool, out, code);
            let s = t.state(tool).await;
            assert!(
                matches!(s, SetupState::Unreadable { .. }),
                "{tool:?} {out:?} {code}: {s:?}"
            );
        }
    }
}

#[tokio::test]
async fn config_folders_reach_the_tool() {
    let t = Tools::new();
    t.answers(CliTool::Claude, none(CliTool::Claude), 1);
    let env = t.env(&[
        ("CLAUDE_CONFIG_DIR", "/cfg/claude"),
        ("CODEX_HOME", "/cfg/codex"),
    ]);
    read_state(&env, CliTool::Claude, &t.server()).await;
    assert!(
        t.log()
            .contains("CLAUDE_CONFIG_DIR=/cfg/claude CODEX_HOME=/cfg/codex"),
        "{}",
        t.log()
    );
    // An ordinary request to the tool still doesn't get Claude Code's.
    let vars = [("CLAUDE_CONFIG_DIR".to_string(), "/cfg/claude".to_string())];
    let plain = posta_core::ai_cli::child_env(vars, "/bin");
    assert!(plain.iter().all(|(k, _)| k != "CLAUDE_CONFIG_DIR"));
}
