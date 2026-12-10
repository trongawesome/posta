//! How each platform writes a mention: the `mentionFormat` methods of
//! Postiz's providers (`libraries/nestjs-libraries/src/integrations/social/`).

/// A platform's mention syntax. `id` is the mention's `data-mention-id`, `name`
/// the text of the mention span (with its leading `@`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MentionFormat {
    /// `@[Name](urn:li:organization:id)`, the first `@` of the name dropped
    /// (linkedin.provider.ts:1250).
    LinkedIn,
    /// `@id` (x.provider.ts:1771, bluesky.provider.ts:1096).
    Handle,
    /// `[[[@id]]]` with the first `@` of the id dropped, except `@here` and
    /// `@everyone`, which are kept as written (discord.provider.ts:366).
    Discord,
}

impl MentionFormat {
    /// The mention as the platform expects it in the post text.
    pub fn format(self, id: &str, name: &str) -> String {
        match self {
            MentionFormat::LinkedIn => {
                format!("@[{}](urn:li:organization:{id})", name.replacen('@', "", 1))
            }
            MentionFormat::Handle => format!("@{id}"),
            MentionFormat::Discord => {
                if name == "@here" || name == "@everyone" {
                    name.to_string()
                } else {
                    format!("[[[@{}]]]", id.replacen('@', "", 1))
                }
            }
        }
    }
}
