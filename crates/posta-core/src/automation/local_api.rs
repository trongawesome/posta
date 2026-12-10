//! The local HTTP API: an optional server, off by default, for scripts and
//! tools on this computer (`docs/HTTP-API.md`).
//!
//! Safety, in the order requests are checked:
//!
//! 1. It listens on `127.0.0.1` only; [`Posta::start_local_api_at`] refuses
//!    any other address (`0.0.0.0`, a LAN address, `::1`).
//! 2. The `Host` header must be `127.0.0.1` or `localhost` (with the port
//!    it listens on, if any): a web page that points its own name at
//!    127.0.0.1 (DNS rebinding) is refused.
//! 3. Any request with an `Origin` header is refused, CORS preflights
//!    included: browsers add it to requests from web pages, and no page is
//!    allowed. Scripts and `curl` don't send it.
//! 4. `Authorization: Bearer <access key>`. The key is made by Posta (244
//!    random bits: two random UUIDs hashed), kept in the keychain, shown
//!    once; it is compared in constant time.
//! 5. The same rules as the MCP server: scheduled posts are checked first
//!    (every problem returned); a request that publishes now or within 15
//!    minutes, changes a post about to go out, schedules again a failed,
//!    needs-review or late post, or deletes a post is answered `409
//!    confirm_required` with a one-time `confirmationToken`, bound to the
//!    request and its body (see [`crate::confirm`]); the same request with
//!    the token goes through. Media from a web address may not reach this
//!    computer or a private network.
//!
//! Bodies are capped (1 MB of JSON, [`super::MAX_URL_MEDIA_BYTES`] for a
//! file), headers must arrive within [`HEADER_TIMEOUT`], a connection idle
//! between requests is closed after [`IDLE_TIMEOUT`], and at most 32
//! connections are served at once: one more gets `503` and is closed. An
//! internal failure (database, files, keychain) answers with a general
//! sentence; the details go to Posta's log only.
//!
//! Differences from Postiz's public API: Postiz authenticates with the
//! organisation's API key over the internet and can connect channels; here
//! the server is reachable from this computer only, and connecting
//! channels or reading tokens is not offered.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN, WWW_AUTHENTICATE};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

use super::fetch::Reach;
use super::{LocalApiChange, LocalApiStatus, MAX_URL_MEDIA_BYTES};
use crate::confirm::{self, Confirmations};
use crate::db;
use crate::types::{
    ChannelOverride, NewPost, PostMode, PostPatch, PostQuery, PostStatus, ThreadItem,
};
use crate::{Error, Posta, Result};

pub const DEFAULT_LOCAL_API_PORT: u16 = 8765;
/// Secret-store key of the access key.
pub const LOCAL_API_TOKEN_KEY: &str = "local-api-token";
const ENABLED_KEY: &str = "local_api_enabled";
const PORT_KEY: &str = "local_api_port";
const MAX_JSON: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
/// Connections over the limit being answered `503` at once; past this they
/// are closed without an answer.
const MAX_BUSY_ANSWERS: usize = 64;
/// Time for a request's headers to arrive, from the connection or from the
/// first byte of a request.
pub const HEADER_TIMEOUT: Duration = Duration::from_secs(5);
/// A kept-alive connection with no request in progress is closed after this.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// The server while it runs.
pub(crate) struct Running {
    addr: SocketAddr,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
    token_hash: Arc<Mutex<Option<[u8; 32]>>>,
}

fn hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn same(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A new access key: `posta_` and 64 hex digits from two random UUIDs
/// hashed together (244 random bits).
fn new_token() -> String {
    let mut h = Sha256::new();
    h.update(uuid::Uuid::new_v4().as_bytes());
    h.update(uuid::Uuid::new_v4().as_bytes());
    format!("posta_{}", hex::encode(h.finalize()))
}

/// Only `127.0.0.1` is accepted.
pub fn check_bind(addr: &str) -> Result<SocketAddr> {
    let a: SocketAddr = addr
        .parse()
        .map_err(|_| Error::Invalid(format!("“{addr}” is not an address and port")))?;
    if a.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
        return Err(Error::Invalid(format!(
            "the local API only listens on 127.0.0.1, this computer, not {}",
            a.ip()
        )));
    }
    Ok(a)
}

