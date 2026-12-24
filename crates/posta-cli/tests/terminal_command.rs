//! `posta command`, with a home folder and a login shell of the test's own:
//! the shell says which folders a terminal searches, so the real
//! `/usr/local/bin` is never one of them.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        let h = Home(tempfile::tempdir().unwrap());
        let sh = h.at("shell");
        let path = h.bin().parent().unwrap().to_path_buf();
        std::fs::write(
            &sh,
            format!("#!/bin/sh\necho POSTA_PATH='{}'\n", path.display()),
        )
        .unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        h
    }
    fn at(&self, rel: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(rel)
    }
    fn bin(&self) -> PathBuf {
        self.at(".local/bin/posta")
    }
    fn run(&self, program: &Path, args: &[&str]) -> (bool, String) {
        let out = Command::new(program)
            .args(args)
            .env("HOME", self.at(""))
            .env("SHELL", self.at("shell"))
            // Not needed, so not opened: a data folder that can't be.
            .env("POSTA_DATA_DIR", "/dev/null/no")
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.success(), String::from_utf8(text).unwrap())
    }
    fn json(&self, program: &Path, args: &[&str]) -> Value {
        let (ok, out) = self.run(program, &[&["--json", "command"], args].concat());
        assert!(ok, "{args:?}: {out}");
        serde_json::from_str(&out).unwrap()
    }
}

const POSTA: &str = env!("CARGO_BIN_EXE_posta");

#[test]
fn adds_shows_and_removes_the_command() {
    let h = Home::new();
    let posta = Path::new(POSTA);
    let s = h.json(posta, &["status"]);
    assert_eq!(s["place"], "~/.local/bin", "never the real folder: {s}");
    assert_eq!(s["state"]["state"], "notAdded");
    let (_, words) = h.run(posta, &["command", "status"]);
    assert!(
        words.contains("command add") && words.contains("~/.local/bin"),
        "{words}"
    );

    assert_eq!(h.json(posta, &["add"])["state"]["state"], "added");
    // Through the link it still knows which program it is.
    let s = h.json(&h.bin(), &["status"]);
    assert_eq!(s["state"]["state"], "added", "{s}");
    let real = std::fs::canonicalize(POSTA).unwrap();
    assert_eq!(s["program"], real.to_string_lossy().as_ref());

    assert_eq!(h.json(&h.bin(), &["remove"])["state"]["state"], "notAdded");
    assert!(!h.bin().is_symlink());
}

#[test]
fn someone_elses_command_needs_replace() {
    let h = Home::new();
    std::fs::create_dir_all(h.bin().parent().unwrap()).unwrap();
    std::fs::write(h.bin(), "mail").unwrap();
    let posta = Path::new(POSTA);
    let (ok, out) = h.run(posta, &["command", "add"]);
    assert!(
        !ok && out.contains("--replace") && out.contains("posta-old"),
        "{out}"
    );
    assert_eq!(std::fs::read_to_string(h.bin()).unwrap(), "mail");
    assert_eq!(
        h.json(posta, &["add", "--replace"])["state"]["state"],
        "added"
    );
    let kept = std::fs::read_to_string(h.at(".local/bin/posta-old")).unwrap();
    assert_eq!(kept, "mail");
}

/// A folder put on the `PATH` in this terminal only isn't searched by a new
/// one, so a command there isn't "Added".
#[test]
fn a_path_set_in_this_terminal_only_does_not_count() {
    let h = Home::new();
    let here = h.at("only-here");
    std::fs::create_dir(&here).unwrap();
    std::os::unix::fs::symlink(POSTA, here.join("posta")).unwrap();
    std::fs::write(h.at("shell"), "#!/bin/sh\necho \"POSTA_PATH=$PATH\"\n").unwrap();
    let out = Command::new(POSTA)
        .args(["--json", "command", "status"])
        .env("HOME", h.at(""))
        .env("SHELL", h.at("shell"))
        .env("PATH", format!("{}:/usr/bin:/bin", here.display()))
        .output()
        .unwrap();
    let s: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_ne!(s["state"]["state"], "added", "{s}");
}
