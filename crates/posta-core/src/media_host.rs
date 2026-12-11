//! Public media hosting for platforms that fetch media by URL (Instagram
//! images, Threads, TikTok photos). A [`MediaHost`] uploads a file and
//! returns a URL; Posta deletes the object once the post is published or has
//! failed.
//!
//! [`S3Host`] speaks the S3 API with AWS Signature Version 4, so it works
//! with Cloudflare R2, AWS S3 and other S3-compatible stores. URLs are the
//! bucket's public base URL when configured, otherwise presigned GET links
//! valid for [`PRESIGN_SECONDS`]. Objects are uploaded with the media's
//! `Content-Type`, so the presigned link serves the right type, directly (no
//! redirect).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use sha2::{Digest, Sha256};

use crate::clock::Clock;
use crate::providers::ProviderError;
use crate::types::BucketConfig;

/// Presigned links last 15 minutes.
pub const PRESIGN_SECONDS: u64 = 15 * 60;

#[async_trait]
pub trait MediaHost: Send + Sync {
    /// Stores `bytes` under `key` and returns a URL the platform can fetch.
    /// Failures are `Retryable` (nothing was posted).
    async fn upload(
        &self,
        key: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<String, ProviderError>;

    /// Deletes the object. Deleting a missing object succeeds.
    async fn delete(&self, key: &str) -> Result<(), ProviderError>;

    /// Stores the file at `path` under `key` as it is, and returns its size.
    /// The default reads the file and calls [`MediaHost::upload`];
    /// [`S3Host`] sends a large file in parts read one at a time, so a video
    /// of up to [`crate::media::MAX_VIDEO_BYTES`] is never held whole.
    async fn upload_file(
        &self,
        key: &str,
        path: &std::path::Path,
        content_type: &str,
    ) -> Result<u64, ProviderError> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| ProviderError::Retryable(format!("could not read the file: {e}")))?;
        let size = bytes.len() as u64;
        self.upload(key, bytes, content_type).await?;
        Ok(size)
    }
}

/// Files larger than this go to an S3 bucket in parts (multipart upload).
pub const MULTIPART_FROM: u64 = 64 * 1024 * 1024;
/// The size of each part but the last. Every part but the last has the same
/// size (R2: "Each part must be uniform in size with an exception for the
/// final part which can be smaller"); S3's smallest part is 5 MiB.
pub const PART_SIZE: u64 = 16 * 1024 * 1024;
/// Sends of one part before the upload is given up (a part sent again
/// replaces the earlier one with the same number).
const PART_TRIES: u32 = 3;

// ------------------------------------------------------------------ SigV4

/// Characters AWS leaves unencoded: `A-Z a-z 0-9 - . _ ~`.
const AWS: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub fn uri_encode(s: &str, keep_slash: bool) -> String {
    if keep_slash {
        s.split('/')
            .map(|p| utf8_percent_encode(p, AWS).to_string())
            .collect::<Vec<_>>()
            .join("/")
    } else {
        utf8_percent_encode(s, AWS).to_string()
    }
}

fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const B: usize = 64;
    let mut k = [0u8; B];
    if key.len() > B {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; B];
    let mut opad = [0x5cu8; B];
    for i in 0..B {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// A SigV4 signer for one service in one region.
#[derive(Debug, Clone)]
pub struct SigV4 {
    pub access_key: String,
    pub secret_key: String,
    pub region: String,
    pub service: String,
}

/// One request to sign. `headers` must include `host`; names lower case.
pub struct SignRequest<'a> {
    pub method: &'a str,
    /// Already URI-encoded path, starting with `/`.
    pub path: &'a str,
    /// Unencoded query pairs.
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    /// Hex SHA-256 of the body, or `UNSIGNED-PAYLOAD`.
    pub payload_hash: &'a str,
}

fn amz_date(t: DateTime<Utc>) -> (String, String) {
    (
        t.format("%Y%m%dT%H%M%SZ").to_string(),
        t.format("%Y%m%d").to_string(),
    )
}

impl SigV4 {
    fn scope(&self, date: &str) -> String {
        format!("{date}/{}/{}/aws4_request", self.region, self.service)
    }

