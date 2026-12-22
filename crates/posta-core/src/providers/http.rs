//! Shared HTTP helper with Postiz's retry and error classification rule
//! (`SocialAbstract.fetch`), made safe for requests that publish:
//!
//! * 2xx: success.
//! * After 3 retries (4 requests in total), any further failure is `BadBody`.
//! * [`Effect::Safe`] (reads, sign-ins, uploads): 429, a 500 the provider
//!   does not classify, or a body mentioning `rate_limit_exceeded` /
//!   `Rate limit`: wait (5 s by default) and retry. Provider classification
//!   `Retry` or `Unclear`: wait and retry.
//! * Provider classification `Disconnect`: `Disconnected`.
//! * 401 (unless the provider classifies it otherwise) or classification
//!   `RefreshToken`: `RefreshToken`.
//! * Anything else: `BadBody` with the provider's message or the platform's.
//!
//! Requests that create something ([`Effect::Publish`],
//! [`Effect::PublishDeduplicated`]) or change something already live
//! ([`Effect::Edit`]: the text of a published post) are never sent again
//! when the first one may have been acted on (`docs/CONTRACT.md`, "Publish
//! at most once"):
//!
//! * Any 5xx answer is `Unknown`: a server or gateway error says nothing
//!   about whether the post was created before it.
//! * A transport failure after the connection was made is `Unknown`.
//! * Classification `Unclear` (an "unknown error" answer) is `Unknown`.
//! * A rate limit (429 or the texts above) is a refusal. With
//!   `PublishDeduplicated` it is waited out and sent again (the platform
//!   recognises the repeat); with `Publish` it is `BadBody` ("not published,
//!   try later"), never re-sent automatically.
//! * Classification `Retry` on any other answer below 500 is a refusal the
//!   provider recognised (Meta's "media not ready", LinkedIn's "Unable to
//!   obtain activity"): sent again after the wait, as in Postiz.
//!
//! Transport failures (no HTTP status) are classified by whether the request
//! could have reached the platform; see [`Effect`].

use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::ProviderError;
use crate::clock::{Sleeper, TokioSleeper};
use crate::messages::Msg;

/// What a provider's own classifier decided about an error response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Classified {
    RefreshToken(String),
    BadBody(String),
    /// The platform refused the request and it may be sent again (nothing
    /// was created).
    Retry(String),
    Disconnect(String),
    /// An error answer that does not say whether the platform acted on the
    /// request (Meta's "unknown error"). Retried for a safe request;
    /// `Unknown` for a publish.
    Unclear(String),
}

/// Provider hook, like Postiz's `handleErrors(body, status)`.
pub type Classifier = fn(body: &str, status: u16) -> Option<Classified>;

pub fn no_classifier(_: &str, _: u16) -> Option<Classified> {
    None
}

/// Whether a request changes anything on the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Reads, sign-ins, media uploads: safe to repeat, so a transport failure
    /// is `Retryable`.
    Safe,
    /// The publish itself, or anything else that creates something people
    /// see (a comment, a repost). Never sent twice: a 5xx answer or a
    /// transport failure after the connection was made (timeout, reset,
    /// unreadable response) is `Unknown`, since the platform may have
    /// published the post; a rate limit is `BadBody`.
    Publish,
    /// A publish the platform recognises when it is repeated (Mastodon's
    /// `Idempotency-Key`, a Bluesky record with a fixed key, X's one repost
    /// per account and post): like `Publish`, except that a rate limit (a
    /// refusal) is waited out and the request sent again.
    PublishDeduplicated,
    /// A change to something already live (the text of a published post).
    /// Creates nothing, but people see the change: treated like `Publish`
    /// (never sent again after a 5xx, a broken connection or an unclear
    /// answer, which are `Unknown`; a rate limit is a refusal). Addition
    /// (0.18).
    Edit,
}

impl Effect {
    /// The request creates something on the platform.
    pub fn publishes(self) -> bool {
        self != Effect::Safe
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
    /// The response headers (for platforms that answer in a header, such as
    /// LinkedIn's `x-restli-id` and the `ETag` of an uploaded part).
    pub headers: reqwest::header::HeaderMap,
}

impl HttpResponse {
    /// A header's value as text, if present and readable. Names are
    /// case-insensitive.
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.body)
    }
}

