//! Mastodon: text, media upload (v2 media API with processing poll),
//! threads as replies. Every status POST carries an `Idempotency-Key` (the
//! Posta post id), so Mastodon itself drops a duplicate if the same post is
//! ever sent twice.
//!
//! Connecting (addition 0.18), two ways:
//!
//! - **Sign in on your server** (`Posta::begin_server_connect`, Postiz's
//!   `externalUrl` flow): the person types the server's address; Posta
//!   registers itself there (`POST /api/v1/apps`, client name "Posta", the
//!   loopback redirect and [`SCOPES`]), keeps the client id and secret per
//!   server and reuses them, opens `/oauth/authorize`, takes the code on
//!   the loopback listener, exchanges it at `/oauth/token` (PKCE `S256`
//!   when `/.well-known/oauth-authorization-server` lists it, else the
//!   plain code flow with `state`) and checks the account with
//!   `/api/v1/accounts/verify_credentials`. Removing the channel revokes
//!   the token (`POST /oauth/revoke`).
//! - **A pasted access token** (`connect`, the fields), kept for servers
//!   where registering apps is closed.
//!
//! The redirect is `http://127.0.0.1:8724/mastodon/callback`, on a fixed
//! port like X's: the registration is reused on later sign-ins, and
//! Mastodon compares the redirect with the registered one exactly. (Its
//! OAuth library may accept any port on a loopback address, RFC 8252 7.3,
//! but Posta does not rely on that.) Posta registers again when the
//! redirect or the permissions change.
//!
//! Every request of the sign-in (registration, discovery, token, account,
//! revoke) goes through the automation network guard
//! ([`crate::automation::fetch`]): `https://` only, public internet
//! addresses only (the name is resolved once and the connection pinned to
//! the address checked), no redirects, answers capped at 1 MB. So a typed
//! address can't make Posta reach this computer or the local network.
//!
//! Statistics (additions 0.14): a post's favourites, boosts, replies and
//! quotes from `GET /api/v1/statuses/{id}` (Postiz `dynamicPostAnalytics`,
//! mastodon.provider.ts:622-683), and the account's follower, following
//! and post counts from `GET /api/v1/accounts/verify_credentials` (the
//! request `connect` already makes; `followers_count`, `following_count`,
//! `statuses_count` of Mastodon's Account entity; Postiz has no Mastodon
//! channel statistics). Postiz reads the status without a token because
//! its token has write scopes only; Posta's pasted token has read access
//! (the setup asks for it), so it is sent, and followers-only posts work.

use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Method, Url};
use serde_json::{Value, json};

use super::http::{Classified, Effect, HttpClient};
use super::{
    AccountDetails, AppCredentials, Connected, MediaFile, OAuthSpec, OutgoingPost, Pkce, Provider,
    ProviderError, RedirectStyle, Release, RemotePost, ReplyTo, Secrets, ServerSignIn, TokenSet,
    field, parse_time, str_of,
};
use super::{ProviderContext, insights};
use crate::analytics::{Aggregation, AnalyticsError, AnalyticsMetric, AnalyticsSupport};
use crate::automation::fetch;
use crate::oauth;
use crate::types::{
    AuthKind, FieldKind, FieldSpec, Fields, LiveEditInfo, PlatformPostsInfo, ProviderInfo,
    ServerSignInInfo,
};

pub const MAX_LENGTH: usize = 500;
pub const MAX_MEDIA: usize = 4;
const MEDIA_POLLS: usize = 30;
/// The largest file the relay sends to Mastodon: a multipart upload is
/// held in the Worker's memory (128 MB) while it is sent.
const RELAY_MAX_FILE: u64 = 40 * 1024 * 1024;
const MEDIA_POLL_WAIT: Duration = Duration::from_secs(2);
/// Ranges offered: TikTok's, since every value is a count as of now.
pub const ANALYTICS_DAYS: &[u32] = &[7, 30];

/// The permissions Posta asks for when it signs in, and no more: post
/// (`write:statuses`), upload pictures and videos (`write:media`), read the
/// account (`read:accounts`: the sign-in check and the follower counts on
/// the Analytics screen) and read statuses (`read:statuses`: a post's
/// favourites, boosts and replies). Posta reads no notifications: mentions
/// are not searched and Mastodon has no plugs.
pub const SCOPES: &[&str] = &[
    "read:accounts",
    "read:statuses",
    "write:statuses",
    "write:media",
];
/// The loopback port the server sends the browser back to (X uses 8723).
pub const REDIRECT_PORT: u16 = 8724;
pub const REDIRECT_PATH: &str = "/mastodon/callback";
/// The app name the server shows on its sign-in page.
pub const CLIENT_NAME: &str = "Posta";
/// The most a sign-in answer may weigh.
pub const MAX_ANSWER_BYTES: u64 = 1024 * 1024;
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Mastodon {
    http: HttpClient,
    redirect: RedirectStyle,
    /// Tests only: servers on this computer over `http://` (stand-in
    /// servers). Never set by the app, the CLI or the MCP server.
    allow_local: bool,
}

