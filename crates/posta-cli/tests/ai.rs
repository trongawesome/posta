//! `posta ai`: settings, test, write, generate and split against fake AI
//! services. The key never appears in the output.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-ant-api03-CLIKEYNEVERPRINTED42";

fn run(dir: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_posta"));
    cmd.args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_SECRETS", "file")
        .env("POSTA_ENABLE_MOCK", "1")
        .env_remove("POSTA_AI_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(s) = stdin {
        child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
    } else {
        drop(child.stdin.take());
    }
    child.wait_with_output().unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn ok(out: Output) -> Value {
    let t = text(&out);
    assert!(out.status.success(), "failed: {t}");
    assert!(!t.contains("CLIKEY"), "the key was printed: {t}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn claude(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}], "stop_reason": "end_turn"})
}

#[tokio::test]
async fn ai_commands() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude("Shorter text.")))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let base = server.uri();

    let s = ok(run(d, &["ai", "show"], None));
    assert_eq!(s["ready"], false);
    assert_eq!(s["model"], "claude-sonnet-5-5");

    let s = ok(run(
        d,
        &["ai", "set", "--base-url", &base, "--key-from-stdin"],
        Some(&format!("{KEY}\n")),
    ));
    assert_eq!(
        (s["ready"].clone(), s["hasKey"].clone()),
        (json!(true), json!(true))
    );

    let r = ok(run(d, &["ai", "test"], None));
    assert!(r["message"].as_str().unwrap().contains("Claude Sonnet 5.5"));

    let ch = ok(run(
        d,
        &["channels", "add", "mock", "--field", "name=Shop"],
        None,
    ));
    let id = ch["id"].as_str().unwrap();
    let w = ok(run(
        d,
        &["ai", "write", "shorten", "--channel", id],
        Some("A long text that goes on."),
    ));
    assert_eq!(w["text"], "Shorter text.");
    let body: Value = serde_json::from_slice(
        &server
            .received_requests()
            .await
            .unwrap()
            .last()
            .unwrap()
            .body,
    )
    .unwrap();
    assert!(
        body["system"]
            .as_str()
            .unwrap()
            .contains("at most 500 characters")
    );

    let g = ok(run(
        d,
        &["ai", "generate", "our open day", "--channel", id],
        None,
    ));
    assert_eq!(g[0]["platform"], "Mock (testing)");
    assert_eq!(g[0]["text"], "Shorter text.");

    // Split: the fake's answer isn't a split, so Posta splits by itself.
    let long = "One sentence here. ".repeat(20);
    let t = ok(run(d, &["ai", "split", "--max", "100"], Some(&long)));
    let posts = t["posts"].as_array().unwrap();
    assert!(posts.len() >= 4);
    assert!(
        posts
            .iter()
            .all(|p| p.as_str().unwrap().chars().count() <= 100)
    );
    assert_eq!(t["adjusted"], true);

    // A wrong key: a plain sentence, no key.
    let bad = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "type": "error", "error": {"type": "authentication_error", "message": format!("invalid x-api-key {KEY}")}
        })))
        .mount(&bad)
        .await;
    // A saved key goes only to the address it was saved for: a new address
    // needs the key again.
    ok(run(
        d,
        &["ai", "set", "--base-url", &bad.uri(), "--key-from-stdin"],
        Some(KEY),
    ));
    let out = run(d, &["ai", "test"], None);
    assert!(!out.status.success());
    let t = text(&out);
    assert!(t.contains("didn’t accept the API key"), "{t}");
    assert!(!t.contains("CLIKEY"), "{t}");

    ok(run(d, &["ai", "clear"], None));
    let s = ok(run(d, &["ai", "show"], None));
    assert_eq!(s["hasKey"], false);
    let secrets = std::fs::read_to_string(d.join("secrets.json")).unwrap_or_default();
    assert!(!secrets.contains("CLIKEY"));
}
