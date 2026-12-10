//! Post text on its way to a platform, through `posta-text`.
//!
//! Content is stored as the composer wrote it (restricted HTML, or plain
//! text). Before a provider sees it, it is converted with the provider's
//! `editor()` exactly as Postiz's post activity does:
//! `stripHtmlValidation(editor, content, true, false, isPlain, mentionFormat,
//! inlineImages)`, where `isPlain` means the content has no tag. Plain text
//! therefore reaches the provider unchanged.
//!
//! Addition (0.6): a mention span picked from a platform's account search
//! carries `data-mention-platform` (the provider id). On any other platform
//! it is sent as its text (`@Name`), not in that platform's mention format:
//! an X handle means nothing to LinkedIn. Spans without the attribute (made
//! by Postiz, the MCP server or older versions) are converted as before.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::providers::Provider;

pub use posta_text::{count_length, is_plain_text, to_preview_text, weighted_length};

/// The text `p` receives for `content`. `publish` is false for thread
/// replies, which Postiz converts without inline images.
pub fn for_provider(p: &dyn Provider, content: &str, settings: &Value, publish: bool) -> String {
    let content = foreign_mentions_as_text(content, &p.info().id);
    let mention = p.mention_format();
    let format = mention.map(|m| move |id: &str, name: &str| m.format(id, name));
    posta_text::strip_html_validation(
        p.editor(),
        &content,
        posta_text::StripOptions {
            replace_bold: true,
            none: false,
            plain: is_plain_text(&content),
            mention: format.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String),
            inline_images: publish && p.inline_images(settings),
        },
    )
}

/// Replaces each mention span picked for another platform than `platform`
/// with its text, so it is sent as written (`@Name`).
pub fn foreign_mentions_as_text(content: &str, platform: &str) -> String {
    static SPAN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<span\b([^>]*\bdata-mention-id="[^>]*)>(.*?)</span>"#).expect("regex")
    });
    static PLATFORM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\bdata-mention-platform="([^"]*)""#).expect("regex"));
    if !content.contains("data-mention-platform") {
        return content.to_string();
    }
    SPAN.replace_all(content, |c: &regex::Captures| {
        match PLATFORM.captures(&c[1]) {
            Some(m) if &m[1] != platform => c[2].to_string(),
            _ => c[0].to_string(),
        }
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_mentions_become_text() {
        let html = r#"<p>Hi <span data-mention-id="ada" data-mention-label="Ada" data-mention-platform="x" class="mention">@Ada</span> and <span data-mention-id="bob.bsky.social" data-mention-label="Bob" data-mention-platform="bluesky">@Bob</span> and <span data-mention-id="7" data-mention-label="Old">@Old</span></p>"#;
        let out = foreign_mentions_as_text(html, "x");
        assert!(out.contains(r#"data-mention-id="ada""#));
        assert!(out.contains(" and @Bob and "));
        assert!(out.contains(r#"data-mention-id="7""#));
        assert_eq!(foreign_mentions_as_text("plain @x", "x"), "plain @x");
    }
}
