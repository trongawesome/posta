//! Outgoing HTTP for automation: feeds, webhooks and media from a web
//! address. Every request goes through [`request`]:
//!
//! - only `http://` and `https://` addresses;
//! - the host is resolved here and the connection pinned to the address
//!   that was checked, so a second DNS answer can't swap in another one;
//!   with [`Reach::PublicOnly`] loopback, private, link-local, shared,
//!   multicast and reserved addresses are refused (IPv4-mapped IPv6 too);
//! - redirects are followed by hand (at most [`MAX_REDIRECTS`]), each hop
//!   checked the same way; system proxies are not used, as they would
//!   resolve the name again;
//! - the body is read up to a cap and the read stops there.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Method, Url};

use crate::error::{Error, Result};

pub const MAX_REDIRECTS: usize = 5;

/// Which addresses a request may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Any address, this computer and the local network included: for
    /// addresses the person typed into Posta themselves (feeds, webhooks,
    /// media from the app).
    Any,
    /// Public internet addresses only: for addresses that come through the
    /// MCP server or the local HTTP API, which a program or a page could
    /// have chosen.
    PublicOnly,
}

pub struct Limits {
    pub max_bytes: u64,
    pub timeout: Duration,
    pub reach: Reach,
    pub follow_redirects: bool,
}

pub struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
    /// The address of the last hop.
    pub url: Url,
}

/// Checks the address form: `http(s)://host...`. Returns it parsed.
pub fn check_url(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    let url =
        Url::parse(raw).map_err(|_| Error::Invalid(format!("“{raw}” is not a web address")))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(Error::Invalid(format!(
                "only http:// and https:// addresses can be used, not {other}:"
            )));
        }
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(Error::Invalid(format!("“{raw}” has no host name")));
    }
    Ok(url)
}

/// Whether `ip` is an ordinary public internet address.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let s = v6.segments();
            // NAT64 (64:ff9b::/96) carries an IPv4 address.
            if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
                let o = v6.octets();
                return is_public_v4(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] & 0xffc0) == 0xfec0 // site-local (deprecated)
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || v6 == Ipv6Addr::from([0u8; 16])
                || (s[0..6] == [0, 0, 0, 0, 0, 0])) // IPv4-compatible
        }
    }
}

fn is_public_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    !(v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // shared (CGNAT) 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF 192.0.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking 198.18/15
        || o[0] >= 240) // reserved
}

/// Resolves `url`'s host and picks the address to connect to.
async fn resolve(url: &Url, reach: Reach) -> Result<SocketAddr> {
    let host = url.host_str().unwrap_or_default();
    let port = url.port_or_known_default().unwrap_or(80);
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = match bare.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::time::timeout(
            Duration::from_secs(10),
            tokio::net::lookup_host((bare, port)),
        )
        .await
        .map_err(|_| Error::Invalid(format!("could not find {host}: the lookup timed out")))?
        .map_err(|_| Error::Invalid(format!("could not find {host}. Check the address")))?
        .collect(),
    };
    if addrs.is_empty() {
        return Err(Error::Invalid(format!(
            "could not find {host}. Check the address"
        )));
    }
    if reach == Reach::PublicOnly && addrs.iter().any(|a| !is_public(a.ip())) {
        return Err(Error::Invalid(format!(
            "{host} is on this computer or a private network, which is not allowed here"
        )));
    }
    Ok(addrs[0])
}

/// Sends one request and reads the answer, following redirects for `GET`
/// when `limits.follow_redirects` is set.
pub async fn request(
    method: Method,
    url: &str,
    headers: &[(&str, String)],
    body: Option<Vec<u8>>,
    limits: &Limits,
) -> Result<Response> {
    let mut url = check_url(url)?;
    let mut hops = 0;
    loop {
        let addr = resolve(&url, limits.reach).await?;
        let host = url.host_str().unwrap_or_default().to_string();
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .timeout(limits.timeout)
            .user_agent(concat!("Posta/", env!("CARGO_PKG_VERSION")));
        if host.parse::<IpAddr>().is_err() && !host.starts_with('[') {
            builder = builder.resolve(&host, addr);
        }
        let client = builder
            .build()
            .map_err(|e| Error::Invalid(format!("could not prepare the request: {e}")))?;
        let mut req = client.request(method.clone(), url.clone());
        for (k, v) in headers {
            if let (Ok(k), Ok(v)) = (HeaderName::try_from(*k), HeaderValue::try_from(v.as_str())) {
                req = req.header(k, v);
            }
        }
        if let Some(b) = &body {
            req = req.body(b.clone());
        }
        let mut resp = req.send().await.map_err(|e| {
            Error::Invalid(if e.is_timeout() {
                format!("{host} did not answer in time")
            } else {
                format!("could not reach {host}")
            })
        })?;
        let status = resp.status();
        if status.is_redirection() && limits.follow_redirects && method == Method::GET {
            let next = resp
                .headers()
                .get(LOCATION)
                .and_then(|l| l.to_str().ok())
                .and_then(|l| url.join(l).ok());
            if let Some(next) = next {
                hops += 1;
                if hops > MAX_REDIRECTS {
                    return Err(Error::Invalid(format!(
                        "{host} redirected more than {MAX_REDIRECTS} times"
                    )));
                }
                url = check_url(next.as_str())?;
                continue;
            }
        }
        if resp.content_length().is_some_and(|n| n > limits.max_bytes) {
            return Err(too_big(limits.max_bytes));
        }
        let mut out = Vec::new();
        loop {
            let chunk = resp
                .chunk()
                .await
                .map_err(|_| Error::Invalid(format!("the answer from {host} was cut off")))?;
            let Some(chunk) = chunk else { break };
            if out.len() as u64 + chunk.len() as u64 > limits.max_bytes {
                return Err(too_big(limits.max_bytes));
            }
            out.extend_from_slice(&chunk);
        }
        return Ok(Response {
            status: status.as_u16(),
            headers: resp.headers().clone(),
            body: out,
            url,
        });
    }
}

fn too_big(max: u64) -> Error {
    Error::Invalid(format!(
        "the file is larger than {} MB, the most Posta takes",
        max / (1024 * 1024)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_addresses() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad} should be refused");
        }
        for good in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(is_public(good.parse().unwrap()), "{good} should be allowed");
        }
    }

    #[test]
    fn only_web_addresses() {
        assert!(check_url("https://example.com/feed").is_ok());
        assert!(check_url("http://127.0.0.1:8080/x").is_ok());
        for bad in [
            "file:///etc/passwd",
            "ftp://x.org/a",
            "javascript:alert(1)",
            "nope",
            "http://",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }
}
