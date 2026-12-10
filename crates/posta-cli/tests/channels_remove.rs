//! `posta channels remove` goes through the core's one removal path and
//! says what happened on the platform's side.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn posta(dir: &Path, args: &[&str]) -> (Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "posta {args:?} failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn remove_reports_what_the_platform_did() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (ch, _) = posta(d, &["channels", "add", "mock", "--field", "name=T"]);
    let id = ch["id"].as_str().unwrap();
    let (r, stderr) = posta(d, &["channels", "remove", id]);
    assert_eq!(r["removed"], id);
    // The mock platform has no way to end access: nothing tried, no warning.
    assert_eq!(r["revokeSupported"], false);
    assert_eq!(r["revoked"], false);
    assert!(r["revokeError"].is_null());
    assert!(!stderr.contains("Warning"), "{stderr}");
    let (list, _) = posta(d, &["channels", "list"]);
    assert!(list.as_array().unwrap().is_empty());
}
