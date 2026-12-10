//! Every SQLite transaction in the workspace starts with
//! `posta_core::db::write_tx` (`BEGIN IMMEDIATE`). A deferred transaction
//! that reads before it writes fails at once with "database is locked"
//! when another program (the app, `posta`, the MCP server) commits in
//! between, whatever the busy timeout. Clippy refuses the rusqlite methods
//! too (`clippy.toml`); this test also catches SQL `BEGIN` and runs with
//! `cargo test`. A line may opt out with a `write-tx-rule:` comment that
//! says why.

use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &[
    "unchecked_transaction(",
    ".transaction(",
    "transaction_with_behavior(",
    "Transaction::new(",
    "Transaction::new_unchecked(",
    "TransactionBehavior::Deferred",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if p.is_dir() {
            if name != "target" && name != "node_modules" && !name.starts_with('.') {
                rust_files(&p, out);
            }
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

/// `BEGIN` that is not `BEGIN IMMEDIATE` / `BEGIN EXCLUSIVE`, in a string.
fn deferred_begin(line: &str) -> bool {
    let up = line.to_ascii_uppercase();
    let mut rest = up.as_str();
    while let Some(i) = rest.find("\"BEGIN") {
        let after = rest[i + 6..].trim_start();
        if !(after.starts_with("IMMEDIATE") || after.starts_with("EXCLUSIVE")) {
            return true;
        }
        rest = &rest[i + 6..];
    }
    false
}

#[test]
fn transactions_start_only_with_write_tx() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["crates", "apps/desktop/src-tauri/src"] {
        rust_files(&root.join(dir), &mut files);
    }
    assert!(files.len() > 50, "found only {} files", files.len());
    let me = Path::new(file!()).file_name().unwrap();
    let mut found = Vec::new();
    for f in files {
        if f.file_name() == Some(me) {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (i, line) in text.lines().enumerate() {
            if line.contains("write-tx-rule:") || line.trim_start().starts_with("//") {
                continue;
            }
            if FORBIDDEN.iter().any(|p| line.contains(p)) || deferred_begin(line) {
                found.push(format!("{}:{}: {}", f.display(), i + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "start transactions with posta_core::db::write_tx (BEGIN IMMEDIATE):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_scan_sees_what_it_should() {
    assert!(deferred_begin(r#"c.execute_batch("BEGIN")"#));
    assert!(deferred_begin(r#"c.execute_batch("BEGIN DEFERRED")"#));
    assert!(!deferred_begin(r#"c.execute_batch("BEGIN IMMEDIATE")"#));
    assert!(!deferred_begin(r#"c.execute_batch("begin exclusive")"#));
}
