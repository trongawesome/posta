//! End to end: a scheduled post created with the CLI is published by
//! `posta daemon`, using the mock provider in a temp data dir.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

fn posta(dir: &Path, args: &[&str]) -> Value {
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
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn daemon_publishes_scheduled_post() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();

    let providers = posta(d, &["providers"]);
    assert!(
        providers
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "mock")
    );

    let ch = posta(d, &["channels", "add", "mock", "--field", "name=Tester"]);
    let ch_id = ch["id"].as_str().unwrap().to_string();
    assert_eq!(posta(d, &["channels", "list"]).as_array().unwrap().len(), 1);

    let at = (chrono::Utc::now() + chrono::Duration::seconds(2)).to_rfc3339();
    let created = posta(
        d,
        &[
            "post",
            "create",
            "--channel",
            &ch_id,
            "--text",
            "hello from the CLI",
            "--at",
            &at,
        ],
    );
    let post_id = created[0]["id"].as_str().unwrap().to_string();
    assert_eq!(created[0]["status"], "scheduled");

    let status = posta(d, &["status"]);
    assert_eq!(status["running"], false);
    assert!(status["nextPostAt"].is_string());

    // The daemon's log, kept for the assertion messages (outside the data
    // folder).
    let logs = tempfile::tempdir().unwrap();
    let log_path = logs.path().join("daemon-stderr.txt");
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["daemon"])
        .env("POSTA_DATA_DIR", d)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log_path).unwrap())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = Value::Null;
    let mut saw_running = false;
    while Instant::now() < deadline {
        saw_running |= posta(d, &["status"])["running"] == true;
        last = posta(d, &["post", "list"]);
        if last[0]["status"] == "published" {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = daemon.kill();
    let _ = daemon.wait();
    let log = std::fs::read_to_string(&log_path).unwrap_or_default();

    assert_eq!(last[0]["id"], post_id.as_str());
    assert_eq!(
        last[0]["status"], "published",
        "{last}\ndaemon stderr: {log}"
    );
    assert!(
        last[0]["releaseUrl"]
            .as_str()
            .unwrap()
            .starts_with("https://mock.invalid/")
    );
    assert!(
        saw_running,
        "status reported the daemon as running; daemon stderr: {log}"
    );

    let published = posta(d, &["post", "list", "--status", "published"]);
    assert_eq!(published.as_array().unwrap().len(), 1);
}

#[test]
fn now_media_draft_delete_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=T"]);
    let ch_id = ch["id"].as_str().unwrap();

    // A tiny valid GIF.
    let gif = d.join("a.gif");
    std::fs::write(
        &gif,
        b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;",
    )
    .unwrap();
    let m = posta(d, &["media", "add", gif.to_str().unwrap()]);
    assert_eq!(m["mime"], "image/gif");
    assert_eq!(m["width"], 1);

    let now = posta(
        d,
        &[
            "post",
            "create",
            "--channel",
            ch_id,
            "--text",
            "now",
            "--now",
            "--media",
            gif.to_str().unwrap(),
        ],
    );
    assert_eq!(now[0]["status"], "published");

    let draft = posta(
        d,
        &["post", "create", "--channel", ch_id, "--text", "later"],
    );
    assert_eq!(draft[0]["status"], "draft");
    let id = draft[0]["id"].as_str().unwrap();
    posta(d, &["post", "delete", id]);
    assert_eq!(posta(d, &["post", "list"]).as_array().unwrap().len(), 1);

    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json", "post", "delete", "nope"])
        .env("POSTA_DATA_DIR", d)
        .env("POSTA_SECRETS", "file")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["error"].as_str().unwrap().contains("Could not find"));
}

#[test]
fn posts_on_the_platform_from_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=Tester"]);
    let ch_id = ch["id"].as_str().unwrap();
    let now = posta(
        d,
        &[
            "post",
            "create",
            "--channel",
            ch_id,
            "--text",
            "live",
            "--now",
        ],
    );
    let id = now[0]["id"].as_str().unwrap();
    assert_eq!(now[0]["status"], "published");

    let found = posta(d, &["post", "find", id]);
    assert_eq!(found["status"], "ok", "{found}");
    assert_eq!(found["canLink"], false);
    let edited = posta(d, &["post", "edit-live", id, "--text", "live, changed"]);
    assert_eq!(edited["content"], "live, changed");

    // Only a post waiting for review can be marked as not sent.
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json", "post", "not-sent", id])
        .env("POSTA_DATA_DIR", d)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["error"].as_str().unwrap().contains("waiting for review"),
        "{v}"
    );
}

#[test]
fn analytics_is_not_available_for_the_mock() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=Stats"]);
    let id = ch["id"].as_str().unwrap();
    let a = posta(d, &["analytics", "channel", id, "--days", "30"]);
    assert_eq!(a["status"], "notAvailable");
    assert_eq!(a["days"], 30);
    assert!(a["reason"].as_str().unwrap().contains("statistics"));
}

#[test]
fn now_leaves_the_post_to_the_scheduler_that_holds_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=T"]);
    let ch_id = ch["id"].as_str().unwrap().to_string();

    // Another scheduler (here: this test) holds the workspace's lock.
    let lock = posta_core::workspace::SchedulerLock::try_acquire(d)
        .unwrap()
        .unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json", "post", "create", "--channel", &ch_id])
        .args(["--text", "only once", "--now"])
        .env("POSTA_DATA_DIR", d)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // `--now` does not send by itself while the lock is held (it used to
    // tick without it, racing the scheduler).
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if posta(d, &["post", "list"])
            .as_array()
            .is_some_and(|a| !a.is_empty())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let listed = posta(d, &["post", "list"]);
    assert_eq!(listed[0]["status"], "scheduled", "{listed}");

    // The scheduler stops: `--now` takes the lock and sends.
    drop(lock);
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v[0]["status"], "published", "{v}");
}
