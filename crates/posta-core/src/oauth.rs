//! Provider-agnostic OAuth 2 pieces for a desktop app: the spec a provider
//! declares, PKCE, the standard authorize URL, code exchange and refresh, and
//! the short-lived loopback HTTP listener that receives the browser's
//! redirect. The flow itself (`begin_connect` / `finish_connect`) is in
//! `connect.rs`.
//!
//! Channel secrets written by [`TokenSet::into_secrets`] use fixed keys
//! (`accessToken`, `refreshToken`, `expiresAt` in Unix seconds) and the app
//! credentials the channel was created with are kept under `app`, so the core
//! can refresh before expiry and providers can refresh with one call to
//! [`refresh_secrets`].

use std::time::Duration;

use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::providers::http::{Classified, Effect, HttpClient};
use crate::providers::{ProviderError, Secrets};
use crate::types::{Fields, OAuthInfo};

pub const ACCESS_TOKEN: &str = "accessToken";
pub const REFRESH_TOKEN: &str = "refreshToken";
/// Unix seconds.
pub const EXPIRES_AT: &str = "expiresAt";
/// The app credentials (`client_id`, `client_secret`, ...) the channel uses.
pub const APP: &str = "app";

/// How the code challenge is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pkce {
    None,
    /// RFC 7636 `S256`: base64url(sha256(verifier)) without padding (X,
    /// LinkedIn native flow).
    S256,
    /// TikTok Login Kit for Desktop: hex(sha256(verifier)), sent with
    /// `code_challenge_method=S256`.
    HexSha256,
}

/// Where the browser is sent back to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RedirectStyle {
    /// `http://<host>:<port><path>` on a fixed, pre-registered port (X:
    /// host `127.0.0.1`).
    LoopbackFixed {
        host: String,
        port: u16,
        path: String,
    },
    /// `http://<host>:<any port><path>` (TikTok desktop accepts any port).
    LoopbackAny { host: String, path: String },
    /// An HTTPS page registered with the platform that forwards the query to
    /// the loopback listener (for platforms that refuse `http://` redirects).
    /// The local port is the last `.`-separated part of `state`; the page
    /// must redirect to `http://127.0.0.1:<port><path>?<same query>`.
    ///
    /// An empty `url` means Posta's sign-in page: the one address set with
    /// `Posta::set_sign_in_page_url` or `POSTA_OAUTH_BOUNCE_URL`, else
    /// [`DEFAULT_SIGN_IN_PAGE_URL`] (see [`RedirectStyle::sign_in_page`]).
    /// The core fills it in; when it is explicitly empty, connecting fails
    /// with `Error::SignInPageMissing`.
    Bounce { url: String, path: String },
}

/// The environment variable naming Posta's sign-in page (the HTTPS page that
/// forwards a platform's redirect to the loopback listener). A value saved
/// with `Posta::set_sign_in_page_url` takes precedence. Set but empty: no
/// sign-in page (platforms that need one can't connect).
pub const BOUNCE_URL_ENV: &str = "POSTA_OAUTH_BOUNCE_URL";
/// Posta's hosted sign-in page (`docs/bounce/index.html`), used when neither
/// the saved setting nor `POSTA_OAUTH_BOUNCE_URL` says otherwise. This is the
/// exact redirect address to register with LinkedIn, Facebook and Instagram.
/// The domain is temporary: change it here, or override it with the setting.
pub const DEFAULT_SIGN_IN_PAGE_URL: &str = "https://posta.undivided.app/oauth/";
/// The loopback path Posta's sign-in page forwards to (`docs/bounce/`).
pub const SIGN_IN_PAGE_PATH: &str = "/callback";
/// Ports the sign-in page accepts in `state` (the listener binds an
/// ephemeral port, never a privileged one).
pub const SIGN_IN_PAGE_PORTS: std::ops::RangeInclusive<u16> = 1024..=65535;

impl RedirectStyle {
    /// Posta's shared HTTPS sign-in page, with the address filled in by the
    /// core from the configured setting (one mechanism for every platform
    /// that refuses `http://` redirects).
    pub fn sign_in_page() -> Self {
        RedirectStyle::Bounce {
            url: String::new(),
            path: SIGN_IN_PAGE_PATH.into(),
        }
    }

