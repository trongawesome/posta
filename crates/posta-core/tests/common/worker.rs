//! The real relay Worker (`relay/worker.js`) under Node, served by
//! `relay/test/serve.mjs` with fake Durable Object storage and a fake R2
//! bucket, for end-to-end tests. Tests skip themselves, with a note, when
//! Node 18 or later is not installed.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use posta_core::*;
use serde_json::json;

pub struct Worker {
    child: Child,
    pub url: String,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn node_ok() -> bool {
    let Ok(out) = Command::new("node").arg("--version").output() else {
        return false;
    };
    let v = String::from_utf8_lossy(&out.stdout);
    v.trim()
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok())
        .is_some_and(|m| m >= 18)
}

pub fn start(auth: &str, data: &str) -> Worker {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("relay/test/serve.mjs");
    let mut child = Command::new("node")
        .arg(script)
        .env("POSTA_RELAY_AUTH_KEY", auth)
        .env("POSTA_RELAY_DATA_KEY", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("node");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .expect("the Worker's port");
    Worker {
        child,
        url: format!("http://127.0.0.1:{port}"),
    }
}

/// A test control of `serve.mjs` (`/__time`, `/__run`).
pub async fn control(w: &Worker, path: &str, body: serde_json::Value) {
    let r = reqwest::Client::new()
        .post(format!("{}{path}", w.url))
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{path}: {}", r.status());
}

/// Sets the Worker's clock.
pub async fn worker_time(w: &Worker, t: chrono::DateTime<chrono::Utc>) {
    control(w, "/__time", json!({ "ms": t.timestamp_millis() })).await;
}

/// The keys in the Worker's bucket.
pub async fn bucket_keys(w: &Worker) -> Vec<String> {
    reqwest::get(format!("{}/__bucket", w.url))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// The bucket the Worker has bound, reached the way the desktop reaches R2
/// (its S3 interface): both write the same objects.
pub struct WorkerBucket {
    pub url: String,
}

#[async_trait::async_trait]
impl media_host::MediaHost for WorkerBucket {
    async fn upload(
        &self,
        key: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> std::result::Result<String, providers::ProviderError> {
        let r = reqwest::Client::new()
            .put(format!("{}/__bucket/{key}", self.url))
            .header("content-type", content_type)
            .body(bytes)
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success());
        Ok(format!("https://r2.test/{key}"))
    }
    async fn delete(&self, key: &str) -> std::result::Result<(), providers::ProviderError> {
        reqwest::Client::new()
            .delete(format!("{}/__bucket/{key}", self.url))
            .send()
            .await
            .unwrap();
        Ok(())
    }
}

/// The R2 bucket the relay binds, as Settings saves it.
pub fn r2_bucket() -> BucketConfig {
    BucketConfig {
        endpoint: "https://acc.r2.cloudflarestorage.com".into(),
        region: "auto".into(),
        bucket: "posta-media".into(),
        access_key_id: "key".into(),
        secret_access_key: "secret".into(),
        public_base_url: None,
        ..Default::default()
    }
}
