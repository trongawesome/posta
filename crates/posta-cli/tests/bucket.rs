//! `posta bucket`: show, set, test and clear the storage bucket, against a
//! local stand-in for S3. The secret key never appears in the output.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const SECRET: &str = "very-secret-key-123";

fn run(dir: &Path, args: &[&str], env: &[(&str, &str)], stdin: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_posta"));
    cmd.args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_SECRETS", "file")
        .env_remove("POSTA_BUCKET_SECRET_ACCESS_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(s) = stdin {
        child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
    } else {
        drop(child.stdin.take());
    }
    child.wait_with_output().unwrap()
}

fn ok(out: Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "failed: {text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!text.contains(SECRET), "the secret was printed: {text}");
    serde_json::from_str(&text).unwrap()
}

async fn fake_bucket() -> MockServer {
    let server = MockServer::start().await;
    let store: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
    let st = store.clone();
    Mock::given(method("PUT"))
        .and(path_regex("^/media/.+"))
        .respond_with(move |r: &Request| {
            st.lock()
                .unwrap()
                .insert(r.url.path().to_string(), r.body.clone());
            ResponseTemplate::new(200)
        })
        .mount(&server)
        .await;
    let st = store.clone();
    Mock::given(method("GET"))
        .and(path_regex("^/media/.+"))
        .respond_with(
            move |r: &Request| match st.lock().unwrap().get(r.url.path()) {
                Some(b) => ResponseTemplate::new(200)
                    .insert_header("content-type", "text/plain")
                    .set_body_bytes(b.clone()),
                None => ResponseTemplate::new(404),
            },
        )
        .mount(&server)
        .await;
    let st = store.clone();
    Mock::given(method("DELETE"))
        .and(path_regex("^/media/.+"))
        .respond_with(move |r: &Request| {
            st.lock().unwrap().remove(r.url.path());
            ResponseTemplate::new(204)
        })
        .mount(&server)
        .await;
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn bucket_show_set_test_clear() {
    let dir = tempfile::tempdir().unwrap();
    let d: PathBuf = dir.path().to_path_buf();
    let server = fake_bucket().await;
    let endpoint = server.uri();

    let blocking = move || {
        let d = d.as_path();
        assert_eq!(
            ok(run(d, &["bucket", "show"], &[], None))["bucket"],
            Value::Null
        );
        let e = run(d, &["bucket", "test"], &[], None);
        assert!(!e.status.success());
        assert!(
            String::from_utf8_lossy(&e.stdout)
                .to_lowercase()
                .contains("no storage bucket")
        );

        let set_args = [
            "bucket",
            "set",
            "--endpoint",
            endpoint.as_str(),
            "--region",
            "auto",
            "--bucket",
            "media",
            "--access-key-id",
            "AK",
        ];
        // The secret from stdin.
        let mut with_stdin = set_args.to_vec();
        with_stdin.push("--secret-from-stdin");
        let saved = ok(run(d, &with_stdin, &[], Some(&format!("{SECRET}\n"))));
        assert_eq!(saved["bucket"]["bucket"], "media");
        assert_eq!(saved["bucket"]["secretAccessKey"], "saved, not shown");
        let stored = std::fs::read_to_string(d.join("secrets.json")).unwrap();
        assert!(stored.contains(SECRET), "kept in the secret store");

        // Changing a setting without a secret keeps the saved one.
        let mut public = set_args.to_vec();
        let base = format!("{endpoint}/media");
        public.extend(["--public-base-url", base.as_str()]);
        ok(run(d, &public, &[], None));
        let stored = std::fs::read_to_string(d.join("secrets.json")).unwrap();
        assert!(stored.contains(SECRET));

        // Or from the environment.
        ok(run(
            d,
            &set_args,
            &[("POSTA_BUCKET_SECRET_ACCESS_KEY", "other-secret")],
            None,
        ));
        let shown = ok(run(d, &["bucket", "show"], &[], None));
        assert_eq!(shown["bucket"]["accessKeyId"], "AK");
        assert!(!shown.to_string().contains("other-secret"));

        let tested = ok(run(d, &["bucket", "test"], &[], None));
        assert_eq!(tested["ok"], true);
        // Only the host, never the (signed) link.
        let host = endpoint
            .trim_start_matches("http://")
            .trim_start_matches("https://");
        assert_eq!(tested["host"].as_str().unwrap(), host.trim_end_matches('/'));
        assert!(!tested.to_string().contains("X-Amz"), "{tested}");
        assert!(tested.get("url").is_none());

        // Human output never shows the secret either.
        let out = Command::new(env!("CARGO_BIN_EXE_posta"))
            .args(["bucket", "show"])
            .env("POSTA_DATA_DIR", d)
            .env("POSTA_SECRETS", "file")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("saved, not shown") && !text.contains("other-secret"));

        assert_eq!(ok(run(d, &["bucket", "clear"], &[], None))["cleared"], true);
        assert_eq!(
            ok(run(d, &["bucket", "show"], &[], None))["bucket"],
            Value::Null
        );
        let stored = std::fs::read_to_string(d.join("secrets.json")).unwrap();
        assert!(!stored.contains("other-secret"), "the secret is gone");
    };
    tokio::task::spawn_blocking(blocking).await.unwrap();
}