impl Mastodon {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            redirect: RedirectStyle::LoopbackFixed {
                host: "127.0.0.1".into(),
                port: REDIRECT_PORT,
                path: REDIRECT_PATH.into(),
            },
            allow_local: false,
        }
    }

    /// Another redirect (tests use a free port instead of 8724).
    pub fn with_redirect(mut self, r: RedirectStyle) -> Self {
        self.redirect = r;
        self
    }

    /// Tests only: lets the sign-in reach a stand-in server on this
    /// computer (`http://127.0.0.1:<port>`). Every other address is checked
    /// as strictly as ever.
    #[doc(hidden)]
    pub fn allow_local_servers_for_tests(mut self) -> Self {
        self.allow_local = true;
        self
    }

    fn redirect_uri(&self) -> String {
        match &self.redirect {
            RedirectStyle::LoopbackFixed { host, port, path } => {
                format!("http://{host}:{port}{path}")
            }
            RedirectStyle::LoopbackAny { host, path } => format!("http://{host}:*{path}"),
            RedirectStyle::Bounce { url, .. } => url.clone(),
        }
    }

    /// One sign-in request through the network guard: public addresses
    /// only (unless `allow_local`), no redirects, the answer capped.
    async fn guarded(
        &self,
        method: Method,
        url: &str,
        headers: &[(&str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<fetch::Response, ProviderError> {
        let host = Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_default();
        let limits = fetch::Limits {
            max_bytes: MAX_ANSWER_BYTES,
            timeout: SIGN_IN_TIMEOUT,
            reach: if self.allow_local {
                fetch::Reach::Any
            } else {
                fetch::Reach::PublicOnly
            },
            follow_redirects: false,
        };
        let mut all = vec![("Accept", "application/json".to_string())];
        all.extend(headers.iter().map(|(k, v)| (*k, v.clone())));
        let r = fetch::request(method, url, &all, body, &limits)
            .await
            .map_err(|e| {
                let m = e.to_string();
                ProviderError::BadBody(if m.contains("larger than") {
                    format!("{host} sent a much larger answer than a Mastodon server does")
                } else {
                    m
                })
            })?;
        if (300..400).contains(&r.status) {
            return Err(ProviderError::BadBody(format!(
                "{host} sent Posta to another address. {REDIRECTED}"
            )));
        }
        Ok(r)
    }

    /// Whether the server offers PKCE (`S256` in
    /// `/.well-known/oauth-authorization-server`, Mastodon 4.3 and later).
    /// No document, or one without it: the plain code flow with `state`.
    async fn discover_pkce(&self, base: &str) -> Result<Pkce, ProviderError> {
        let r = self
            .guarded(
                Method::GET,
                &format!("{base}/.well-known/oauth-authorization-server"),
                &[],
                None,
            )
            .await;
        let r = match r {
            Ok(r) => r,
            // A redirect only means "no document here".
            Err(ProviderError::BadBody(m)) if m.ends_with(REDIRECTED) => return Ok(Pkce::None),
            Err(e) => return Err(e),
        };
        if r.status != 200 {
            return Ok(Pkce::None);
        }
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let s256 = v["code_challenge_methods_supported"]
            .as_array()
            .is_some_and(|a| a.iter().any(|m| m.as_str() == Some("S256")));
        Ok(if s256 { Pkce::S256 } else { Pkce::None })
    }

    /// `POST /api/v1/apps`: registers Posta on the server.
    async fn register_app(
        &self,
        base: &str,
        redirect_uri: &str,
        scopes: &str,
    ) -> Result<Fields, ProviderError> {
        let host = host_of(base);
        let body = json!({
            "client_name": CLIENT_NAME,
            "redirect_uris": redirect_uri,
            "scopes": scopes,
        });
        let r = self
            .guarded(
                Method::POST,
                &format!("{base}/api/v1/apps"),
                &[("Content-Type", "application/json".into())],
                Some(serde_json::to_vec(&body).unwrap_or_default()),
            )
            .await?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let id = v["client_id"].as_str().filter(|s| !s.is_empty());
        let secret = v["client_secret"].as_str().filter(|s| !s.is_empty());
        match (r.status, id, secret) {
            (200..=299, Some(id), Some(secret)) => {
                let mut f = Fields::new();
                f.insert("client_id".into(), json!(id));
                f.insert("client_secret".into(), json!(secret));
                f.insert("instanceUrl".into(), json!(base));
                f.insert("redirect_uri".into(), json!(redirect_uri));
                f.insert("scopes".into(), json!(scopes));
                Ok(f)
            }
            (200..=299, ..) => Err(ProviderError::BadBody(format!(
                "{host} does not look like a Mastodon server: it did not register Posta. Check the address, or {USE_TOKEN}"
            ))),
            (status, ..) => Err(ProviderError::BadBody(format!(
                "{host} did not let Posta register ({}). Some servers close this to new apps. {USE_TOKEN_SENTENCE}",
                answer_detail(&r.body, status)
            ))),
        }
    }

    /// Whether the server still knows a saved registration. Mastodon
    /// deletes registrations nobody signed in with (and those whose tokens
    /// were all revoked) after a while, and its sign-in page would then
    /// only say "unknown client". Checked as Mastodon documents it
    /// (https://docs.joinmastodon.org/client/token/#app): an app token
    /// (`grant_type=client_credentials`), revoked again at once. A server
    /// that refuses the client (401, `invalid_client`) no longer knows it;
    /// any other answer (a server without that grant) keeps it.
    async fn still_registered(&self, base: &str, saved: &Fields) -> Result<bool, ProviderError> {
        let s = |k: &str| {
            saved
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let (id, secret) = (s("client_id"), s("client_secret"));
        let form = |pairs: &[(&str, &str)]| {
            let mut f = form_urlencoded::Serializer::new(String::new());
            for (k, v) in pairs {
                f.append_pair(k, v);
            }
            f.finish().into_bytes()
        };
        let headers = [("Content-Type", "application/x-www-form-urlencoded".to_string())];
        let r = self
            .guarded(
                Method::POST,
                &format!("{base}/oauth/token"),
                &headers,
                Some(form(&[
                    ("grant_type", "client_credentials"),
                    ("client_id", &id),
                    ("client_secret", &secret),
                    ("scope", SCOPES[0]),
                ])),
            )
            .await?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if r.status == 401 || v["error"].as_str() == Some("invalid_client") {
            return Ok(false);
        }
        if let Some(token) = v["access_token"].as_str() {
            // Best effort: the app token is not needed.
            let _ = self
                .guarded(
                    Method::POST,
                    &format!("{base}/oauth/revoke"),
                    &headers,
                    Some(form(&[
                        ("client_id", &id),
                        ("client_secret", &secret),
                        ("token", token),
                    ])),
                )
                .await;
        }
        Ok(true)
    }

    /// `GET /api/v1/accounts/verify_credentials` with a new token.
    async fn verify(&self, base: &str, token: &str) -> Result<Value, ProviderError> {
        let host = host_of(base);
        let r = self
            .guarded(
                Method::GET,
                &format!("{base}/api/v1/accounts/verify_credentials"),
                &[("Authorization", format!("Bearer {token}"))],
                None,
            )
            .await?;
        if !(200..300).contains(&r.status) {
            return Err(ProviderError::BadBody(format!(
                "{host} did not accept the new sign-in ({}). Try again",
                answer_detail(&r.body, r.status)
            )));
        }
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if v["id"].as_str().is_none() {
            return Err(ProviderError::BadBody(format!(
                "{host} did not return the account"
            )));
        }
        Ok(v)
    }

    async fn upload(
        &self,
        base: &str,
        token: &str,
        m: &MediaFile,
    ) -> Result<String, ProviderError> {
        let bytes = tokio::fs::read(&m.path).await.map_err(|e| {
            ProviderError::BadBody(format!("could not read media {}: {e}", m.path.display()))
        })?;
        let file_name = m
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload".into());
        let url = format!("{base}/api/v2/media");
        let resp = self
            .http
            .send(Effect::Safe, classify, |c| {
                let part = reqwest::multipart::Part::bytes(bytes.clone())
                    .file_name(file_name.clone())
                    .mime_str(&m.mime)
                    .expect("valid mime");
                let mut form = reqwest::multipart::Form::new().part("file", part);
                if let Some(alt) = &m.alt {
                    form = form.text("description", alt.clone());
                }
                c.post(&url).bearer_auth(token).multipart(form)
            })
            .await?;
        let v: Value = resp.json().map_err(|e| {
            ProviderError::BadBody(format!("unexpected media response from Mastodon: {e}"))
        })?;
        let id = v
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::BadBody("Mastodon did not return a media id".into()))?
            .to_string();

        // 202 means the server is still processing; GET answers 206 until done.
        if resp.status == 202 {
            let url = format!("{base}/api/v1/media/{id}");
            let mut ready = false;
            for _ in 0..MEDIA_POLLS {
                self.http.pause(MEDIA_POLL_WAIT).await;
                let r = self
                    .http
                    .send(Effect::Safe, classify, |c| c.get(&url).bearer_auth(token))
                    .await?;
                if r.status == 200 {
                    ready = true;
                    break;
                }
            }
            if !ready {
                return Err(ProviderError::Retryable(
                    "Mastodon is still processing the media".into(),
                ));
            }
        }
        Ok(id)
    }

    /// One statistics read with the channel's token (no retries).
    async fn stats_get(&self, secrets: &Secrets, path: &str) -> Result<Value, AnalyticsError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let url = format!("{base}{path}");
        insights::read(&self.http, "Mastodon", stats_pre, classify, |c| {
            c.get(&url).bearer_auth(&token)
        })
        .await
    }

    async fn post(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: Option<&str>,
        scheduled_for: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<Release, ProviderError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let mut media_ids = Vec::new();
        for m in &post.media {
            media_ids.push(self.upload(&base, &token, m).await?);
        }
        let visibility = post
            .settings
            .get("visibility")
            .and_then(Value::as_str)
            .unwrap_or("public");
        let mut body = json!({
            "status": post.content,
            "visibility": visibility,
        });
        if !media_ids.is_empty() {
            body["media_ids"] = json!(media_ids);
        }
        if let Some(id) = reply_to {
            body["in_reply_to_id"] = json!(id);
        }
        // Held by Mastodon until then (addition 0.19): the answer is a
        // `ScheduledStatus`, which has no address until it is published.
        if let Some(at) = scheduled_for {
            body["scheduled_at"] =
                json!(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        }
        let url = format!("{base}/api/v1/statuses");
        // Mastodon keeps the status made with an `Idempotency-Key` (for about
        // an hour, per account) and answers it again for a repeat. The key is
        // Posta's post id, stored with the post, so it is the same for every
        // attempt and after a restart; a plug reply sends its own id. A
        // repeat is still never sent after a 5xx or a broken connection: the
        // first request may still be running, and the key is saved only when
        // it ends.
        let v: Value = self
            .http
            .send_json(Effect::PublishDeduplicated, classify, |c| {
                c.post(&url)
                    .bearer_auth(&token)
                    .header("Idempotency-Key", &post.post_id)
                    .json(&body)
            })
            .await?;
        let id = v.get("id").and_then(Value::as_str);
        let Some(id) = id else {
            return Err(ProviderError::Unknown(
                "Mastodon accepted the post but did not return its id".into(),
            ));
        };
        if scheduled_for.is_some() {
            return Ok(Release {
                id: id.into(),
                url: String::new(),
                meta: json!({ "scheduled": true }),
            });
        }
        Ok(Release {
            id: id.into(),
            url: v
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            meta: Value::Null,
        })
    }
}

fn secret(s: &Secrets, key: &str) -> Result<String, ProviderError> {
    s.get(key)
        .and_then(Value::as_str)
        .map(|v| v.trim_end_matches('/').to_string())
        .ok_or_else(|| ProviderError::Disconnected(format!("stored sign-in is missing `{key}`")))
}

/// `check_server_address`'s words as a sentence of their own.
fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

const REDIRECTED: &str =
    "Type your server's address as your browser shows it when you are signed in";
const USE_TOKEN: &str = "connect with an access token instead (Advanced)";
const USE_TOKEN_SENTENCE: &str = "Connect with an access token instead (Advanced)";

/// `https://host` -> `host`.
fn host_of(base: &str) -> &str {
    base.split("://")
        .nth(1)
        .unwrap_or(base)
        .trim_end_matches('/')
}

/// The channel's account from Mastodon's Account entity.
fn account_details(base: &str, v: &Value) -> Result<AccountDetails, ProviderError> {
    let id = v
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::BadBody("Mastodon did not return an account".into()))?;
    let username = v.get("username").and_then(Value::as_str).unwrap_or(id);
    let display = v
        .get("display_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(username);
    Ok(AccountDetails {
        external_id: format!("{}:{id}", host_of(base)),
        name: display.into(),
        username: Some(username.into()),
        avatar_url: v.get("avatar").and_then(Value::as_str).map(String::from),
    })
}

/// The server's error in a few words: its JSON message, else the HTTP
/// status. Never the raw page (a web server's HTML error page says
/// nothing to a person) and never a token.
fn answer_detail(body: &[u8], status: u16) -> String {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| super::http::json_message(&oauth::scrub_tokens(&v).to_string()))
        .map(|m| m.chars().take(200).collect())
        .unwrap_or_else(|| format!("HTTP {status}"))
}

/// Checks the server address the person typed and returns `https://host`.
///
/// Accepted: a host name (`mastodon.social`), the same with `https://`
/// and a final `/`, or a handle (`@me@mastodon.social`). Refused: any
/// other scheme, a user name or password, a port, a path, a query or a
/// fragment, an IP address, and names of this computer or the local
/// network (`localhost`, names without a dot, `.local`, `.lan`, ...).
/// Where the name points is checked when Posta connects (the network
/// guard refuses loopback, private and link-local addresses).
/// `allow_local` (tests only) also accepts `http://127.0.0.1:<port>` and
/// `http://localhost:<port>`.
pub fn check_server_address(input: &str, allow_local: bool) -> Result<String, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("enter your server's address, for example mastodon.social".into());
    }
    // A handle: `@me@mastodon.social` or `me@mastodon.social`.
    let candidate = if !raw.contains("://") && !raw.contains('/') && raw.contains('@') {
        format!("https://{}", raw.rsplit('@').next().unwrap_or_default())
    } else if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let bad = || {
        format!(
            "“{raw}” is not a server address. Type only the server's name, for example mastodon.social"
        )
    };
    let url = Url::parse(&candidate).map_err(|_| bad())?;
    let local_test =
        allow_local && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if url.scheme() != "https" && !(local_test && url.scheme() == "http") {
        return Err(format!(
            "Posta signs in to servers over https:// only, not {}:",
            url.scheme()
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the server address can't contain a user name or password".into());
    }
    if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
        return Err(
            "type only the server's name, without a path or anything after it (for example mastodon.social)"
                .into(),
        );
    }
    if local_test {
        return Ok(url.as_str().trim_end_matches('/').to_string());
    }
    if url.port().is_some() {
        return Err("the server address can't contain a port".into());
    }
    let host = url.host_str().ok_or_else(bad)?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<IpAddr>().is_ok() {
        return Err(
            "type the server's name (for example mastodon.social), not an IP address".into(),
        );
    }
    if fetch::is_local_host(bare) {
        return Err(format!(
            "{bare} is a name on this computer or a local network. Posta signs in only to servers on the internet"
        ));
    }
    Ok(format!("https://{}", bare.trim_end_matches('.')))
}