impl Posta {
    fn api_settings(&self) -> Result<(bool, u16)> {
        self.db(|c| {
            let enabled = db::get_setting(c, ENABLED_KEY)?.is_some_and(|v| v == "1");
            let port = db::get_setting(c, PORT_KEY)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_LOCAL_API_PORT);
            Ok((enabled, port))
        })
    }

    fn api_token(&self) -> Result<Option<String>> {
        Ok(self
            .inner
            .secrets
            .get(LOCAL_API_TOKEN_KEY)?
            .and_then(|m| m.get("token").and_then(Value::as_str).map(str::to_string)))
    }

    pub async fn local_api_status(&self) -> Result<LocalApiStatus> {
        let (enabled, port) = self.api_settings()?;
        let running = self.inner.automation.api.lock().await;
        Ok(LocalApiStatus {
            enabled,
            port,
            running: running.is_some(),
            address: running.as_ref().map(|r| format!("http://{}", r.addr)),
            error: self.inner.automation.api_error.lock().unwrap().clone(),
            has_token: self.api_token()?.is_some(),
        })
    }

    /// Turns the API on or off and sets its port (1024 to 65535), then
    /// starts or stops it in this process. Turning it on without an access
    /// key makes one, returned once in `token`.
    pub async fn set_local_api(&self, enabled: bool, port: Option<u16>) -> Result<LocalApiChange> {
        if let Some(p) = port
            && p < 1024
        {
            return Err(Error::Invalid("pick a port from 1024 to 65535".into()));
        }
        self.db(|c| {
            db::set_setting(c, ENABLED_KEY, if enabled { "1" } else { "0" })?;
            if let Some(p) = port {
                db::set_setting(c, PORT_KEY, &p.to_string())?;
            }
            Ok(())
        })?;
        let token = if enabled && self.api_token()?.is_none() {
            Some(self.regenerate_local_api_token().await?)
        } else {
            None
        };
        self.changed();
        let status = self.apply_local_api().await?;
        Ok(LocalApiChange { status, token })
    }

    /// Makes a new access key, saves it in the keychain and returns it.
    /// The old key stops working at once.
    pub async fn regenerate_local_api_token(&self) -> Result<String> {
        let token = new_token();
        let mut m = serde_json::Map::new();
        m.insert("token".into(), Value::String(token.clone()));
        self.inner.secrets.set(LOCAL_API_TOKEN_KEY, &m)?;
        if let Some(r) = self.inner.automation.api.lock().await.as_ref() {
            *r.token_hash.lock().unwrap() = Some(hash(&token));
        }
        Ok(token)
    }

    /// Starts or stops the server to match the saved settings. A port that
    /// can't be used is reported in `error`, not as a failure.
    pub async fn apply_local_api(&self) -> Result<LocalApiStatus> {
        self.stop_local_api().await;
        let (enabled, port) = self.api_settings()?;
        let mut err = None;
        if enabled && let Err(e) = self.start_local_api_at(&format!("127.0.0.1:{port}")).await {
            err = Some(e.to_string());
        }
        *self.inner.automation.api_error.lock().unwrap() = err;
        self.local_api_status().await
    }

    /// Starts the server at `addr`, which must be `127.0.0.1:<port>` (port
    /// 0 picks a free one). Returns the address it listens on.
    pub async fn start_local_api_at(&self, addr: &str) -> Result<SocketAddr> {
        let addr = check_bind(addr)?;
        self.stop_local_api().await;
        let listener = TcpListener::bind(addr).await.map_err(|e| {
            Error::Invalid(if e.kind() == std::io::ErrorKind::AddrInUse {
                format!(
                    "port {} is used by another program. Pick another port",
                    addr.port()
                )
            } else {
                format!("could not listen on port {}: {e}", addr.port())
            })
        })?;
        let addr = listener.local_addr()?;
        let token_hash = Arc::new(Mutex::new(self.api_token()?.map(|t| hash(&t))));
        let (stop, mut stop_rx) = watch::channel(false);
        let ctx = Arc::new(Ctx {
            posta: self.clone(),
            port: addr.port(),
            token_hash: token_hash.clone(),
            confirmations: Confirmations::default(),
        });
        let task = tokio::spawn(async move {
            let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
            let busy_slots = Arc::new(Semaphore::new(MAX_BUSY_ANSWERS));
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { continue };
                        let Ok(permit) = slots.clone().try_acquire_owned() else {
                            // Too many connections: say so, then close.
                            if let Ok(p) = busy_slots.clone().try_acquire_owned() {
                                tokio::spawn(async move {
                                    answer_busy(stream).await;
                                    drop(p);
                                });
                            }
                            continue;
                        };
                        let ctx = ctx.clone();
                        let mut stop_rx = stop_rx.clone();
                        tokio::spawn(async move {
                            let activity = Arc::new(Activity::default());
                            let seen = activity.clone();
                            let service = hyper::service::service_fn(move |req| {
                                let ctx = ctx.clone();
                                let working = Working::start(seen.clone());
                                async move {
                                    let r = ctx.handle(req).await;
                                    drop(working);
                                    Ok::<_, Infallible>(r)
                                }
                            });
                            let conn = hyper::server::conn::http1::Builder::new()
                                .timer(TokioTimer::new())
                                .header_read_timeout(HEADER_TIMEOUT)
                                .serve_connection(TokioIo::new(stream), service);
                            tokio::select! {
                                _ = conn => {}
                                _ = stop_rx.changed() => {}
                                _ = activity.idle_for(IDLE_TIMEOUT) => {}
                            }
                            drop(permit);
                        });
                    }
                }
            }
        });
        *self.inner.automation.api.lock().await = Some(Running {
            addr,
            stop,
            task,
            token_hash,
        });
        Ok(addr)
    }

    pub async fn stop_local_api(&self) {
        if let Some(r) = self.inner.automation.api.lock().await.take() {
            let _ = r.stop.send(true);
            let _ = r.task.await;
        }
    }
}

