//! Adding Posta to Claude Code and Codex, played by small shell scripts
//! that answer as the real ones did on 2026-12-22 (Claude Code 2.1.354,
//! Codex 0.176.0). Unix only (the scripts). Never touches a real setup.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use posta_core::ai_cli::{CliEnv, CliTool, Output, ProcessRunner, Run, SystemRunner};
use posta_core::assistant_setup::{NoServer, ServerSpec, SetupState, read_state, server_spec};
use posta_core::providers::mock::MockProvider;
use posta_core::{MockClock, Posta};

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

// ------------------------------------------------------------ changing it

/// Real programs, with a short wait so a hanging tool doesn't slow the tests.
struct Quick;

#[async_trait::async_trait]
impl ProcessRunner for Quick {
    async fn run(&self, mut run: Run) -> std::io::Result<Option<Output>> {
        if run.args.get(1).is_some_and(|a| a == "add") {
            run.timeout = Duration::from_secs(1);
        }
        SystemRunner.run(run).await
    }
}

/// Keeps its entry in `~/.claude.json`, as the real one does. `~/fail`
/// makes `mcp add` exit 1, hang, or say it worked and do nothing.
const CLAUDE: &str = r#"
[ "$1" = --version ] && { echo "2.1.354 (Claude Code)"; exit 0; }
echo "$*" >> "$LOG"
F="$HOME/.claude.json"
C=$(sed -n 's/.*"command":"\([^"]*\)".*/\1/p' "$F" 2>/dev/null)
for a in "$@"; do last=$a; done
case "$2" in
  get)
    [ -z "$C" ] && { echo 'No MCP server named "posta". Run `claude mcp add` to add one.' >&2; exit 1; }
    printf 'posta:\n  Scope: User config (available in all your projects)\n  Type: stdio\n  Command: %s\n' "$C";;
  add)
    case "$(cat "$HOME/fail" 2>/dev/null)" in exit) echo "disk is full" >&2; exit 1;; hang) sleep 20;; lie) exit 0;; esac
    [ -n "$C" ] && { echo "MCP server posta already exists in user config" >&2; exit 1; }
    printf '{"mcpServers":{"posta":{"type":"stdio","command":"%s","args":[],"env":{}}}}' "$last" > "$F";;
  add-json)
    [ -n "$C" ] && exit 1
    [ -e "$HOME/fail-json" ] && exit 1
    printf '{"mcpServers":{"posta":%s}}' "$(cat)" > "$F";;
  remove) echo '{"mcpServers":{}}' > "$F";;
esac
"#;

/// Replaces an entry on `add` without a word, as the real one does.
const CODEX: &str = r#"
[ "$1" = --version ] && { echo "codex-cli 99.0.0"; exit 0; }
echo "$*" >> "$LOG"
F="$HOME/codex-entry"
for a in "$@"; do last=$a; done
case "$2" in
  get)
    [ -e "$F" ] || { echo "Error: No MCP server named 'posta' found." >&2; exit 1; }
    printf '{"name":"posta","enabled":true,"transport":{"type":"stdio","command":"%s"}}' "$(cat "$F")";;
  add)
    case "$(cat "$HOME/fail" 2>/dev/null)" in exit) echo "disk is full" >&2; exit 1;; hang) sleep 20;; lie) exit 0;; esac
    printf '%s' "$last" > "$F";;
  remove) rm -f "$F";;
esac
"#;

struct App {
    t: Tools,
    posta: Posta,
}

impl App {
    fn new() -> Self {
        let t = Tools::new();
        for (name, body) in [("claude", CLAUDE), ("codex", CODEX)] {
            let log = t.path("log");
            t.program(
                &format!("bin/{name}"),
                &format!("LOG='{}'\n{body}", log.display()),
            );
        }
        let posta = common::open_at(
            &t.path("data"),
            MockClock::new(common::t0()),
            Arc::new(MockProvider::new()),
            Default::default(),
        );
        let vars = vec![(
            "HOME".to_string(),
            t.path("home").to_string_lossy().into_owned(),
        )];
        let path = format!("{}:/usr/bin:/bin", t.path("bin").display());
        posta.set_cli_env(CliEnv::new(Arc::new(Quick), t.path("home"), path, vars));
        App { t, posta }
    }
    /// Gives `tool` an entry that starts `command`.
    fn has(&self, tool: CliTool, command: &str) {
        match tool {
            CliTool::Claude => std::fs::write(
                self.t.path("home/.claude.json"),
                format!(
                    r#"{{"mcpServers":{{"posta":{{"type":"stdio","command":"{command}","args":["--old"],"env":{{"TOKEN":"s3cret"}}}}}}}}"#
                ),
            ),
            _ => std::fs::write(self.t.path("home/codex-entry"), command),
        }
        .unwrap();
    }
    /// The entry as the tool keeps it.
    fn entry(&self, tool: CliTool) -> serde_json::Value {
        match tool {
            CliTool::Claude => {
                let s = std::fs::read_to_string(self.t.path("home/.claude.json")).unwrap();
                serde_json::from_str::<serde_json::Value>(&s).unwrap()["mcpServers"]["posta"]
                    .clone()
            }
            _ => std::fs::read_to_string(self.t.path("home/codex-entry"))
                .map(Into::into)
                .unwrap_or_default(),
        }
    }
    fn fail(&self, how: &str) {
        std::fs::write(self.t.path("home/fail"), how).unwrap();
    }
    fn exe(&self) -> PathBuf {
        self.t.path("app/Posta")
    }
    async fn add(&self, tool: CliTool, replace: bool) -> posta_core::Result<SetupState> {
        let exe = self.exe();
        let r = self.posta.assistant_setup_add(&exe, tool, replace).await?;
        Ok(r.setup)
    }
    async fn now(&self, tool: CliTool) -> SetupState {
        let r = self
            .posta
            .assistant_setup_status(&self.exe())
            .await
            .unwrap();
        r.tools.into_iter().find(|t| t.tool == tool).unwrap().setup
    }
}