    fn signing_key(&self, date: &str) -> [u8; 32] {
        let k = hmac_sha256(
            format!("AWS4{}", self.secret_key).as_bytes(),
            date.as_bytes(),
        );
        let k = hmac_sha256(&k, self.region.as_bytes());
        let k = hmac_sha256(&k, self.service.as_bytes());
        hmac_sha256(&k, b"aws4_request")
    }

    fn canonical(req: &SignRequest) -> (String, String) {
        let mut q: Vec<(String, String)> = req
            .query
            .iter()
            .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
            .collect();
        q.sort();
        let query = q
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        let mut h: Vec<(String, String)> = req
            .headers
            .iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        h.sort();
        let canon_headers: String = h.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let signed = h
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>()
            .join(";");
        (
            format!(
                "{}\n{}\n{query}\n{canon_headers}\n{signed}\n{}",
                req.method, req.path, req.payload_hash
            ),
            signed,
        )
    }

    /// Signature for a request whose headers include `x-amz-date`. Returns
    /// the `Authorization` header value.
    pub fn authorization(&self, req: &SignRequest, t: DateTime<Utc>) -> String {
        let (stamp, date) = amz_date(t);
        let (canonical, signed) = Self::canonical(req);
        let sts = format!(
            "AWS4-HMAC-SHA256\n{stamp}\n{}\n{}",
            self.scope(&date),
            sha256_hex(canonical.as_bytes())
        );
        let sig = hex::encode(hmac_sha256(&self.signing_key(&date), sts.as_bytes()));
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{},SignedHeaders={signed},Signature={sig}",
            self.access_key,
            self.scope(&date)
        )
    }

    /// Presigned query string (without the leading `?`) for a request signed
    /// on its `host` header only.
    pub fn presign_query(
        &self,
        method: &str,
        path: &str,
        host: &str,
        t: DateTime<Utc>,
        expires: u64,
    ) -> String {
        let (stamp, date) = amz_date(t);
        let query = vec![
            (
                "X-Amz-Algorithm".to_string(),
                "AWS4-HMAC-SHA256".to_string(),
            ),
            (
                "X-Amz-Credential".to_string(),
                format!("{}/{}", self.access_key, self.scope(&date)),
            ),
            ("X-Amz-Date".to_string(), stamp.clone()),
            ("X-Amz-Expires".to_string(), expires.to_string()),
            ("X-Amz-SignedHeaders".to_string(), "host".to_string()),
        ];
        let req = SignRequest {
            method,
            path,
            query: query.clone(),
            headers: vec![("host".into(), host.into())],
            payload_hash: "UNSIGNED-PAYLOAD",
        };
        let (canonical, _) = Self::canonical(&req);
        let sts = format!(
            "AWS4-HMAC-SHA256\n{stamp}\n{}\n{}",
            self.scope(&date),
            sha256_hex(canonical.as_bytes())
        );
        let sig = hex::encode(hmac_sha256(&self.signing_key(&date), sts.as_bytes()));
        let mut q: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
            .collect();
        q.sort();
        q.push(("X-Amz-Signature".into(), sig));
        q.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&")
    }
}

// ------------------------------------------------------------------- S3

/// An S3-compatible bucket.
pub struct S3Host {
    cfg: BucketConfig,
    signer: SigV4,
    clock: Arc<dyn Clock>,
    client: reqwest::Client,
    multipart_from: u64,
    part_size: u64,
}