/// Postiz's Mastodon `handleErrors`, plus: a pasted token can't be refreshed,
/// so a 401 means the channel must be reconnected.
fn classify(body: &str, status: u16) -> Option<Classified> {
    if body.contains("Your login is currently disabled") {
        return Some(Classified::Disconnect(
            "Your login is currently disabled".into(),
        ));
    }
    if body.contains("not finished processing") {
        return Some(Classified::BadBody(
            "The media was still processing when the post was published, please try again".into(),
        ));
    }
    if body.contains("could not be found") {
        return Some(Classified::BadBody(
            "The uploaded media expired before the post was published, please post again".into(),
        ));
    }
    if status == 401 {
        return Some(Classified::Disconnect(
            "Mastodon rejected the access token; reconnect the channel".into(),
        ));
    }
    None
}

/// Statistics classes: HTTP 429 is a rate limit; 403 is a token without
/// read access ("This action is outside the authorized scopes").
fn stats_pre(_body: &str, status: u16) -> Option<insights::Kind> {
    match status {
        429 => Some(insights::Kind::RateLimit),
        403 => Some(insights::Kind::Permission),
        _ => None,
    }
}

fn classify_connect(body: &str, status: u16) -> Option<Classified> {
    if status == 401 || status == 403 {
        return Some(Classified::BadBody(
            "Mastodon rejected the access token; check it and the instance address".into(),
        ));
    }
    classify(body, status)
}

