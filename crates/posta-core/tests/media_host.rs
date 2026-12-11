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

// --------------------------------------------- large files, in parts

/// What the multipart fake saw: `(method, query, body length)` per request,
/// the stored objects, and the parts of open uploads.
#[derive(Default)]
struct Parts {
    log: Vec<(String, String, usize)>,
    objects: HashMap<String, Vec<u8>>,
    open: HashMap<String, HashMap<u32, Vec<u8>>>,
    /// Part number -> answers before it is stored (500s).
    fail: HashMap<u32, u32>,
    next_id: u32,
}

/// A fake S3 with multipart upload (CreateMultipartUpload, UploadPart,
/// CompleteMultipartUpload, AbortMultipartUpload) as the S3 API names
/// them, checking every signature, query included.
async fn fake_s3_parts() -> (MockServer, Arc<Mutex<Parts>>) {
    let server = MockServer::start().await;
    let st: Arc<Mutex<Parts>> = Arc::default();
    let host = server.address().to_string();
    let s = st.clone();
    Mock::given(path_regex("^/media/.+"))
        .respond_with(move |req: &Request| {
            let hash = hex::encode(Sha256::digest(&req.body));
            let query: Vec<(String, String)> = req.url.query_pairs().into_owned().collect();
            let mut headers = vec![
                ("host".to_string(), host.clone()),
                ("x-amz-content-sha256".to_string(), hash.clone()),
                ("x-amz-date".to_string(), h(req, "x-amz-date")),
            ];
            if !h(req, "content-type").is_empty() {
                headers.push(("content-type".into(), h(req, "content-type")));
            }
            let expected = signer().authorization(
                &SignRequest {
                    method: req.method.as_str(),
                    path: req.url.path(),
                    query: query.clone(),
                    headers,
                    payload_hash: &hash,
                },
                parse_amz(&h(req, "x-amz-date")),
            );
            if h(req, "authorization") != expected || h(req, "x-amz-content-sha256") != hash {
                return ResponseTemplate::new(403)
                    .set_body_string("<Error><Code>SignatureDoesNotMatch</Code></Error>");
            }
            let q: HashMap<String, String> = query.into_iter().collect();
            let key = req.url.path().to_string();
            let mut s = s.lock().unwrap();
            s.log.push((
                req.method.to_string(),
                req.url.query().unwrap_or_default().to_string(),
                req.body.len(),
            ));
            match (req.method.as_str(), q.get("uploadId"), q.get("partNumber")) {
                ("POST", None, None) if q.contains_key("uploads") => {
                    s.next_id += 1;
                    let id = format!("up{}", s.next_id);
                    s.open.insert(id.clone(), HashMap::new());
                    ResponseTemplate::new(200).set_body_string(format!(
                        "<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"
                    ))
                }
                ("PUT", Some(id), Some(n)) => {
                    let n: u32 = n.parse().unwrap();
                    if let Some(left) = s.fail.get_mut(&n)
                        && *left > 0
                    {
                        *left -= 1;
                        return ResponseTemplate::new(500)
                            .set_body_string("<Error><Code>InternalError</Code></Error>");
                    }
                    let Some(parts) = s.open.get_mut(id) else {
                        return ResponseTemplate::new(404).set_body_string("<Code>NoSuchUpload</Code>");
                    };
                    parts.insert(n, req.body.clone());
                    ResponseTemplate::new(200).insert_header("etag", format!("\"etag-{n}\"").as_str())
                }
                ("POST", Some(id), None) => {
                    let Some(parts) = s.open.remove(id) else {
                        return ResponseTemplate::new(404).set_body_string("<Code>NoSuchUpload</Code>");
                    };
                    let body = String::from_utf8_lossy(&req.body).to_string();
                    let mut bytes = Vec::new();
                    for (i, piece) in body.split("<Part>").skip(1).enumerate() {
                        let n = i as u32 + 1;
                        assert!(piece.contains(&format!("<PartNumber>{n}</PartNumber>")), "{body}");
                        assert!(piece.contains(&format!("<ETag>\"etag-{n}\"</ETag>")), "{body}");
                        bytes.extend_from_slice(&parts[&n]);
                    }
                    s.objects.insert(key, bytes);
                    ResponseTemplate::new(200).set_body_string("<CompleteMultipartUploadResult/>")
                }
                ("DELETE", Some(id), None) => {
                    s.open.remove(id);
                    ResponseTemplate::new(204)
                }
                ("PUT", None, None) => {
                    s.objects.insert(key, req.body.clone());
                    ResponseTemplate::new(200)
                }
                _ => ResponseTemplate::new(400),
            }
        })
        .mount(&server)
        .await;
    (server, st)
}

