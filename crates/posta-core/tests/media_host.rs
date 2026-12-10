//! The S3-compatible media host against a local fake S3, the bucket
//! settings API, and media hosting during a real publish.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDateTime, Utc};
use common::platform::*;
use common::t0;
use posta_core::media_host::{SigV4, SignRequest};
use posta_core::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

type Store = Arc<Mutex<HashMap<String, (Vec<u8>, String)>>>;

fn signer() -> SigV4 {
    SigV4 {
        access_key: "AK".into(),
        secret_key: "SK".into(),
        region: "auto".into(),
        service: "s3".into(),
    }
}

fn h(req: &Request, k: &str) -> String {
    req.headers
        .get(k)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn parse_amz(s: &str) -> DateTime<Utc> {
    NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%SZ")
        .unwrap()
        .and_utc()
}

/// A fake S3 that checks every signature with the same signer.
async fn fake_s3() -> (MockServer, Store) {
    let server = MockServer::start().await;
    let store: Store = Arc::default();
    let host = server.address().to_string();

    let (st, hst) = (store.clone(), host.clone());
    Mock::given(method("PUT"))
        .and(path_regex("^/media/.+"))
        .respond_with(move |req: &Request| {
            let hash = hex::encode(Sha256::digest(&req.body));
            if h(req, "x-amz-content-sha256") != hash {
                return ResponseTemplate::new(400).set_body_string("<Code>BadDigest</Code>");
            }
            let mut headers = vec![
                ("host".to_string(), hst.clone()),
                ("x-amz-content-sha256".to_string(), hash.clone()),
                ("x-amz-date".to_string(), h(req, "x-amz-date")),
            ];
            let ct = h(req, "content-type");
            headers.push(("content-type".into(), ct.clone()));
            let expected = signer().authorization(
                &SignRequest {
                    method: "PUT",
                    path: req.url.path(),
                    query: vec![],
                    headers,
                    payload_hash: &hash,
                },
                parse_amz(&h(req, "x-amz-date")),
            );
            if h(req, "authorization") != expected {
                return ResponseTemplate::new(403)
                    .set_body_string("<Error><Code>SignatureDoesNotMatch</Code></Error>");
            }
            st.lock()
                .unwrap()
                .insert(req.url.path().to_string(), (req.body.clone(), ct));
            ResponseTemplate::new(200)
        })
        .mount(&server)
        .await;

    let (st, hst) = (store.clone(), host.clone());
    Mock::given(method("GET"))
        .and(path_regex("^/media/.+"))
        .respond_with(move |req: &Request| {
            let q: HashMap<String, String> = req.url.query_pairs().into_owned().collect();
            let expected = signer().presign_query(
                "GET",
                req.url.path(),
                &hst,
                parse_amz(&q["X-Amz-Date"]),
                q["X-Amz-Expires"].parse().unwrap(),
            );
            if req.url.query() != Some(expected.as_str()) {
                return ResponseTemplate::new(403)
                    .set_body_string("<Error><Code>SignatureDoesNotMatch</Code></Error>");
            }
            match st.lock().unwrap().get(req.url.path()) {
                Some((body, ct)) => ResponseTemplate::new(200)
                    .insert_header("content-type", ct.as_str())
                    .set_body_bytes(body.clone()),
                None => ResponseTemplate::new(404),
            }
        })
        .mount(&server)
        .await;

    let st = store.clone();
    Mock::given(method("DELETE"))
        .and(path_regex("^/media/.+"))
        .respond_with(move |req: &Request| {
            st.lock().unwrap().remove(req.url.path());
            ResponseTemplate::new(204)
        })
        .mount(&server)
        .await;
    (server, store)
}

fn cfg(server: &MockServer) -> BucketConfig {
    BucketConfig {
        endpoint: server.uri(),
        region: "auto".into(),
        bucket: "media".into(),
        access_key_id: "AK".into(),
        secret_access_key: "SK".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn upload_presign_fetch_delete() {
    let (server, store) = fake_s3().await;
    let host = S3Host::new(cfg(&server), Arc::new(MockClock::new(t0()))).unwrap();
    let url = host
        .upload("posta/p1/a b.jpg", b"jpeg bytes".to_vec(), "image/jpeg")
        .await
        .unwrap();
    assert!(
        url.starts_with(&format!(
            "{}/media/posta/p1/a%20b.jpg?X-Amz-Algorithm=",
            server.uri()
        )),
        "{url}"
    );
    assert!(url.contains("X-Amz-Expires=900"));
    // The URL a platform gets serves the bytes with the right type, directly.
    let r = reqwest::get(&url).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/jpeg");
    assert_eq!(r.bytes().await.unwrap().as_ref(), b"jpeg bytes");

    host.delete("posta/p1/a b.jpg").await.unwrap();
    assert!(store.lock().unwrap().is_empty());
    // Deleting again is fine.
    host.delete("posta/p1/a b.jpg").await.unwrap();
}

#[tokio::test]
async fn wrong_secret_is_reported() {
    let (server, _) = fake_s3().await;
    let mut c = cfg(&server);
    c.secret_access_key = "wrong".into();
    let host = S3Host::new(c, Arc::new(MockClock::new(t0()))).unwrap();
    let err = host
        .upload("posta/x.txt", b"x".to_vec(), "text/plain")
        .await
        .unwrap_err();
    assert_eq!(
        err,
        ProviderError::Retryable("the storage bucket rejected the secret access key".into())
    );
}

#[tokio::test]
async fn bucket_settings_save_test_and_clear() {
    let (server, store) = fake_s3().await;
    let e = common::env();
    assert_eq!(e.posta.media_bucket().await.unwrap(), None);
    let err = e.posta.test_media_bucket(None).await.unwrap_err();
    assert_eq!(err.code(), "media_host_required");

    // Checks before saving.
    let mut bad = cfg(&server);
    bad.bucket = String::new();
    assert_eq!(
        e.posta.set_media_bucket(bad).await.unwrap_err().to_string(),
        "Enter the bucket name"
    );

    // Only the host comes back: the presigned link is a credential.
    let host = e.posta.test_media_bucket(Some(cfg(&server))).await.unwrap();
    assert_eq!(host, server.uri().trim_start_matches("http://"));
    assert!(store.lock().unwrap().is_empty(), "test file deleted");

    let seq = e.posta.change_seq();
    let saved = e.posta.set_media_bucket(cfg(&server)).await.unwrap();
    assert!(e.posta.change_seq() > seq);
    assert_eq!(saved.secret_access_key, "", "secret never returned");
    assert_eq!(saved.bucket, "media");
    let secrets: serde_json::Value =
        serde_json::from_slice(&std::fs::read(e.dir.path().join("secrets.json")).unwrap()).unwrap();
    assert_eq!(secrets["media-bucket"]["secretAccessKey"], json!("SK"));

    // Saving again without the secret keeps it.
    let mut again = cfg(&server);
    again.secret_access_key = String::new();
    again.public_base_url = Some("http://127.0.0.1:9".into());
    e.posta.set_media_bucket(again).await.unwrap();
    let got = e.posta.media_bucket().await.unwrap().unwrap();
    assert_eq!(got.public_base_url.as_deref(), Some("http://127.0.0.1:9"));
    let secrets: serde_json::Value =
        serde_json::from_slice(&std::fs::read(e.dir.path().join("secrets.json")).unwrap()).unwrap();
    assert_eq!(secrets["media-bucket"]["secretAccessKey"], json!("SK"));

    // With a public URL that does not serve the file, the test says so,
    // naming the host only.
    let err = e.posta.test_media_bucket(None).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("could not be fetched from 127.0.0.1:9"),
        "{err}"
    );
    assert!(!err.to_string().contains("posta/check"), "{err}");

    e.posta.clear_media_bucket().await.unwrap();
    assert_eq!(e.posta.media_bucket().await.unwrap(), None);
}

#[tokio::test]
async fn publish_uses_the_saved_bucket_and_cleans_up() {
    let (server, store) = fake_s3().await;
    let e = OEnv::new().await;
    e.posta.set_media_host(None);
    e.posta.set_media_bucket(cfg(&server)).await.unwrap();
    let ch = e.connect().await;
    let m = e.posta.import_media(png(e.dir.path())).await.unwrap();
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "pic".into(),
            media: vec![m.id],
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"visibility": "public"})),
                },
            )]
            .into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    let urls = e.platform.posts()[0].body["media_urls"].clone();
    let url = urls[0].as_str().unwrap();
    assert!(
        url.starts_with(&format!("{}/media/posta/{}/", server.uri(), p.id)),
        "{url}"
    );
    assert!(store.lock().unwrap().is_empty(), "deleted after publishing");
}

/// A bucket saved or cleared by another process (the CLI) applies to a
/// running app without a restart, and moves its change counter.
#[tokio::test]
async fn bucket_saved_by_another_process_is_used_at_once() {
    let (server, _) = fake_s3().await;
    let app = common::env();
    // The "CLI": a second Posta on the same data folder and secret file.
    let cli = common::open_at(
        app.dir.path(),
        app.clock.clone(),
        app.mock.clone(),
        SchedulerConfig::default(),
    );
    // The app looks first and remembers that there is no bucket.
    let err = app.posta.test_media_bucket(None).await.unwrap_err();
    assert_eq!(err.code(), "media_host_required");

    let seq = app.posta.change_seq();
    cli.set_media_bucket(cfg(&server)).await.unwrap();
    assert!(app.posta.change_seq() > seq, "the app sees a change");
    let host = app.posta.test_media_bucket(None).await.unwrap();
    assert_eq!(host, server.uri().trim_start_matches("http://"));

    let seq = app.posta.change_seq();
    cli.clear_media_bucket().await.unwrap();
    assert!(app.posta.change_seq() > seq);
    let err = app.posta.test_media_bucket(None).await.unwrap_err();
    assert_eq!(err.code(), "media_host_required");
}