const OLD: &str = "/old place/posta-mcp";
const NODE: &str = "/usr/bin/node";

#[tokio::test]
async fn adds_to_each_tool_and_reads_it_back() {
    for tool in BOTH {
        let a = App::new();
        assert_eq!(a.now(tool).await, SetupState::NotAdded);
        assert_eq!(a.add(tool, false).await.unwrap(), SetupState::Added);
        assert_eq!(a.now(tool).await, SetupState::Added, "{tool:?}");
    }
}

#[tokio::test]
async fn repairs_a_moved_entry() {
    for tool in BOTH {
        let a = App::new();
        a.has(tool, OLD);
        assert_eq!(a.add(tool, false).await.unwrap(), SetupState::Added);
        assert_eq!(a.now(tool).await, SetupState::Added, "{tool:?}");
    }
}

#[tokio::test]
async fn removes_our_entry_and_nothing_else() {
    for tool in BOTH {
        let a = App::new();
        a.has(tool, OLD);
        let s = a.posta.assistant_setup_remove(&a.exe(), tool).await;
        assert_eq!(s.unwrap().setup, SetupState::NotAdded, "{tool:?}");
        a.has(tool, NODE);
        let before = a.entry(tool);
        let s = a.posta.assistant_setup_remove(&a.exe(), tool).await;
        assert!(s.is_err(), "{tool:?}");
        assert_eq!(a.entry(tool), before);
    }
}

#[tokio::test]
async fn a_foreign_entry_is_left_alone_without_replace() {
    for tool in BOTH {
        let a = App::new();
        a.has(tool, NODE);
        let e = a.add(tool, false).await.unwrap_err().to_string();
        assert!(e.contains(NODE), "{e}");
        assert!(
            a.t.log().lines().all(|l| l.starts_with("mcp get ")),
            "{}",
            a.t.log()
        );
        assert_eq!(a.add(tool, true).await.unwrap(), SetupState::Added);
    }
}

#[tokio::test]
async fn a_failed_add_puts_the_old_entry_back() {
    for tool in BOTH {
        for (command, replace) in [(OLD, false), (NODE, true)] {
            for how in ["exit", "hang", "lie"] {
                let a = App::new();
                a.has(tool, command);
                let before = a.entry(tool);
                a.fail(how);
                let e = a.add(tool, replace).await.unwrap_err().to_string();
                assert_eq!(a.entry(tool), before, "{tool:?} {command} {how}: {e}");
                if how == "exit" {
                    assert!(e.contains("disk is full"), "{e}");
                }
                assert!(!a.t.log().contains("s3cret"), "a secret in the arguments");
            }
        }
    }
}

#[tokio::test]
async fn an_entry_that_cannot_be_put_back_is_said_so() {
    let a = App::new();
    a.has(CliTool::Claude, NODE);
    a.fail("exit");
    std::fs::write(a.t.path("home/fail-json"), "").unwrap();
    let e = a.add(CliTool::Claude, true).await.unwrap_err().to_string();
    assert!(e.contains("put back") && e.contains(NODE), "{e}");
    assert!(!e.contains("s3cret"), "{e}");
}

#[tokio::test]
async fn two_adds_at_once_run_one_after_the_other() {
    for tool in BOTH {
        let a = App::new();
        let (x, y) = tokio::join!(a.add(tool, false), a.add(tool, false));
        assert_eq!(
            (x.unwrap(), y.unwrap()),
            (SetupState::Added, SetupState::Added)
        );
        let adds =
            a.t.log()
                .lines()
                .filter(|l| l.starts_with("mcp add"))
                .count();
        assert_eq!(adds, 1, "{tool:?}\n{}", a.t.log());
    }
}

