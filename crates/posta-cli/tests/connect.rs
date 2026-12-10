//! `posta channels connect`: browser sign-in against a local fake platform
//! (the `mock-oauth` provider). The test plays the browser.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn platform() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "at", "refresh_token": "rt", "expires_in": 3600
        })))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "u1", "name": "U"})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/accounts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": "a1", "name": "Page One"}, {"id": "a2", "name": "Page Two"}
        ]})))
        .mount(&s)
        .await;
    s
}

fn spawn(dir: &Path, base: &str, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_posta"))
        .args([
            "--json",
            "channels",
            "connect",
            "mock-oauth",
            "--no-browser",
        ])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .env("POSTA_MOCK_OAUTH_URL", base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Reads stderr until the sign-in address appears; returns its query.
async fn auth_query(child: &mut Child) -> HashMap<String, String> {
    let stderr = child.stderr.take().unwrap();
    tokio::task::spawn_blocking(move || {
        for line in BufReader::new(stderr).lines() {
            let line = line.unwrap();
            if line.starts_with("http") {
                let q = line.split_once('?').unwrap().1.to_string();
                return form_urlencoded::parse(q.as_bytes()).into_owned().collect();
            }
        }
        panic!("no address printed");
    })
    .await
    .unwrap()
}

async fn finish(child: Child) -> Value {
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_through_the_loopback_redirect() {
    let s = platform().await;
    let dir = tempfile::tempdir().unwrap();
    let mut child = spawn(
        dir.path(),
        &s.uri(),
        &["--field", "client_id=cid", "--account", "a2"],
    );
    let q = auth_query(&mut child).await;
    assert_eq!(q["client_id"], "cid");
    assert_eq!(q["code_challenge_method"], "S256");
    // The browser comes back to the loopback address.
    let url = format!("{}?code=c1&state={}", q["redirect_uri"], q["state"]);
    let status = reqwest::get(&url).await.unwrap().status();
    assert_eq!(status, 200);
    let chans = finish(child).await;
    assert_eq!(chans[0]["name"], "Page Two");
    assert_eq!(chans[0]["provider"], "mock-oauth");
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_by_pasting_and_reusing_saved_app_credentials() {
    let s = platform().await;
    let dir = tempfile::tempdir().unwrap();
    let mut child = spawn(
        dir.path(),
        &s.uri(),
        &["--field", "client_id=cid", "--paste", "--account", "a1"],
    );
    let q = auth_query(&mut child).await;
    let pasted = format!("{}?code=c1&state={}\n", q["redirect_uri"], q["state"]);
    child
        .stdin
        .take()
        .unwrap()
        .write_all(pasted.as_bytes())
        .unwrap();
    assert_eq!(finish(child).await[0]["name"], "Page One");

    // Several accounts and none picked: a clear error listing them; the app
    // credentials were saved, so no --field is needed.
    let mut child = spawn(dir.path(), &s.uri(), &["--paste"]);
    let q = auth_query(&mut child).await;
    assert_eq!(q["client_id"], "cid");
    let pasted = format!("{}?code=c2&state={}\n", q["redirect_uri"], q["state"]);
    child
        .stdin
        .take()
        .unwrap()
        .write_all(pasted.as_bytes())
        .unwrap();
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let err = v["error"].as_str().unwrap();
    assert!(
        err.contains("--account") && err.contains("a2  Page Two"),
        "{err}"
    );
}

/// `posta channels connect mastodon`: the server is required, and an
/// address on this computer or a private network is refused before
/// anything is sent (the sign-in itself is tested in posta-core,
/// `tests/mastodon_sign_in.rs`).
#[test]
fn mastodon_needs_a_public_server_address() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_posta"))
            .args(["--json", "channels", "connect", "mastodon", "--no-browser"])
            .args(args)
            .env("POSTA_DATA_DIR", dir.path())
            .env("POSTA_SECRETS", "memory")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?}");
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["error"].as_str().unwrap().to_string()
    };
    let err = run(&[]);
    assert!(err.contains("--server"), "{err}");
    for bad in [
        "localhost",
        "127.0.0.1",
        "192.168.1.20",
        "http://mastodon.social",
        "mastodon.social/@me",
        "nas.local",
    ] {
        let err = run(&["--server", bad]);
        assert!(!err.is_empty(), "{bad}");
        assert!(!err.contains("--server <address>"), "{bad}: {err}");
    }
    let err = run(&["--server", "mastodon.social", "--field", "a=b"]);
    assert!(err.contains("without --field"), "{err}");
}
