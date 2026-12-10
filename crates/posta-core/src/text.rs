//! Post text on its way to a platform, through `posta-text`.
//!
//! Content is stored as the composer wrote it (restricted HTML, or plain
//! text). Before a provider sees it, it is converted with the provider's
//! `editor()` exactly as Postiz's post activity does:
//! `stripHtmlValidation(editor, content, true, false, isPlain, mentionFormat,
//! inlineImages)`, where `isPlain` means the content has no tag. Plain text
//! therefore reaches the provider unchanged.

use serde_json::Value;

use crate::providers::Provider;

pub use posta_text::{count_length, is_plain_text, to_preview_text, weighted_length};

/// The text `p` receives for `content`. `publish` is false for thread
/// replies, which Postiz converts without inline images.
pub fn for_provider(p: &dyn Provider, content: &str, settings: &Value, publish: bool) -> String {
    let mention = p.mention_format();
    let format = mention.map(|m| move |id: &str, name: &str| m.format(id, name));
    posta_text::strip_html_validation(
        p.editor(),
        content,
        posta_text::StripOptions {
            replace_bold: true,
            none: false,
            plain: is_plain_text(content),
            mention: format.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String),
            inline_images: publish && p.inline_images(settings),
        },
    )
}