impl S3Host {
    pub fn new(cfg: BucketConfig, clock: Arc<dyn Clock>) -> Result<Self, String> {
        for (v, what) in [
            (&cfg.bucket, crate::messages::Msg::BucketEnterName),
            (&cfg.access_key_id, crate::messages::Msg::BucketEnterKeyId),
            (
                &cfg.secret_access_key,
                crate::messages::Msg::BucketEnterSecret,
            ),
        ] {
            if v.trim().is_empty() {
                return Err(what.to_string());
            }
        }
        if !cfg.endpoint.is_empty()
            && !cfg.endpoint.starts_with("https://")
            && !cfg.endpoint.starts_with("http://")
        {
            return Err("The endpoint must start with https://".into());
        }
        let region = if cfg.region.trim().is_empty() {
            "auto".to_string()
        } else {
            cfg.region.trim().to_string()
        };
        let client = reqwest::Client::builder()
            .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            signer: SigV4 {
                access_key: cfg.access_key_id.trim().into(),
                secret_key: cfg.secret_access_key.trim().into(),
                region,
                service: "s3".into(),
            },
            cfg,
            clock,
            client,
            multipart_from: MULTIPART_FROM,
            part_size: PART_SIZE,
        })
    }

    /// Smaller multipart sizes, so tests can send small files in parts.
    #[doc(hidden)]
    pub fn with_parts(mut self, multipart_from: u64, part_size: u64) -> Self {
        self.multipart_from = multipart_from;
        self.part_size = part_size.max(1);
        self
    }

    fn virtual_host(&self) -> bool {
        self.cfg
            .virtual_host_style
            .unwrap_or(self.cfg.endpoint.is_empty())
    }

    /// (scheme://host[:port], host[:port], encoded path) of an object.
    fn locate(&self, key: &str) -> (String, String, String) {
        let endpoint = if self.cfg.endpoint.is_empty() {
            format!("https://s3.{}.amazonaws.com", self.signer.region)
        } else {
            self.cfg.endpoint.trim_end_matches('/').to_string()
        };
        let (scheme, host) = endpoint.split_once("://").unwrap_or(("https", &endpoint));
        let host = host.split('/').next().unwrap_or(host).to_string();
        let key = uri_encode(key, true);
        if self.virtual_host() {
            let h = format!("{}.{host}", self.cfg.bucket);
            (format!("{scheme}://{h}"), h, format!("/{key}"))
        } else {
            (
                format!("{scheme}://{host}"),
                host,
                format!("/{}/{key}", uri_encode(&self.cfg.bucket, false)),
            )
        }
    }

    /// The URL a platform gets for `key`.
    pub fn url_for(&self, key: &str) -> String {
        if let Some(base) = self
            .cfg
            .public_base_url
            .as_deref()
            .filter(|b| !b.is_empty())
        {
            return format!("{}/{}", base.trim_end_matches('/'), uri_encode(key, true));
        }
        let (origin, host, path) = self.locate(key);
        let q = self
            .signer
            .presign_query("GET", &path, &host, self.clock.now(), PRESIGN_SECONDS);
        format!("{origin}{path}?{q}")
    }

    async fn signed(
        &self,
        method: reqwest::Method,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<reqwest::Response, ProviderError> {
        self.signed_query(method, key, &[], body, content_type)
            .await
    }

    /// A signed request with query parameters (multipart upload).
    async fn signed_query(
        &self,
        method: reqwest::Method,
        key: &str,
        query: &[(&str, &str)],
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<reqwest::Response, ProviderError> {
        let (origin, host, path) = self.locate(key);
        let query: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut encoded: Vec<String> = query
            .iter()
            .map(|(k, v)| format!("{}={}", uri_encode(k, false), uri_encode(v, false)))
            .collect();
        encoded.sort();
        let url = if encoded.is_empty() {
            format!("{origin}{path}")
        } else {
            format!("{origin}{path}?{}", encoded.join("&"))
        };
        let now = self.clock.now();
        let hash = sha256_hex(&body);
        let (stamp, _) = amz_date(now);
        let mut headers = vec![
            ("host".to_string(), host),
            ("x-amz-content-sha256".to_string(), hash.clone()),
            ("x-amz-date".to_string(), stamp.clone()),
        ];
        if let Some(ct) = content_type {
            headers.push(("content-type".into(), ct.into()));
        }
        let auth = self.signer.authorization(
            &SignRequest {
                method: method.as_str(),
                path: &path,
                query,
                headers: headers.clone(),
                payload_hash: &hash,
            },
            now,
        );
        let mut r = self
            .client
            .request(method, url)
            .header("Authorization", auth)
            .header("x-amz-content-sha256", hash)
            .header("x-amz-date", stamp);
        if let Some(ct) = content_type {
            r = r.header("Content-Type", ct);
        }
        r.body(body).send().await.map_err(|e| {
            ProviderError::Retryable(format!("could not reach the storage bucket: {e}"))
        })
    }
}

async fn bucket_error(resp: reqwest::Response) -> ProviderError {
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let code = body
        .split("<Code>")
        .nth(1)
        .and_then(|s| s.split("</Code>").next())
        .unwrap_or("");
    let msg = match (status, code) {
        (403, "SignatureDoesNotMatch") => crate::messages::Msg::BucketWrongSecret.to_string(),
        (403, _) | (401, _) => {
            crate::messages::Msg::BucketRefused { code: code.into() }.to_string()
        }
        (404, _) => crate::messages::Msg::BucketNotFound.to_string(),
        _ => crate::messages::Msg::BucketHttp {
            status: status.into(),
            code: code.into(),
        }
        .to_string(),
    };
    ProviderError::Retryable(msg)
}

#[async_trait]
impl MediaHost for S3Host {
    async fn upload(
        &self,
        key: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<String, ProviderError> {
        let resp = self
            .signed(reqwest::Method::PUT, key, bytes, Some(content_type))
            .await?;
        if !resp.status().is_success() {
            return Err(bucket_error(resp).await);
        }
        Ok(self.url_for(key))
    }

    async fn delete(&self, key: &str) -> Result<(), ProviderError> {
        let resp = self
            .signed(reqwest::Method::DELETE, key, Vec::new(), None)
            .await?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(bucket_error(resp).await)
        }
    }

    /// Up to [`MULTIPART_FROM`] in one PUT; larger files in parts of
    /// [`PART_SIZE`], read from disk one at a time (S3 multipart upload:
    /// `CreateMultipartUpload`, `UploadPart`, `CompleteMultipartUpload`, all
    /// in R2's S3 interface). A part that fails is sent again, three sends in
    /// all; an upload that can't finish is aborted, so no parts are left.
    async fn upload_file(
        &self,
        key: &str,
        path: &std::path::Path,
        content_type: &str,
    ) -> Result<u64, ProviderError> {
        use tokio::io::AsyncReadExt;
        let unreadable =
            |e: std::io::Error| ProviderError::Retryable(format!("could not read the file: {e}"));
        let mut file = tokio::fs::File::open(path).await.map_err(unreadable)?;
        let size = file.metadata().await.map_err(unreadable)?.len();
        if size <= self.multipart_from {
            let mut bytes = Vec::with_capacity(size as usize);
            file.read_to_end(&mut bytes).await.map_err(unreadable)?;
            let n = bytes.len() as u64;
            self.upload(key, bytes, content_type).await?;
            return Ok(n);
        }
        let resp = self
            .signed_query(
                reqwest::Method::POST,
                key,
                &[("uploads", "")],
                Vec::new(),
                Some(content_type),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(bucket_error(resp).await);
        }
        let text = resp.text().await.unwrap_or_default();
        let Some(upload_id) = xml_value(&text, "UploadId") else {
            return Err(ProviderError::Retryable(
                "the storage bucket did not start the upload".into(),
            ));
        };
        let sent = self.send_parts(key, &upload_id, &mut file, size).await;
        let done = match sent {
            Ok(parts) => self.complete_parts(key, &upload_id, &parts).await,
            Err(e) => Err(e),
        };
        if let Err(e) = done {
            // No parts are kept in the bucket (aborting is free on R2).
            let _ = self
                .signed_query(
                    reqwest::Method::DELETE,
                    key,
                    &[("uploadId", upload_id.as_str())],
                    Vec::new(),
                    None,
                )
                .await;
            return Err(e);
        }
        Ok(size)
    }
}

/// The text of the first `<name>` element of an S3 XML answer.
fn xml_value(xml: &str, name: &str) -> Option<String> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    let v = xml[start..end].trim();
    (!v.is_empty()).then(|| v.to_string())
}

