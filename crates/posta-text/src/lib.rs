//! Post text handling for Posta, ported from Postiz (AGPL-3.0) so a post
//! comes out exactly as Postiz would send it.
//!
//! The composer stores restricted HTML (`<p>`, `<strong>`, `<u>`, `<h1>`-`<h3>`,
//! `<ul>`/`<li>`, `<a>`, mention `<span>`s, `<img>`). Each platform takes one of
//! four shapes ([`Editor`]), produced by [`strip_html_validation`]:
//!
//! | Postiz `editor` | here | platforms |
//! |---|---|---|
//! | `normal` | [`to_plain`] (bold/underline as Unicode look-alikes) | LinkedIn, Bluesky, Threads, Mastodon, Facebook, Instagram, ... and X tweets |
//! | `markdown` | [`to_markdown`] | Discord, Medium, dev.to, Hashnode, Whop |
//! | `html` | [`to_platform_html`] | Telegram, WordPress, Listmonk, X articles |
//! | `none` | [`to_preview_text`] | the calendar preview |
//!
//! Mentions are written per platform with [`MentionFormat`]; links are found
//! with [`has_links`] / [`strip_links`]; lengths are counted with
//! [`count_length`] (X uses twitter-text weighting).
//!
//! Every function is checked against cases recorded from the original
//! TypeScript (`tests/fixtures/cases.jsonl`, replayed by `tests/parity.rs`).
//! Quirks of the original are kept on purpose; the notable ones:
//!
//! - In `normal` mode a `<pre>` tag is read as a paragraph (`<p[^>]*>` matches
//!   `<pre>`), and the first paragraph tag only is dropped without a newline.
//! - In `normal` mode without `<p` in the HTML, the parse5-serialised HTML is
//!   returned as is, tags included.
//! - `markdown` decodes `&amp;` before dropping tags, so `&amp;lt;` written by a
//!   user becomes `<`.
//! - A `<` followed by a newline outside a tag becomes `"< "` (striptags).

mod count;
mod html;
mod js;
mod links;
mod mention;
mod strip;
mod striptags;

pub use count::{count_length, text_slicer, weighted_length};
pub use html::normalize_fragment;
pub use links::{has_links, replace_scheme_urls, scheme_urls, strip_links};
pub use mention::MentionFormat;
pub use strip::{
    convert_images, convert_mention, convert_to_ascii, strip_html_validation, Editor, MentionFn,
    StripOptions,
};
pub use striptags::striptags;

/// Whether Postiz would treat the content as plain text: it holds no tag
/// (`!/<\/?[a-z][\s\S]*>/i.test(content)` in the post activity). Pass the
/// result as [`StripOptions::plain`].
pub fn is_plain_text(content: &str) -> bool {
    use std::sync::LazyLock;
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| js::re("</?[A-Za-z](?s:.*)>"));
    !TAG.is_match(content)
}

/// Plain text for `normal` platforms, as Postiz publishes it: paragraphs on
/// their own lines, bold and underline as Unicode look-alikes, links as their
/// URL, list items as `- item`, mentions in the platform's format.
pub fn to_plain(html: &str, mention: Option<MentionFormat>) -> String {
    let format = mention.map(|m| move |id: &str, name: &str| m.format(id, name));
    strip_html_validation(
        Editor::Normal,
        html,
        StripOptions {
            replace_bold: true,
            plain: is_plain_text(html),
            mention: format.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String),
            ..StripOptions::default()
        },
    )
}

/// Markdown for `markdown` platforms, as Postiz publishes it.
pub fn to_markdown(html: &str, mention: Option<MentionFormat>) -> String {
    let format = mention.map(|m| move |id: &str, name: &str| m.format(id, name));
    strip_html_validation(
        Editor::Markdown,
        html,
        StripOptions {
            replace_bold: true,
            plain: is_plain_text(html),
            mention: format.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String),
            ..StripOptions::default()
        },
    )
}

/// HTML for `html` platforms: only `ul li h1 h2 h3 p strong u a br` (and `img`
/// with `inline_images`) are kept, entities decoded, as Postiz publishes it.
pub fn to_platform_html(html: &str, mention: Option<MentionFormat>, inline_images: bool) -> String {
    let format = mention.map(|m| move |id: &str, name: &str| m.format(id, name));
    strip_html_validation(
        Editor::Html,
        html,
        StripOptions {
            replace_bold: true,
            plain: is_plain_text(html),
            mention: format.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String),
            inline_images,
            ..StripOptions::default()
        },
    )
}

/// Text with every tag removed and entities decoded, as Postiz's calendar
/// preview shows a post (`stripHtmlValidation('none', html, false, true)`).
pub fn to_preview_text(html: &str) -> String {
    strip_html_validation(
        Editor::None,
        html,
        StripOptions {
            none: true,
            ..StripOptions::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrappers_make_postiz_calls() {
        let html = "<p>Hi <strong>you</strong></p><p>bye</p>";
        assert_eq!(to_plain(html, None), "Hi 𝘆𝗼𝘂\nbye");
        assert_eq!(to_markdown(html, None), "Hi **you**\nbye\n");
        assert_eq!(to_platform_html(html, None, false), html);
        assert_eq!(to_preview_text(html), "Hi youbye");
        assert_eq!(to_plain("no tags <here", None), "no tags <here");
        assert!(is_plain_text("a < b"));
        assert!(!is_plain_text("<p>x</p>"));
    }

    #[test]
    fn mention_formats() {
        let span = r#"<p><span data-mention-id="42" data-mention-label="Acme">@Acme</span></p>"#;
        assert_eq!(
            to_plain(span, Some(MentionFormat::LinkedIn)),
            "@[Acme](urn:li:organization:42)"
        );
        assert_eq!(to_plain(span, Some(MentionFormat::Handle)), "@42");
        assert_eq!(
            to_markdown(span, Some(MentionFormat::Discord)),
            "[[[@42]]]\n"
        );
    }

    #[test]
    fn counts() {
        assert_eq!(count_length("x", "hi https://postiz.com 😀"), 29);
        assert_eq!(count_length("threads", "😀"), 1);
        assert_eq!(count_length("linkedin", "😀"), 2);
        assert_eq!(text_slicer("linkedin", 5, "anything"), (0, 5));
    }
}