    /// `true` for [`RedirectStyle::sign_in_page`] (a bounce with no address
    /// of its own yet).
    pub fn uses_sign_in_page(&self) -> bool {
        matches!(self, RedirectStyle::Bounce { url, .. } if url.trim().is_empty())
    }
}

/// Checks an address for Posta's sign-in page and returns it trimmed.
/// Platforms require HTTPS; `http://localhost` and `http://127.0.0.1` are
/// accepted for development.
pub fn check_sign_in_page_url(url: &str) -> Result<String, String> {
    let u = url.trim();
    let parsed = reqwest::Url::parse(u)
        .map_err(|_| format!("`{u}` is not a web address (it should start with https://)"))?;
    let local = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1"));
    let ok_scheme = parsed.scheme() == "https" || (parsed.scheme() == "http" && local);
    if !ok_scheme || parsed.host_str().is_none_or(str::is_empty) {
        return Err(format!(
            "the sign-in page must be an https:// address (got `{u}`)"
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("the sign-in page address can't contain `?` or `#`".into());
    }
    Ok(u.to_string())
}

/// Which sign-in page address applies: the saved one, else the environment
/// variable, else [`DEFAULT_SIGN_IN_PAGE_URL`]. The first of the two that is
/// present decides; present but blank means "no sign-in page" (`None`).
pub fn resolve_sign_in_page(saved: Option<&str>, env: Option<&str>) -> Option<String> {
    match saved.or(env) {
        Some(v) => Some(v.trim()).filter(|s| !s.is_empty()).map(String::from),
        None => Some(DEFAULT_SIGN_IN_PAGE_URL.to_string()),
    }
}

/// How the client authenticates at the token endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenAuth {
    /// `client_id` (and `client_secret` if set) in the form body.
    Body,
    /// HTTP Basic with client id and secret (X confidential clients).
    Basic,
}

/// What an `oauth` provider declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSpec {
    pub auth_url: String,
    pub token_url: String,
    pub scopes: Vec<String>,
    /// `" "` for most platforms, `","` for TikTok.
    pub scope_separator: String,
    pub pkce: Pkce,
    pub redirect: RedirectStyle,
    /// The query/body name of the client id (`client_key` for TikTok).
    pub client_id_param: String,
    pub token_auth: TokenAuth,
    /// Extra query parameters for the authorize URL.
    pub extra_auth_params: Vec<(String, String)>,
    /// Extra fields of the code exchange.
    pub extra_token_params: Vec<(String, String)>,
    /// Permissions asked for only when the person chooses them
    /// (`Posta::begin_connect_with`).
    pub optional_scopes: Vec<crate::types::ScopeOption>,
}

impl OAuthSpec {
    /// A standard spec: space-separated scopes, `client_id`, body auth.
    pub fn new(
        auth_url: &str,
        token_url: &str,
        scopes: &[&str],
        pkce: Pkce,
        redirect: RedirectStyle,
    ) -> Self {
        Self {
            auth_url: auth_url.into(),
            token_url: token_url.into(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            scope_separator: " ".into(),
            pkce,
            redirect,
            client_id_param: "client_id".into(),
            token_auth: TokenAuth::Body,
            extra_auth_params: Vec::new(),
            extra_token_params: Vec::new(),
            optional_scopes: Vec::new(),
        }
    }

    pub fn redirect_path(&self) -> &str {
        match &self.redirect {
            RedirectStyle::LoopbackFixed { path, .. }
            | RedirectStyle::LoopbackAny { path, .. }
            | RedirectStyle::Bounce { path, .. } => path,
        }
    }

    /// What the user needs to register. For any-port loopback the address
    /// carries the wildcard port the platform asks for
    /// (`http://127.0.0.1:*/callback/`, TikTok Login Kit for Desktop). For
    /// Posta's sign-in page the address is empty here; `Posta::providers`
    /// fills in the configured one.
    pub fn public_info(&self) -> OAuthInfo {
        let (redirect_uri, any_port) = match &self.redirect {
            RedirectStyle::LoopbackFixed { host, port, path } => {
                (format!("http://{host}:{port}{path}"), false)
            }
            RedirectStyle::LoopbackAny { host, path } => (format!("http://{host}:*{path}"), true),
            RedirectStyle::Bounce { url, .. } => (url.trim().to_string(), false),
        };
        OAuthInfo {
            redirect_uri,
            any_port,
            scopes: self.scopes.clone(),
            uses_sign_in_page: self.redirect.uses_sign_in_page(),
            sign_in_page_missing: None,
            optional_scopes: self.optional_scopes.clone(),
        }
    }
}

/// The values the authorize URL is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizeRequest {
    pub client_id: String,
    pub redirect_uri: String,
    pub state: String,
    /// With `Pkce::None`: `None`.
    pub code_challenge: Option<String>,
    pub scope: String,
}