/// Registration hook for the `providers!` list.
pub fn register(env: &super::ProviderEnv) -> Option<std::sync::Arc<dyn Provider>> {
    Some(std::sync::Arc::new(Mastodon::new(env.http.clone())))
}

#[async_trait]
impl Provider for Mastodon {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "mastodon".into(),
            name: "Mastodon".into(),
            auth_kind: AuthKind::Fields,
            fields: vec![
                FieldSpec::new(
                    "instanceUrl",
                    "Instance address",
                    FieldKind::Text,
                    Some("for example https://mastodon.social"),
                ),
                FieldSpec::new(
                    "accessToken",
                    "Access token",
                    FieldKind::Password,
                    Some("Preferences > Development > New application, with read and write scopes"),
                ),
            ],
            max_length: MAX_LENGTH,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    /// No search: Postiz's Mastodon provider has no `mention`.
    fn mention_hint(&self) -> Option<String> {
        Some("Posta can't search Mastodon accounts. Type @user@server; it goes out as you wrote it.".into())
    }

    fn max_concurrent(&self) -> usize {
        // Postiz: Mastodon limits are per user, not per app.
        10
    }

    /// Mastodon counts characters (the core checks the limit).
    fn length_rule(&self) -> String {
        "Unicode characters (code points)".into()
    }

