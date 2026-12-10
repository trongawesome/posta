//! Link preview cards: the title, description and picture a page gives in
//! its Open Graph tags (`og:title`, `og:description`, `og:image`), with the
//! Twitter-card tags, `<title>` and `<meta name="description">` as
//! fallbacks.
//!
//! Pages and pictures are read with the automation fetcher
//! (`automation::fetch::request`): `http(s)` only, every address checked
//! (with [`Reach::PublicOnly`], public addresses only) and the connection
//! pinned to it, redirects re-checked, and the body capped.
//!
//! Postiz has no link cards: its LinkedIn provider posts the text alone.
//! LinkedIn's Posts API does not read the page itself ("does not support URL
//! scraping for article post creation"), so the card is built here.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};

use crate::Posta;
use crate::automation::fetch::{self, Limits, Reach};
use crate::error::{Error, Result};

/// The most of a page Posta reads.
pub const MAX_PAGE_BYTES: u64 = 3 * 1024 * 1024;
/// The largest picture Posta takes for a card.
pub const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
/// Title and description are cut to these many characters.
pub const MAX_TITLE: usize = 200;
pub const MAX_DESCRIPTION: usize = 300;

/// What a card shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPreview {
    /// The link as written in the post.
    pub url: String,
    pub title: String,
    pub description: Option<String>,
    /// The picture's address, resolved against the page.
    pub image_url: Option<String>,
    /// The site's name (`og:site_name`), else the host.
    pub site: String,
}

fn limits(max_bytes: u64, reach: Reach) -> Limits {
    Limits {
        max_bytes,
        timeout: Duration::from_secs(15),
        reach,
        follow_redirects: true,
    }
}

/// Reads `url` and builds its card. Fails when the page can't be read, is
/// not HTML or has no title at all.
pub async fn fetch_preview(url: &str, reach: Reach) -> Result<LinkPreview> {
    let resp = fetch::request(
        Method::GET,
        url,
        &[("Accept", "text/html,application/xhtml+xml".to_string())],
        None,
        &limits(MAX_PAGE_BYTES, reach),
    )
    .await?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Invalid(format!("the page answered {}", resp.status)));
    }
    let ctype = resp
        .headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !ctype.is_empty() && !ctype.contains("html") {
        return Err(Error::Invalid("the link is not a web page".into()));
    }
    let html = String::from_utf8_lossy(&resp.body);
    parse(&html, url, &resp.url).ok_or_else(|| Error::Invalid("the page has no title".into()))
}

/// Downloads a card's picture: `(bytes, mime)`. Only JPEG, PNG and GIF
/// (what LinkedIn's image upload takes), at most [`MAX_IMAGE_BYTES`].
pub async fn fetch_image(url: &str, reach: Reach) -> Result<(Vec<u8>, String)> {
    let resp = fetch::request(
        Method::GET,
        url,
        &[("Accept", "image/*".to_string())],
        None,
        &limits(MAX_IMAGE_BYTES, reach),
    )
    .await?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::Invalid(format!(
            "the picture answered {}",
            resp.status
        )));
    }
    let mime = match crate::media::sniff(&resp.body) {
        Ok((m, _)) if matches!(m, "image/jpeg" | "image/png" | "image/gif") => m.to_string(),
        _ => {
            return Err(Error::Invalid(
                "the card picture is not a JPEG, PNG or GIF".into(),
            ));
        }
    };
    Ok((resp.body, mime))
}

static META: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<meta\b[^>]*>").expect("regex"));
static ATTR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)([a-z_:][-a-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#)
        .expect("regex")
});
static TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<title\b[^>]*>(.*?)</title>").expect("regex"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("regex"));

fn decode(s: &str) -> String {
    let s = s
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#039;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    SPACES.replace_all(s.trim(), " ").into_owned()
}

