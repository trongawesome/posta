//! Link detection, as Postiz's `libraries/helpers/src/utils/strip.links.ts`.
//!
//! The JavaScript patterns use the `iu` flags. Under them `\w` and `\b` mean
//! ASCII word characters plus `ſ` (U+017F) and the Kelvin sign (U+212A), which
//! case-fold into ASCII; Rust's `\w` and `\b` are Unicode-wide, so they are
//! spelled out here. Case folding (`(?i)`) is simple Unicode folding in both.

use std::sync::LazyLock;

use fancy_regex::Regex;

/// JavaScript `\w` under the `iu` flags.
pub(crate) const WORD: &str = r"[A-Za-z0-9_\x{17F}\x{212A}]";

/// JavaScript `\b` under the `iu` flags.
pub(crate) fn boundary() -> String {
    format!("(?:(?<={WORD})(?!{WORD})|(?<!{WORD})(?={WORD}))")
}

/// The source of `urlRegex()` (strip.links.ts:44): a scheme'd URL or a bare
/// domain with one of the TLDs X linkifies. To be compiled with `(?i)`.
/// The source of `schemeUrl` (strip.links.ts:19): only links that start with
/// `http://` or `https://`. To be compiled with `(?i)`.
pub(crate) fn scheme_url_source() -> String {
    url_parts().0
}

pub(crate) fn url_source() -> String {
    let (scheme_url, bare_domain) = url_parts();
    format!("(?:{scheme_url})|(?:{bare_domain})")
}

/// `schemeUrl` and `bareDomain`.
fn url_parts() -> (String, String) {
    let b = boundary();
    let url_letter = r"(?![\x00-\x7F\x{FF00}-\x{FFEF}\p{sc=Common}\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}\p{sc=Thai}\p{sc=Lao}\p{sc=Khmer}\p{sc=Myanmar}])[\p{L}\p{M}\p{N}]";
    let url_char = format!(
        r"(?:&amp;|(?!&[a-zA-Z0-9#]+;)[-a-zA-Z0-9@:%_+.~#?&/=!$*]|[,;](?!https?://)|'(?!s{b})|{url_letter})"
    );
    let url_parens = format!(r"\((?:{url_char})*\)");
    let url_path =
        format!(r"(?:{url_char}|{url_parens})*(?:[-a-zA-Z0-9@%_+~#/=]|{url_letter}|{url_parens})");
    let scheme_url = format!(
        r"https?://(?:www\.)?[-a-zA-Z0-9@:%._+~#=]{{1,256}}\.[a-zA-Z0-9()]{{1,6}}{b}(?:(?=[/?#:]){url_path})?"
    );
    let tlds = "online|store|cloud|social|world|blog|shop|site|tech|news|live|link|info|app|dev|xyz|com|net|org|edu|gov|biz|io|co|ai|me|tv|cc|ly|gl|sh|fm|am|be|to|gg|so|is|us|uk|ca|au|de|fr|es|it|nl|se|no|dk|fi|pl|ch|at|ie|nz|za|in|jp|br|mx|ru|eu";
    let bare_domain = format!(
        r"(?<![A-Za-z0-9_\x{{17F}}\x{{212A}}@./-])(?:[a-zA-Z0-9-]+\.)+(?:{tlds}){b}(?:/(?:{url_path})?)?"
    );
    (scheme_url, bare_domain)
}

pub(crate) fn fancy(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(r) => r,
        // INFALLIBLE: the patterns are constants covered by the tests
        Err(e) => panic!("posta-text: bad pattern: {e}"),
    }
}

static URL: LazyLock<Regex> = LazyLock::new(|| fancy(&format!("(?i){}", url_source())));
static SCHEME_URL: LazyLock<Regex> =
    LazyLock::new(|| fancy(&format!("(?i){}", scheme_url_source())));
static URL_AND_PUNCT: LazyLock<Regex> =
    LazyLock::new(|| fancy(&format!("(?i)(?:{})[.,!?;:]*", url_source())));

/// Whether `text` holds a link (`hasLinks`, strip.links.ts:47): a scheme'd URL
/// or a bare domain such as `postiz.com` or `bit.ly/abc`, but not an email.
pub fn has_links(text: &str) -> bool {
    URL.is_match(text).unwrap_or(false)
}

/// Removes every link and the punctuation right after it (`stripLinks`,
/// strip.links.ts:51), then empty anchors, runs of spaces or tabs, spaces before
/// a newline, and surrounding whitespace.
pub fn strip_links(text: &str) -> String {
    let removed = URL_AND_PUNCT.replace_all(text, "");
    let empty_anchor = crate::js::re(&format!(
        r"{}(?:>|[^A-Za-z0-9_>][^>]*>)[{}]*{}",
        crate::js::ci("<a"),
        crate::js::SPACE_CLASS,
        crate::js::ci("</a>")
    ));
    let s = empty_anchor.replace_all(&removed, "");
    let s = crate::js::re("[ \t]{2,}").replace_all(&s, " ");
    let s = crate::js::re(" +\n").replace_all(&s, "\n");
    crate::js::trim(&s).to_string()
}

/// Every `http(s)://` link in `text`, in order, as Postiz's short-link
/// service finds them (`schemeUrl`, short.link.service.ts). Bare domains
/// such as `example.com` are not included.
pub fn scheme_urls(text: &str) -> Vec<String> {
    SCHEME_URL
        .find_iter(text)
        .filter_map(Result::ok)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// `text` with each `http(s)://` link replaced by what `f` returns for it.
pub fn replace_scheme_urls(text: &str, mut f: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in SCHEME_URL.find_iter(text).filter_map(Result::ok) {
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(m.as_str()));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod scheme_tests {
    use super::*;

    #[test]
    fn finds_and_replaces_scheme_links_only() {
        let t =
            "See https://example.com/a?b=1&amp;c=2, and www.x.com or example.org. Also http://b.io";
        assert_eq!(
            scheme_urls(t),
            vec!["https://example.com/a?b=1&amp;c=2", "http://b.io"]
        );
        assert_eq!(
            replace_scheme_urls("x https://a.com/1 y https://a.com/12", |u| format!("<{u}>")),
            "x <https://a.com/1> y <https://a.com/12>"
        );
    }
}