    fn text_length(&self, text: &str) -> usize {
        text.chars().count()
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        if post.media.len() > MAX_MEDIA {
            return Err(crate::messages::Msg::MastodonTooManyMedia { max: MAX_MEDIA }.into());
        }
        if post.content.trim().is_empty() && post.media.is_empty() {
            return Err(crate::messages::Msg::PostEmpty.into());
        }
        Ok(())
    }

    /// A pasted access token. The address is checked like the sign-in's
    /// ([`check_server_address`]) and the token tried through the same
    /// network guard (public addresses only, no redirects), so a typed
    /// address can't make Posta reach this computer or the local network.
    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let base = check_server_address(field(fields, "instanceUrl")?, self.allow_local)
            .map_err(|m| ProviderError::BadBody(capitalized(&m)))?;
        let token = field(fields, "accessToken")?.trim().to_string();
        let r = self
            .guarded(
                Method::GET,
                &format!("{base}/api/v1/accounts/verify_credentials"),
                &[("Authorization", format!("Bearer {token}"))],
                None,
            )
            .await?;
        let body = String::from_utf8_lossy(&r.body);
        if !(200..300).contains(&r.status) {
            return Err(ProviderError::BadBody(
                match classify_connect(&body, r.status) {
                    Some(
                        Classified::BadBody(m)
                        | Classified::Disconnect(m)
                        | Classified::Retry(m)
                        | Classified::Unclear(m)
                        | Classified::RefreshToken(m),
                    ) => m,
                    None => format!(
                        "{} did not accept the access token ({})",
                        host_of(&base),
                        answer_detail(&r.body, r.status)
                    ),
                },
            ));
        }
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let account = account_details(&base, &v)?;
        let mut secrets = Secrets::new();
        secrets.insert("instanceUrl".into(), json!(base));
        secrets.insert("accessToken".into(), json!(token));
        Ok(Connected { account, secrets })
    }

    // ------------------------------------------------- sign in per server

    fn server_sign_in(&self) -> Option<ServerSignInInfo> {
        Some(ServerSignInInfo {
            scopes: SCOPES.iter().map(|s| s.to_string()).collect(),
            redirect_uri: self.redirect_uri(),
            example: "mastodon.social".into(),
        })
    }

    fn check_server(&self, input: &str) -> Result<String, String> {
        check_server_address(input, self.allow_local)
    }

    /// Reuses the saved registration when it was made for this server,
    /// redirect and permissions; registers Posta again otherwise.
    async fn prepare_server_sign_in(
        &self,
        _ctx: &ProviderContext,
        server: &str,
        saved: Option<&Fields>,
    ) -> Result<ServerSignIn, ProviderError> {
        let base = server.trim_end_matches('/').to_string();
        let redirect_uri = self.redirect_uri();
        let scopes = SCOPES.join(" ");
        let pkce = self.discover_pkce(&base).await?;
        let s = |f: &Fields, k: &str| f.get(k).and_then(Value::as_str).map(String::from);
        let reusable = saved.filter(|f| {
            s(f, "client_id").is_some_and(|v| !v.is_empty())
                && s(f, "client_secret").is_some_and(|v| !v.is_empty())
                && s(f, "instanceUrl").as_deref() == Some(base.as_str())
                && s(f, "redirect_uri").as_deref() == Some(redirect_uri.as_str())
                && s(f, "scopes").as_deref() == Some(scopes.as_str())
        });
        let known = match reusable {
            Some(f) => self.still_registered(&base, f).await?,
            None => false,
        };
        let fields = match reusable {
            Some(f) if known => f.clone(),
            _ => self.register_app(&base, &redirect_uri, &scopes).await?,
        };
        let spec = OAuthSpec::new(
            &format!("{base}/oauth/authorize"),
            &format!("{base}/oauth/token"),
            SCOPES,
            pkce,
            self.redirect.clone(),
        );
        Ok(ServerSignIn {
            spec,
            app: AppCredentials { fields },
        })
    }

    /// `POST /oauth/token` through the network guard. A server that no
    /// longer knows the registration (`invalid_client`) answers
    /// `Disconnected`, so the core forgets it and registers again next
    /// time.
    async fn exchange_code(
        &self,
        _ctx: &ProviderContext,
        spec: &OAuthSpec,
        app: &AppCredentials,
        code: &str,
        code_verifier: Option<&str>,
        redirect_uri: &str,
    ) -> Result<TokenSet, ProviderError> {
        let host = Url::parse(&spec.token_url)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_default();
        let body = {
            let mut form = form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("client_id", app.client_id())
                .append_pair("client_secret", app.client_secret().unwrap_or_default())
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("scope", &spec.scopes.join(" "));
            if let Some(v) = code_verifier {
                form.append_pair("code_verifier", v);
            }
            form.finish().into_bytes()
        };
        let r = self
            .guarded(
                Method::POST,
                &spec.token_url,
                &[("Content-Type", "application/x-www-form-urlencoded".into())],
                Some(body),
            )
            .await?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if r.status == 401 || v["error"].as_str() == Some("invalid_client") {
            return Err(ProviderError::Disconnected(format!(
                "{host} no longer knows Posta's registration ({}). Start again: Posta registers again",
                answer_detail(&r.body, r.status)
            )));
        }
        if !(200..300).contains(&r.status) {
            return Err(ProviderError::BadBody(format!(
                "{host} refused the sign-in ({}). Start again",
                answer_detail(&r.body, r.status)
            )));
        }
        TokenSet::from_json(v)
    }

    /// Checks the account with the new token and keeps the server's
    /// address, the token, the permissions granted and the registration
    /// (to revoke the token when the channel is removed).
    async fn oauth_connect(
        &self,
        _ctx: &ProviderContext,
        app: &AppCredentials,
        tokens: TokenSet,
    ) -> Result<Connected, ProviderError> {
        let base = app
            .get("instanceUrl")
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or_else(|| ProviderError::BadBody("the sign-in lost the server address".into()))?;
        let v = self.verify(&base, &tokens.access_token).await?;
        let account = account_details(&base, &v)?;
        let granted: Vec<String> = tokens
            .scope
            .as_deref()
            .unwrap_or_default()
            .split([' ', ','])
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        let mut secrets = Secrets::new();
        secrets.insert("instanceUrl".into(), json!(base));
        secrets.insert(oauth::ACCESS_TOKEN.into(), json!(tokens.access_token));
        if !granted.is_empty() {
            secrets.insert(super::GRANTED_SCOPES.into(), json!(granted));
        }
        let mut app_fields = Fields::new();
        for k in ["client_id", "client_secret", "instanceUrl"] {
            if let Some(v) = app.fields.get(k) {
                app_fields.insert(k.into(), v.clone());
            }
        }
        secrets.insert(oauth::APP.into(), Value::Object(app_fields));
        Ok(Connected { account, secrets })
    }

    /// Mastodon documents token revocation: `POST /oauth/revoke` with
    /// `client_id`, `client_secret` and `token`
    /// (https://docs.joinmastodon.org/methods/oauth/#revoke). A channel
    /// connected with a pasted token has no registration to revoke with.
    fn supports_revoke(&self) -> bool {
        true
    }

    async fn revoke(&self, _ctx: &ProviderContext, secrets: &Secrets) -> Result<(), ProviderError> {
        let app = AppCredentials::from_secrets(secrets).ok_or_else(|| {
            ProviderError::BadBody(
                "this channel was connected with a pasted access token, which Posta can't end. Delete the application you made for Posta in Mastodon under Preferences, then Development".into(),
            )
        })?;
        let base = secret(secrets, "instanceUrl")?;
        let host = host_of(&base).to_string();
        let token = secret(secrets, oauth::ACCESS_TOKEN)?;
        let body = {
            let mut form = form_urlencoded::Serializer::new(String::new());
            form.append_pair("client_id", app.client_id())
                .append_pair("client_secret", app.client_secret().unwrap_or_default())
                .append_pair("token", &token);
            form.finish().into_bytes()
        };
        let r = self
            .guarded(
                Method::POST,
                &format!("{base}/oauth/revoke"),
                &[("Content-Type", "application/x-www-form-urlencoded".into())],
                Some(body),
            )
            .await?;
        if !(200..300).contains(&r.status) {
            return Err(ProviderError::BadBody(format!(
                "{host} did not end Posta's access ({}). Remove Posta in Mastodon under Preferences, then Account, then Authorized apps",
                answer_detail(&r.body, r.status)
            )));
        }
        Ok(())
    }

    async fn publish(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        self.post(secrets, post, None, None).await
    }

    /// With `ctx.scheduled_for()`, Mastodon holds the post (`scheduled_at`).
    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<super::PublishResult, ProviderError> {
        self.post(secrets, post, None, ctx.scheduled_for())
            .await
            .map(super::PublishResult::Done)
    }

    /// Mastodon holds scheduled statuses itself: `scheduled_at` must be at
    /// least 5 minutes ahead (6 here, for the time the request takes). No
    /// documented upper bound; a year is Posta's.
    fn platform_scheduling(&self) -> Option<crate::types::PlatformScheduling> {
        Some(crate::types::PlatformScheduling {
            min_lead_minutes: 6,
            max_lead_minutes: 365 * 24 * 60,
        })
    }

    /// Relay plan for threads (single posts are held by Mastodon): the
    /// same `POST /api/v1/statuses` as `post`, with the same
    /// `Idempotency-Key`, each reply on the previous post's id.
    fn relay_plan(
        &self,
        input: &crate::relay::plan::RelayInput,
    ) -> Result<crate::relay::plan::RelayParts, String> {
        use crate::relay::plan::*;
        if input.posts.len() < 2 {
            return Err(crate::messages::Msg::RelayHeldByPlatform {
                platform: "Mastodon".into(),
            }
            .into());
        }
        input.media_allowed()?;
        if input
            .posts
            .iter()
            .flat_map(|p| &p.media)
            .any(|m| m.size > RELAY_MAX_FILE)
        {
            return Err(crate::messages::Msg::RelayMediaTooBig {
                platform: "Mastodon".into(),
                limit: "40 MB".into(),
            }
            .into());
        }
        let mut parts = RelayParts::default();
        let base = secret(input.secrets, "instanceUrl").map_err(|e| e.to_string())?;
        let token = secret(input.secrets, "accessToken").map_err(|e| e.to_string())?;
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("accessToken".to_string(), token);
        let visibility = input.posts[0]
            .settings
            .get("visibility")
            .and_then(Value::as_str)
            .unwrap_or("public")
            .to_string();
        let mut wait = 0;
        let mut segments = Vec::new();
        for (i, p) in input.posts.iter().enumerate() {
            {
                // A reply has no settings of its own; `post` reads the
                // reply's (empty) settings, so replies are public.
                let vis = if i == 0 { visibility.as_str() } else { "public" };
                let mut body = json!({ "status": p.content, "visibility": vis });
                if i > 0 {
                    body["in_reply_to_id"] = json!(seg_var(i - 1, "id"));
                }
                // Media: uploaded (safe: unattached media is never seen),
                // then, while Mastodon processes it (202, then 206), asked
                // for until it has an address.
                let mut steps = Vec::new();
                let mut ids = Vec::new();
                for (k, m) in p.media.iter().enumerate() {
                    let idx = parts.use_media(i, k, MediaConvert::None);
                    let mut form = vec![Part {
                        name: "file".into(),
                        value: None,
                        media: Some(idx),
                        filename: Some("media".into()),
                    }];
                    if let Some(alt) = m.alt.as_ref().filter(|a| !a.is_empty()) {
                        form.push(Part {
                            name: "description".into(),
                            value: Some(alt.clone()),
                            media: None,
                            filename: None,
                        });
                    }
                    let mut req =
                        crate::relay::plan::Request::new("POST", format!("{base}/api/v2/media"))
                            .bearer();
                    req.body = Body::Multipart { parts: form };
                    let var = format!("m{k}");
                    steps.push(
                        Step::new(&format!("upload {k}"), StepEffect::Safe, req)
                            .extract(&var, "/id"),
                    );
                    let runs = if m.mime.starts_with("video/") { 30 } else { 5 };
                    wait = wait.max(runs);
                    steps.push(
                        Step::new(
                            &format!("upload {k} ready"),
                            StepEffect::Safe,
                            crate::relay::plan::Request::new(
                                "GET",
                                format!("{base}/api/v1/media/{{{{v.{var}}}}}"),
                            )
                            .bearer(),
                        )
                        .poll(poll_runs(
                            Match {
                                pointer: "/url".into(),
                                values: vec![],
                                present: true,
                            },
                            None,
                            runs,
                        )),
                    );
                    ids.push(format!("{{{{v.{var}}}}}"));
                }
                if !ids.is_empty() {
                    body["media_ids"] = json!(ids);
                }
                steps.push(Step::new(
                        "status",
                        StepEffect::PublishDedup,
                        crate::relay::plan::Request::new("POST", format!("{base}/api/v1/statuses"))
                            .bearer()
                            .header("Idempotency-Key", "{{postId}}")
                            .json(body),
                    )
                    .extract("id", "/id")
                    .extract("url", "/url")
                    .classify(ClassifyRule {
                        status: Some(401),
                        contains: None,
                        class: ClassAs::Disconnect,
                        message: Some(
                            "Mastodon rejected the access token; reconnect the channel".into(),
                        ),
                    }));
                segments.push(Segment {
                    post_id: p.post_id.clone(),
                    delay_minutes: if i == 0 { 0 } else { p.delay_minutes },
                    steps,
                    release: ReleaseTemplate {
                        id: "{{v.id}}".into(),
                        url: "{{v.url}}".into(),
                        meta: Value::Null,
                        url_fallback: None,
                    },
                });
            }
        }
        Ok(RelayParts {
            auth: Auth::Static,
            segments,
            secrets,
            media: parts.media,
            wait_minutes: wait * 2,
        })
    }

    async fn comment(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<Release, ProviderError> {
        self.post(secrets, post, Some(&reply_to.parent.id), None).await
    }

    // ------------------------------------------------------- analytics

    /// No sign-in choice: the sign-in asks for `read:accounts` and
    /// `read:statuses`, and a pasted token already reads. Counts are as of
    /// now, so the range changes nothing (presented as TikTok's).
    fn analytics(&self) -> Option<AnalyticsSupport> {
        Some(AnalyticsSupport {
            days: ANALYTICS_DAYS.to_vec(),
            previous_period: false,
            posts: true,
            permissions: Vec::new(),
            option: None,
        })
    }

    /// The account's follower, following and post counts as of now.
    async fn channel_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        _days: u32,
        _offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = self
            .stats_get(secrets, "/api/v1/accounts/verify_credentials")
            .await?;
        let today = insights::ymd(ctx.now());
        Ok([
            ("followers_count", "Followers"),
            ("following_count", "Following"),
            ("statuses_count", "Posts"),
        ]
        .into_iter()
        .filter(|(k, _)| !v[*k].is_null())
        .map(|(k, label)| {
            AnalyticsMetric::single(label, Aggregation::Latest, &today, insights::number(&v[k]))
        })
        .collect())
    }

    /// Postiz `dynamicPostAnalytics` (mastodon.provider.ts:622-683), same
    /// labels.
    async fn post_analytics(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let v = self
            .stats_get(secrets, &format!("/api/v1/statuses/{}", release.id))
            .await?;
        if v["id"].is_null() {
            return Ok(Vec::new());
        }
        let today = insights::ymd(ctx.now());
        Ok([
            ("favourites_count", "Favorites"),
            ("reblogs_count", "Boosts"),
            ("replies_count", "Replies"),
            ("quotes_count", "Quotes"),
        ]
        .into_iter()
        .filter(|(k, _)| !v[*k].is_null())
        .map(|(k, label)| {
            AnalyticsMetric::single(label, Aggregation::Sum, &today, insights::number(&v[k]))
        })
        .collect())
    }

    /// The account's latest statuses (addition 0.18). The pasted token has
    /// read access (the setup asks for it); a token without it gets 403.
    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            ..Default::default()
        }
    }

    /// `GET /api/v1/accounts/verify_credentials` for the account id, then
    /// `GET /api/v1/accounts/{id}/statuses` without boosts and replies.
    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let me: Value = self
            .http
            .send_json(Effect::Safe, classify_list, |c| {
                c.get(format!("{base}/api/v1/accounts/verify_credentials"))
                    .bearer_auth(&token)
            })
            .await?;
        let id = str_of(&me, "id");
        if id.is_empty() {
            return Err(ProviderError::BadBody(
                "Mastodon did not say which account this is".into(),
            ));
        }
        let limit = limit.clamp(1, 40).to_string();
        let list: Value = self
            .http
            .send_json(Effect::Safe, classify_list, |c| {
                c.get(format!("{base}/api/v1/accounts/{id}/statuses"))
                    .query(&[
                        ("limit", limit.as_str()),
                        ("exclude_reblogs", "true"),
                        ("exclude_replies", "true"),
                    ])
                    .bearer_auth(&token)
            })
            .await?;
        Ok(list
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|s| !str_of(s, "id").is_empty())
            .map(|s| {
                let thumb = s["media_attachments"]
                    .as_array()
                    .and_then(|m| m.first())
                    .and_then(|m| m["preview_url"].as_str().or(m["url"].as_str()))
                    .map(String::from);
                RemotePost {
                    id: str_of(s, "id"),
                    url: str_of(s, "url"),
                    text: crate::text::to_preview_text(s["content"].as_str().unwrap_or_default()),
                    created_at: parse_time(&s["created_at"]),
                    media_thumb: thumb,
                    meta: Value::Null,
                }
            })
            .collect())
    }

    /// Mastodon 3.5 and later let the author change a status's text.
    fn live_edit(&self) -> LiveEditInfo {
        LiveEditInfo {
            available: true,
            reason: None,
            replies: true,
        }
    }

    /// `PUT /api/v1/statuses/{id}` with the new `status` text (sent once).
    /// The visibility and media stay as they are.
    async fn edit_live(
        &self,
        _ctx: &ProviderContext,
        secrets: &Secrets,
        release: &Release,
        post: &OutgoingPost,
    ) -> Result<(), ProviderError> {
        let base = secret(secrets, "instanceUrl")?;
        let token = secret(secrets, "accessToken")?;
        let url = format!("{base}/api/v1/statuses/{}", release.id);
        let body = json!({ "status": post.content });
        self.http
            .send(Effect::Edit, classify_edit, |c| {
                c.put(&url).bearer_auth(&token).json(&body)
            })
            .await?;
        Ok(())
    }
}