#[tokio::test]
async fn a_server_that_does_not_start_is_never_added() {
    let a = App::new();
    a.t.program("app/posta-mcp", "echo 'bad data' >&2; exit 1");
    let e = a.add(CliTool::Codex, false).await.unwrap_err().to_string();
    assert!(e.contains("bad data"), "{e}");
    assert_eq!(a.now(CliTool::Codex).await, SetupState::NotAdded);
}

#[tokio::test]
async fn an_add_that_changes_nothing_is_an_error() {
    for tool in BOTH {
        let a = App::new();
        a.fail("lie");
        assert!(a.add(tool, false).await.is_err(), "{tool:?}");
    }
}

#[tokio::test]
async fn an_entry_whose_server_is_gone_is_not_added() {
    for tool in BOTH {
        let a = App::new();
        let server = a.t.path("app/posta-mcp");
        a.add(tool, false).await.unwrap();
        std::fs::remove_file(&server).unwrap();
        let command = server.to_string_lossy().into_owned();
        assert_eq!(a.now(tool).await, SetupState::Moved { command }, "{tool:?}");
    }
}

#[tokio::test]
async fn status_has_the_commands_to_copy() {
    let a = App::new();
    let r = a.posta.assistant_setup_status(&a.exe()).await.unwrap();
    let server = a.t.path("app/posta-mcp").to_string_lossy().into_owned();
    assert_eq!(r.server.as_deref(), Some(server.as_str()));
    let clients: Vec<_> = r.manual.iter().map(|m| m.client.as_str()).collect();
    assert_eq!(clients, ["claude", "codex", "cursor", "claudeDesktop"]);
    assert!(r.manual.iter().all(|m| m.text.contains(&server)), "{r:?}");
    let cursor: serde_json::Value = serde_json::from_str(&r.manual[2].text).unwrap();
    assert_eq!(cursor["mcpServers"]["posta"]["command"], server.as_str());

    std::fs::remove_file(&server).unwrap();
    let r = a.posta.assistant_setup_status(&a.exe()).await.unwrap();
    assert_eq!((r.server, r.no_server), (None, Some(NoServer::NotIncluded)));
    assert!(r.manual.is_empty());
}

/// The real Claude Code on a throwaway config folder. Run it from a normal
/// terminal: inside one of its own sessions Claude Code refuses an entry on
/// standard input, on purpose, and this test doesn't get around that.
/// `cargo test -p posta-core --test assistant_setup -- --ignored`
#[tokio::test]
#[ignore = "runs the real Claude Code"]
async fn real_claude_code_round_trip() {
    assert!(
        std::env::var_os("CLAUDECODE").is_none(),
        "run this from a normal terminal, not inside Claude Code"
    );
    let t = Tools::new();
    let config = t.path("config");
    std::fs::create_dir(&config).unwrap();
    let mut vars: Vec<(String, String)> = std::env::vars().collect();
    vars.retain(|(k, _)| k != "CLAUDE_CONFIG_DIR");
    vars.push((
        "CLAUDE_CONFIG_DIR".into(),
        config.to_string_lossy().into_owned(),
    ));
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let env = CliEnv::new(
        Arc::new(SystemRunner),
        home,
        posta_core::ai_cli::child_path(),
        vars,
    );
    let (claude, _) = env.find(CliTool::Claude).await.expect("Claude Code");
    let old = r#"{"type":"stdio","command":"/usr/bin/true","args":["a b"],"env":{"K":"v"}}"#;
    let args = ["mcp", "add-json", "--scope", "user", "posta", "-"];
    let args = args.map(String::from).to_vec();
    let out = env.run_setup(&claude, args, Some(old.into())).await;
    let out = out.unwrap().unwrap();
    assert_eq!(out.code, Some(0), "{out:?}");
    let kept: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(config.join(".claude.json")).unwrap())
            .unwrap();
    let old: serde_json::Value = serde_json::from_str(old).unwrap();
    assert_eq!(kept["mcpServers"]["posta"], old);

    let posta = common::open_at(
        &t.path("data"),
        MockClock::new(common::t0()),
        Arc::new(MockProvider::new()),
        Default::default(),
    );
    posta.set_cli_env(env);
    let exe = t.path("app/Posta");
    let s = posta.assistant_setup_add(&exe, CliTool::Claude, true).await;
    assert_eq!(s.unwrap().setup, SetupState::Added);
    let s = posta.assistant_setup_remove(&exe, CliTool::Claude).await;
    assert_eq!(s.unwrap().setup, SetupState::NotAdded);
}
