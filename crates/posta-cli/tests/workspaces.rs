//! `posta workspaces` and the global `--workspace` flag (Additions 0.17),
//! with the mock provider, a temp data root and the file secret store.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

fn run(root: &Path, args: &[&str]) -> (bool, Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", root)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (
        out.status.success(),
        v,
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn posta(root: &Path, args: &[&str]) -> Value {
    let (ok, v, err) = run(root, args);
    assert!(ok, "posta {args:?} failed: {v} {err}");
    v
}

fn fails(root: &Path, args: &[&str]) -> String {
    let (ok, v, err) = run(root, args);
    assert!(!ok, "posta {args:?} should fail: {v}");
    format!("{} {err}", v["error"].as_str().unwrap_or_default())
}

fn count(v: &Value) -> usize {
    v.as_array().unwrap().len()
}

#[test]
fn workspaces_list_create_use_rename_delete() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // An existing data folder: the Default workspace.
    posta(root, &["channels", "add", "mock", "--field", "name=Mine"]);
    let list = posta(root, &["workspaces", "list"]);
    assert_eq!(count(&list), 1);
    assert_eq!(list[0]["name"], "Default");
    assert_eq!(list[0]["current"], true);
    assert_eq!(list[0]["isDefault"], true);

    let a = posta(
        root,
        &[
            "workspaces",
            "create",
            "Client A",
            "--color",
            "green",
            "--emoji",
            "🌿",
        ],
    );
    assert_eq!(a["name"], "Client A");
    assert_eq!(a["color"], "green");
    assert_eq!(a["current"], false);
    posta(root, &["workspaces", "create", "Personal"]);
    assert_eq!(count(&posta(root, &["workspaces", "list"])), 3);
    assert!(fails(root, &["workspaces", "create", "personal"]).contains("already"));

    // --workspace picks one for a single command.
    posta(
        root,
        &[
            "--workspace",
            "client a",
            "channels",
            "add",
            "mock",
            "--field",
            "name=Shop",
        ],
    );
    let in_a = posta(root, &["--workspace", "Client A", "channels", "list"]);
    assert_eq!(count(&in_a), 1);
    assert_eq!(in_a[0]["name"], "Shop");
    // The current workspace is still Default.
    let here = posta(root, &["channels", "list"]);
    assert_eq!(count(&here), 1);
    assert_eq!(here[0]["name"], "Mine");
    assert!(fails(root, &["--workspace", "Nobody", "channels", "list"]).contains("no workspace"));

    // `use` changes the current one.
    let used = posta(root, &["workspaces", "use", "Client A"]);
    assert_eq!(used["current"], true);
    assert_eq!(posta(root, &["channels", "list"])[0]["name"], "Shop");
    assert_eq!(
        posta(root, &["--workspace", "Default", "channels", "list"])[0]["name"],
        "Mine"
    );
    // --data-dir wins over --workspace and the current workspace.
    let root_s = root.to_str().unwrap();
    let via_dir = posta(
        root,
        &[
            "--data-dir",
            root_s,
            "--workspace",
            "Client A",
            "channels",
            "list",
        ],
    );
    assert_eq!(via_dir[0]["name"], "Mine");

    // Rename.
    let renamed = posta(root, &["workspaces", "rename", "Client A", "Client Alpha"]);
    assert_eq!(renamed["name"], "Client Alpha");
    assert_eq!(renamed["emoji"], "🌿");

    // Delete: asks (here stdin is not a terminal, so --yes is needed); never
    // the Default workspace; the current one falls back to Default.
    assert!(fails(root, &["workspaces", "delete", "Client Alpha"]).contains("--yes"));
    assert!(
        fails(root, &["workspaces", "delete", "Default", "--yes"]).contains("can't be deleted")
    );
    let path = renamed["path"].as_str().unwrap().to_string();
    assert!(Path::new(&path).join("posta.db").exists());
    posta(root, &["workspaces", "delete", "client alpha", "--yes"]);
    assert!(!Path::new(&path).exists());
    let list = posta(root, &["workspaces", "list"]);
    assert_eq!(count(&list), 2);
    assert_eq!(list[0]["current"], true);
    assert_eq!(posta(root, &["channels", "list"])[0]["name"], "Mine");
}

// Unix only, like `scheduler_stops_when_its_lock_file_is_removed`.
#[cfg(unix)]
#[test]
fn a_daemon_whose_lock_file_is_deleted_stops_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Opened (and migrated) before the daemon starts: two processes
    // migrating a new database at once is a separate, known race.
    posta(root, &["status"]);
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["daemon"])
        .env("POSTA_DATA_DIR", root)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while posta(root, &["status"])["running"] != true {
        if Instant::now() >= deadline || daemon.try_wait().unwrap().is_some() {
            let _ = daemon.kill();
            let out = daemon.wait_with_output().unwrap();
            panic!(
                "the daemon did not start: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::fs::remove_file(root.join("scheduler.lock")).unwrap();
    // It notices within its check interval (5 s) and exits with an error,
    // instead of sending next to a second scheduler.
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(s) = daemon.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < deadline, "the daemon stopped");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(!status.success());
    let mut err = String::new();
    std::io::Read::read_to_string(&mut daemon.stderr.take().unwrap(), &mut err).unwrap();
    assert!(err.contains("lock file"), "{err}");

    let list = posta(root, &["workspaces", "list"]);
    let reason = list[0]["schedulerProblem"]["reason"]
        .as_str()
        .unwrap_or_default();
    assert!(reason.contains("lock file"), "{list}");
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["workspaces", "list"])
        .env("POSTA_DATA_DIR", root)
        .env("POSTA_SECRETS", "file")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Posts in Default are not being sent:"),
        "{text}"
    );
}

#[test]
fn one_daemon_per_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    posta(root, &["workspaces", "create", "A"]);

    // Each daemon's stderr goes to a file (outside the data folder) that
    // the assertion messages show.
    let logs = tempfile::tempdir().unwrap();
    let log = |name: &str| logs.path().join(format!("{name}.txt"));
    let read = |name: &str| std::fs::read_to_string(log(name)).unwrap_or_default();
    let spawn = |args: &[&str], name: &str| {
        Command::new(env!("CARGO_BIN_EXE_posta"))
            .args(args)
            .env("POSTA_DATA_DIR", root)
            .env("POSTA_ENABLE_MOCK", "1")
            .env("POSTA_SECRETS", "file")
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(log(name)).unwrap())
            .spawn()
            .unwrap()
    };
    let mut first = spawn(&["--workspace", "A", "daemon"], "first");
    // Wait until it reports running.
    let deadline = Instant::now() + Duration::from_secs(20);
    while posta(root, &["--workspace", "A", "status"])["running"] != true {
        assert!(
            Instant::now() < deadline,
            "the daemon started; its stderr: {}",
            read("first")
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // A second daemon for the same workspace refuses...
    let msg = fails(root, &["--workspace", "A", "daemon"]);
    assert!(msg.contains("already running"), "{msg}");
    // ...and deleting it refuses too.
    assert!(fails(root, &["workspaces", "delete", "A", "--yes"]).contains("running"));

    // Another workspace's daemon runs alongside.
    let mut other = spawn(&["daemon"], "other");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        other.try_wait().unwrap().is_none(),
        "Default's daemon keeps running; its stderr: {}",
        read("other")
    );

    let _ = first.kill();
    let _ = first.wait();
    let _ = other.kill();
    let _ = other.wait();
}