/// Requests in progress on one connection, and when the last one ended.
struct Activity {
    working: std::sync::atomic::AtomicUsize,
    last: Mutex<std::time::Instant>,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            working: Default::default(),
            last: Mutex::new(std::time::Instant::now()),
        }
    }
}

impl Activity {
    /// Resolves once no request has been in progress for `limit`.
    async fn idle_for(&self, limit: Duration) {
        use std::sync::atomic::Ordering;
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let idle = self.last.lock().unwrap().elapsed();
            if self.working.load(Ordering::SeqCst) == 0 && idle >= limit {
                return;
            }
        }
    }
}

/// One request in progress, until dropped.
struct Working(Arc<Activity>);

impl Working {
    fn start(a: Arc<Activity>) -> Self {
        a.working.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Working(a)
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        *self.0.last.lock().unwrap() = std::time::Instant::now();
        self.0
            .working
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Answers `503` on a connection over the limit, then closes it (reading
/// what the client sent for a moment, so the answer isn't lost to a reset).
async fn answer_busy(mut stream: tokio::net::TcpStream) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = json!({ "error": {
        "code": "busy",
        "message": "Posta's local API is serving too many connections. Try again in a moment.",
    }})
    .to_string();
    let head = format!(
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nRetry-After: 1\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let write = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        stream.shutdown().await
    };
    if tokio::time::timeout(Duration::from_secs(1), write)
        .await
        .is_err()
    {
        return;
    }
    let mut sink = [0u8; 4096];
    let drain = async {
        let mut total = 0usize;
        while let Ok(n) = stream.read(&mut sink).await {
            total += n;
            if n == 0 || total > 64 * 1024 {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), drain).await;
}

struct Ctx {
    posta: Posta,
    port: u16,
    token_hash: Arc<Mutex<Option<[u8; 32]>>>,
    confirmations: Confirmations,
}

type Resp = Response<Full<Bytes>>;

fn reply(status: StatusCode, body: Value) -> Resp {
    let mut r = Response::new(Full::new(Bytes::from(body.to_string())));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, "application/json".parse().expect("valid"));
    r
}

fn fail(status: StatusCode, code: &str, message: impl Into<String>) -> Resp {
    let message = crate::error::sentence(&message.into());
    reply(
        status,
        json!({ "error": { "code": code, "message": message } }),
    )
}

fn core_fail(e: &Error) -> Resp {
    let status = match e.code() {
        "not_found" => StatusCode::NOT_FOUND,
        "invalid" | "media_host_required" | "data" => StatusCode::BAD_REQUEST,
        // The platform's answer (addition 0.18: listing, linking, live edits).
        c if c.starts_with("provider_") => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    // Database, file and keychain errors can name paths and internals:
    // the caller gets a general sentence, the log gets the details.
    if matches!(e.code(), "database" | "file" | "keychain" | "data") {
        tracing::error!("local API: {e}");
        return fail(
            status,
            e.code(),
            "something went wrong inside Posta; the details are in Posta's log",
        );
    }
    fail(status, e.code(), e.to_string())
}

impl Ctx {
    /// The confirmation gate (the rule is in [`crate::confirm`]): `None`
    /// lets the request through (no reason, or a token issued for exactly
    /// this action and body, now used up); otherwise `409 confirm_required`
    /// with a new `confirmationToken`.
    fn confirmation(
        &self,
        action: &str,
        args: &Value,
        token: Option<&str>,
        reason: Option<String>,
    ) -> Option<Resp> {
        let reason = reason?;
        if let Some(t) = token
            && self.confirmations.redeem(t, action, args)
        {
            return None;
        }
        let fresh = self.confirmations.issue(action, args);
        let again = if token.is_some() {
            "The confirmationToken given does not fit this request (another request or body, already used, or older than 5 minutes). "
        } else {
            ""
        };
        let message = crate::error::sentence(&format!(
            "{again}Nothing was done: this needs confirming because {reason}. If that is what you want, send the same request again with \"confirmationToken\": \"{fresh}\" (once, within 5 minutes)"
        ));
        Some(reply(
            StatusCode::CONFLICT,
            json!({ "error": {
                "code": "confirm_required",
                "message": message,
                "confirmationToken": fresh,
                "expiresInSeconds": crate::confirm::TOKEN_TTL.as_secs(),
            }}),
        ))
    }
}

macro_rules! core {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(err) => return core_fail(&err),
        }
    };
}

fn ok<T: serde::Serialize>(v: &T) -> Resp {
    reply(
        StatusCode::OK,
        serde_json::to_value(v).unwrap_or(Value::Null),
    )
}

fn query(req: &Request<Incoming>) -> Vec<(String, String)> {
    req.uri()
        .query()
        .map(|q| form_urlencoded::parse(q.as_bytes()).into_owned().collect())
        .unwrap_or_default()
}

fn param<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn time_param(
    q: &[(String, String)],
    key: &str,
) -> std::result::Result<Option<DateTime<Utc>>, Resp> {
    match param(q, key) {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|d| Some(d.with_timezone(&Utc)))
            .map_err(|_| {
                fail(
                    StatusCode::BAD_REQUEST,
                    "invalid",
                    format!("{key} must be a time like 2026-12-24T09:00:00+01:00"),
                )
            }),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateBody {
    channel_ids: Vec<String>,
    content: String,
    #[serde(default)]
    per_channel: HashMap<String, ChannelOverride>,
    #[serde(default)]
    thread: Vec<ThreadItem>,
    #[serde(default)]
    media_ids: Vec<String>,
    #[serde(default)]
    publish_at: Option<DateTime<Utc>>,
    #[serde(default)]
    mode: PostMode,
    /// Accepted for older scripts; has no effect without a token.
    #[serde(default)]
    #[allow(dead_code)]
    confirm: bool,
    #[serde(default)]
    confirmation_token: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum NewStatus {
    Draft,
    Scheduled,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateBody {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    settings: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    media_ids: Option<Vec<String>>,
    #[serde(default)]
    publish_at: Option<DateTime<Utc>>,
    #[serde(default)]
    status: Option<NewStatus>,
    #[serde(default)]
    #[allow(dead_code)]
    confirm: bool,
    #[serde(default)]
    confirmation_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UrlBody {
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LinkBody {
    remote_id: String,
    #[serde(default)]
    confirmation_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NotSentBody {
    status: NewStatus,
    #[serde(default)]
    publish_at: Option<DateTime<Utc>>,
    #[serde(default)]
    confirmation_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditLiveBody {
    content: String,
    #[serde(default)]
    confirmation_token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConfirmBody {
    #[serde(default)]
    #[allow(dead_code)]
    confirm: bool,
    #[serde(default)]
    confirmation_token: Option<String>,
}

impl Ctx {
    /// Host, Origin and the access key, then the route.
    async fn handle(&self, req: Request<Incoming>) -> Resp {
        if !self.host_ok(&req) {
            return fail(
                StatusCode::FORBIDDEN,
                "bad_host",
                "requests must be addressed to 127.0.0.1 or localhost",
            );
        }
        if req.headers().contains_key(ORIGIN) {
            return fail(
                StatusCode::FORBIDDEN,
                "origin_not_allowed",
                "web pages may not call Posta's local API",
            );
        }
        if !self.authorized(&req) {
            let mut r = fail(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "send the access key from Posta's settings as Authorization: Bearer <key>",
            );
            r.headers_mut()
                .insert(WWW_AUTHENTICATE, "Bearer".parse().expect("valid"));
            return r;
        }
        self.route(req).await
    }

    fn host_ok(&self, req: &Request<Incoming>) -> bool {
        let Some(host) = req.headers().get(HOST).and_then(|h| h.to_str().ok()) else {
            return false;
        };
        let (name, port) = match host.rsplit_once(':') {
            Some((n, p)) if !n.ends_with(']') || n.starts_with('[') => (n, Some(p)),
            _ => (host, None),
        };
        let name_ok = name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1";
        let port_ok = port.is_none_or(|p| p.parse::<u16>().ok() == Some(self.port));
        name_ok && port_ok
    }

    fn authorized(&self, req: &Request<Incoming>) -> bool {
        let Some(expected) = *self.token_hash.lock().unwrap() else {
            return false;
        };
        let given = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer "))
            .map(str::trim);
        given.is_some_and(|g| same(&hash(g), &expected))
    }

    async fn json<T: for<'de> Deserialize<'de>>(
        req: Request<Incoming>,
    ) -> std::result::Result<T, Resp> {
        Self::json_and_value(req).await.map(|(t, _)| t)
    }

    /// The body as `T`, and as JSON (what a confirmation token is bound to).
    async fn json_and_value<T: for<'de> Deserialize<'de>>(
        req: Request<Incoming>,
    ) -> std::result::Result<(T, Value), Resp> {
        let bytes = Self::body(req, MAX_JSON).await?;
        let bytes = if bytes.is_empty() {
            Bytes::from_static(b"{}")
        } else {
            bytes
        };
        let bad = |e: serde_json::Error| {
            fail(
                StatusCode::BAD_REQUEST,
                "invalid",
                format!("the request body is not what this endpoint takes: {e}"),
            )
        };
        let value: Value = serde_json::from_slice(&bytes).map_err(bad)?;
        let t = serde_json::from_value(value.clone()).map_err(bad)?;
        Ok((t, value))
    }

    async fn body(req: Request<Incoming>, max: usize) -> std::result::Result<Bytes, Resp> {
        match Limited::new(req.into_body(), max).collect().await {
            Ok(b) => Ok(b.to_bytes()),
            Err(_) => Err(fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!("the request body is larger than {} MB", max / (1024 * 1024)),
            )),
        }
    }

    async fn route(&self, req: Request<Incoming>) -> Resp {
        let p = &self.posta;
        let path = req.uri().path().trim_end_matches('/').to_string();
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let method = req.method().clone();
        match (method, parts.as_slice()) {
            (Method::GET, ["v1"]) => ok(&json!({
                "name": "Posta",
                "version": env!("CARGO_PKG_VERSION"),
            })),
            (Method::GET, ["v1", "channels"]) => ok(&core!(p.channels().await)),
            (Method::GET, ["v1", "scheduler"]) => ok(&core!(p.scheduler_status().await)),
            (Method::GET, ["v1", "free-slot"]) => {
                let q = query(&req);
                let ids: Vec<String> = q
                    .iter()
                    .filter(|(k, _)| k == "channelId")
                    .map(|(_, v)| v.clone())
                    .collect();
                for id in &ids {
                    core!(p.get_channel(id).await);
                }
                let at = core!(p.next_free_slot(&ids).await);
                ok(&json!({ "publishAt": at }))
            }
            (Method::GET, ["v1", "posts"]) => self.list_posts(&req).await,
            (Method::POST, ["v1", "posts"]) => {
                match Self::json_and_value::<CreateBody>(req).await {
                    Ok((b, v)) => self.create_post(b, v).await,
                    Err(r) => r,
                }
            }
            (Method::GET, ["v1", "posts", id]) => ok(&core!(p.get_post(id).await)),
            (Method::PATCH, ["v1", "posts", id]) => {
                let id = id.to_string();
                match Self::json_and_value::<UpdateBody>(req).await {
                    Ok((b, v)) => self.update_post(&id, b, v).await,
                    Err(r) => r,
                }
            }
            (Method::DELETE, ["v1", "posts", id]) => {
                let id = id.to_string();
                let in_query = param(&query(&req), "confirmationToken").map(str::to_string);
                match Self::json::<ConfirmBody>(req).await {
                    Ok(b) => {
                        self.delete_post(&id, in_query.or(b.confirmation_token))
                            .await
                    }
                    Err(r) => r,
                }
            }
            (Method::GET, ["v1", "posts", id, "platform-posts"]) => {
                let q = query(&req);
                let opts = crate::remote::FindOptions {
                    limit: param(&q, "limit").and_then(|l| l.parse().ok()),
                    go_ahead: param(&q, "goAhead") == Some("true"),
                    refresh: param(&q, "refresh") == Some("true"),
                };
                ok(&core!(p.platform_posts(id, opts).await))
            }
            (Method::POST, ["v1", "posts", id, "link"]) => {
                let id = id.to_string();
                match Self::json_and_value::<LinkBody>(req).await {
                    Ok((b, v)) => self.link_post(&id, b, v).await,
                    Err(r) => r,
                }
            }
            (Method::POST, ["v1", "posts", id, "not-sent"]) => {
                let id = id.to_string();
                match Self::json_and_value::<NotSentBody>(req).await {
                    Ok((b, v)) => self.not_sent(&id, b, v).await,
                    Err(r) => r,
                }
            }
            (Method::POST, ["v1", "posts", id, "edit-live"]) => {
                let id = id.to_string();
                match Self::json_and_value::<EditLiveBody>(req).await {
                    Ok((b, v)) => self.edit_live(&id, b, v).await,
                    Err(r) => r,
                }
            }
            (Method::POST, ["v1", "media"]) => {
                match Self::body(req, MAX_URL_MEDIA_BYTES as usize).await {
                    Ok(b) if b.is_empty() => fail(
                        StatusCode::BAD_REQUEST,
                        "invalid",
                        "send the file's bytes as the request body",
                    ),
                    Ok(b) => ok(&core!(p.import_media_bytes(&b, None).await)),
                    Err(r) => r,
                }
            }
            (Method::POST, ["v1", "media", "from-url"]) => match Self::json::<UrlBody>(req).await {
                Ok(b) => ok(&core!(
                    p.upload_media_from_url(&b.url, Reach::PublicOnly).await
                )),
                Err(r) => r,
            },
            (_, ["v1", ..]) => fail(
                StatusCode::NOT_FOUND,
                "not_found",
                "no such endpoint; see docs/HTTP-API.md",
            ),
            _ => fail(StatusCode::NOT_FOUND, "not_found", "the API is under /v1"),
        }
    }

    async fn list_posts(&self, req: &Request<Incoming>) -> Resp {
        let q = query(req);
        let from = match time_param(&q, "from") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let to = match time_param(&q, "to") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let status = match param(&q, "status") {
            None => None,
            Some(s) => match PostStatus::parse(s) {
                Some(s) => Some(s),
                None => {
                    return fail(
                        StatusCode::BAD_REQUEST,
                        "invalid",
                        format!("unknown status “{s}”"),
                    );
                }
            },
        };
        let limit = param(&q, "limit")
            .and_then(|l| l.parse::<usize>().ok())
            .unwrap_or(50)
            .clamp(1, 500);
        let offset = param(&q, "offset")
            .and_then(|l| l.parse().ok())
            .unwrap_or(0);
        let query = PostQuery {
            from,
            to,
            status,
            channel_id: param(&q, "channelId").map(str::to_string),
            roots_only: param(&q, "rootsOnly") == Some("true"),
            tag: param(&q, "tag").map(str::to_string),
            search: param(&q, "search").map(str::to_string),
            needs_attention: param(&q, "needsAttention") == Some("true"),
            newest_first: param(&q, "oldestFirst") != Some("true"),
            limit: Some(limit),
            offset,
        };
        ok(&core!(self.posta.query_posts(&query).await))
    }

    async fn create_post(&self, b: CreateBody, body: Value) -> Resp {
        let p = &self.posta;
        let now = p.now();
        if b.mode == PostMode::Now && b.publish_at.is_some() {
            return fail(
                StatusCode::BAD_REQUEST,
                "invalid",
                "mode \"now\" publishes at once and takes no publishAt",
            );
        }
        if let Some(k) = b.per_channel.keys().find(|k| !b.channel_ids.contains(k)) {
            return fail(
                StatusCode::BAD_REQUEST,
                "invalid",
                format!("perChannel has channel {k}, which is not in channelIds"),
            );
        }
        if let Some(refusal) = self.confirmation(
            "POST /v1/posts",
            &body,
            b.confirmation_token.as_deref(),
            confirm::for_new_post(now, b.mode, b.publish_at, None),
        ) {
            return refusal;
        }
        let new = NewPost {
            channel_ids: b.channel_ids,
            content: b.content,
            per_channel: b.per_channel,
            thread: b.thread,
            media: b.media_ids,
            publish_at: b.publish_at,
            mode: b.mode,
        };
        if new.mode != PostMode::Draft {
            let checks = core!(p.validate_post_all(&new).await);
            let problems: Vec<Value> = checks
                .iter()
                .filter(|c| !c.problems.is_empty())
                .map(|c| json!({ "channelId": c.channel_id, "problems": c.problems }))
                .collect();
            if !problems.is_empty() {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": {
                        "code": "invalid",
                        "message": "Nothing was saved. Fix these problems, or save a draft.",
                        "problems": problems,
                    }}),
                );
            }
        }
        let mut posts = core!(p.create_post(new).await);
        if !b.tags.is_empty()
            && let Some(first) = posts.first().map(|p| p.id.clone())
        {
            core!(p.set_post_tags(&first, b.tags).await);
            for post in posts.iter_mut() {
                *post = core!(p.get_post(&post.id).await);
            }
        }
        reply(StatusCode::CREATED, json!({ "posts": posts }))
    }

    async fn update_post(&self, id: &str, b: UpdateBody, body: Value) -> Resp {
        let p = &self.posta;
        let current = core!(p.get_post(id).await);
        if matches!(
            current.status,
            PostStatus::Published | PostStatus::Publishing
        ) {
            return fail(
                StatusCode::CONFLICT,
                "cannot_change",
                format!(
                    "this post is {} and can't be changed",
                    current.status.as_str()
                ),
            );
        }
        let status = b.status.map(|s| match s {
            NewStatus::Draft => PostStatus::Draft,
            NewStatus::Scheduled => PostStatus::Scheduled,
        });
        let effective_at = b.publish_at.or(current.publish_at);
        if status.unwrap_or(current.status) == PostStatus::Scheduled && effective_at.is_none() {
            return fail(
                StatusCode::BAD_REQUEST,
                "invalid",
                "to schedule this post, give it a publishAt",
            );
        }
        let late = core!(p.late_posts().await)
            .iter()
            .any(|l| l.id == current.id);
        let edit = confirm::PostEdit {
            status_after: status,
            publish_at_after: effective_at,
            changes_anything: b.content.is_some()
                || b.settings.is_some()
                || b.media_ids.is_some()
                || b.publish_at.is_some()
                || status.is_some(),
            deletes_replies: 0,
        };
        if let Some(refusal) = self.confirmation(
            &format!("PATCH /v1/posts/{id}"),
            &body,
            b.confirmation_token.as_deref(),
            confirm::for_post_edit(p.now(), &current, late, &edit),
        ) {
            return refusal;
        }
        let patch = PostPatch {
            content: b.content,
            settings: b.settings.map(Value::Object),
            media: b.media_ids,
            publish_at: b.publish_at,
            status,
        };
        ok(&json!({ "post": core!(p.update_post(id, patch).await) }))
    }

    async fn delete_post(&self, id: &str, token: Option<String>) -> Resp {
        let p = &self.posta;
        let post = core!(p.get_post(id).await);
        if let Some(refusal) = self.confirmation(
            &format!("DELETE /v1/posts/{id}"),
            &json!({}),
            token.as_deref(),
            Some(confirm::for_delete(&post)),
        ) {
            return refusal;
        }
        core!(p.delete_post(id).await);
        ok(&json!({ "deleted": id }))
    }

    /// Connects a post to one already on the platform: always confirmed.
    async fn link_post(&self, id: &str, b: LinkBody, body: Value) -> Resp {
        let p = &self.posta;
        let post = core!(p.get_post(id).await);
        let summary = core!(p.link_summary(id, &b.remote_id).await);
        if let Some(refusal) = self.confirmation(
            &format!("POST /v1/posts/{id}/link"),
            &body,
            b.confirmation_token.as_deref(),
            Some(confirm::for_link(
                &post,
                &summary.platform,
                &summary.url,
                summary.replies_follow,
            )),
        ) {
            return refusal;
        }
        ok(&json!({ "post": core!(p.link_platform_post(id, &b.remote_id).await) }))
    }

    /// "It did not go out": the post-edit rule decides what is confirmed.
    async fn not_sent(&self, id: &str, b: NotSentBody, body: Value) -> Resp {
        let p = &self.posta;
        let current = core!(p.get_post(id).await);
        let status = match b.status {
            NewStatus::Draft => PostStatus::Draft,
            NewStatus::Scheduled => PostStatus::Scheduled,
        };
        if status == PostStatus::Scheduled && b.publish_at.is_none() {
            return fail(
                StatusCode::BAD_REQUEST,
                "invalid",
                "to schedule this post again, give it a publishAt",
            );
        }
        let edit = confirm::PostEdit {
            status_after: Some(status),
            publish_at_after: b.publish_at.or(current.publish_at),
            changes_anything: true,
            deletes_replies: 0,
        };
        if current.status == PostStatus::NeedsReview
            && let Some(refusal) = self.confirmation(
                &format!("POST /v1/posts/{id}/not-sent"),
                &body,
                b.confirmation_token.as_deref(),
                confirm::for_post_edit(p.now(), &current, false, &edit),
            )
        {
            return refusal;
        }
        ok(&json!({ "post": core!(p.mark_not_published(id, status, b.publish_at).await) }))
    }

    /// Changes a live post's text: always confirmed.
    async fn edit_live(&self, id: &str, b: EditLiveBody, body: Value) -> Resp {
        let p = &self.posta;
        let post = core!(p.get_post(id).await);
        if post.status != PostStatus::Published {
            return fail(
                StatusCode::CONFLICT,
                "cannot_change",
                format!(
                    "only a published post can be changed on the platform; this one is {}",
                    post.status.as_str()
                ),
            );
        }
        let provider = core!(p.get_channel(&post.channel_id).await).provider;
        let platform = core!(p.provider(&provider)).info().name;
        if let Some(refusal) = self.confirmation(
            &format!("POST /v1/posts/{id}/edit-live"),
            &body,
            b.confirmation_token.as_deref(),
            Some(confirm::for_live_edit(
                &platform,
                post.release_url.as_deref().unwrap_or_default(),
            )),
        ) {
            return refusal;
        }
        ok(&json!({ "post": core!(p.edit_live_post(id, &b.content).await) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_to_loopback_only() {
        assert!(check_bind("127.0.0.1:8765").is_ok());
        for bad in [
            "0.0.0.0:8765",
            "192.168.1.10:8765",
            "[::1]:8765",
            "[::]:8765",
            "localhost:1",
        ] {
            assert!(check_bind(bad).is_err(), "{bad}");
        }
    }

    /// Review finding: internal errors were returned word for word.
    #[tokio::test]
    async fn internal_errors_stay_in_the_log() {
        let e = Error::Io(std::io::Error::other(
            "/Users/someone/Library/Application Support/posta/posta.db is locked",
        ));
        let r = core_fail(&e);
        assert_eq!(r.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = r.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&body);
        assert!(!body.contains("/Users/someone"), "{body}");
        assert!(body.contains("Posta's log"), "{body}");
        // Errors meant for the caller keep their words.
        let r = core_fail(&Error::Invalid("pick at least one channel".into()));
        let body = r.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("Pick at least one channel"));
    }

    #[test]
    fn tokens_are_long_and_different() {
        let a = new_token();
        assert!(a.starts_with("posta_") && a.len() == 70);
        assert_ne!(a, new_token());
        assert!(same(&hash(&a), &hash(&a)));
        assert!(!same(&hash(&a), &hash("x")));
    }
}
