//! Signed requests to the relay (`docs/CONTRACT.md`, "Posta Relay").
//!
//! Every request carries `X-Posta-Time`, `X-Posta-Nonce` and
//! `X-Posta-Signature`: hex HMAC-SHA256 with the auth key over
//! `METHOD\npath\nsha256hex(body)\ntime\nnonce`. Every answer carries
//! `X-Posta-Reply`: HMAC over `reply\nnonce\nsha256hex(body)`. An answer
//! without a good reply signature is no answer.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::media_host::hmac_sha256;

/// How long one request to the relay may take.
pub const RELAY_TIMEOUT: Duration = Duration::from_secs(30);

/// Where the relay is and the key that signs requests to it.
#[derive(Clone)]
pub struct RelayEndpoint {
    /// `https://posta-relay.<subdomain>.workers.dev` (no trailing slash).
    pub url: String,
    pub auth_key: Vec<u8>,
}

impl std::fmt::Debug for RelayEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayEndpoint")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// Why a request got no usable answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayError {
    /// The request never reached the relay (no connection): it was not
    /// processed.
    Unreachable(String),
    /// The request may have been processed: a timeout after sending, an
    /// error status, an answer without the relay's signature.
    Unclear(String),
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(m) | Self::Unclear(m) => f.write_str(m),
        }
    }
}

fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// The signature of a request.
pub fn sign(key: &[u8], method: &str, path: &str, body: &[u8], time: i64, nonce: &str) -> String {
    let msg = format!("{method}\n{path}\n{}\n{time}\n{nonce}", sha256_hex(body));
    hex::encode(hmac_sha256(key, msg.as_bytes()))
}

/// The signature the relay puts on its answer to `nonce`.
pub fn reply_signature(key: &[u8], nonce: &str, body: &[u8]) -> String {
    let msg = format!("reply\n{nonce}\n{}", sha256_hex(body));
    hex::encode(hmac_sha256(key, msg.as_bytes()))
}

/// Equal without an early exit.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A client for the relay.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(RELAY_TIMEOUT)
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default()
}

/// Sends `body` to `path` (`/v1/...`) and returns the relay's answer.
pub async fn call(
    http: &reqwest::Client,
    ep: &RelayEndpoint,
    path: &str,
    body: &Value,
    now: DateTime<Utc>,
) -> Result<Value, RelayError> {
    let bytes = serde_json::to_vec(body).expect("json");
    let nonce = crate::oauth::random_hex(16);
    let time = now.timestamp();
    let sig = sign(&ep.auth_key, "POST", path, &bytes, time, &nonce);
    let resp = http
        .post(format!("{}{path}", ep.url))
        .header("content-type", "application/json")
        .header("x-posta-time", time.to_string())
        .header("x-posta-nonce", &nonce)
        .header("x-posta-signature", sig)
        .body(bytes)
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() {
                RelayError::Unreachable(format!("couldn't reach the relay: {e}"))
            } else {
                RelayError::Unclear(format!("no answer from the relay: {e}"))
            }
        })?;
    let status = resp.status();
    let reply = resp
        .headers()
        .get("x-posta-reply")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let text = resp
        .bytes()
        .await
        .map_err(|e| RelayError::Unclear(format!("the relay's answer was cut off: {e}")))?;
    if status.as_u16() == 401 {
        return Err(RelayError::Unclear(
            "the relay did not accept Posta's key (check the computer's clock, or update the relay)"
                .into(),
        ));
    }
    let good = reply.is_some_and(|r| {
        ct_eq(
            r.as_bytes(),
            reply_signature(&ep.auth_key, &nonce, &text).as_bytes(),
        )
    });
    if !good {
        return Err(RelayError::Unclear(format!(
            "the answer (HTTP {}) was not signed by your relay",
            status.as_u16()
        )));
    }
    if !status.is_success() {
        return Err(RelayError::Unclear(format!(
            "the relay answered HTTP {}",
            status.as_u16()
        )));
    }
    serde_json::from_slice(&text)
        .map_err(|e| RelayError::Unclear(format!("the relay's answer was not JSON: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_cover_every_part() {
        let k = b"k".repeat(32);
        let base = sign(&k, "POST", "/v1/hold", b"{}", 10, "n0000000000000000");
        assert_ne!(
            base,
            sign(&k, "GET", "/v1/hold", b"{}", 10, "n0000000000000000")
        );
        assert_ne!(
            base,
            sign(&k, "POST", "/v1/take", b"{}", 10, "n0000000000000000")
        );
        assert_ne!(
            base,
            sign(&k, "POST", "/v1/hold", b"{ }", 10, "n0000000000000000")
        );
        assert_ne!(
            base,
            sign(&k, "POST", "/v1/hold", b"{}", 11, "n0000000000000000")
        );
        assert_ne!(
            base,
            sign(&k, "POST", "/v1/hold", b"{}", 10, "n0000000000000001")
        );
        assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"ab", b"abc"));
    }
}
