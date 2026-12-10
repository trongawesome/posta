//! AI writing with a model that runs on this computer: Ollama, LM Studio,
//! Jan or llama.cpp's server, all through their OpenAI-compatible API, with
//! no key and nothing sent off the computer.
//!
//! Default addresses, checked against each app's documentation (2026-12):
//!
//! | App        | Address                     | Source                                   |
//! |------------|-----------------------------|------------------------------------------|
//! | Ollama     | `http://127.0.0.1:11434/v1` | docs.ollama.com/api/openai-compatibility |
//! | LM Studio  | `http://127.0.0.1:1234/v1`  | lmstudio.ai/docs/developer/openai-compat |
//! | Jan        | `http://127.0.0.1:1337/v1`  | docs.jan.ai/desktop/api-server           |
//! | llama.cpp  | `http://127.0.0.1:9931/v1`  | llama.cpp tools/server/README.md (`--port` default 9931; 8080 in older builds and the Docker examples) |
//!
//! All four serve `GET /v1/models` (the installed models) and
//! `POST /v1/chat/completions`. LM Studio's own `GET /api/v0/models` also
//! says which models are chat models and whether each is loaded.
//!
//! Detection ([`detect`]) only ever asks `127.0.0.1` (then `::1`) on those
//! ports, with `GET` and a short timeout, no proxy and no redirects, and
//! only when someone asks (the AI settings screen opens, "Check again",
//! `posta ai detect`). It sends no text. A saved address for this choice
//! must be on this computer too ([`loopback_base`]): anything else is
//! refused before a connection is made.

use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::{TextModel, scrub};
use crate::messages::Msg;
use crate::{Error, Result};

/// The address used when none is given (Ollama).
pub const DEFAULT_LOCAL_URL: &str = "http://127.0.0.1:11434/v1";
/// How long detection waits for each address.
pub const DETECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// How long a model on this computer may take to answer: a large model on
/// a laptop can need minutes for a long text.
pub const LOCAL_ANSWER_TIMEOUT: Duration = Duration::from_secs(600);
/// How long connecting to it may take (it is on this computer).
const LOCAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// A model app on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalApp {
    Ollama,
    Lmstudio,
    Jan,
    Llamacpp,
    /// Another OpenAI-compatible server on this computer (an address typed
    /// in the CLI).
    Other,
}

impl LocalApp {
    /// Its name to show.
    pub fn name(self) -> &'static str {
        match self {
            LocalApp::Ollama => "Ollama",
            LocalApp::Lmstudio => "LM Studio",
            LocalApp::Jan => "Jan",
            LocalApp::Llamacpp => "llama.cpp",
            LocalApp::Other => "The model server",
        }
    }

    /// The app that usually listens on `port`.
    pub fn by_port(port: Option<u16>) -> LocalApp {
        KNOWN_PORTS
            .iter()
            .find(|(_, p)| Some(*p) == port)
            .map(|(a, _)| *a)
            .unwrap_or(LocalApp::Other)
    }

    /// The app that answers at `base_url`, guessed from its port.
    pub fn of(base_url: &str) -> LocalApp {
        LocalApp::by_port(reqwest::Url::parse(base_url).ok().and_then(|u| u.port()))
    }
}

/// The ports detection tries, in this order. Nothing else is contacted.
pub const KNOWN_PORTS: [(LocalApp, u16); 5] = [
    (LocalApp::Ollama, 11434),
    (LocalApp::Lmstudio, 1234),
    (LocalApp::Jan, 1337),
    (LocalApp::Llamacpp, 9931),
    (LocalApp::Llamacpp, 8080),
];

/// One installed model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelInfo {
    pub id: String,
    /// Whether it is in memory now, when the app says (LM Studio); `None`
    /// when the app loads models on demand or doesn't say.
    pub loaded: Option<bool>,
}

/// A model server found on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalServer {
    pub app: LocalApp,
    /// Its name to show ("Ollama").
    pub name: String,
    /// The OpenAI-compatible address (`http://127.0.0.1:11434/v1`).
    pub base_url: String,
    /// Chat models, as the server names them (embedding models left out).
    pub models: Vec<LocalModelInfo>,
    /// The server asks for an API key (it answered 401 or 403).
    pub needs_key: bool,
}

