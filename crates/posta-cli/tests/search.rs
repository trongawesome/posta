//! Additions 0.9: `posta post list --search` and `posta media list --search`,
//! with the mock provider in a temp data dir.

use std::path::Path;
use std::process::Command;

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

fn texts(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| p["content"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn post_and_media_lists_search() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=Studio"]);
    let ch_id = ch["id"].as_str().unwrap();
    for text in ["Winter MARKET on Thursday", "Kiln opening"] {
        posta(d, &["post", "create", "--channel", ch_id, "--text", text]);
    }
    posta(
        d,
        &[
            "post",
            "create",
            "--channel",
            ch_id,
            "--text",
            "Gift cards",
            "--tag",
            "Holidays",
        ],
    );

    assert_eq!(
        texts(&posta(d, &["post", "list", "--search", "market"])),
        ["Winter MARKET on Thursday"]
    );
    assert_eq!(
        texts(&posta(d, &["post", "list", "--search", "holidays"])),
        ["Gift cards"]
    );
    // Every word must match; the channel name counts.
    assert_eq!(
        texts(&posta(d, &["post", "list", "--search", "studio kiln"])),
        ["Kiln opening"]
    );
    assert!(texts(&posta(d, &["post", "list", "--search", "zebra"])).is_empty());
    assert_eq!(
        texts(&posta(d, &["post", "list", "--search", " "])).len(),
        3
    );
    assert_eq!(
        texts(&posta(
            d,
            &[
                "post", "list", "--search", "a", "--status", "draft", "--tag", "holidays"
            ]
        )),
        ["Gift cards"]
    );

    // A tiny valid GIF, imported under two names.
    let gif: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    for name in ["Team Photo.gif", "logo.gif"] {
        let p = d.join(name);
        std::fs::write(&p, gif).unwrap();
        let m = posta(d, &["media", "add", p.to_str().unwrap()]);
        assert_eq!(m["name"], name);
    }
    let found = posta(d, &["media", "list", "--search", "TEAM"]);
    let found = found.as_array().unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["name"], "Team Photo.gif");
    assert_eq!(posta(d, &["media", "list"]).as_array().unwrap().len(), 2);
}
