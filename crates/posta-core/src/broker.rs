//! "Connect with Posta": channels signed in with Posta's own platform apps
//! (design: `docs/superpowers/specs/2026-12-18-connect-with-posta-broker-design.md`).
//!
//! Posta's app secrets never ship in the app. A channel connected this way
//! keeps Posta's public app ID and [`PLACEHOLDER`] where its secret would
//! be. [`crate::providers::http::HttpClient`] sends every request that
//! carries the placeholder to Posta's broker (`server/broker`) instead of
//! the platform, with the person's licence; the broker puts the secret in,
//! sends it on and returns the platform's answer. No other request goes to
//! the broker, and a request with the placeholder never goes to a platform.

use std::sync::{Arc, RwLock};

use base64::Engine;
use serde_json::{Map, Value, json};

use crate::messages::Msg;
use crate::providers::ProviderError;
use crate::types::Fields;

/// Stands in for the app secret of a Posta-app channel. Matches
/// `PLACEHOLDER` in `server/broker/worker.ts`.
pub const PLACEHOLDER: &str = "{{posta.secret}}";
/// The placeholder as a URL query or form body writes it.
const PLACEHOLDER_ENCODED: &str = "%7B%7Bposta.secret%7D%7D";
/// Posta's broker.
pub const DEFAULT_BROKER_URL: &str = "https://posta.undivided.app/broker";
/// Overrides [`DEFAULT_BROKER_URL`] (tests, staging).
pub const BROKER_URL_ENV: &str = "POSTA_BROKER_URL";
/// Secret-store entry holding the licence: `{licence}`.
pub const LICENCE_SECRET_KEY: &str = "posta-licence";
/// Bodies larger than this are not read to look for the placeholder (a
/// sign-in form is a few hundred bytes; media uploads are far larger).
pub const MAX_INSPECTED_BODY: u64 = 64 * 1024;

/// Where placeholder requests go, and with which licence. Shared by every
/// clone of an [`crate::providers::http::HttpClient`].
#[derive(Clone, Default)]
pub struct Broker(Arc<RwLock<BrokerConfig>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerConfig {
    pub url: String,
    pub licence: Option<String>,
}

impl Default for BrokerConfig {
    fn default() -> Self {
        Self {
            url: std::env::var(BROKER_URL_ENV)
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_BROKER_URL.into()),
            licence: None,
        }
    }
}

impl Broker {
    pub fn config(&self) -> BrokerConfig {
        self.0.read().unwrap().clone()
    }
    pub fn set_licence(&self, licence: Option<String>) {
        self.0.write().unwrap().licence = licence.filter(|s| !s.trim().is_empty());
    }
    pub fn set_url(&self, url: &str) {
        self.0.write().unwrap().url = url.trim_end_matches('/').to_string();
    }
}

/// A licence key as the broker issues it: `posta_` and 26 base32 letters.
pub fn is_licence_key(s: &str) -> bool {
    s.len() == 32
        && s.starts_with("posta_")
        && s[6..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

/// The channel was connected with Posta's app (its stored app secret is the
/// placeholder).
pub fn uses_posta_app(secrets: &crate::providers::Secrets) -> bool {
    crate::oauth::AppCredentials::from_secrets(secrets)
        .is_some_and(|a| a.client_secret() == Some(PLACEHOLDER))
}

/// Which of Posta's platform apps each provider signs in with, as the
/// broker's rule table names them.
pub fn posta_app_name(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "facebook" | "instagram-facebook" | "instagram-unified" => "META",
        "instagram" => "INSTAGRAM",
        "threads" => "THREADS",
        "tiktok" => "TIKTOK",
        "linkedin" => "LINKEDIN",
        _ => return None,
    })
}

/// The public fields of Posta's app for `provider` (`client_id`, and
/// `config_id` for Instagram's business login), or `None` while that app
/// does not exist yet. Built in once the apps are created; until then (and
/// in tests) `POSTA_APP_<NAME>` holds them as JSON, `<NAME>` from
/// [`posta_app_name`] and, for `instagram-unified`, `META_UNIFIED`.
pub fn posta_app_fields(provider: &str) -> Option<Fields> {
    let name = match provider {
        "instagram-unified" => "META_UNIFIED",
        p => posta_app_name(p)?,
    };
    let raw = std::env::var(format!("POSTA_APP_{name}")).ok()?;
    let mut fields: Map<String, Value> = serde_json::from_str(&raw).ok()?;
    if !fields
        .get("client_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return None;
    }
    fields.insert("client_secret".into(), Value::String(PLACEHOLDER.into()));
    Some(fields)
}

// ------------------------------------------------------------ the licence

/// Whether a licence is saved, for Settings: never the key itself.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenceStatus {
    pub saved: bool,
    /// The key's last four letters, so the person can tell which one.
    pub ends_with: Option<String>,
}

impl crate::Posta {
    /// The saved licence key, if any.
    pub(crate) fn licence(&self) -> crate::Result<Option<String>> {
        Ok(self
            .inner
            .secrets
            .get(LICENCE_SECRET_KEY)?
            .and_then(|m| m.get("licence").and_then(Value::as_str).map(String::from))
            .filter(|s| is_licence_key(s)))
    }