impl S3Host {
    /// The parts of a multipart upload, in order: `(number, ETag)`.
    async fn send_parts(
        &self,
        key: &str,
        upload_id: &str,
        file: &mut tokio::fs::File,
        size: u64,
    ) -> Result<Vec<(u32, String)>, ProviderError> {
        use tokio::io::AsyncReadExt;
        let mut parts = Vec::new();
        let mut sent = 0u64;
        let mut number = 0u32;
        while sent < size {
            number += 1;
            let len = self.part_size.min(size - sent) as usize;
            let mut bytes = vec![0u8; len];
            file.read_exact(&mut bytes)
                .await
                .map_err(|e| ProviderError::Retryable(format!("could not read the file: {e}")))?;
            let n = number.to_string();
            let mut last_error = None;
            let mut etag = None;
            for _ in 0..PART_TRIES {
                let resp = self
                    .signed_query(
                        reqwest::Method::PUT,
                        key,
                        &[("partNumber", n.as_str()), ("uploadId", upload_id)],
                        bytes.clone(),
                        None,
                    )
                    .await;
                match resp {
                    Ok(r) if r.status().is_success() => {
                        etag = r
                            .headers()
                            .get("etag")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from);
                        if etag.is_some() {
                            break;
                        }
                        last_error = Some(ProviderError::Retryable(
                            "the storage bucket did not confirm a part of the file".into(),
                        ));
                    }
                    Ok(r) => last_error = Some(bucket_error(r).await),
                    Err(e) => last_error = Some(e),
                }
            }
            let Some(etag) = etag else {
                return Err(last_error.unwrap_or_else(|| {
                    ProviderError::Retryable("a part of the file was not stored".into())
                }));
            };
            sent += len as u64;
            tracing::info!("{key}: {sent} of {size} bytes in the bucket");
            parts.push((number, etag));
        }
        Ok(parts)
    }

    async fn complete_parts(
        &self,
        key: &str,
        upload_id: &str,
        parts: &[(u32, String)],
    ) -> Result<(), ProviderError> {
        let mut xml = String::from("<CompleteMultipartUpload>");
        for (n, etag) in parts {
            let etag = etag
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            xml.push_str(&format!(
                "<Part><PartNumber>{n}</PartNumber><ETag>{etag}</ETag></Part>"
            ));
        }
        xml.push_str("</CompleteMultipartUpload>");
        let resp = self
            .signed_query(
                reqwest::Method::POST,
                key,
                &[("uploadId", upload_id)],
                xml.into_bytes(),
                Some("application/xml"),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(bucket_error(resp).await);
        }
        // S3 may answer 200 with an error in the body.
        let text = resp.text().await.unwrap_or_default();
        if text.contains("<Error>") {
            let code = xml_value(&text, "Code").unwrap_or_default();
            return Err(ProviderError::Retryable(
                crate::messages::Msg::BucketHttp {
                    status: 200u16.into(),
                    code,
                }
                .to_string(),
            ));
        }
        Ok(())
    }
}

