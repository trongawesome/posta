//! `posta channels rename|slots|group|next-slot` and `posta groups`.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn run(dir: &Path, args: &[&str]) -> (bool, Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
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
fn rename_slots_groups_and_next_slot() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=Tester"]);
    let id = ch["id"].as_str().unwrap().to_string();

    let r = posta(d, &["channels", "rename", &id, "Client feed"]);
    assert_eq!(r["name"], "Client feed");
    assert_eq!(r["platformName"], "Tester");
    let r = posta(d, &["channels", "rename", &id, "--reset"]);
    assert_eq!(r["name"], "Tester");
    let (ok, v, _) = run(d, &["channels", "rename", &id]);
    assert!(!ok);
    assert!(v["error"].as_str().unwrap().contains("--reset"), "{v}");

    let s = posta(d, &["channels", "slots", &id]);
    assert_eq!(
        s["timeSlots"],
        serde_json::json!(["02:00", "06:40", "11:40"])
    );
    let s = posta(d, &["channels", "slots", &id, "17:00", "9:30"]);
    assert_eq!(s["timeSlots"], serde_json::json!(["09:30", "17:00"]));
    let (ok, v, _) = run(d, &["channels", "slots", &id, "25:00"]);
    assert!(!ok);
    assert!(v["error"].as_str().unwrap().contains("25:00"), "{v}");
    let s = posta(d, &["channels", "slots", &id, "--clear"]);
    assert_eq!(s["timeSlots"], serde_json::json!([]));
    let s = posta(d, &["channels", "slots", &id, "--reset"]);
    assert_eq!(s["timeSlots"].as_array().unwrap().len(), 3);

    let next = posta(d, &["channels", "next-slot", "--channel", &id]);
    let at = chrono::DateTime::parse_from_rfc3339(next["at"].as_str().unwrap()).unwrap();
    assert!(at > chrono::Utc::now());

    let c = posta(d, &["channels", "group", &id, "Acme"]);
    let gid = c["customerId"].as_str().unwrap().to_string();
    let gs = posta(d, &["groups", "list"]);
    assert_eq!(gs[0]["name"], "Acme");
    assert_eq!(gs[0]["channelCount"], 1);
    let g = posta(d, &["groups", "rename", &gid, "Acme Co"]);
    assert_eq!(g["name"], "Acme Co");
    let c = posta(d, &["channels", "group", &id, "--none"]);
    assert_eq!(c["customerId"], Value::Null);
    posta(d, &["groups", "delete", &gid]);
    assert_eq!(posta(d, &["groups", "list"]), serde_json::json!([]));
}