    /// Gives the licence to every HTTP client that may meet the placeholder.
    fn apply_licence(&self, licence: Option<String>) {
        if let Some(b) = self.inner.registry.broker() {
            b.set_licence(licence.clone());
        }
        self.inner.http.broker().set_licence(licence);
    }

    /// Reads the saved licence at start-up. A secret store that can't be
    /// read leaves Connect with Posta without a licence until it can.
    pub(crate) fn load_licence(&self) {
        let licence = self.licence().ok().flatten();
        self.apply_licence(licence);
    }

    pub fn licence_status(&self) -> crate::Result<LicenceStatus> {
        let l = self.licence()?;
        Ok(LicenceStatus {
            saved: l.is_some(),
            ends_with: l.map(|k| k[k.len() - 4..].to_string()),
        })
    }

    /// Saves a licence key (OS keychain). Checks its shape only; the broker
    /// checks it at the next sign-in.
    pub fn set_licence(&self, key: &str) -> crate::Result<LicenceStatus> {
        let key = key.trim().to_ascii_lowercase();
        if !is_licence_key(&key) {
            return Err(crate::Error::Invalid(
                "That is not a Posta licence key. It starts with posta_ and has 26 more letters and digits".into(),
            ));
        }
        let mut m = Map::new();
        m.insert("licence".into(), Value::String(key.clone()));
        self.inner.secrets.set(LICENCE_SECRET_KEY, &m)?;
        self.apply_licence(Some(key));
        self.licence_status()
    }

    pub fn clear_licence(&self) -> crate::Result<()> {
        self.inner.secrets.delete(LICENCE_SECRET_KEY)?;
        self.apply_licence(None);
        Ok(())
    }

    /// The platforms "Connect with Posta" can sign in to now (Posta's app
    /// for them exists).
    pub fn posta_connect_providers(&self) -> Vec<String> {
        [
            "facebook",
            "instagram-facebook",
            "instagram-unified",
            "instagram",
            "threads",
            "tiktok",
            "linkedin",
        ]
        .into_iter()
        .filter(|p| posta_app_fields(p).is_some())
        .map(String::from)
        .collect()
    }
}

// ------------------------------------------------------------- the request

fn query_has_placeholder(url: &reqwest::Url) -> bool {
    url.query_pairs().any(|(_, v)| v.contains(PLACEHOLDER))
}

fn bytes_have_placeholder(b: &[u8]) -> bool {
    let has = |needle: &[u8]| b.windows(needle.len()).any(|w| w == needle);
    has(PLACEHOLDER.as_bytes()) || has(PLACEHOLDER_ENCODED.as_bytes())
}

fn basic_has_placeholder(req: &reqwest::Request) -> bool {
    let Some(v) = req
        .headers()
        .get(reqwest::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(b64) = v.strip_prefix("Basic ") else {
        return false;
    };
    base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()
        .and_then(|d| String::from_utf8(d).ok())
        .is_some_and(|s| s.contains(PLACEHOLDER))
}

/// Reads a small streamed body (a multipart form) into memory so it can be
/// inspected and sent again. Large or unsized bodies are left alone.
async fn buffer_small_body(req: &mut reqwest::Request) -> Option<Vec<u8>> {
    if let Some(b) = req.body().and_then(|b| b.as_bytes()) {
        return Some(b.to_vec());
    }
    let len = req
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())?;
    if len > MAX_INSPECTED_BODY {
        return None;
    }
    let body = req.body_mut().take()?;
    let bytes = http_body_util::BodyExt::collect(body)
        .await
        .ok()?
        .to_bytes()
        .to_vec();
    *req.body_mut() = Some(reqwest::Body::from(bytes.clone()));
    Some(bytes)
}

/// `Some(body)` when the request carries the placeholder and must go to the
/// broker (`body`: the request body, read so it can be forwarded). `None`
/// for every other request, which is left as it was. A large in-memory
/// body (a media upload) is scanned in place, never copied.
pub(crate) async fn needs_broker(req: &mut reqwest::Request) -> Option<Option<Vec<u8>>> {
    if query_has_placeholder(req.url()) || basic_has_placeholder(req) {
        return Some(buffer_small_body(req).await);
    }
    if let Some(b) = req.body().and_then(|b| b.as_bytes()) {
        return bytes_have_placeholder(b).then(|| Some(b.to_vec()));
    }
    let body = buffer_small_body(req).await?;
    bytes_have_placeholder(&body).then_some(Some(body))
}

/// What can go wrong on the way through the broker, as the person reads it.
fn broker_error(status: u16, body: &str) -> ProviderError {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v["error"].as_str().unwrap_or("");
    let message = v["message"].as_str().unwrap_or(body).to_string();
    if code.starts_with("licence_") {
        return ProviderError::BadBody(Msg::BrokerLicenceNeeded.into());
    }
    if code == "platform_unreachable" || status >= 500 && code != "not_configured" {
        return ProviderError::Retryable(Msg::PlatformUnreachable { error: message }.into());
    }
    ProviderError::BadBody(Msg::BrokerRefused { answer: message }.into())
}

