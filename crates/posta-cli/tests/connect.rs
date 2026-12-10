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

/// A running `posta channels connect` whose stderr is read to the end on a
/// thread. The pipe must stay open: the CLI writes more after the address
/// (the paste prompt), and a write to a closed pipe makes it exit with an
/// error before printing anything on stdout.
struct Connect {
    child: Child,
    stderr: std::thread::JoinHandle<String>,
    address: std::sync::mpsc::Receiver<String>,
}

fn connect(dir: &Path, base: &str, args: &[&str]) -> Connect {
    let mut child = spawn(dir, base, args);
    let pipe = child.stderr.take().unwrap();
    let (tx, address) = std::sync::mpsc::channel();
    let stderr = std::thread::spawn(move || {
        let mut all = String::new();
        for line in BufReader::new(pipe).lines() {
            let Ok(line) = line else { break };
            if line.starts_with("http") {
                let _ = tx.send(line.clone());
            }
            all.push_str(&line);
            all.push('\n');
        }
        all
    });
    Connect {
        child,
        stderr,
        address,
    }
}

impl Connect {
    /// Waits for the sign-in address on stderr; returns its query.
    async fn auth_query(&mut self) -> HashMap<String, String> {
        let rx = std::mem::replace(&mut self.address, std::sync::mpsc::channel().1);
        let line = tokio::task::spawn_blocking(move || {
            rx.recv_timeout(std::time::Duration::from_secs(30))
        })
        .await
        .unwrap();
        let line = match line {
            Ok(l) => l,
            Err(_) => {
                let _ = self.child.kill();
                let (out, err) = self.output_blocking();
                panic!("no address printed\nstdout: {out}\nstderr: {err}");
            }
        };
        let q = line.split_once('?').unwrap().1.to_string();
        form_urlencoded::parse(q.as_bytes()).into_owned().collect()
    }

