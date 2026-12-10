//! Short links with the person's own Dub, Short.io or Kutt key.
//!
//! Requests follow Postiz's `short-linking/providers/*.ts`
//! (reference/postiz-app/libraries/nestjs-libraries/src/short-linking):
//!
//! | Service | Make a link | Clicks |
//! |---|---|---|
//! | Dub (`dub.ts`) | `POST {api}/links` `{url, domain}`, `Authorization: Bearer` -> `shortLink` | `GET {api}/links/info?domain=&key=` -> `clicks` |
//! | Short.io (`short.io.ts`) | `POST {api}/links` `{originalURL, domain}`, `Authorization: Bearer` -> `shortURL` | `GET {api}/links/expand?domain=&path=` -> `id`, then `GET {stats}/statistics/link/{id}?period=last30&tz=UTC` -> `totalClicks` |
//! | Kutt (`kutt.ts`) | `POST {api}/links` `{target, domain, reuse: false}`, `X-API-Key` -> `link` | `GET {api}/links?limit=100&skip=` -> `data[].link`, `visit_count` (Postiz `getAllLinksStatistics`) |
//!
//! Differences from Postiz: Postiz picks the service from server
//! environment variables and rewrites the post text when it is saved; Posta
//! keeps the key in the keychain, keeps the text as written and stores each
//! post's short links in `short_links`, made when the post is scheduled (or,
//! failing that, when it is sent) and reused by every retry. Postiz also
//! sends `tenantId` (its organization id) to Dub and Short.io, and `url`
//! beside `originalURL` to Short.io; Posta has no organizations and sends
//! neither. Short.io's domain is the person's own (Postiz fixes `short.io`).
//! LinkDrip is not offered: Postiz's LinkDrip has no click statistics and
//! Posta could not confirm its request shape beyond the create call.

use std::sync::LazyLock;
use std::time::Duration;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Posta;
use crate::db::{self, ts};
use crate::error::{Error, Result};
use crate::types::Post;

/// The post setting (on the thread's first post) that turns shortening on.
pub const SHORTEN_SETTING: &str = "shortenLinks";
/// Settings-table key of the service settings (no key in it).
pub const SETTINGS_KEY: &str = "link_shortener";
/// Secret-store entry holding `{apiKey}`.
pub const SECRET_KEY: &str = "link-shortener";
/// Kutt pages read when looking for a link's clicks.
const KUTT_PAGES: usize = 5;

/// One request at a time makes short links, in this process: a post being
/// scheduled and the same post being sent can't both make one.
static MAKING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortenerService {
    Dub,
    Shortio,
    Kutt,
}

impl ShortenerService {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dub => "Dub",
            Self::Shortio => "Short.io",
            Self::Kutt => "Kutt",
        }
    }
    fn default_api(self) -> &'static str {
        match self {
            Self::Dub => "https://api.dub.co",
            Self::Shortio => "https://api.short.io",
            Self::Kutt => "https://kutt.it/api/v2",
        }
    }
    fn default_domain(self) -> Option<&'static str> {
        match self {
            Self::Dub => Some("dub.sh"),
            Self::Shortio => None,
            Self::Kutt => Some("kutt.it"),
        }
    }
    /// The period click counts cover.
    fn period(self) -> &'static str {
        match self {
            Self::Shortio => "last 30 days",
            _ => "all time",
        }
    }
}

/// The saved service, as shown (never the key).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortenerSettings {
    pub service: ShortenerService,
    pub name: String,
    pub domain: String,
    pub api_url: Option<String>,
    pub has_key: bool,
}

/// What Settings saves. An empty or absent `apiKey` keeps the saved one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortenerInput {
    pub service: ShortenerService,
    #[serde(default)]
    pub domain: Option<String>,
    /// Another API address (a self-hosted Kutt, Dub's `DUB_API_ENDPOINT`).
    #[serde(default)]
    pub api_url: Option<String>,
    /// Short.io's statistics address (tests).
    #[serde(default)]
    pub stats_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

