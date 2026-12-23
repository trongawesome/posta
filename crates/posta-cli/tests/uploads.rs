//! Posts that are uploaded in pieces: `--now` stays until the upload is done,
//! and the commands say what the platform holds.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_posta"));
    c.args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn ok(out: Output) -> (String, String) {
    let (o, e) = (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    );
    assert!(out.status.success(), "{o}{e}");
    (o, e)
}

fn run(dir: &Path, args: &[&str]) -> (String, String) {
    ok(command(dir, args).output().unwrap())
}

fn json(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&run(dir, &[&["--json"], args].concat()).0).unwrap()
}

fn channel(dir: &Path) -> String {
    let add = ["channels", "add", "mock-upload"];
    let fields = ["--field", "name=T", "--field", "pieces=3"];
    let ch = json(dir, &[&add[..], &fields[..]].concat());
    ch["id"].as_str().unwrap().to_string()
}

#[test]
fn create_now_runs_until_the_upload_is_done() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = channel(d);
    let create = ["post", "create", "--channel", &ch, "--text", "a", "--now"];
    let as_text = command(d, &create).spawn().unwrap();
    let (out, err) = ok(as_text.wait_with_output().unwrap());
    assert!(out.contains("published"), "{out}");
    assert!(err.contains("Uploading 33%"), "{err}");
    assert!(err.contains("Uploading 66%"), "{err}");
    let list = json(d, &["post", "list"]);
    assert_eq!(list[0]["status"], "published", "{list}");
}

#[test]
fn create_now_as_json_prints_no_progress() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = channel(d);
    let create = ["post", "create", "--channel", &ch, "--text", "a", "--now"];
    let (out, err) = run(d, &[&["--json"], &create[..]].concat());
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v[0]["status"], "published", "{v}");
    assert!(!err.contains("Uploading"), "{err}");
}

#[test]
fn scheduling_says_when_the_upload_starts() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = channel(d);
    let at = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let create = ["post", "create", "--channel", &ch, "--text", "a"];
    let (_, err) = run(d, &[&create[..], &["--at", &at]].concat());
    let says = "The upload starts when Posta or `posta daemon` runs.";
    assert!(err.contains(says), "{err}");
    // A draft is not uploaded.
    let (_, err) = run(d, &create);
    assert!(!err.contains("upload"), "{err}");
}