/// The host (and port) of a URL, without its path or query. A presigned
/// link carries a signature that works as a credential until it expires, so
/// messages name only the host.
pub fn url_host(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| match u.port() {
                Some(p) => format!("{h}:{p}"),
                None => h.to_string(),
            })
        })
        .unwrap_or_else(|| "the bucket's address".into())
}

/// Uploads a small file, fetches it back through the URL a platform would
/// get (no redirects followed, Content-Type checked), and deletes it.
/// Returns the host the file was fetched from (never the link itself).
pub async fn check_host(host: &dyn MediaHost) -> Result<String, String> {
    let key = format!("posta/check/{}.txt", uuid::Uuid::new_v4());
    let body = b"Posta storage check".to_vec();
    let url = host
        .upload(&key, body.clone(), "text/plain")
        .await
        .map_err(|e| crate::error::sentence(&strip(e)))?;
    let at = url_host(&url);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let fetched = client.get(&url).send().await;
    let verdict = match fetched {
        Err(e) => Err(crate::messages::Msg::BucketFetchFailed {
            host: at.clone(),
            error: e.without_url().to_string(),
        }
        .to_string()),
        Ok(r) if r.status().is_redirection() => Err(crate::messages::Msg::BucketRedirects {
            status: r.status().as_u16().into(),
        }
        .to_string()),
        Ok(r) if !r.status().is_success() => Err(crate::messages::Msg::BucketNotPublic {
            status: r.status().as_u16().into(),
        }
        .to_string()),
        Ok(r) => {
            let ct = r
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let got = r.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
            if got != body {
                Err(crate::messages::Msg::BucketWrongFile.to_string())
            } else if !ct.starts_with("text/plain") {
                Err(crate::messages::Msg::BucketWrongType { content_type: ct }.to_string())
            } else {
                Ok(at.clone())
            }
        }
    };
    let deleted = host.delete(&key).await;
    match (verdict, deleted) {
        (Ok(h), Ok(())) => Ok(h),
        (Ok(_), Err(e)) => Err(crate::messages::Msg::BucketDeleteFailed {
            detail: strip(e).into(),
        }
        .to_string()),
        (Err(e), _) => Err(e),
    }
}