/// What detection found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDetection {
    pub servers: Vec<LocalServer>,
}

// ------------------------------------------------------------------ addresses

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    match h.parse::<IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => h.eq_ignore_ascii_case("localhost"),
    }
}

/// `url` as an address on this computer (`http://127.0.0.1:<port>/...`
/// or `http://[::1]:<port>/...`; `localhost` becomes `127.0.0.1`), without
/// a trailing slash. Anything else is refused.
pub fn loopback_base(url: &str) -> Result<String> {
    let s = url.trim().trim_end_matches('/');
    let mut u = reqwest::Url::parse(s).map_err(|_| Error::from(Msg::AiLocalNotLoopback))?;
    let ok_scheme = u.scheme() == "http" || u.scheme() == "https";
    let host = u.host_str().unwrap_or("").to_string();
    if !ok_scheme || !is_loopback_host(&host) || !u.username().is_empty() || u.password().is_some()
    {
        return Err(Msg::AiLocalNotLoopback.into());
    }
    if host.eq_ignore_ascii_case("localhost") {
        u.set_host(Some("127.0.0.1"))
            .map_err(|_| Error::from(Msg::AiLocalNotLoopback))?;
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

/// A client for this computer only: no proxy (a proxy would see the text),
/// no redirects (a redirect could lead off the computer).
fn client(timeout: Duration, connect: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect)
        .timeout(timeout)
        .build()
        .expect("local http client")
}

// ------------------------------------------------------------------ detection

/// Looks for model servers on this computer's known ports (see the module
/// documentation). At most two `GET`s per port (three for LM Studio), each
/// with [`DETECT_TIMEOUT`].
pub async fn detect() -> LocalDetection {
    let mut jobs = tokio::task::JoinSet::new();
    for (i, (app, port)) in KNOWN_PORTS.iter().enumerate() {
        let (app, port) = (*app, *port);
        jobs.spawn(async move {
            for host in ["127.0.0.1", "[::1]"] {
                let base = format!("http://{host}:{port}/v1");
                match probe_as_app(app, &base).await {
                    Ok(Some(s)) => return (i, Some(s)),
                    Ok(None) => continue,
                    Err(_) => return (i, None),
                }
            }
            (i, None)
        });
    }
    let mut found: Vec<(usize, LocalServer)> = Vec::new();
    while let Some(r) = jobs.join_next().await {
        if let Ok((i, Some(s))) = r {
            found.push((i, s));
        }
    }
    found.sort_by_key(|(i, _)| *i);
    // 8080 is llama.cpp's old port; keep one llama.cpp.
    let mut servers: Vec<LocalServer> = Vec::new();
    for (_, s) in found {
        if !servers
            .iter()
            .any(|x| x.app == s.app && s.app == LocalApp::Llamacpp)
        {
            servers.push(s);
        }
    }
    LocalDetection { servers }
}

/// Asks the server at `base_url` (which must be on this computer) for its
/// models. `Ok(None)`: nothing that looks like a model server answers there.
pub async fn probe(base_url: &str) -> Result<Option<LocalServer>> {
    let base = loopback_base(base_url)?;
    probe_as_app(LocalApp::of(&base), &base).await
}

/// As [`probe`], naming the app (LM Studio is also asked for its own list).
/// `Ok(None)` when nothing listens or the answer isn't a model list; `Err`
/// is only for an address that isn't on this computer.
pub async fn probe_as_app(app: LocalApp, base_url: &str) -> Result<Option<LocalServer>> {
    let base = loopback_base(base_url)?;
    let http = client(DETECT_TIMEOUT, DETECT_TIMEOUT);
    let Ok(resp) = http.get(format!("{base}/models")).send().await else {
        return Ok(None);
    };
    let status = resp.status().as_u16();
    let server = |models: Vec<LocalModelInfo>, needs_key: bool| LocalServer {
        app,
        name: app.name().to_string(),
        base_url: base.clone(),
        models,
        needs_key,
    };
    if status == 401 || status == 403 {
        return Ok(Some(server(Vec::new(), true)));
    }
    if !(200..300).contains(&status) {
        return Ok(None);
    }
    let Ok(v) = resp.json::<Value>().await else {
        return Ok(None);
    };
    let Some(list) = v.get("data").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut models: Vec<LocalModelInfo> = list
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .filter(|id| !looks_like_embedding(id))
        .map(|id| LocalModelInfo {
            id: id.to_string(),
            loaded: None,
        })
        .collect();
    if app == LocalApp::Lmstudio
        && let Some(native) = lmstudio_models(&http, &base).await
    {
        models = native;
    }
    Ok(Some(server(models, false)))
}

fn looks_like_embedding(id: &str) -> bool {
    let l = id.to_ascii_lowercase();
    l.contains("embed") || l.contains("rerank")
}

/// LM Studio's own list (`GET /api/v0/models`): chat models (`llm`, `vlm`)
/// with their `state` (`loaded` / `not-loaded`).
async fn lmstudio_models(http: &reqwest::Client, base: &str) -> Option<Vec<LocalModelInfo>> {
    let root = base.strip_suffix("/v1").unwrap_or(base);
    let resp = http
        .get(format!("{root}/api/v0/models"))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v: Value = resp.json().await.ok()?;
    let list = v.get("data").and_then(Value::as_array)?;
    Some(
        list.iter()
            .filter(|m| {
                matches!(
                    m.get("type").and_then(Value::as_str),
                    Some("llm") | Some("vlm") | None
                )
            })
            .filter_map(|m| {
                let id = m.get("id").and_then(Value::as_str)?;
                Some(LocalModelInfo {
                    id: id.to_string(),
                    loaded: m
                        .get("state")
                        .and_then(Value::as_str)
                        .map(|s| s == "loaded"),
                })
            })
            .collect(),
    )
}

// ------------------------------------------------------------------ the model

/// Output budget for one answer: enough for a thread split of the longest
/// text (it repeats the text), at least 2,048 so a model that thinks first
/// still has room, at most 8,192.
pub fn local_max_tokens(user: &str) -> u32 {
    let chars = user.chars().count() as u32;
    (chars / 2 + 1024).clamp(2048, 8192)
}

/// A chat model on this computer: `POST {base}/chat/completions` with
/// `{model, messages, max_tokens, stream: false}`, never a key, no proxy,
/// no redirects, and a generous timeout ([`LOCAL_ANSWER_TIMEOUT`]).
pub struct LocalModel {
    http: reqwest::Client,
    base_url: String,
    model: String,
    app: LocalApp,
}

impl LocalModel {
    /// `base_url` must be on this computer.
    pub fn new(base_url: &str, model: &str) -> Result<Self> {
        Self::with_timeout(base_url, model, LOCAL_ANSWER_TIMEOUT)
    }

    pub fn with_timeout(base_url: &str, model: &str, timeout: Duration) -> Result<Self> {
        let base_url = loopback_base(base_url)?;
        let model = model.trim().to_string();
        if model.is_empty() {
            return Err(Msg::AiLocalNoModel.into());
        }
        Ok(Self {
            http: client(timeout, LOCAL_CONNECT_TIMEOUT),
            app: LocalApp::of(&base_url),
            base_url,
            model,
        })
    }

    pub fn app(&self) -> LocalApp {
        self.app
    }

    /// The request body (public for tests).
    pub fn body(&self, system: &str, user: &str) -> Value {
        json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "max_tokens": local_max_tokens(user),
            "stream": false,
        })
    }

    fn err(&self, m: Msg) -> Error {
        crate::ai::ai_msg(m)
    }

    fn status_error(&self, status: u16, body: &str) -> Error {
        let app = self.app.name().to_string();
        let model = self.model.clone();
        let detail = crate::providers::http::json_message(body)
            .unwrap_or_else(|| body.chars().take(300).collect());
        let detail = scrub(&detail, "");
        let l = detail.to_lowercase();
        if status == 401 || status == 403 {
            return self.err(Msg::AiLocalNeedsKey { app });
        }
        let memory = [
            "out of memory",
            "more system memory",
            "insufficient memory",
            "not enough memory",
            "failed to allocate",
            "unable to allocate",
            "cudamalloc",
        ];
        if memory.iter().any(|m| l.contains(m)) {
            return self.err(Msg::AiLocalOutOfMemory { app, model });
        }
        let not_loaded = [
            "no models loaded",
            "not loaded",
            "loading model",
            "model is loading",
            "please load",
        ];
        if status == 503 || not_loaded.iter().any(|m| l.contains(m)) {
            return self.err(Msg::AiLocalNotLoaded { app, model });
        }
        let missing = status == 404
            || (l.contains("model")
                && (l.contains("not found")
                    || l.contains("does not exist")
                    || l.contains("no such")
                    || l.contains("try pulling")));
        if missing {
            return self.err(Msg::AiLocalModelMissing { app, model });
        }
        let answer = if detail.trim().is_empty() {
            format!("HTTP {status}")
        } else {
            detail
        };
        self.err(Msg::AiLocalFailed { app, answer })
    }
}

