//! `posta feeds`, `posta webhooks` and `posta media add-url`, against local
//! wiremock servers.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn run_with(dir: &Path, args: &[&str], stdin: Option<&str>) -> (bool, Value, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_posta"))
        .args(["--json"])
        .args(args)
        .env("POSTA_DATA_DIR", dir)
        .env("POSTA_ENABLE_MOCK", "1")
        .env("POSTA_SECRETS", "file")
        .env_remove("POSTA_WEBHOOK_SECRET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(s) = stdin {
        child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (
        out.status.success(),
        v,
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

fn posta(dir: &Path, args: &[&str]) -> Value {
    let (ok, v, err) = run_with(dir, args, None);
    assert!(ok, "posta {args:?} failed: {err}");
    v
}

fn rss(ids: &[&str]) -> String {
    let items: String = ids
        .iter()
        .map(|i| format!("<item><title>Post {i}</title><link>https://b.example/{i}</link><guid>{i}</guid></item>"))
        .collect();
    format!("<rss><channel><title>B</title>{items}</channel></rss>")
}

#[tokio::test]
async fn feeds_from_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(rss(&["1"]), "application/rss+xml"))
        .mount(&server)
        .await;
    let ch = posta(d, &["channels", "add", "mock", "--field", "name=Tester"]);
    let ch = ch["id"].as_str().unwrap().to_string();
    let url = format!("{}/feed", server.uri());
    let f = posta(
        d,
        &[
            "feeds",
            "add",
            &url,
            "--channel",
            &ch,
            "--template",
            "New: {title} {link}",
        ],
    );
    let id = f["id"].as_str().unwrap().to_string();
    assert_eq!(f["mode"], "draft");
    assert_eq!(f["title"], "B");

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(rss(&["2", "1"]), "application/rss+xml"),
        )
        .mount(&server)
        .await;
    let c = posta(d, &["feeds", "check", &id]);
    assert_eq!(c["newItems"], 1);
    assert_eq!(c["posts"][0]["content"], "New: Post 2 https://b.example/2");
    assert_eq!(c["posts"][0]["status"], "draft");
    let c = posta(d, &["feeds", "check", &id]);
    assert_eq!(c["newItems"], 0);

    let f = posta(d, &["feeds", "pause", &id]);
    assert_eq!(f["enabled"], false);
    let (ok, v, _) = run_with(d, &["feeds", "check", &id], None);
    assert!(!ok);
    assert!(v["error"].as_str().unwrap().contains("turned off"), "{v}");
    assert_eq!(posta(d, &["feeds", "list"]).as_array().unwrap().len(), 1);
    posta(d, &["feeds", "remove", &id]);
    assert_eq!(posta(d, &["feeds", "list"]), serde_json::json!([]));

    let (ok, v, _) = run_with(
        d,
        &["feeds", "add", "file:///etc/passwd", "--channel", &ch],
        None,
    );
    assert!(!ok);
    assert!(v["error"].as_str().unwrap().contains("http"), "{v}");
}

#[tokio::test]
async fn webhooks_from_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let url = format!("{}/hook", server.uri());
    let secret = "cli-secret-0123456789";
    let (ok, h, out) = run_with(
        d,
        &[
            "webhooks",
            "add",
            &url,
            "--event",
            "published",
            "--secret-from-stdin",
        ],
        Some(&format!("{secret}\n")),
    );
    assert!(ok, "{out}");
    assert!(!out.contains(secret), "the secret is never printed");
    assert_eq!(h["hasSecret"], true);
    assert_eq!(h["events"], serde_json::json!(["post.published"]));
    let id = h["id"].as_str().unwrap().to_string();

    let t = posta(d, &["webhooks", "test", &id]);
    assert_eq!(t["outcome"], "delivered");
    let req = &server.received_requests().await.unwrap()[0];
    assert!(req.headers.contains_key("x-posta-signature"));
    let log = posta(d, &["webhooks", "log", &id]);
    assert_eq!(log.as_array().unwrap().len(), 1);
    let (_, _, listed) = run_with(d, &["webhooks", "list"], None);
    assert!(!listed.contains(secret));
    posta(d, &["webhooks", "remove", &id]);
    assert_eq!(posta(d, &["webhooks", "list"]), serde_json::json!([]));
}

#[tokio::test]
async fn media_from_a_url_on_the_command_line() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let pic = d.join("p.png");
    image_png(&pic);
    let server = MockServer::start().await;
    Mock::given(path("/p.png"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(std::fs::read(&pic).unwrap(), "image/png"),
        )
        .mount(&server)
        .await;
    let url = format!("{}/p.png", server.uri());
    let (ok, v, _) = run_with(d, &["media", "add-url", &url], None);
    assert!(!ok);
    assert!(
        v["error"].as_str().unwrap().contains("private network"),
        "{v}"
    );
    let m = posta(d, &["media", "add-url", &url, "--allow-local"]);
    assert_eq!(m["mime"], "image/png");
}

/// A 1x1 PNG, written by hand (the CLI has no image dependency).
fn image_png(p: &Path) {
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    std::fs::write(p, PNG).unwrap();
}