fn file_of(dir: &std::path::Path, n: usize) -> (std::path::PathBuf, Vec<u8>) {
    let bytes: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
    let p = dir.join("big.mp4");
    std::fs::write(&p, &bytes).unwrap();
    (p, bytes)
}

#[tokio::test]
async fn a_large_file_goes_to_the_bucket_in_parts_read_one_at_a_time() {
    let (server, st) = fake_s3_parts().await;
    let dir = tempfile::tempdir().unwrap();
    let (path, bytes) = file_of(dir.path(), 2500);
    let host = S3Host::new(cfg(&server), Arc::new(MockClock::new(t0())))
        .unwrap()
        .with_parts(1000, 1000);
    let n = host
        .upload_file("posta/relay/p/0.mp4", &path, "video/mp4")
        .await
        .unwrap();
    assert_eq!(n, 2500);
    {
        let s = st.lock().unwrap();
        assert_eq!(s.objects["/media/posta/relay/p/0.mp4"], bytes);
        let log: Vec<(&str, usize)> = s.log.iter().map(|(m, _, n)| (m.as_str(), *n)).collect();
        // Started, three parts of at most 1000 bytes (one request each, so
        // never the whole file at once), completed.
        assert_eq!(
            log,
            [
                ("POST", 0),
                ("PUT", 1000),
                ("PUT", 1000),
                ("PUT", 500),
                ("POST", log[4].1)
            ]
        );
        assert!(s.log[0].1.contains("uploads"));
        assert!(s.log[1].1.contains("partNumber=1") && s.log[1].1.contains("uploadId=up1"));
        assert!(s.open.is_empty());
    }

    // A file up to the threshold: one PUT, as before.
    let (path, bytes) = file_of(dir.path(), 1000);
    host.upload_file("posta/relay/p/1.mp4", &path, "video/mp4")
        .await
        .unwrap();
    let s = st.lock().unwrap();
    assert_eq!(s.objects["/media/posta/relay/p/1.mp4"], bytes);
    assert_eq!(s.log.last().unwrap().0, "PUT");
    assert_eq!(s.log.last().unwrap().1, "");
}

#[tokio::test]
async fn a_part_that_fails_is_sent_again_and_an_upload_that_cannot_finish_is_aborted() {
    let (server, st) = fake_s3_parts().await;
    let dir = tempfile::tempdir().unwrap();
    let (path, bytes) = file_of(dir.path(), 2500);
    let host = S3Host::new(cfg(&server), Arc::new(MockClock::new(t0())))
        .unwrap()
        .with_parts(1000, 1000);
    // Part 2 fails twice: the third send stores it.
    st.lock().unwrap().fail.insert(2, 2);
    host.upload_file("posta/relay/p/0.mp4", &path, "video/mp4")
        .await
        .unwrap();
    assert_eq!(
        st.lock().unwrap().objects["/media/posta/relay/p/0.mp4"],
        bytes
    );

    // Part 3 keeps failing: the upload is given up and aborted, nothing is
    // left in the bucket, and the error says the bucket answered.
    st.lock().unwrap().fail.insert(3, 10);
    let e = host
        .upload_file("posta/relay/p/9.mp4", &path, "video/mp4")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("500"), "{e}");
    let s = st.lock().unwrap();
    assert!(!s.objects.contains_key("/media/posta/relay/p/9.mp4"));
    assert!(s.open.is_empty(), "the upload was aborted");
    let last = s.log.last().unwrap();
    assert_eq!(last.0, "DELETE");
    assert!(last.1.contains("uploadId=up2"));
    assert_eq!(
        s.log
            .iter()
            .filter(|(m, q, _)| m == "PUT" && q.contains("partNumber=3") && q.contains("up2"))
            .count(),
        3,
        "three sends of the failing part"
    );
}