/// The app credentials the user pasted (`info().fields` of the provider).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AppCredentials {
    pub fields: Fields,
}

impl AppCredentials {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
    pub fn client_id(&self) -> &str {
        self.get("client_id").unwrap_or_default()
    }
    pub fn client_secret(&self) -> Option<&str> {
        self.get("client_secret")
    }
    /// The credentials saved in a channel's secrets (`app`).
    pub fn from_secrets(s: &Secrets) -> Option<Self> {
        s.get(APP)
            .and_then(Value::as_object)
            .map(|m| Self { fields: m.clone() })
    }
}

/// A sign-in on a server the person names (Mastodon): the addresses and
/// PKCE of that server, and the app credentials Posta registered there
/// (`Provider::prepare_server_sign_in`). Addition (0.18).
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSignIn {
    pub spec: OAuthSpec,
    pub app: AppCredentials,
}

/// A token endpoint answer.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Seconds.
    pub expires_in: Option<i64>,
    pub scope: Option<String>,
    /// The whole response, for platform-specific fields (TikTok `open_id`).
    pub raw: Value,
}

impl TokenSet {
    /// Reads the standard fields of a token response.
    pub fn from_json(v: Value) -> Result<Self, ProviderError> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(String::from);
        let access_token = s("access_token").ok_or_else(|| {
            ProviderError::BadBody(format!(
                "the platform did not return an access token ({})",
                crate::providers::http::platform_message(&scrub_tokens(&v).to_string())
            ))
        })?;
        let expires_in = v.get("expires_in").and_then(|e| {
            e.as_i64()
                .or_else(|| e.as_str().and_then(|s| s.parse().ok()))
        });
        Ok(Self {
            access_token,
            refresh_token: s("refresh_token"),
            expires_in,
            scope: s("scope"),
            raw: v,
        })
    }

    /// The standard secret keys for these tokens.
    pub fn into_secrets(self, now: DateTime<Utc>) -> Secrets {
        let mut s = Secrets::new();
        self.write_to(&mut s, now);
        s
    }

    /// Updates `s` with these tokens. A refresh that returns no new refresh
    /// token keeps the old one.
    pub fn write_to(&self, s: &mut Secrets, now: DateTime<Utc>) {
        s.insert(ACCESS_TOKEN.into(), json!(self.access_token));
        if let Some(r) = &self.refresh_token {
            s.insert(REFRESH_TOKEN.into(), json!(r));
        }
        match self.expires_in {
            Some(e) => {
                s.insert(EXPIRES_AT.into(), json!(now.timestamp() + e));
            }
            None => {
                s.remove(EXPIRES_AT);
            }
        }
    }
}

/// The stored access token.
pub fn access_token(s: &Secrets) -> Result<&str, ProviderError> {
    s.get(ACCESS_TOKEN)
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::Disconnected("the stored sign-in has no access token".into()))
}

/// `expiresAt` of the stored token, if known.
pub fn expires_at(s: &Secrets) -> Option<DateTime<Utc>> {
    s.get(EXPIRES_AT)
        .and_then(Value::as_i64)
        .and_then(|t| DateTime::from_timestamp(t, 0))
}

// ------------------------------------------------------------------ PKCE