/// One short link of a post and its clicks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkClicks {
    pub original: String,
    pub short: String,
    /// `None` when the service did not say.
    pub clicks: Option<u64>,
    /// Why there is no count.
    pub error: Option<String>,
}

/// The short links of a post's thread with their clicks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostLinkClicks {
    /// The service's name, or `None` when none is set up now.
    pub service: Option<String>,
    /// What the counts cover ("all time", "last 30 days").
    pub period: Option<String>,
    pub links: Vec<LinkClicks>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    service: Option<ShortenerService>,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    api_url: Option<String>,
    #[serde(default)]
    stats_url: Option<String>,
}

/// A service ready to call.
#[derive(Debug, Clone)]
pub(crate) struct Service {
    pub(crate) kind: ShortenerService,
    pub(crate) domain: String,
    api: String,
    stats: String,
    key: String,
}

fn clean_url(raw: Option<&str>) -> Result<Option<String>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(u) => {
            crate::automation::fetch::check_url(u)?;
            Ok(Some(u.trim_end_matches('/').to_string()))
        }
    }
}

fn clean_domain(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

impl Service {
    fn client() -> Result<reqwest::Client> {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Invalid(format!("could not prepare the request: {e}")))
    }

    fn auth(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.kind {
            ShortenerService::Kutt => r.header("X-API-Key", &self.key),
            _ => r.bearer_auth(&self.key),
        }
    }

    fn name(&self) -> &'static str {
        self.kind.name()
    }

    /// Sends one request and reads the JSON answer, with plain messages.
    async fn call(&self, r: reqwest::RequestBuilder) -> Result<(u16, Value)> {
        let resp = self
            .auth(r)
            .header("Content-Type", "application/json")
            .send()
            .await
            .map_err(|e| {
                Error::Invalid(if e.is_timeout() {
                    format!("{} did not answer in time. Try again later", self.name())
                } else {
                    format!(
                        "could not reach {}. Check the connection and the address",
                        self.name()
                    )
                })
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status == 401 || status == 403 {
            return Err(Error::Invalid(format!(
                "{} refused the key. Check it in Settings, Links",
                self.name()
            )));
        }
        Ok((status, v))
    }

    fn failed(&self, status: u16, v: &Value) -> Error {
        let detail = v["error"]["message"]
            .as_str()
            .or_else(|| v["message"].as_str())
            .or_else(|| v["error"].as_str())
            .map(|m| format!(": {}", crate::ai::scrub(m, &self.key)))
            .unwrap_or_default();
        Error::Invalid(format!("{} answered {status}{detail}", self.name()))
    }

    /// Makes a short link for `url`.
    pub(crate) async fn shorten(&self, url: &str) -> Result<String> {
        let c = Self::client()?;
        let endpoint = format!("{}/links", self.api);
        let body = match self.kind {
            ShortenerService::Dub => json!({ "url": url, "domain": self.domain }),
            ShortenerService::Shortio => json!({ "originalURL": url, "domain": self.domain }),
            ShortenerService::Kutt => {
                json!({ "target": url, "domain": self.domain, "reuse": false })
            }
        };
        let (status, v) = self.call(c.post(&endpoint).body(body.to_string())).await?;
        if !(200..300).contains(&status) {
            return Err(self.failed(status, &v));
        }
        let field = match self.kind {
            ShortenerService::Dub => "shortLink",
            ShortenerService::Shortio => "shortURL",
            ShortenerService::Kutt => "link",
        };
        v[field]
            .as_str()
            .filter(|s| s.starts_with("http"))
            .map(String::from)
            .ok_or_else(|| Error::Invalid(format!("{} did not return a short link", self.name())))
    }

    /// The clicks of one short link.
    pub(crate) async fn clicks(&self, short: &str) -> Result<Option<u64>> {
        let c = Self::client()?;
        let key = short
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        match self.kind {
            ShortenerService::Dub => {
                let (status, v) = self
                    .call(
                        c.get(format!("{}/links/info", self.api))
                            .query(&[("domain", self.domain.as_str()), ("key", key)]),
                    )
                    .await?;
                if status != 200 {
                    return Err(self.failed(status, &v));
                }
                Ok(number(&v["clicks"]))
            }
            ShortenerService::Shortio => {
                let (status, v) = self
                    .call(
                        c.get(format!("{}/links/expand", self.api))
                            .query(&[("domain", self.domain.as_str()), ("path", key)]),
                    )
                    .await?;
                if status != 200 {
                    return Err(self.failed(status, &v));
                }
                let id = match &v["id"] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => {
                        return Err(Error::Invalid(
                            "Short.io did not say which link this is".into(),
                        ));
                    }
                };
                let (status, v) = self
                    .call(
                        c.get(format!("{}/statistics/link/{id}", self.stats))
                            .query(&[("period", "last30"), ("tz", "UTC")]),
                    )
                    .await?;
                if status != 200 {
                    return Err(self.failed(status, &v));
                }
                Ok(number(&v["totalClicks"]))
            }
            ShortenerService::Kutt => {
                for page in 0..KUTT_PAGES {
                    let skip = (page * 100).to_string();
                    let (status, v) = self
                        .call(
                            c.get(format!("{}/links", self.api))
                                .query(&[("limit", "100"), ("skip", skip.as_str())]),
                        )
                        .await?;
                    if status != 200 {
                        return Err(self.failed(status, &v));
                    }
                    let items = v["data"].as_array().cloned().unwrap_or_default();
                    if let Some(found) = items.iter().find(|l| {
                        l["link"].as_str().map(|s| s.trim_end_matches('/'))
                            == Some(short.trim_end_matches('/'))
                    }) {
                        return Ok(number(&found["visit_count"]));
                    }
                    if items.len() < 100 {
                        break;
                    }
                }
                Err(Error::Invalid(
                    "Kutt did not list this link among the newest 500".into(),
                ))
            }
        }
    }

    /// One harmless request that needs the key.
    async fn check(&self) -> Result<()> {
        let c = Self::client()?;
        let (status, v) = match self.kind {
            ShortenerService::Dub => {
                self.call(
                    c.get(format!("{}/links", self.api))
                        .query(&[("page", "1"), ("pageSize", "1")]),
                )
                .await?
            }
            ShortenerService::Shortio => {
                let (s, v) = self
                    .call(c.get(format!("{}/links/expand", self.api)).query(&[
                        ("domain", self.domain.as_str()),
                        ("path", "posta-key-check"),
                    ]))
                    .await?;
                // An unknown path is fine: the key was accepted.
                (if s == 404 { 200 } else { s }, v)
            }
            ShortenerService::Kutt => {
                self.call(
                    c.get(format!("{}/links", self.api))
                        .query(&[("limit", "1"), ("skip", "0")]),
                )
                .await?
            }
        };
        if status != 200 {
            return Err(self.failed(status, &v));
        }
        Ok(())
    }
}