#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    sleeper: Arc<dyn Sleeper>,
    retry_wait: Duration,
    max_retries: u32,
    /// Where requests carrying Posta's app-secret placeholder go
    /// ([`crate::broker`]). Shared by every clone.
    broker: crate::broker::Broker,
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new(Arc::new(TokioSleeper))
    }
}

impl HttpClient {
    pub fn new(sleeper: Arc<dyn Sleeper>) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(300))
            .build()
            .expect("http client");
        Self {
            client,
            sleeper,
            retry_wait: Duration::from_secs(5),
            max_retries: 3,
            broker: crate::broker::Broker::default(),
        }
    }

    /// The broker settings this client (and its clones) use.
    pub fn broker(&self) -> &crate::broker::Broker {
        &self.broker
    }

    /// Sends one request. A request carrying Posta's app-secret placeholder
    /// goes to Posta's broker instead of the platform ([`crate::broker`]);
    /// every other request is sent as it is. `transport` maps a failure to
    /// reach the platform.
    async fn execute(
        &self,
        builder: reqwest::RequestBuilder,
        transport: impl Fn(&reqwest::Error) -> ProviderError,
    ) -> Result<reqwest::Response, ProviderError> {
        let mut req = builder.build().map_err(|e| transport(&e))?;
        if let Some(body) = crate::broker::needs_broker(&mut req).await {
            return crate::broker::forward(&self.client, &self.broker, req, body).await;
        }
        self.client.execute(req).await.map_err(|e| transport(&e))
    }

    pub fn with_retry_wait(mut self, d: Duration) -> Self {
        self.retry_wait = d;
        self
    }

    pub fn with_timeout(mut self, d: Duration) -> Self {
        self.client = reqwest::Client::builder()
            .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(d)
            .timeout(d)
            .build()
            .expect("http client");
        self
    }

    /// Sends a request built by `build` (called again for each retry, so
    /// bodies such as multipart forms can be rebuilt).
    pub async fn send<F>(
        &self,
        effect: Effect,
        classify: Classifier,
        build: F,
    ) -> Result<HttpResponse, ProviderError>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let mut retries = 0u32;
        let mut last_message = String::from("Unknown Error");
        loop {
            let resp = self
                .execute(build(&self.client), |e| transport_error(e, effect))
                .await?;
            let status = resp.status().as_u16();
            let headers = resp.headers().clone();
            let body = match resp.bytes().await {
                Ok(b) => b.to_vec(),
                Err(e) if (200..300).contains(&status) => {
                    return Err(match effect {
                        Effect::Safe => ProviderError::Retryable(
                            Msg::ResponseUnreadable {
                                error: e.to_string(),
                            }
                            .into(),
                        ),
                        Effect::Publish | Effect::PublishDeduplicated | Effect::Edit => {
                            ProviderError::Unknown(
                                Msg::AcceptedResponseUnreadable {
                                    error: e.to_string(),
                                }
                                .into(),
                            )
                        }
                    });
                }
                Err(_) => Vec::new(),
            };
            if (200..300).contains(&status) {
                return Ok(HttpResponse {
                    status,
                    body,
                    headers,
                });
            }

            let text = String::from_utf8_lossy(&body).into_owned();
            // A publish answered with a server or gateway error may have
            // gone out before the error: never send it again.
            if effect.publishes() && (500..600).contains(&status) {
                return Err(ProviderError::Unknown(
                    Msg::ServerErrorUnknown {
                        status: status.into(),
                        answer: platform_message(&text),
                    }
                    .into(),
                ));
            }
            if retries >= self.max_retries {
                return Err(ProviderError::BadBody(
                    Msg::RetriesExhausted {
                        detail: last_message.into(),
                        status: status.into(),
                        answer: platform_message(&text),
                    }
                    .into(),
                ));
            }

            let classified = classify(if text.is_empty() { "{}" } else { &text }, status);
            let rate_limited = status == 429
                || (status == 500 && classified.is_none())
                || text.contains("rate_limit_exceeded")
                || text.contains("Rate limit");
            if effect.publishes() {
                if let Some(Classified::Unclear(m)) = &classified {
                    return Err(ProviderError::Unknown(
                        Msg::UnclearAnswer {
                            answer: m.clone(),
                            status: status.into(),
                        }
                        .into(),
                    ));
                }
                if rate_limited && effect != Effect::PublishDeduplicated {
                    let m = match &classified {
                        Some(Classified::Retry(m) | Classified::BadBody(m)) => m.clone(),
                        _ => Msg::TooManyRequests {
                            status: status.into(),
                        }
                        .to_string(),
                    };
                    return Err(ProviderError::BadBody(
                        Msg::RateLimitedPublish {
                            detail: m.trim_end_matches('.').into(),
                        }
                        .into(),
                    ));
                }
            }
            let unclear = matches!(classified, Some(Classified::Unclear(_)));
            if rate_limited || unclear || matches!(classified, Some(Classified::Retry(_))) {
                if let Some(Classified::Retry(m) | Classified::Unclear(m)) = &classified {
                    last_message = m.clone();
                } else {
                    last_message = Msg::RateLimitedOrServerError {
                        status: status.into(),
                    }
                    .to_string();
                }
                self.sleeper.sleep(self.retry_wait).await;
                retries += 1;
                continue;
            }

            return Err(match classified {
                Some(Classified::Disconnect(m)) => ProviderError::Disconnected(m),
                Some(Classified::RefreshToken(_)) => ProviderError::RefreshToken,
                None if status == 401 => ProviderError::RefreshToken,
                Some(Classified::BadBody(m)) => ProviderError::BadBody(m),
                _ => ProviderError::BadBody(
                    Msg::PlatformHttpError {
                        status: status.into(),
                        answer: platform_message(&text),
                    }
                    .into(),
                ),
            });
        }
    }

    /// Like [`send`](Self::send) and then parses the JSON body. For a publish,
    /// an unparseable success body is `Unknown` (the post may be live).
    pub async fn send_json<T, F>(
        &self,
        effect: Effect,
        classify: Classifier,
        build: F,
    ) -> Result<T, ProviderError>
    where
        T: DeserializeOwned,
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let resp = self.send(effect, classify, build).await?;
        resp.json::<T>().map_err(|e| match effect {
            Effect::Safe => ProviderError::BadBody(
                Msg::UnexpectedResponse {
                    error: e.to_string(),
                }
                .into(),
            ),
            Effect::Publish | Effect::PublishDeduplicated | Effect::Edit => ProviderError::Unknown(
                Msg::AcceptedUnexpectedResponse {
                    error: e.to_string(),
                }
                .into(),
            ),
        })
    }
}