/// `n` random bytes as lower-case hex.
pub fn random_hex(n: usize) -> String {
    let mut out = String::new();
    while out.len() < n * 2 {
        out.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    out.truncate(n * 2);
    out
}

/// A code verifier: 64 characters from the unreserved set.
pub fn new_verifier() -> String {
    random_hex(32)
}

pub fn code_challenge(pkce: Pkce, verifier: &str) -> Option<String> {
    let digest = Sha256::digest(verifier.as_bytes());
    match pkce {
        Pkce::None => None,
        Pkce::S256 => Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)),
        Pkce::HexSha256 => Some(hex::encode(digest)),
    }
}

// ------------------------------------------------------- standard requests

fn encode(pairs: &[(&str, &str)]) -> String {
    let mut s = form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        s.append_pair(k, v);
    }
    s.finish()
}

/// `auth_url?response_type=code&client_id=...&redirect_uri=...&scope=...&state=...`
/// plus the PKCE challenge and `extra_auth_params`.
pub fn standard_authorize_url(spec: &OAuthSpec, req: &AuthorizeRequest) -> String {
    let mut pairs: Vec<(&str, &str)> = vec![
        ("response_type", "code"),
        (&spec.client_id_param, &req.client_id),
        ("redirect_uri", &req.redirect_uri),
        ("scope", &req.scope),
        ("state", &req.state),
    ];
    if let Some(c) = &req.code_challenge {
        pairs.push(("code_challenge", c));
        pairs.push(("code_challenge_method", "S256"));
    }
    for (k, v) in &spec.extra_auth_params {
        pairs.push((k, v));
    }
    let sep = if spec.auth_url.contains('?') {
        '&'
    } else {
        '?'
    };
    format!("{}{sep}{}", spec.auth_url, encode(&pairs))
}

/// Token endpoint errors: a refused grant or client needs a reconnect, not
/// another refresh.
fn classify_token(body: &str, status: u16) -> Option<Classified> {
    if body.contains("invalid_grant") || body.contains("invalid_client") || status == 401 {
        return Some(Classified::Disconnect(format!(
            "the platform refused the sign-in ({}); reconnect the channel",
            crate::providers::http::platform_message(body)
        )));
    }
    if status == 400 {
        return Some(Classified::BadBody(format!(
            "the platform refused the sign-in: {}",
            crate::providers::http::platform_message(body)
        )));
    }
    None
}

async fn token_request(
    http: &HttpClient,
    spec: &OAuthSpec,
    app: &AppCredentials,
    mut pairs: Vec<(&str, &str)>,
) -> Result<TokenSet, ProviderError> {
    let id = app.client_id().to_string();
    let secret = app.client_secret().map(String::from);
    if spec.token_auth == TokenAuth::Body {
        pairs.push((&spec.client_id_param, &id));
        if let Some(s) = &secret {
            pairs.push(("client_secret", s));
        }
    } else if secret.is_none() {
        pairs.push((&spec.client_id_param, &id));
    }
    let body = encode(&pairs);
    let url = spec.token_url.clone();
    let basic = spec.token_auth == TokenAuth::Basic && secret.is_some();
    let v: Value = http
        .send_json(Effect::Safe, classify_token, |c| {
            let mut r = c
                .post(&url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .header("Accept", "application/json")
                .body(body.clone());
            if basic {
                r = r.basic_auth(&id, secret.as_deref());
            }
            r
        })
        .await?;
    TokenSet::from_json(v)
}

/// The standard authorization-code exchange.
pub async fn exchange_code(
    http: &HttpClient,
    spec: &OAuthSpec,
    app: &AppCredentials,
    code: &str,
    code_verifier: Option<&str>,
    redirect_uri: &str,
) -> Result<TokenSet, ProviderError> {
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
    ];
    if let Some(v) = code_verifier {
        pairs.push(("code_verifier", v));
    }
    let extra = spec.extra_token_params.iter();
    pairs.extend(extra.map(|(k, v)| (k.as_str(), v.as_str())));
    token_request(http, spec, app, pairs).await
}

