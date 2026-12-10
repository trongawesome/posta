//! Outgoing HTTP for automation: feeds, webhooks and media from a web
//! address. Every request goes through [`request`]:
//!
//! - only `http://` and `https://` addresses;
//! - the host is resolved here and the connection pinned to the address
//!   that was checked, so a second DNS answer can't swap in another one;
//!   with [`Reach::PublicOnly`] loopback, private, link-local, shared,
//!   multicast and reserved addresses are refused, and IPv6 must be global
//!   unicast (`2000::/3` without its special ranges; 6to4 and NAT64
//!   addresses are judged by the IPv4 address they carry);
//! - redirects are followed by hand (at most [`MAX_REDIRECTS`]), each hop
//!   checked the same way. [`Reach::Any`] covers the address given only: a
//!   redirect may stay on that same host and port while no public address
//!   was met, and any other hop must be public, so a feed or file on the
//!   internet can't send Posta into this computer or the local network. A
//!   redirect from `https://` to `http://` is refused. System proxies are
//!   not used, as they would resolve the name again;
//! - the body is read up to a cap and the read stops there.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Method, Url};

use crate::error::{Error, Result};

pub const MAX_REDIRECTS: usize = 5;

/// Which addresses a request may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Any address, this computer and the local network included, for the
    /// address itself: for addresses the person typed into Posta themselves
    /// (feeds, webhooks, media from the app). Redirects elsewhere must be
    /// public (see the module notes).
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
///
/// IPv6 must be global unicast (`2000::/3`) outside the special-purpose
/// ranges; addresses that carry an IPv4 address (IPv4-mapped, 6to4 and the
/// well-known NAT64 prefix) are judged by that IPv4 address. Everything
/// else (loopback, the IPv4-compatible and IPv4-translated forms,
/// discard-only `100::/64`, local-use NAT64 `64:ff9b:1::/48`, unique and
/// link local, multicast...) is outside `2000::/3` and so refused.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let s = v6.segments();
            let o = v6.octets();
            // Well-known NAT64 (64:ff9b::/96) carries an IPv4 address.
            if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
                return is_public_v4(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
            }
            // Global unicast only.
            if (s[0] & 0xe000) != 0x2000 {
                return false;
            }
            // 6to4 (2002::/16) tunnels to the IPv4 address in bits 16..48.
            if s[0] == 0x2002 {
                return is_public_v4(Ipv4Addr::new(o[2], o[3], o[4], o[5]));
            }
            !((s[0] == 0x2001 && s[1] < 0x0200) // 2001::/23: Teredo, benchmarking, ORCHID...
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] & 0xfff0) == 0x3ff0) // documentation 3fff::/20 and the rest of 3ff0::/12
        }
    }
}