/// What an answer that is not the expected one means, for a request made with
/// [`HttpClient::send_once_effect`] that is safe to repeat. Trouble at the
/// platform's end passes (`Retryable`).
pub fn refusal(r: &HttpResponse, classify: Classifier) -> ProviderError {
    let body = r.text();
    let other = || -> String {
        Msg::PlatformHttpError {
            status: r.status.into(),
            answer: platform_message(&body),
        }
        .into()
    };
    match classify(&body, r.status) {
        Some(Classified::RefreshToken(_)) => ProviderError::RefreshToken,
        Some(Classified::Disconnect(m)) => ProviderError::Disconnected(m),
        Some(Classified::BadBody(m)) => ProviderError::BadBody(m),
        Some(Classified::Retry(m) | Classified::Unclear(m)) => ProviderError::Retryable(m),
        None if r.status == 401 => ProviderError::RefreshToken,
        None if r.status >= 500 || [408, 429].contains(&r.status) => {
            ProviderError::Retryable(other())
        }
        None => ProviderError::BadBody(other()),
    }
}

fn transport_error(e: &reqwest::Error, effect: Effect) -> ProviderError {
    if e.is_builder() {
        return ProviderError::BadBody(
            Msg::InvalidRequest {
                error: e.to_string(),
            }
            .into(),
        );
    }
    if e.is_connect() || effect == Effect::Safe {
        // The connection was never made (or the call is safe to repeat).
        return ProviderError::Retryable(
            Msg::PlatformUnreachable {
                error: e.to_string(),
            }
            .into(),
        );
    }
    ProviderError::Unknown(
        Msg::ConnectionFailedSending {
            error: e.to_string(),
        }
        .into(),
    )
}