    fn paste(&mut self, text: &str) {
        self.child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn output_blocking(&mut self) -> (String, String) {
        let mut out = String::new();
        if let Some(mut s) = self.child.stdout.take() {
            let _ = std::io::Read::read_to_string(&mut s, &mut out);
        }
        let _ = self.child.wait();
        let stderr = std::mem::replace(&mut self.stderr, std::thread::spawn(String::new));
        (out, stderr.join().unwrap_or_default())
    }

    /// Waits for the exit: (success, stdout, stderr).
    async fn wait(mut self) -> (bool, String, String) {
        tokio::task::spawn_blocking(move || {
            let (out, err) = self.output_blocking();
            let ok = self.child.wait().unwrap().success();
            (ok, out, err)
        })
        .await
        .unwrap()
    }

    async fn finish(self) -> Value {
        let (ok, out, err) = self.wait().await;
        assert!(ok, "the connect failed\nstdout: {out}\nstderr: {err}");
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}\nstdout: {out}\nstderr: {err}"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_through_the_loopback_redirect() {
    let s = platform().await;
    let dir = tempfile::tempdir().unwrap();
    let mut child = connect(
        dir.path(),
        &s.uri(),
        &["--field", "client_id=cid", "--account", "a2"],
    );
    let q = child.auth_query().await;
    assert_eq!(q["client_id"], "cid");
    assert_eq!(q["code_challenge_method"], "S256");
    // The browser comes back to the loopback address.
    let url = format!("{}?code=c1&state={}", q["redirect_uri"], q["state"]);
    let status = reqwest::get(&url).await.unwrap().status();
    assert_eq!(status, 200);
    let chans = child.finish().await;
    assert_eq!(chans[0]["name"], "Page Two");
    assert_eq!(chans[0]["provider"], "mock-oauth");
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_by_pasting_and_reusing_saved_app_credentials() {
    let s = platform().await;
    let dir = tempfile::tempdir().unwrap();
    let mut child = connect(
        dir.path(),
        &s.uri(),
        &["--field", "client_id=cid", "--paste", "--account", "a1"],
    );
    let q = child.auth_query().await;
    child.paste(&format!(
        "{}?code=c1&state={}\n",
        q["redirect_uri"], q["state"]
    ));
    assert_eq!(child.finish().await[0]["name"], "Page One");

    // Several accounts and none picked: a clear error listing them; the app
    // credentials were saved, so no --field is needed.
    let mut child = connect(dir.path(), &s.uri(), &["--paste"]);
    let q = child.auth_query().await;
    assert_eq!(q["client_id"], "cid");
    child.paste(&format!(
        "{}?code=c2&state={}\n",
        q["redirect_uri"], q["state"]
    ));
    let (ok, out, stderr) = child.wait().await;
    assert!(!ok, "stdout: {out}\nstderr: {stderr}");
    let v: Value = serde_json::from_str(&out)
        .unwrap_or_else(|e| panic!("{e}\nstdout: {out}\nstderr: {stderr}"));
    let err = v["error"].as_str().unwrap();
    assert!(
        err.contains("--account") && err.contains("a2  Page Two"),
        "{err}"
    );
}

#[test]
fn a_closed_stderr_does_not_stop_the_sign_in() {
    // Nobody reads stderr any more (the reader stopped after the address):
    // the CLI used to panic on the next prompt and exit 101 with nothing on
    // stdout (Linux CI). It now carries on and reports on stdout.
    let dir = tempfile::tempdir().unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut child = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args([
            "--json",
            "channels",
            "connect",
            "mock-oauth",
            "--no-browser",
            "--paste",
            "--field",
            "client_id=cid",
        ])
        .env("POSTA_DATA_DIR", dir.path())
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .env("POSTA_MOCK_OAUTH_URL", "http://127.0.0.1:9")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(writer)
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"http://127.0.0.1:1/cb?code=c&state=wrong\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)));
    assert!(v["error"].as_str().unwrap().contains("state"), "{v}");
}

/// `--option`: the steps are printed before the browser opens; a choice
/// the platform did not grant still connects, and says what is off.
#[tokio::test(flavor = "multi_thread")]
async fn an_option_prints_its_steps_and_a_declined_one_still_connects() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "at", "refresh_token": "rt", "expires_in": 3600,
            "scope": "posts.write offline"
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
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": [{"id": "a1", "name": "Page One"}]})),
        )
        .mount(&s)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let mut child = connect(
        dir.path(),
        &s.uri(),
        &["--field", "client_id=cid", "--option", "analytics"],
    );
    let q = child.auth_query().await;
    assert_eq!(q["scope"], "posts.write offline stats.read");
    let url = format!("{}?code=c1&state={}", q["redirect_uri"], q["state"]);
    reqwest::get(&url).await.unwrap();
    let (ok, out, err) = child.wait().await;
    assert!(ok, "stdout: {out}\nstderr: {err}");
    assert!(
        err.contains("--option analytics (Also read statistics (Analytics)) needs stats.read in your Mock app. Do this first:"),
        "{err}"
    );
    assert!(err.contains("  2. Find stats.read and add it."), "{err}");
    assert!(
        err.contains(
            "Connected without “Also read statistics (Analytics)”: stats.read was not granted"
        ),
        "{err}"
    );
    let chans: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(chans[0]["name"], "Page One");

    // The platform comes back refusing the permission: the CLI says to run
    // again without the option.
    let mut child = connect(dir.path(), &s.uri(), &["--option", "analytics"]);
    let q = child.auth_query().await;
    let url = format!(
        "{}?error=invalid_scope&error_description=Invalid+Scopes%3A+stats.read&state={}",
        q["redirect_uri"], q["state"]
    );
    reqwest::get(&url).await.unwrap();
    let (ok, out, err) = child.wait().await;
    assert!(!ok);
    let v: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("your Mock app doesn't have stats.read yet"),
        "{v}"
    );
    assert!(err.contains("without --option analytics"), "{err}");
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