/// The standard refresh-token grant.
pub async fn refresh_tokens(
    http: &HttpClient,
    spec: &OAuthSpec,
    app: &AppCredentials,
    refresh_token: &str,
) -> Result<TokenSet, ProviderError> {
    token_request(
        http,
        spec,
        app,
        vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
    .await
}

/// Refreshes a channel's standard secrets and returns the updated map
/// (rotated refresh token included). A provider's `refresh_with` is usually
/// just this.
pub async fn refresh_secrets(
    http: &HttpClient,
    spec: &OAuthSpec,
    secrets: &Secrets,
    now: DateTime<Utc>,
) -> Result<Secrets, ProviderError> {
    let app = AppCredentials::from_secrets(secrets).ok_or_else(|| {
        ProviderError::Disconnected("the stored sign-in has no app credentials".into())
    })?;
    let refresh = secrets
        .get(REFRESH_TOKEN)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProviderError::Disconnected(
                "the sign-in expired and has no refresh token; reconnect the channel".into(),
            )
        })?;
    let tokens = refresh_tokens(http, spec, &app, refresh).await?;
    let mut out = secrets.clone();
    tokens.write_to(&mut out, now);
    Ok(out)
}

// --------------------------------------------------------- loopback server

/// What the browser brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackParams(pub Vec<(String, String)>);

impl CallbackParams {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    pub fn parse_query(q: &str) -> Self {
        Self(
            form_urlencoded::parse(q.trim_start_matches('?').as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect(),
        )
    }
    /// The query of a full redirected URL (pasted by the user).
    pub fn from_url(url: &str) -> Self {
        let q = url.split_once('?').map(|(_, q)| q).unwrap_or("");
        let q = q.split('#').next().unwrap_or("");
        Self::parse_query(q)
    }
}

/// Binds the loopback listener. `localhost` binds 127.0.0.1.
/// `v` with the values of token-like fields (`refresh_token`, `id_token`,
/// a nested `access_token`, secrets, codes) replaced by `"[hidden]"`, at
/// any depth: error messages quote token answers, and those end up in the
/// app, logs and posts' errors.
pub fn scrub_tokens(v: &Value) -> Value {
    fn secret(key: &str) -> bool {
        let k = key.to_ascii_lowercase();
        k.contains("token")
            || k.contains("secret")
            || k.contains("password")
            || k.contains("jwt")
            || k == "code"
            || k == "key"
            || k.ends_with("_key")
            || k.ends_with("key_id")
    }
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let v = if secret(k) && !v.is_object() && !v.is_array() {
                        Value::String("[hidden]".into())
                    } else {
                        scrub_tokens(v)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(scrub_tokens).collect()),
        other => other.clone(),
    }
}

pub(crate) async fn bind(host: &str, port: u16) -> std::io::Result<TcpListener> {
    let ip = if host == "localhost" {
        "127.0.0.1"
    } else {
        host
    };
    TcpListener::bind((ip, port)).await
}

const PAGE_OK: &str = "<!doctype html><meta charset=utf-8><title>Posta</title><body style=\"font-family:system-ui;margin:4em;text-align:center\"><h1>You're signed in</h1><p>You can close this window and go back to Posta.</p>";
const PAGE_ERR: &str = "<!doctype html><meta charset=utf-8><title>Posta</title><body style=\"font-family:system-ui;margin:4em;text-align:center\"><h1>Sign-in did not complete</h1><p>Go back to Posta and try again.</p>";
const PAGE_STATE: &str = "<!doctype html><meta charset=utf-8><title>Posta</title><body style=\"font-family:system-ui;margin:4em;text-align:center\"><h1>This sign-in link is not from this session</h1><p>Start the connection again from Posta.</p>";

