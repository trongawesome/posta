//! `posta relay forget`: says what forgetting means and does nothing
//! without `--yes`; with it, Posta stops using the relay. The rules are
//! tested in the core (`tests/relay_cloudflare.rs`, `forgetting_*`).

use std::path::Path;
use std::process::{Command, Output};

fn posta(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_SECRETS", "file")
        .output()
        .unwrap()
}

#[test]
fn forget_explains_first_and_needs_yes() {
    let dir = tempfile::tempdir().unwrap();
    let out = posta(dir.path(), &["relay", "forget"]);
    assert!(!out.status.success());
    // With --json the error is printed as JSON on stdout.
    let err = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(err.contains("WITHOUT the relay confirming"), "{err}");
    assert!(err.contains("could go out twice"), "{err}");
    assert!(err.contains("--yes"), "{err}");

    let out = posta(dir.path(), &["relay", "forget", "--yes"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["removed"], false);
    assert_eq!(v["needsReview"], 0);
    assert_eq!(v["scheduled"], 0);
}
