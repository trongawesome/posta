//! Small JSON views of core types for the assistant. Lists use short
//! previews; single items show everything the assistant may need.

use std::collections::HashMap;

use posta_core::{Channel, Post, PostStatus, ProviderInfo, SendFrom, SettingField, SettingKind};
use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::time;

// ------------------------------------------------------------ character counts

/// How a platform counts characters, as its provider's `validate` does.
///
/// The core has no public "count for this platform" function, so this maps
/// provider ids to the counting each provider's `validate` uses (see
/// `posta-core/src/providers/*.rs`). Unknown platforms fall back to
/// Postiz's default `countLength` (UTF-16 code units). The core's
/// `validate_post` stays the authority on whether a post fits.
fn rule(provider: &str) -> (&'static str, fn(&str) -> usize) {
    match provider {
        "x" | "mock-oauth" => (
            "X weighted count: every link counts as 23, most emoji and CJK characters count as 2",
            |s| posta_core::text::weighted_length(s).max(0) as usize,
        ),
        "bluesky" => ("graphemes (what a reader sees as one character)", |s| {
            s.graphemes(true).count()
        }),
        "mastodon" | "facebook" | "threads" | "mock" => {
            ("Unicode characters (code points)", |s| s.chars().count())
        }
        _ => ("UTF-16 units (most emoji count as 2)", |s| {
            s.encode_utf16().count()
        }),
    }
}

/// The text the platform receives: plain text is sent unchanged; composer
/// HTML is converted for the platform's editor (mentions are not resolved
/// here, so a count for HTML with mentions is approximate).
fn platform_text(editor: &str, content: &str) -> String {
    if posta_text::is_plain_text(content) {
        return content.to_string();
    }
    match editor {
        "markdown" => posta_text::to_markdown(content, None),
        "html" => posta_text::to_platform_html(content, None, false),
        "none" => posta_text::to_preview_text(content),
        _ => posta_text::to_plain(content, None),
    }
}

/// `{count, max, countedAs}` for `content` on the platform.
pub fn characters(info: &ProviderInfo, content: &str, settings: &Value) -> Value {
    let (counted_as, count) = rule(&info.id);
    let n = count(&platform_text(&info.editor, content));
    // X Premium accounts may post 4,000 weighted characters.
    let max = if info.id == "x" && settings.get("verified") == Some(&Value::Bool(true)) {
        4000
    } else {
        info.max_length
    };
    json!({ "count": n, "max": max, "countedAs": counted_as })
}

pub fn counted_as(provider: &str) -> &'static str {
    rule(provider).0
}

// ------------------------------------------------------------------ platforms

fn editor_text(editor: &str) -> &'static str {
    match editor {
        "markdown" => "markdown (formatting is converted to markdown)",
        "html" => "HTML",
        "none" => "plain text only",
        _ => "plain text (write plain text; formatting is removed)",
    }
}

fn setting_view(f: &SettingField) -> Value {
    let kind = match f.kind {
        SettingKind::Text => "text",
        SettingKind::Textarea => "textarea",
        SettingKind::Number => "number",
        SettingKind::Select => "select",
        SettingKind::Checkbox => "checkbox (true or false)",
    };
    let mut v = json!({ "key": f.key, "label": f.label, "type": kind, "required": f.required });
    if !f.options.is_empty() {
        v["options"] = json!(f.options);
    }
    if f.options_tool.is_some() {
        v["optionsFor"] = json!(
            "The account decides the valid choices: call get_setting_options with the channel id and this key."
        );
    }
    if let Some(d) = &f.default_value {
        v["default"] = d.clone();
    }
    if let Some(m) = f.max_length {
        v["maxLength"] = json!(m);
    }
    if let Some(h) = &f.hint {
        v["hint"] = json!(h);
    }
    v
}

/// What an assistant needs to write for a platform.
pub fn platform_rules(info: &ProviderInfo, bucket_ready: bool) -> Value {
    let mut v = json!({
        "name": info.name,
        "maxLength": info.max_length,
        "countedAs": counted_as(&info.id),
        "text": editor_text(&info.editor),
        "supportsThreads": info.supports_threads,
        "supportsMedia": info.supports_media,
    });
    if info.supports_media && info.needs_media_host {
        v["mediaNeedsStorageBucket"] = json!(true);
        v["storageBucketConnected"] = json!(bucket_ready);
        if !bucket_ready {
            v["mediaNote"] = json!(
                "This platform fetches media from a web address. Posts with media can't be scheduled until the user connects a storage bucket in the Posta app (Settings)."
            );
        }
    }
    if let Some(ps) = info.platform_scheduling {
        v["platformScheduling"] = json!(format!(
            "{} holds scheduled posts itself when they are {} minutes to {} days ahead and have no thread replies; those go out even if this computer is off.",
            info.name,
            ps.min_lead_minutes,
            ps.max_lead_minutes / (60 * 24)
        ));
    }
    if !info.settings_fields.is_empty() {
        v["settings"] = Value::Array(info.settings_fields.iter().map(setting_view).collect());
        v["settingsNote"] =
            json!("Pass settings per channel in perChannel.<channelId>.settings as {key: value}.");
    }
    v
}

// ------------------------------------------------------------------- channels

pub fn channel_state(c: &Channel) -> &'static str {
    if c.disabled {
        "disabled"
    } else if c.needs_reconnect {
        "needs_reconnect"
    } else {
        "ok"
    }
}

