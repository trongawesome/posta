//! The assistant setup commands with the frontend's JSON shapes, against a
//! fake Codex. Unix only (a shell script).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use posta_core::ai_cli::{CliEnv, SystemRunner};
use posta_desktop_lib::assistant_setup_commands::ops;
use serde_json::json;

const CODEX: &str = r#"#!/bin/sh
F="$HOME/entry"
for a in "$@"; do last=$a; done
case "$1 $2" in
  "mcp get") [ -e "$F" ] || { echo "Error: No MCP server named 'posta' found." >&2; exit 1; }
    printf '{"transport":{"command":"%s"}}' "$(cat "$F")";;
  "mcp add") printf '%s' "$last" > "$F";;
  "mcp remove") rm -f "$F";;
  *) echo "codex-cli 99.0.0";;
esac
"#;

#[tokio::test]
async fn setup_commands_speak_the_frontends_json() {
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    for (name, body) in [
        ("codex", CODEX),
        ("posta-mcp", "#!/bin/sh\necho posta-mcp 0.1.0\n"),
    ] {
        let p = dir.path().join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let posta = posta_core::Posta::open(dir.path().join("data")).unwrap();
    posta.set_cli_env(CliEnv::new(
        Arc::new(SystemRunner),
        home.clone(),
        format!("{}:/usr/bin:/bin", dir.path().display()),
        vec![("HOME".into(), home.to_string_lossy().into_owned())],
    ));
    let exe = dir.path().join("Posta");

    let s = serde_json::to_value(ops::status(&posta, &exe).await.unwrap()).unwrap();
    assert_eq!(s["tools"][0]["tool"], "claude");
    assert_eq!(s["tools"][1]["tool"], "codex");
    assert_eq!(s["tools"][1]["setup"]["state"], "notAdded");
    assert_eq!(s["noServer"], json!(null));
    assert_eq!(s["manual"][3]["client"], "claudeDesktop");

    let a = serde_json::from_value(json!({"tool": "codex", "replace": false})).unwrap();
    let s = serde_json::to_value(ops::add(&posta, &exe, a).await.unwrap()).unwrap();
    assert_eq!(s["setup"]["state"], "added");

    let a = serde_json::from_value(json!({"tool": "codex"})).unwrap();
    let s = serde_json::to_value(ops::remove(&posta, &exe, a).await.unwrap()).unwrap();
    assert_eq!(s["setup"]["state"], "notAdded");

    std::fs::write(home.join("entry"), "/usr/bin/node").unwrap();
    let a = serde_json::from_value(json!({"tool": "codex"})).unwrap();
    let e = ops::add(&posta, &exe, a).await.unwrap_err();
    let e = serde_json::to_value(e).unwrap();
    assert!(e.to_string().contains("mcp_not_ours"), "{e}");
}
