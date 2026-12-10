//! Links in posts (additions 0.13): short links with click counts
//! ([`shortener`]) and link preview cards ([`preview`]).

pub mod preview;
pub mod shortener;

pub use preview::LinkPreview;
pub use shortener::{
    LinkClicks, PostLinkClicks, SHORTEN_SETTING, ShortenerInput, ShortenerService,
    ShortenerSettings,
};

/// The first `http(s)://` link in a post's text (HTML or plain), with
/// `&amp;` decoded.
pub fn first_link(content: &str) -> Option<String> {
    links_in(content).into_iter().next()
}

/// Every `http(s)://` link in a post's text, in order, without repeats, as
/// a person reads them (as plain text, paragraphs on their own lines).
pub fn links_in(content: &str) -> Vec<String> {
    let text = if posta_text::is_plain_text(content) {
        content.to_string()
    } else {
        posta_text::to_plain(content, None)
    };
    let mut out: Vec<String> = Vec::new();
    for u in posta_text::scheme_urls(&text) {
        let u = decode_amp(&u);
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

pub(crate) fn decode_amp(s: &str) -> String {
    s.replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_as_shown() {
        let html = "<p>Read https://example.com/a?x=1&amp;y=2 now</p><p>and http://b.io, https://example.com/a?x=1&amp;y=2</p>";
        assert_eq!(
            links_in(html),
            vec!["https://example.com/a?x=1&y=2", "http://b.io"]
        );
        assert_eq!(first_link("no links, example.com"), None);
    }
}