/// Drops a `<think>…</think>` block some local models put before the answer.
pub fn strip_thinking(s: &str) -> String {
    let t = s.trim_start();
    if let Some(rest) = t.strip_prefix("<think>")
        && let Some(end) = rest.find("</think>")
    {
        return rest[end + "</think>".len()..].trim().to_string();
    }
    s.to_string()
}

#[async_trait]
impl TextModel for LocalModel {
    fn service(&self) -> String {
        self.app.name().to_string()
    }
    fn model(&self) -> &str {
        &self.model
    }

    async fn complete(&self, system: &str, user: &str) -> Result<String> {
        let url = format!("{}/chat/completions", self.base_url);
        let app = self.app.name().to_string();
        let resp = match self
            .http
            .post(&url)
            .json(&self.body(system, user))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_timeout() && !e.is_connect() => {
                return Err(self.err(Msg::AiLocalTimeout { app }));
            }
            Err(_) => return Err(self.err(Msg::AiLocalNotRunning { app })),
        };
        let status = resp.status().as_u16();
        let body = match resp.text().await {
            Ok(b) => b,
            Err(e) if e.is_timeout() => return Err(self.err(Msg::AiLocalTimeout { app })),
            Err(_) => return Err(self.err(Msg::AiLocalNotRunning { app })),
        };
        if !(200..300).contains(&status) {
            return Err(self.status_error(status, &body));
        }
        let bad = || {
            self.err(Msg::AiLocalFailed {
                app: app.clone(),
                answer: "its answer couldn’t be read".into(),
            })
        };
        let v: Value = serde_json::from_str(&body).map_err(|_| bad())?;
        if let Some(e) = v.get("error") {
            return Err(self.status_error(500, &json!({ "error": e }).to_string()));
        }
        let text = v
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(strip_thinking)
            .ok_or_else(bad)?;
        if text.trim().is_empty() {
            return Err(bad());
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computer_is_accepted() {
        assert_eq!(
            loopback_base("http://127.0.0.1:11434/v1/").unwrap(),
            "http://127.0.0.1:11434/v1"
        );
        assert_eq!(
            loopback_base("http://localhost:1234/v1").unwrap(),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            loopback_base("http://[::1]:1337/v1").unwrap(),
            "http://[::1]:1337/v1"
        );
        for bad in [
            "http://192.168.1.5:11434/v1",
            "http://10.0.0.2:1234/v1",
            "http://example.com:11434/v1",
            "http://127.0.0.1.example.com:11434/v1",
            "http://user:pw@127.0.0.1:11434/v1",
            "ftp://127.0.0.1/v1",
            "not an address",
        ] {
            let e = loopback_base(bad).unwrap_err();
            assert!(e.to_string().contains("on this computer"), "{bad}: {e}");
        }
    }

    #[test]
    fn apps_by_port() {
        assert_eq!(LocalApp::of("http://127.0.0.1:11434/v1"), LocalApp::Ollama);
        assert_eq!(LocalApp::of("http://127.0.0.1:1234/v1"), LocalApp::Lmstudio);
        assert_eq!(LocalApp::of("http://127.0.0.1:1337/v1"), LocalApp::Jan);
        assert_eq!(LocalApp::of("http://127.0.0.1:9931/v1"), LocalApp::Llamacpp);
        assert_eq!(LocalApp::of("http://127.0.0.1:5000/v1"), LocalApp::Other);
    }

    #[test]
    fn budgets_and_thinking() {
        assert_eq!(local_max_tokens("hi"), 2048);
        assert_eq!(local_max_tokens(&"a".repeat(20_000)), 8192);
        assert_eq!(strip_thinking("<think>hmm</think>\n\nHello"), "Hello");
        assert_eq!(strip_thinking("Hello"), "Hello");
    }
}
