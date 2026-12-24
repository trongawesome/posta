//! A fake Pinterest on a local wiremock server (never Pinterest), for the
//! provider's tests and the relay's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

pub const SCOPES: &str = "boards:read,boards:write,pins:read,pins:write,user_accounts:read";

/// Reads a link: the answer's status and its bytes.
pub type Fetch = fn(&str) -> (u16, Vec<u8>);

#[derive(Default)]
pub struct St {
    pub access: String,
    pub refresh: String,
    pub generation: u32,
    /// How many boards the account has.
    pub boards: usize,
    /// The account's boards may not be read.
    pub denied: bool,
    /// Creating a pin is refused with this status, code and message.
    pub refuse_pin: Option<(u16, i64, &'static str)>,
    /// The pin is created, and then the connection drops.
    pub lose_answer: bool,
    /// What uploads are to carry besides the file, in order.
    pub parameters: Vec<(&'static str, &'static str)>,
    /// The file server refuses the upload.
    pub refuse_file: Option<(u16, &'static str)>,
    /// What an upload's state is, one answer a question; then "succeeded".
    pub states: Vec<&'static str>,
    /// Asking for the state is answered with this status.
    pub trouble: Option<u16>,
    /// Creating a pin takes this long (real time).
    pub slow_pin: Option<std::time::Duration>,
    /// Reads a link in a pin, as Pinterest does; what was read is kept.
    pub fetch: Option<Fetch>,
    pub fetched: Vec<(u16, Vec<u8>)>,
}

pub struct Fake {
    pub server: MockServer,
    pub st: Arc<Mutex<St>>,
}

pub fn header(r: &Request, k: &str) -> String {
    let v = r.headers.get(k).and_then(|v| v.to_str().ok());
    v.unwrap_or_default().to_string()
}

pub fn query(r: &Request, k: &str) -> String {
    let q = r.url.query_pairs().find(|(a, _)| a == k);
    q.map(|(_, v)| v.into_owned()).unwrap_or_default()
}

pub fn refusal(status: u16, code: i64, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"code": code, "message": message}))
}

/// `None` when the request carries the current access token.
pub fn refused(st: &St, r: &Request) -> Option<ResponseTemplate> {
    (header(r, "authorization") != format!("Bearer {}", st.access))
        .then(|| refusal(401, 2, "Authentication failed."))
}