pub fn channel_view(c: &Channel) -> Value {
    let mut v = json!({
        "id": c.id,
        "name": c.name,
        "platform": c.provider,
        "state": channel_state(c),
    });
    if let Some(u) = &c.username {
        v["username"] = json!(u);
    }
    match channel_state(c) {
        "disabled" => {
            v["note"] =
                json!("Disabled in Posta: its posts fail. The user can enable it in the Posta app.")
        }
        "needs_reconnect" => {
            v["note"] = json!(
                "The sign-in expired. The user must reconnect it in the Posta app before it can post."
            )
        }
        _ => {}
    }
    v
}

pub fn channel_label(c: &Channel) -> String {
    format!("{} ({})", c.name, c.provider)
}

// ---------------------------------------------------------------------- posts

pub fn preview(content: &str, max: usize) -> String {
    let text = if posta_text::is_plain_text(content) {
        content.to_string()
    } else {
        posta_text::to_preview_text(content)
    };
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= max {
        one_line
    } else {
        let cut: String = one_line.chars().take(max).collect();
        format!("{}…", cut.trim_end())
    }
}

pub fn send_from_note(s: SendFrom, platform: &str) -> String {
    match s {
        SendFrom::ThisComputer => {
            "Sent by Posta on this computer at its time: the Posta app or `posta daemon` must be running then.".into()
        }
        SendFrom::Platform => format!(
            "Handed to {platform} ahead of time; it goes out even if this computer is off."
        ),
        SendFrom::Cloud => "Sent by Posta's cloud relay.".into(),
    }
}

/// A post. `full` includes the whole text and settings; otherwise a preview.
pub fn post_view(p: &Post, channels: &HashMap<String, Channel>, full: bool) -> Value {
    let mut v = Map::new();
    v.insert("id".into(), json!(p.id));
    v.insert("channelId".into(), json!(p.channel_id));
    if let Some(c) = channels.get(&p.channel_id) {
        v.insert("channel".into(), json!(channel_label(c)));
    }
    v.insert("status".into(), json!(p.status.as_str()));
    if let Some(at) = p.publish_at {
        v.insert("publishAt".into(), json!(time::utc(at)));
        v.insert("publishAtLocal".into(), json!(time::local(at)));
    }
    if full {
        v.insert("content".into(), json!(p.content));
    } else {
        v.insert("preview".into(), json!(preview(&p.content, 100)));
    }
    if !p.media.is_empty() {
        if full {
            v.insert(
                "media".into(),
                json!(
                    p.media
                        .iter()
                        .map(|m| json!({ "id": m.id, "mime": m.mime }))
                        .collect::<Vec<_>>()
                ),
            );
        } else {
            v.insert("mediaCount".into(), json!(p.media.len()));
        }
    }
    if full && p.settings.as_object().is_some_and(|o| !o.is_empty()) {
        v.insert("settings".into(), p.settings.clone());
    }
    if let Some(parent) = &p.parent_id {
        v.insert("parentId".into(), json!(parent));
    }
    if full {
        v.insert("groupId".into(), json!(p.group_id));
    }
    if p.status == PostStatus::Scheduled {
        v.insert("sendFrom".into(), json!(p.send_from.as_str()));
    }
    if let Some(at) = p.published_at {
        v.insert("publishedAt".into(), json!(time::utc(at)));
    }
    if let Some(u) = &p.release_url {
        v.insert("url".into(), json!(u));
    }
    if let Some(e) = &p.error {
        v.insert("error".into(), json!(e));
    }
    Value::Object(v)
}

/// What the assistant can do about a post in this state.
pub fn next_step(p: &Post) -> Option<&'static str> {
    match p.status {
        PostStatus::Failed => Some(
            "Publishing failed; `error` and `attempts` say why. Fix the cause (edit it with update_post, or ask the user to reconnect the channel in the Posta app if the sign-in expired), then call update_post with status \"scheduled\" and a publishAt to try again.",
        ),
        PostStatus::NeedsReview => Some(
            "Posta could not confirm whether this was published. Ask the user to check the account on the platform. If it is not there, update_post with status \"scheduled\" sends it again; if it is, delete_post with confirm: true removes Posta's record.",
        ),
        PostStatus::Publishing => {
            Some("Being sent right now; it can't be edited or deleted until that finishes.")
        }
        PostStatus::Published => Some(
            "Already published; it can't be edited here. Change or delete it on the platform itself.",
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, max: usize) -> ProviderInfo {
        ProviderInfo {
            id: id.into(),
            name: id.into(),
            max_length: max,
            editor: "normal".into(),
            ..Default::default()
        }
    }

    #[test]
    fn counts_like_the_platform() {
        let e = Value::Null;
        // An emoji is one code point, two UTF-16 units, two X-weighted.
        assert_eq!(characters(&info("mastodon", 500), "hi 😀", &e)["count"], 4);
        assert_eq!(characters(&info("linkedin", 3000), "hi 😀", &e)["count"], 5);
        assert_eq!(characters(&info("x", 280), "hi 😀", &e)["count"], 5);
        // A family emoji is one grapheme.
        assert_eq!(characters(&info("bluesky", 300), "👨‍👩‍👧", &e)["count"], 1);
        // X counts any link as 23.
        let n = characters(
            &info("x", 280),
            "see https://example.com/a/very/long/path",
            &e,
        );
        assert_eq!(n["count"], 4 + 23);
        let premium = characters(&info("x", 280), "x", &json!({ "verified": true }));
        assert_eq!(premium["max"], 4000);
    }

    #[test]
    fn previews_are_short() {
        let long = "word ".repeat(100);
        let p = preview(&long, 20);
        assert!(p.chars().count() <= 21, "{p}");
        assert!(p.ends_with('…'));
        assert_eq!(
            preview("<p>Hello <strong>you</strong></p>", 50),
            "Hello you"
        );
    }
}