fn strip(e: ProviderError) -> String {
    match e {
        ProviderError::Retryable(m)
        | ProviderError::BadBody(m)
        | ProviderError::Disconnected(m)
        | ProviderError::Unknown(m)
        | ProviderError::MediaHostRequired(m) => m,
        ProviderError::RefreshToken => "access was refused".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn aws() -> SigV4 {
        SigV4 {
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            region: "us-east-1".into(),
            service: "s3".into(),
        }
    }

    fn t() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap()
    }

    #[test]
    fn hmac_rfc4231_case_2() {
        assert_eq!(
            hex::encode(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    /// AWS documentation example "GET Object" (header-based SigV4).
    #[test]
    fn aws_get_object_example() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let auth = aws().authorization(
            &SignRequest {
                method: "GET",
                path: "/test.txt",
                query: vec![],
                headers: vec![
                    ("host".into(), "examplebucket.s3.amazonaws.com".into()),
                    ("range".into(), "bytes=0-9".into()),
                    ("x-amz-content-sha256".into(), empty.into()),
                    ("x-amz-date".into(), "20130524T000000Z".into()),
                ],
                payload_hash: empty,
            },
            t(),
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    /// AWS documentation example "presigned URL".
    #[test]
    fn aws_presigned_url_example() {
        let q = aws().presign_query(
            "GET",
            "/test.txt",
            "examplebucket.s3.amazonaws.com",
            t(),
            86400,
        );
        assert!(
            q.ends_with(
                "X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
            ),
            "{q}"
        );
        assert!(q.contains(
            "X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request"
        ));
    }

    #[test]
    fn url_host_drops_the_signed_query() {
        assert_eq!(
            url_host("https://acc.r2.cloudflarestorage.com/media/k.txt?X-Amz-Signature=abc"),
            "acc.r2.cloudflarestorage.com"
        );
        assert_eq!(url_host("http://127.0.0.1:9000/b/k?x=1"), "127.0.0.1:9000");
        assert_eq!(url_host("not a url"), "the bucket's address");
    }

    #[test]
    fn urls_for_r2_and_aws() {
        let clock = Arc::new(crate::clock::MockClock::new(t()));
        let r2 = S3Host::new(
            BucketConfig {
                endpoint: "https://acc.r2.cloudflarestorage.com".into(),
                region: "auto".into(),
                bucket: "media".into(),
                access_key_id: "k".into(),
                secret_access_key: "s".into(),
                ..Default::default()
            },
            clock.clone(),
        )
        .unwrap();
        let u = r2.url_for("posta/p 1/a.jpg");
        assert!(
            u.starts_with("https://acc.r2.cloudflarestorage.com/media/posta/p%201/a.jpg?X-Amz-Algorithm=AWS4-HMAC-SHA256"),
            "{u}"
        );
        assert!(u.contains("X-Amz-Expires=900"));

        let aws = S3Host::new(
            BucketConfig {
                region: "eu-west-1".into(),
                bucket: "b".into(),
                access_key_id: "k".into(),
                secret_access_key: "s".into(),
                public_base_url: Some("https://cdn.example.com/".into()),
                ..Default::default()
            },
            clock,
        )
        .unwrap();
        assert_eq!(
            aws.url_for("posta/x.jpg"),
            "https://cdn.example.com/posta/x.jpg"
        );
        assert_eq!(aws.locate("k").0, "https://b.s3.eu-west-1.amazonaws.com");
        assert!(S3Host::new(BucketConfig::default(), Arc::new(crate::clock::SystemClock)).is_err());
    }
}
