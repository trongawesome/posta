//! Small JSON views of core types for the assistant. Lists use short
//! previews; single items show everything the assistant may need.

use std::collections::HashMap;

use posta_core::{
    Channel, CharacterCount, Post, PostStatus, ProviderInfo, SendFrom, SettingField, SettingKind,
};
use serde_json::{Map, Value, json};

use crate::time;

// ------------------------------------------------------------ character counts

/// `{count, max, countedAs}` as the core counts it for the channel
/// (`Posta::character_count`).
pub fn characters(c: &CharacterCount) -> Value {
    json!({ "count": c.count, "max": c.max, "countedAs": c.counted_as })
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
        "countedAs": info.counted_as,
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
    if info.mention_search {
        v["mentions"] = json!(
            "To mention an account, find it with search_mentions and put the span it returns in this channel's text (perChannel.<channelId>.content)."
        );
    } else if let Some(h) = &info.mention_hint {
        v["mentions"] = json!(h);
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
    if c.custom_name.is_some() {
        v["platformName"] = json!(c.platform_name);
    }
    v["timeSlots"] = json!(
        c.time_slots
            .iter()
            .map(|m| posta_core::channel_org::format_slot(*m))
            .collect::<Vec<_>>()
    );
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
        SendFrom::Relay => {
            "Held by the person's own relay (a small program in their Cloudflare account); it goes out even if this computer is off.".into()
        }
    }
}

/// Adds a file's description and a video's chosen cover, where there are any.
pub fn media_details(
    mut v: Value,
    alt: &Option<String>,
    cover: &Option<String>,
    cover_ms: Option<u64>,
) -> Value {
    if let Some(a) = alt {
        v["alt"] = json!(a);
    }
    if let Some(id) = cover {
        v["coverMediaId"] = json!(id);
    }
    if let Some(ms) = cover_ms {
        v["coverAtSeconds"] = json!(ms as f64 / 1000.0);
    }
    v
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
                        .map(|m| {
                            let v = json!({ "id": m.id, "mime": m.mime });
                            media_details(v, &m.alt, &m.thumbnail_id, m.thumbnail_ms)
                        })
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
    if !p.tags.is_empty() {
        v.insert("tags".into(), json!(p.tags));
    }
    if let Some(s) = &p.series_id {
        v.insert("recurringPostId".into(), json!(s));
    }
    if let Some(src) = &p.source_post_id {
        v.insert("copiedFrom".into(), json!(src));
        if let Some(k) = &p.source_kind {
            v.insert("copyKind".into(), json!(k));
        }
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
            "Posta could not confirm whether this was published. Ask the user to check the account on the platform. If it is not there, update_post with status \"scheduled\" sends it again; if it is, delete_post (after confirmation) removes Posta's record.",
        ),
        PostStatus::Publishing if p.upload.is_some() => Some(
            "Being uploaded. Changing it stops the upload and starts again; deleting it stops the upload.",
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

    #[test]
    fn characters_shows_the_core_count() {
        let v = characters(&CharacterCount {
            count: 4,
            max: 500,
            counted_as: "Unicode characters (code points)".into(),
        });
        assert_eq!(
            v,
            json!({ "count": 4, "max": 500, "countedAs": "Unicode characters (code points)" })
        );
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