/// Serves requests until one arrives on `path` with the expected `state`,
/// then sends its parameters and stops. Requests with another state get an
/// error page and are ignored (they can't be from this session).
pub(crate) fn serve(
    listener: TcpListener,
    path: String,
    state: String,
    tx: oneshot::Sender<CallbackParams>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                continue;
            };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 2048];
            let read = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16 * 1024 {
                                break;
                            }
                        }
                    }
                }
            })
            .await;
            if read.is_err() {
                continue;
            }
            let head = String::from_utf8_lossy(&buf);
            let target = head
                .lines()
                .next()
                .and_then(|l| {
                    let mut it = l.split_whitespace();
                    match (it.next(), it.next()) {
                        (Some("GET"), Some(t)) => Some(t.to_string()),
                        _ => None,
                    }
                })
                .unwrap_or_default();
            let (p, q) = target.split_once('?').unwrap_or((&target, ""));
            if p != path {
                respond(&mut sock, 404, "<h1>Not found</h1>").await;
                continue;
            }
            let params = CallbackParams::parse_query(q);
            if params.get("state") != Some(state.as_str()) {
                respond(&mut sock, 400, PAGE_STATE).await;
                continue;
            }
            let ok = params.get("code").is_some() && params.get("error").is_none();
            respond(
                &mut sock,
                if ok { 200 } else { 400 },
                if ok { PAGE_OK } else { PAGE_ERR },
            )
            .await;
            let _ = tx.send(params);
            return;
        }
    })
}

async fn respond(sock: &mut tokio::net::TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Not Found",
    };
    let msg = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(msg.as_bytes()).await;
    let _ = sock.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_rfc7636_vector() {
        // RFC 7636 appendix B.
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            code_challenge(Pkce::S256, v).unwrap(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(code_challenge(Pkce::None, v), None);
        let hex = code_challenge(Pkce::HexSha256, v).unwrap();
        assert_eq!(hex.len(), 64);
        // TikTok's form is the same digest as hex.
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
            .unwrap();
        assert_eq!(hex, hex::encode(raw));
    }

    #[test]
    fn verifier_is_valid() {
        let v = new_verifier();
        assert_eq!(v.len(), 64);
        assert!(v.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(v, new_verifier());
    }

    #[test]
    fn authorize_url_is_standard() {
        let mut spec = OAuthSpec::new(
            "https://x.example/authorize",
            "https://x.example/token",
            &["tweet.write", "offline.access"],
            Pkce::S256,
            RedirectStyle::LoopbackFixed {
                host: "127.0.0.1".into(),
                port: 8765,
                path: "/callback".into(),
            },
        );
        spec.extra_auth_params
            .push(("prompt".into(), "consent".into()));
        let url = standard_authorize_url(
            &spec,
            &AuthorizeRequest {
                client_id: "abc".into(),
                redirect_uri: "http://127.0.0.1:8765/callback".into(),
                state: "s1".into(),
                code_challenge: Some("ch".into()),
                scope: "tweet.write offline.access".into(),
            },
        );
        assert_eq!(
            url,
            "https://x.example/authorize?response_type=code&client_id=abc&redirect_uri=http%3A%2F%2F127.0.0.1%3A8765%2Fcallback&scope=tweet.write+offline.access&state=s1&code_challenge=ch&code_challenge_method=S256&prompt=consent"
        );
        assert_eq!(
            spec.public_info().redirect_uri,
            "http://127.0.0.1:8765/callback"
        );
    }

    #[test]
    fn token_set_into_secrets_keeps_old_refresh_token() {
        let now = DateTime::from_timestamp(1_000, 0).unwrap();
        let t = TokenSet::from_json(
            json!({"access_token": "a", "refresh_token": "r", "expires_in": "60"}),
        )
        .unwrap();
        let mut s = t.into_secrets(now);
        assert_eq!(s[EXPIRES_AT], json!(1_060));
        let t2 = TokenSet::from_json(json!({"access_token": "b"})).unwrap();
        t2.write_to(&mut s, now);
        assert_eq!(s[ACCESS_TOKEN], json!("b"));
        assert_eq!(s[REFRESH_TOKEN], json!("r"));
        assert!(!s.contains_key(EXPIRES_AT));
        assert!(TokenSet::from_json(json!({"error": "nope"})).is_err());
    }

    #[test]
    fn callback_params_from_pasted_url() {
        let p = CallbackParams::from_url("http://127.0.0.1:1234/callback?code=a%2Bb&state=xyz#_");
        assert_eq!(p.get("code"), Some("a+b"));
        assert_eq!(p.get("state"), Some("xyz"));
    }
}