/// Listing errors: a token without read access gets 403.
fn classify_list(body: &str, status: u16) -> Option<Classified> {
    if status == 403 {
        return Some(super::listing_forbidden("Mastodon"));
    }
    classify(body, status)
}

/// Live edit errors: an older server has no edit (404 on the route), and
/// a token without write access gets 403.
fn classify_edit(body: &str, status: u16) -> Option<Classified> {
    match status {
        404 => Some(Classified::BadBody(
            "Mastodon could not find this post to change it (it may be deleted, or the server is older than Mastodon 3.5, which can't change posts)".into(),
        )),
        403 => Some(Classified::BadBody(
            "Mastodon did not let Posta change this post with this sign-in".into(),
        )),
        _ => classify(body, status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::RecordingSleeper;

    fn mastodon() -> Mastodon {
        Mastodon::new(HttpClient::new(std::sync::Arc::new(
            RecordingSleeper::new(),
        )))
    }

    /// A pasted token is checked like the sign-in: addresses of this
    /// computer, the local network, IP literals, other schemes, ports and
    /// paths are refused before anything is sent.
    #[tokio::test]
    async fn a_pasted_token_follows_the_sign_in_address_rules() {
        let m = mastodon();
        for (addr, says) in [
            ("http://mastodon.social", "https://"),
            ("https://127.0.0.1", "IP address"),
            ("https://10.0.0.5", "IP address"),
            ("localhost", "this computer"),
            ("https://nas.local", "this computer"),
            ("https://mastodon.social:8443", "port"),
            ("https://mastodon.social/@me", "path"),
            ("https://user:pw@mastodon.social", "user name"),
        ] {
            let mut f = Fields::new();
            f.insert("instanceUrl".into(), json!(addr));
            f.insert("accessToken".into(), json!("tok"));
            let e = m.connect(&f).await.err().unwrap().to_string();
            assert!(e.contains(says), "{addr}: {e}");
        }
    }

    /// The network guard: a sign-in request to this computer or a private,
    /// link-local or shared address is refused before anything is sent
    /// (address literals, so nothing is looked up).
    #[tokio::test]
    async fn sign_in_requests_reach_public_addresses_only() {
        let m = mastodon();
        for url in [
            "https://127.0.0.1/api/v1/apps",
            "https://10.0.0.1/api/v1/apps",
            "https://192.168.1.1/oauth/token",
            "https://169.254.169.254/oauth/token",
            "https://100.64.0.1/oauth/revoke",
            "https://[::1]/api/v1/apps",
            "https://[fd00::1]/api/v1/apps",
        ] {
            let Err(err) = m.guarded(Method::GET, url, &[], None).await else {
                panic!("{url} was reached");
            };
            assert!(err.to_string().contains("private network"), "{url}: {err}");
        }
        let Err(err) = m
            .guarded(Method::GET, "file:///etc/passwd", &[], None)
            .await
        else {
            panic!("a file address was read");
        };
        assert!(err.to_string().contains("http"), "{err}");
    }

    #[test]
    fn the_redirect_is_on_a_fixed_loopback_port() {
        let info = mastodon().server_sign_in().unwrap();
        assert_eq!(info.redirect_uri, "http://127.0.0.1:8724/mastodon/callback");
        assert_eq!(info.scopes, SCOPES);
        // The test allowance accepts only this computer, over http.
        assert_eq!(
            check_server_address("http://127.0.0.1:8080", true).unwrap(),
            "http://127.0.0.1:8080"
        );
        assert!(check_server_address("http://mastodon.social", true).is_err());
        assert!(check_server_address("https://10.0.0.1", true).is_err());
    }

    #[test]
    fn error_details_never_quote_a_page_or_a_token() {
        assert_eq!(answer_detail(b"<html>500</html>", 500), "HTTP 500");
        assert_eq!(
            answer_detail(br#"{"error":"nope","access_token":"secret"}"#, 400),
            "nope"
        );
    }
}