/// Whether `host` (a name or an address, without port) is this computer or
/// the local network, judged from the name alone (nothing is looked up):
/// an address that is not public, `localhost` and `*.localhost`, a name
/// without a dot (`ollama`, `nas`), or one under `.local`, `.lan`,
/// `.home`, `.internal` or `.home.arpa`. Used to allow keys over `http://`
/// and mail sign-in without encryption only where traffic stays local.
pub fn is_local_host(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !is_public(ip);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return false;
    }
    !name.contains('.')
        || name == "localhost"
        || [
            ".localhost",
            ".local",
            ".lan",
            ".home",
            ".internal",
            ".home.arpa",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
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

/// The reach of a redirect hop to `next`, for a request that started at
/// `first` with `reach`. [`Reach::Any`] covers the first address only: a
/// later hop may reach this computer or the local network only while it
/// stays on the first host and port and no hop so far was public.
pub fn hop_reach(reach: Reach, first: &Url, next: &Url, seen_public: bool) -> Reach {
    let same_place = first.host_str() == next.host_str()
        && first.port_or_known_default() == next.port_or_known_default();
    if reach == Reach::Any && !seen_public && same_place {
        Reach::Any
    } else {
        Reach::PublicOnly
    }
}

/// Refuses a redirect from `https://` to `http://`.
pub fn check_redirect(from: &Url, to: &Url) -> Result<()> {
    if from.scheme() == "https" && to.scheme() != "https" {
        return Err(Error::Invalid(format!(
            "{} redirected from a secure https:// address to an insecure one, which Posta does not follow",
            from.host_str().unwrap_or_default()
        )));
    }
    Ok(())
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
    let first = check_url(url)?;
    let mut url = first.clone();
    let mut reach = limits.reach;
    let mut seen_public = false;
    let mut hops = 0;
    loop {
        let addr = resolve(&url, reach).await?;
        seen_public |= is_public(addr.ip());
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
                let next = check_url(next.as_str())?;
                check_redirect(&url, &next)?;
                reach = hop_reach(limits.reach, &first, &next, seen_public);
                url = next;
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

    /// Review finding: IPv6 forms that embed or tunnel to an IPv4 address,
    /// and other special ranges, counted as public.
    #[test]
    fn ipv6_that_carries_ipv4_or_is_special_is_refused() {
        for bad in [
            "2002:7f00:1::1",                       // 6to4 of 127.0.0.1
            "2002:c0a8:101::1",                     // 6to4 of 192.168.1.1
            "2002:a9fe:a9fe::1",                    // 6to4 of 169.254.169.254
            "2001:0:4136:e378:8000:63bf:3fff:fdd2", // Teredo
            "64:ff9b:1::a00:1",                     // local-use NAT64
            "::ffff:0:7f00:1",                      // IPv4-translated
            "100::1",                               // discard-only
            "2001:10::1",                           // ORCHID
            "2001:20::1",                           // ORCHIDv2
            "2001:2::1",                            // benchmarking
            "3fff::1",                              // documentation
            "::7f00:1",                             // IPv4-compatible
            "4000::1",                              // outside 2000::/3
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad} should be refused");
        }
        // Tunnels and translations to public IPv4 addresses are fine.
        for good in [
            "2002:5db8:d822::1",  // 6to4 of 93.184.216.34
            "64:ff9b::5db8:d822", // NAT64 of 93.184.216.34
            "2a00:1450:4001:80b::200e",
        ] {
            assert!(is_public(good.parse().unwrap()), "{good} should be allowed");
        }
    }

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    /// Review finding: with `Reach::Any` a redirect could lead anywhere,
    /// this computer and the local network included.
    #[test]
    fn any_covers_the_first_address_only() {
        let first = u("http://127.0.0.1:8080/feed");
        // The same local server is still fine (`/feed` -> `/feed/`).
        assert_eq!(
            hop_reach(Reach::Any, &first, &u("http://127.0.0.1:8080/feed/"), false),
            Reach::Any
        );
        // Another port or host must be public.
        for next in ["http://127.0.0.1:9000/x", "http://192.168.1.2:8080/x"] {
            assert_eq!(
                hop_reach(Reach::Any, &first, &u(next), false),
                Reach::PublicOnly,
                "{next}"
            );
        }
        // Once a hop was public, every later hop must be public too.
        let public = u("https://feeds.example.com/rss");
        assert_eq!(
            hop_reach(Reach::Any, &public, &u("https://feeds.example.com/2"), true),
            Reach::PublicOnly
        );
        assert_eq!(
            hop_reach(Reach::PublicOnly, &first, &first, false),
            Reach::PublicOnly
        );
    }

    /// Honest use: http -> https and public -> public redirects still work.
    #[tokio::test]
    async fn ordinary_redirects_are_still_followed() {
        let from = u("http://feeds.example.com/rss");
        let to = u("https://feeds.example.com/rss");
        assert!(check_redirect(&from, &to).is_ok());
        assert!(check_redirect(&to, &u("https://cdn.example.net/rss.xml")).is_ok());
        // A public next hop passes the public-only check (an address
        // literal, so nothing is looked up)...
        let next = u("https://93.184.216.34/rss.xml");
        let reach = hop_reach(Reach::Any, &from, &next, true);
        assert!(resolve(&next, reach).await.is_ok());
        // ...and a hop from there to this computer does not.
        let back = u("http://127.0.0.1:631/");
        let reach = hop_reach(Reach::Any, &next, &back, true);
        assert!(resolve(&back, reach).await.is_err());
    }

    #[test]
    fn https_to_http_redirects_are_refused() {
        let err = check_redirect(
            &u("https://feeds.example.com/rss"),
            &u("http://feeds.example.com/rss"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("insecure"), "{err}");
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