/// Sends `req` through the broker and turns the answer back into the
/// platform's own response, so the provider's error handling reads what the
/// platform said.
pub(crate) async fn forward(
    client: &reqwest::Client,
    broker: &Broker,
    req: reqwest::Request,
    body: Option<Vec<u8>>,
) -> Result<reqwest::Response, ProviderError> {
    let cfg = broker.config();
    let licence = cfg
        .licence
        .ok_or_else(|| ProviderError::BadBody(Msg::BrokerLicenceNeeded.into()))?;
    let mut headers = Map::new();
    for name in ["content-type", "accept", "authorization"] {
        if let Some(v) = req.headers().get(name).and_then(|v| v.to_str().ok()) {
            headers.insert(name.into(), Value::String(v.into()));
        }
    }
    let payload = json!({
        "licence": licence,
        "method": req.method().as_str(),
        "url": req.url().as_str(),
        "headers": headers,
        "body": body.map(|b| base64::engine::general_purpose::STANDARD.encode(b)),
    });
    let resp = client
        .post(format!("{}/forward", cfg.url))
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            ProviderError::Retryable(
                Msg::BrokerUnreachable {
                    error: e.to_string(),
                }
                .into(),
            )
        })?;
    let status = resp.status().as_u16();
    let text = resp.text().await.map_err(|e| {
        ProviderError::Retryable(
            Msg::BrokerUnreachable {
                error: e.to_string(),
            }
            .into(),
        )
    })?;
    if status != 200 {
        return Err(broker_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| {
        ProviderError::Retryable(
            Msg::BrokerUnreachable {
                error: e.to_string(),
            }
            .into(),
        )
    })?;
    let platform_status = v["status"]
        .as_u64()
        .and_then(|s| u16::try_from(s).ok())
        .unwrap_or(502);
    let mut out = http::Response::builder().status(platform_status);
    if let Some(ct) = v["contentType"].as_str().filter(|s| !s.is_empty()) {
        out = out.header(reqwest::header::CONTENT_TYPE, ct);
    }
    let out = out
        .body(v["body"].as_str().unwrap_or_default().to_string())
        .map_err(|e| ProviderError::BadBody(e.to_string()))?;
    Ok(reqwest::Response::from(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licence_keys_have_the_brokers_shape() {
        assert!(is_licence_key("posta_abcdefghijklmnopqrstuvwxyz"));
        assert!(is_licence_key("posta_234567abcdefghijklmnopqrst"));
        assert!(!is_licence_key("posta_ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
        assert!(!is_licence_key("posta_abc"));
        assert!(!is_licence_key("other_abcdefghijklmnopqrstuvwxyz"));
    }

    #[tokio::test]
    async fn finds_the_placeholder_in_query_form_multipart_and_basic() {
        let c = reqwest::Client::new();
        let mut q = c
            .get("https://graph.facebook.com/v27.0/oauth/access_token")
            .query(&[("client_secret", PLACEHOLDER)])
            .build()
            .unwrap();
        assert!(needs_broker(&mut q).await.is_some());

        let mut f = c
            .post("https://open.tiktokapis.com/v2/oauth/token/")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!(
                "grant_type=refresh_token&client_secret={PLACEHOLDER_ENCODED}"
            ))
            .build()
            .unwrap();
        assert!(needs_broker(&mut f).await.is_some());

        let form = reqwest::multipart::Form::new().text("client_secret", PLACEHOLDER);
        let mut m = c
            .post("https://graph.threads.net/oauth/access_token")
            .multipart(form)
            .build()
            .unwrap();
        let body = needs_broker(&mut m)
            .await
            .expect("multipart body is read and checked");
        assert!(body.is_some_and(|b| bytes_have_placeholder(&b)));

        let mut b = c
            .post("https://www.linkedin.com/oauth/v2/accessToken")
            .basic_auth("li", Some(PLACEHOLDER))
            .build()
            .unwrap();
        assert!(needs_broker(&mut b).await.is_some());
    }

    #[tokio::test]
    async fn ordinary_requests_are_left_alone() {
        let c = reqwest::Client::new();
        let mut q = c
            .get("https://graph.facebook.com/v27.0/me")
            .query(&[("access_token", "t")])
            .build()
            .unwrap();
        assert!(needs_broker(&mut q).await.is_none());
        let mut big = c
            .post("https://example.com/upload")
            .body(vec![b'x'; 200_000])
            .build()
            .unwrap();
        assert!(needs_broker(&mut big).await.is_none());
    }

    #[test]
    fn posta_app_fields_carry_the_placeholder() {
        // SAFETY: tests in this module are the only readers of this variable.
        unsafe { std::env::set_var("POSTA_APP_THREADS", r#"{"client_id":"333"}"#) };
        let f = posta_app_fields("threads").unwrap();
        assert_eq!(f["client_id"], "333");
        assert_eq!(f["client_secret"], PLACEHOLDER);
        assert!(posta_app_fields("x").is_none());
        assert!(posta_app_fields("mastodon").is_none());
    }
}