fn number(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

impl Posta {
    fn stored_shortener(&self) -> Result<Stored> {
        Ok(self
            .db(|c| db::get_setting(c, SETTINGS_KEY))?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    fn shortener_key(&self) -> Result<Option<String>> {
        Ok(self
            .inner
            .secrets
            .get(SECRET_KEY)?
            .and_then(|s| s.get("apiKey").and_then(Value::as_str).map(String::from))
            .filter(|k| !k.is_empty()))
    }

    /// The saved link shortener, without its key. `None`: not set up.
    pub fn link_shortener(&self) -> Result<Option<ShortenerSettings>> {
        let st = self.stored_shortener()?;
        let Some(service) = st.service else {
            return Ok(None);
        };
        Ok(Some(ShortenerSettings {
            service,
            name: service.name().into(),
            domain: st.domain,
            api_url: st.api_url,
            has_key: self.shortener_key()?.is_some(),
        }))
    }

    /// Checks `input` and returns the service it describes; the key falls
    /// back to the saved one.
    fn shortener_from(&self, input: &ShortenerInput) -> Result<(Service, Stored)> {
        let kind = input.service;
        let domain = input
            .domain
            .as_deref()
            .map(clean_domain)
            .filter(|d| !d.is_empty())
            .or_else(|| kind.default_domain().map(String::from))
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "enter the short link domain you set up at {} (for example go.example.com)",
                    kind.name()
                ))
            })?;
        if domain.contains('/') || domain.contains(' ') || !domain.contains('.') {
            return Err(Error::Invalid(format!("“{domain}” is not a domain name")));
        }
        let api_url = clean_url(input.api_url.as_deref())?;
        let stats_url = clean_url(input.stats_url.as_deref())?;
        let key = match input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            Some(k) => k.to_string(),
            None => self
                .shortener_key()?
                .ok_or_else(|| Error::Invalid(format!("paste your {} API key", kind.name())))?,
        };
        let service = Service {
            kind,
            domain: domain.clone(),
            api: api_url.clone().unwrap_or_else(|| kind.default_api().into()),
            stats: stats_url
                .clone()
                .unwrap_or_else(|| "https://statistics.short.io".into()),
            key,
        };
        Ok((
            service,
            Stored {
                service: Some(kind),
                domain,
                api_url,
                stats_url,
            },
        ))
    }

    /// The saved service, ready to call. `None` when not set up.
    pub(crate) fn shortener(&self) -> Result<Option<Service>> {
        let st = self.stored_shortener()?;
        let (Some(kind), Some(key)) = (st.service, self.shortener_key()?) else {
            return Ok(None);
        };
        Ok(Some(Service {
            kind,
            domain: st.domain,
            api: st.api_url.unwrap_or_else(|| kind.default_api().into()),
            stats: st
                .stats_url
                .unwrap_or_else(|| "https://statistics.short.io".into()),
            key,
        }))
    }

    /// Saves the service and its key (the key in the keychain).
    pub fn set_link_shortener(&self, input: ShortenerInput) -> Result<ShortenerSettings> {
        let (service, stored) = self.shortener_from(&input)?;
        let mut secret = serde_json::Map::new();
        secret.insert("apiKey".into(), json!(service.key));
        self.inner.secrets.set(SECRET_KEY, &secret)?;
        let text = serde_json::to_string(&stored)?;
        self.db(|c| db::set_setting(c, SETTINGS_KEY, &text))?;
        self.changed();
        self.link_shortener()?
            .ok_or_else(|| Error::Invalid("the link shortener was not saved".into()))
    }

    /// Forgets the service and its key. Short links already made stay.
    pub fn clear_link_shortener(&self) -> Result<()> {
        self.db(|c| db::delete_setting(c, SETTINGS_KEY))?;
        self.inner.secrets.delete(SECRET_KEY)?;
        self.changed();
        Ok(())
    }

    /// One request with what is typed (or the saved settings) to check the
    /// key. Makes no link. Returns a sentence to show.
    pub async fn test_link_shortener(&self, input: Option<ShortenerInput>) -> Result<String> {
        let service = match input {
            Some(i) => self.shortener_from(&i)?.0,
            None => self
                .shortener()?
                .ok_or_else(|| Error::from(crate::messages::Msg::NoShortener))?,
        };
        service.check().await?;
        Ok(crate::messages::Msg::ShortenerAccepted {
            service: service.name().to_string(),
        }
        .to_string())
    }

    /// The settings of the thread's first post for `post`.
    fn thread_root_settings(&self, post: &Post) -> Value {
        if post.parent_id.is_none() {
            return post.settings.clone();
        }
        self.db(|c| {
            let s: String = c.query_row(
                "SELECT settings FROM posts WHERE group_id = ?1 AND channel_id = ?2 \
                 AND parent_id IS NULL",
                params![post.group_id, post.channel_id],
                |r| r.get(0),
            )?;
            Ok(serde_json::from_str(&s).unwrap_or(Value::Null))
        })
        .unwrap_or(Value::Null)
    }

    fn wants_short_links(&self, post: &Post) -> bool {
        self.thread_root_settings(post)[SHORTEN_SETTING].as_bool() == Some(true)
    }

    /// The stored short links of a post: `(original, short)`.
    pub fn short_links(&self, post_id: &str) -> Result<Vec<(String, String)>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT original, short FROM short_links WHERE post_id = ?1 ORDER BY created_at, original",
            )?;
            let rows = st.query_map(params![post_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Makes the short links `post` still lacks and stores them. Links
    /// already on the service's domain are left alone. A link the service
    /// refuses is skipped (sent as written); the first error is returned
    /// after the others were tried.
    async fn make_short_links(&self, post: &Post, service: &Service) -> Result<()> {
        let _one = MAKING.lock().await;
        let have: Vec<String> = self
            .short_links(&post.id)?
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        let mut first_err = None;
        for url in super::links_in(&post.content) {
            if have.contains(&url) {
                continue;
            }
            let host = reqwest::Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase));
            if host.as_deref() == Some(service.domain.as_str()) {
                continue;
            }
            match service.shorten(&url).await {
                Ok(short) => {
                    let now = ts(self.now());
                    let name = service.name();
                    self.db(|c| {
                        c.execute(
                            "INSERT OR IGNORE INTO short_links (post_id, original, short, service, created_at) \
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                            params![post.id, url, short, name, now],
                        )?;
                        Ok(())
                    })?;
                }
                Err(e) => {
                    tracing::warn!("short link for post {} failed: {e}", post.id);
                    first_err.get_or_insert(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// At schedule time: makes the short links of these posts that ask for
    /// them. Best effort; what fails here is tried again when sending.
    pub(crate) async fn shorten_scheduled(&self, ids: &[String]) {
        let Ok(Some(service)) = self.shortener() else {
            return;
        };
        for id in ids {
            let Ok(post) = self.get_post(id).await else {
                continue;
            };
            if post.status != crate::types::PostStatus::Scheduled || !self.wants_short_links(&post)
            {
                continue;
            }
            let _ = self.make_short_links(&post, &service).await;
        }
    }

    /// At send time: `content` (already converted for the platform) with
    /// its links replaced by the post's short links, made now if missing.
    /// If shortening fails the links go out as written, as in Postiz.
    pub(crate) async fn with_short_links(&self, post: &Post, content: String) -> String {
        if !self.wants_short_links(post) {
            return content;
        }
        if let Ok(Some(service)) = self.shortener() {
            let _ = self.make_short_links(post, &service).await;
        }
        let map = self.short_links(&post.id).unwrap_or_default();
        if map.is_empty() {
            return content;
        }
        posta_text::replace_scheme_urls(&content, |u| {
            let plain = super::decode_amp(u);
            map.iter()
                .find(|(o, _)| *o == plain)
                .map(|(_, s)| s.clone())
                .unwrap_or_else(|| u.to_string())
        })
    }

    /// The short links of a post's thread (the post and its replies on the
    /// same channel) with their clicks, asked from the service now.
    pub async fn link_clicks(&self, post_id: &str) -> Result<PostLinkClicks> {
        let post = self.get_post(post_id).await?;
        let mut ids = vec![post.id.clone()];
        ids.extend(self.db(|c| crate::scheduler::descendants(c, &post.id))?);
        let mut rows = Vec::new();
        for id in &ids {
            rows.extend(self.short_links(id)?);
        }
        let service = self.shortener()?;
        let mut links = Vec::new();
        for (original, short) in rows {
            let (clicks, error) = match &service {
                None => (None, Some(crate::messages::Msg::NoShortenerNow.to_string())),
                Some(s) => match s.clicks(&short).await {
                    Ok(n) => (n, None),
                    Err(e) => (None, Some(e.to_string())),
                },
            };
            links.push(LinkClicks {
                original,
                short,
                clicks,
                error,
            });
        }
        Ok(PostLinkClicks {
            service: service.as_ref().map(|s| s.name().to_string()),
            period: service.as_ref().map(|s| s.kind.period().to_string()),
            links,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_have_stable_names() {
        assert_eq!(
            serde_json::to_value(ShortenerService::Shortio).unwrap(),
            json!("shortio")
        );
        assert_eq!(clean_domain(" https://Go.Example.com/ "), "go.example.com");
        assert_eq!(number(&json!("12")), Some(12));
        assert_eq!(number(&json!(3)), Some(3));
        assert_eq!(number(&Value::Null), None);
    }
}