impl Fake {
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let st = Arc::new(Mutex::new(St {
            boards: 2,
            parameters: vec![
                ("x-amz-date", "20261222T000000Z"),
                ("x-amz-signature", "sig"),
                ("key", "uploads/1"),
                ("policy", "cG9saWN5"),
                ("Content-Type", "multipart/form-data"),
            ],
            ..Default::default()
        }));

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v5/oauth/token"))
            .respond_with(move |r: &Request| {
                let basic = format!("Basic {}", STANDARD.encode("app-1:app-secret"));
                if header(r, "authorization") != basic {
                    return refusal(401, 2, "Authentication failed.");
                }
                let f: HashMap<String, String> =
                    form_urlencoded::parse(&r.body).into_owned().collect();
                let mut s = s.lock().unwrap();
                let good = match &*f["grant_type"] {
                    "authorization_code" => {
                        f["code"] == "good-code" && f["redirect_uri"].starts_with("https://")
                    }
                    "refresh_token" => f["refresh_token"] == s.refresh,
                    other => panic!("{other}"),
                };
                if !good {
                    return refusal(400, 283, "Invalid authorization code or refresh token.");
                }
                s.generation += 1;
                s.access = format!("access-{}", s.generation);
                s.refresh = format!("refresh-{}", s.generation);
                ResponseTemplate::new(200).set_body_json(json!({
                    "access_token": s.access, "refresh_token": s.refresh,
                    "response_type": f["grant_type"], "token_type": "bearer",
                    "expires_in": 2_592_000, "refresh_token_expires_in": 5_184_000,
                    "scope": SCOPES
                }))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v5/user_account"))
            .respond_with(move |r: &Request| {
                if let Some(no) = refused(&s.lock().unwrap(), r) {
                    return no;
                }
                ResponseTemplate::new(200).set_body_json(json!({
                    "id": "2783136121146311751", "account_type": "BUSINESS",
                    "username": "adabakes", "profile_image": "https://pin.example/ada.jpg"
                }))
            })
            .mount(&server)
            .await;

        // 250 boards a page; the bookmark is where the next page begins.
        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v5/boards"))
            .respond_with(move |r: &Request| {
                let s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if s.denied {
                    return refusal(403, 7, "PINNER_DATA_ACCESS_DENIED");
                }
                assert_eq!(query(r, "page_size"), "250");
                let from = query(r, "bookmark").parse().unwrap_or(0);
                let to = s.boards.min(from + 250);
                let items: Vec<_> = (from..to)
                    .map(|i| json!({"id": format!("{}", 9000 + i), "name": format!("Board {i}")}))
                    .collect();
                let next = (to < s.boards).then(|| to.to_string());
                ResponseTemplate::new(200).set_body_json(json!({"items": items, "bookmark": next}))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v5/pins"))
            .and(move |_: &Request| s.lock().unwrap().lose_answer)
            .respond_with_err(|_: &Request| std::io::Error::other("connection reset"))
            .with_priority(1)
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/v5/pins"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if let Some((status, code, message)) = s.refuse_pin {
                    return refusal(status, code, message);
                }
                let mut b: Value = serde_json::from_slice(&r.body).unwrap();
                if let Some(fetch) = s.fetch {
                    let source = &b["media_source"];
                    let items = source["items"].as_array().into_iter().flatten();
                    let links = items.map(|i| &i["url"]);
                    let links = links.chain([&source["url"], &source["cover_image_url"]]);
                    let got: Vec<_> = links.filter_map(Value::as_str).map(fetch).collect();
                    s.fetched.extend(got);
                }
                b["id"] = json!("813744226420795884");
                let answer = ResponseTemplate::new(201).set_body_json(b);
                answer.set_delay(s.slow_pin.unwrap_or_default())
            })
            .mount(&server)
            .await;

        let s = st.clone();
        let uri = server.uri();
        Mock::given(method("POST"))
            .and(path("/v5/media"))
            .respond_with(move |r: &Request| {
                let s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                let b: Value = serde_json::from_slice(&r.body).unwrap();
                assert_eq!(b, json!({"media_type": "video"}));
                let p: serde_json::Map<String, Value> = s
                    .parameters
                    .iter()
                    .map(|(k, v)| (k.to_string(), json!(v)))
                    .collect();
                ResponseTemplate::new(201).set_body_json(json!({
                    "media_id": "12345", "media_type": "video",
                    "upload_url": format!("{uri}/files"), "upload_parameters": p
                }))
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("POST"))
            .and(path("/files"))
            .respond_with(move |_: &Request| match s.lock().unwrap().refuse_file {
                Some((status, code)) => ResponseTemplate::new(status).set_body_string(format!(
                    "<?xml version=\"1.0\"?><Error><Code>{code}</Code>\
                     <Message>The file was refused: {code}</Message></Error>"
                )),
                None => ResponseTemplate::new(204),
            })
            .mount(&server)
            .await;

        let s = st.clone();
        Mock::given(method("GET"))
            .and(path("/v5/media/12345"))
            .respond_with(move |r: &Request| {
                let mut s = s.lock().unwrap();
                if let Some(no) = refused(&s, r) {
                    return no;
                }
                if let Some(status) = s.trouble {
                    return refusal(status, 0, "trouble");
                }
                let state = match s.states.is_empty() {
                    true => "succeeded",
                    false => s.states.remove(0),
                };
                ResponseTemplate::new(200).set_body_json(json!({
                    "media_id": "12345", "media_type": "video", "status": state
                }))
            })
            .mount(&server)
            .await;
        Self { server, st }
    }

    /// The pins that were asked for.
    pub async fn pins(&self) -> Vec<Value> {
        let all = self.requests("POST", "/v5/pins").await;
        all.iter()
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect()
    }

    pub fn s(&self) -> std::sync::MutexGuard<'_, St> {
        self.st.lock().unwrap()
    }

    pub fn api(&self) -> String {
        format!("{}/v5", self.server.uri())
    }

    pub async fn requests(&self, verb: &str, p: &str) -> Vec<Request> {
        let all = self.server.received_requests().await.unwrap();
        all.into_iter()
            .filter(|r| r.method.as_str() == verb && r.url.path() == p)
            .collect()
    }
}

/// The parts of a form upload: name, and the bytes.
pub fn parts(r: &Request) -> Vec<(String, Vec<u8>)> {
    let kind = header(r, "content-type");
    let edge = format!("--{}", kind.split_once("boundary=").unwrap().1);
    let find = |from: usize, what: &[u8]| {
        let at = r.body[from..].windows(what.len()).position(|w| w == what);
        at.map(|i| from + i)
    };
    let mut out = vec![];
    let mut at = find(0, edge.as_bytes()).unwrap() + edge.len();
    while let Some(end) = find(at, format!("\r\n{edge}").as_bytes()) {
        let body = find(at, b"\r\n\r\n").unwrap() + 4;
        let head = String::from_utf8_lossy(&r.body[at..body]).into_owned();
        let name = head.split("name=\"").nth(1).unwrap();
        let name = name.split('"').next().unwrap().to_string();
        out.push((name, r.body[body..end].to_vec()));
        at = end + 2 + edge.len();
    }
    out
}

/// A file that is recognised as an MP4, `size` bytes long.
pub fn mp4(dir: &Path, name: &str, size: usize) -> PathBuf {
    let mut b = vec![0, 0, 0, 24];
    b.extend(b"ftypisom\0\0\x02\0isomiso2");
    b.extend((b.len()..size).map(|i| (i % 251) as u8 ^ (i >> 16) as u8));
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}