fn cut(s: String, max: usize) -> String {
    if s.chars().count() <= max {
        return s;
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

/// Builds the card from a page's HTML. `link` is the link as written,
/// `page` the address the page came from (after redirects), used to resolve
/// a relative picture address.
pub fn parse(html: &str, link: &str, page: &Url) -> Option<LinkPreview> {
    let mut tags: Vec<(String, String)> = Vec::new();
    for m in META.find_iter(html) {
        let mut key = None;
        let mut content = None;
        for a in ATTR.captures_iter(m.as_str()) {
            let name = a[1].to_ascii_lowercase();
            let value = a
                .get(2)
                .or_else(|| a.get(3))
                .or_else(|| a.get(4))
                .map(|v| v.as_str())
                .unwrap_or_default();
            match name.as_str() {
                "property" | "name" if key.is_none() => key = Some(value.to_ascii_lowercase()),
                "content" => content = Some(decode(value)),
                _ => {}
            }
        }
        if let (Some(k), Some(c)) = (key, content)
            && !c.is_empty()
        {
            tags.push((k, c));
        }
    }
    let get = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| tags.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()))
    };
    let title = get(&["og:title", "twitter:title"]).or_else(|| {
        TITLE
            .captures(html)
            .map(|c| decode(&c[1]))
            .filter(|t| !t.is_empty())
    })?;
    let description = get(&["og:description", "twitter:description", "description"]);
    let image_url = get(&[
        "og:image:secure_url",
        "og:image",
        "og:image:url",
        "twitter:image",
    ])
    .and_then(|i| page.join(&i).ok())
    .filter(|u| matches!(u.scheme(), "http" | "https"))
    .map(|u| u.to_string());
    let site = get(&["og:site_name"]).unwrap_or_else(|| {
        page.host_str()
            .unwrap_or_default()
            .trim_start_matches("www.")
            .to_string()
    });
    Some(LinkPreview {
        url: link.to_string(),
        title: cut(title, MAX_TITLE),
        description: description.map(|d| cut(d, MAX_DESCRIPTION)),
        image_url,
        site,
    })
}

impl Posta {
    /// The card for `url`, as LinkedIn posts will show it. `reach`: the app
    /// passes [`Reach::PublicOnly`], as sending does.
    pub async fn link_preview(&self, url: &str, reach: Reach) -> Result<LinkPreview> {
        fetch_preview(url, reach).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_open_graph_then_falls_back() {
        let page = Url::parse("https://www.example.com/blog/post").unwrap();
        let html = r#"<html><head>
            <title>Fallback</title>
            <meta property="og:title" content="Big &amp; bold">
            <meta content='About   things' property='og:description'>
            <meta property="og:image" content="/img/card.png">
            </head></html>"#;
        let p = parse(html, "https://example.com/x", &page).unwrap();
        assert_eq!(p.title, "Big & bold");
        assert_eq!(p.description.as_deref(), Some("About things"));
        assert_eq!(
            p.image_url.as_deref(),
            Some("https://www.example.com/img/card.png")
        );
        assert_eq!(p.site, "example.com");
        assert_eq!(p.url, "https://example.com/x");

        let p = parse(
            "<title> Plain page </title><meta name=description content=Hello>",
            "https://a.io",
            &Url::parse("https://a.io").unwrap(),
        )
        .unwrap();
        assert_eq!(p.title, "Plain page");
        assert_eq!(p.description.as_deref(), Some("Hello"));
        assert!(p.image_url.is_none());

        assert!(parse("<p>no title</p>", "https://a.io", &page).is_none());
        // A javascript: picture is ignored.
        let p = parse(
            r#"<meta property="og:title" content="T"><meta property="og:image" content="javascript:alert(1)">"#,
            "https://a.io",
            &page,
        )
        .unwrap();
        assert!(p.image_url.is_none());
    }

    #[test]
    fn long_text_is_cut() {
        let long = "x".repeat(500);
        let html = format!(
            r#"<meta property="og:title" content="{long}"><meta property="og:description" content="{long}">"#
        );
        let p = parse(&html, "https://a.io", &Url::parse("https://a.io").unwrap()).unwrap();
        assert_eq!(p.title.chars().count(), MAX_TITLE);
        assert_eq!(p.description.unwrap().chars().count(), MAX_DESCRIPTION);
    }
}
