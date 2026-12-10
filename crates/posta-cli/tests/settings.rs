//! `posta settings timezone`.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn run(dir: &Path, args: &[&str]) -> (bool, Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_SECRETS", "file")
        .env("TZ", "Europe/Paris")
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (
        out.status.success(),
        v,
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn posta(dir: &Path, args: &[&str]) -> Value {
    let (ok, v, err) = run(dir, args);
    assert!(ok, "posta {args:?} failed: {v} {err}");
    v
}

#[test]
fn timezone_get_set_and_reset() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();

    let s = posta(d, &["settings", "timezone"]);
    assert_eq!(s["zone"], Value::Null);
    assert_eq!(
        s["computer"], "Europe/Paris",
        "TZ names the computer's zone"
    );
    assert_eq!(s["effective"], "Europe/Paris");

    let s = posta(d, &["settings", "timezone", "america/new_york"]);
    assert_eq!(s["zone"], "America/New_York");
    assert_eq!(s["effective"], "America/New_York");
    // Kept for the next run.
    let s = posta(d, &["settings", "timezone"]);
    assert_eq!(s["effective"], "America/New_York");

    let (ok, v, _) = run(d, &["settings", "timezone", "Nowhere/Land"]);
    assert!(!ok);
    assert!(
        v["error"].as_str().unwrap().contains("Unknown time zone"),
        "{v}"
    );

    let s = posta(d, &["settings", "timezone", "--reset"]);
    assert_eq!(s["zone"], Value::Null);
    assert_eq!(s["effective"], "Europe/Paris");
}

#[test]
fn timezone_prints_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["settings", "timezone", "Asia/Tokyo"])
        .env("POSTA_DATA_DIR", dir.path())
        .env("POSTA_SECRETS", "file")
        .env("TZ", "Europe/Paris")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Asia/Tokyo (chosen; this computer is in Europe/Paris)"
    );
}