/// Pulls a readable message out of a platform error body: a top-level
/// `message`, `error_description`, `error` (text) or `detail`, or the nested
/// form Meta uses, `{"error": {"error_user_msg" | "message": ...}}`, or
/// `error_message`.
pub fn platform_message(body: &str) -> String {
    if let Some(m) = json_message(body) {
        return m;
    }
    let mut s: String = body.chars().take(300).collect();
    if s.is_empty() {
        s = "no details".into();
    }
    s
}

/// The message of a JSON error body, if it has one (see
/// [`platform_message`]).
pub fn json_message(body: &str) -> Option<String> {
    let v = serde_json::from_str::<Value>(body).ok()?;
    let text = |p: &str| {
        v.pointer(p)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    [
        "/message",
        "/error_description",
        "/error",
        "/detail",
        "/error/error_user_msg",
        "/error/message",
        "/error_message",
    ]
    .iter()
    .find_map(|p| text(p))
}

impl HttpClient {
    /// One read request with no retry, whatever the status: for lookups a
    /// person is waiting on (mention search, statistics), where Postiz's
    /// 5-second rate-limit retries would only hold the answer open. Only a
    /// transport failure is an error. Map the status with [`search_error`]
    /// or the caller's own reading.
    pub async fn send_once<F>(&self, build: F) -> Result<HttpResponse, ProviderError>
    where
        F: FnOnce(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let resp = self
            .execute(build(&self.client), |e| {
                if e.is_builder() {
                    ProviderError::BadBody(
                        Msg::InvalidRequest {
                            error: e.to_string(),
                        }
                        .into(),
                    )
                } else {
                    ProviderError::Retryable(
                        Msg::PlatformUnreachable {
                            error: e.to_string(),
                        }
                        .into(),
                    )
                }
            })
            .await?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let body = resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
        Ok(HttpResponse {
            status,
            body,
            headers,
        })
    }
}

impl HttpClient {
    /// One request with no retry, whatever the status, for a caller that
    /// reads the answer itself (comment replies, addition 0.22). A transport
    /// failure is classified by `effect` as in [`HttpClient::send`]: for a
    /// request that creates something, a failure after the connection was
    /// made is `Unknown` (it may have gone out); otherwise `Retryable`.
    pub async fn send_once_effect<F>(
        &self,
        effect: Effect,
        build: F,
    ) -> Result<HttpResponse, ProviderError>
    where
        F: FnOnce(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let resp = self
            .execute(build(&self.client), |e| transport_error(e, effect))
            .await?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let body = match resp.bytes().await {
            Ok(b) => b.to_vec(),
            Err(e) if (200..300).contains(&status) && effect.publishes() => {
                return Err(ProviderError::Unknown(
                    Msg::AcceptedResponseUnreadable {
                        error: e.to_string(),
                    }
                    .into(),
                ));
            }
            Err(_) => Vec::new(),
        };
        Ok(HttpResponse {
            status,
            body,
            headers,
        })
    }
}

/// A failed search answer (`status` not 2xx) in plain words. `platform` is
/// the platform's name. 401 is `RefreshToken` so the core can renew the
/// sign-in once; a rate limit and server trouble are `Retryable`.
pub fn search_error(platform: &str, status: u16, body: &str) -> ProviderError {
    let rate_limited =
        status == 429 || body.contains("rate_limit_exceeded") || body.contains("Rate limit");
    if rate_limited {
        return ProviderError::Retryable(
            Msg::SearchRateLimited {
                platform: platform.into(),
            }
            .into(),
        );
    }
    match status {
        401 => ProviderError::RefreshToken,
        403 => ProviderError::BadBody(
            Msg::SearchRefused {
                platform: platform.into(),
                answer: platform_message(body),
            }
            .into(),
        ),
        500..=599 => ProviderError::Retryable(
            Msg::SearchTrouble {
                platform: platform.into(),
                status: status.into(),
            }
            .into(),
        ),
        _ => ProviderError::BadBody(
            Msg::SearchFailed {
                platform: platform.into(),
                answer: platform_message(body),
            }
            .into(),
        ),
    }
}

impl HttpClient {
    /// Waits using the injected sleeper (for provider polling loops).
    pub async fn pause(&self, d: Duration) {
        self.sleeper.sleep(d).await;
    }
}
