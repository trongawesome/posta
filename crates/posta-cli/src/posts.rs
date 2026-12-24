//! Writing posts from the command line: the fields a platform adds to a
//! post (`--set`), a check before saving, one post in full, and changes to a
//! post that has not been sent. Nothing here knows a platform by name: the
//! fields come from the provider, so a new platform needs no change.

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use clap::Args;
use posta_core::{
    Channel, ChannelOverride, MediaDetailsInput, NewPost, Post, PostPatch, PostStatus, Posta,
    ProviderInfo, SettingField, SettingKind,
};
use serde_json::{Map, Value, json};

use crate::{Out, fmt_time, parse_kv, parse_time, post_line};

/// What a post says and where it goes.
#[derive(Args)]
pub struct DraftArgs {
    /// Channel id, repeatable.
    #[arg(long = "channel", required = true)]
    pub channels: Vec<String>,
    #[arg(long)]
    pub text: String,
    /// Another text for one channel: <channel id>=<text>, repeatable.
    #[arg(long = "text-for", value_name = "CHANNEL=TEXT", value_parser = parse_kv)]
    pub text_for: Vec<(String, String)>,
    /// File to attach (imported into the media library), or the id of one
    /// already there (`posta media list`), repeatable.
    #[arg(long)]
    pub media: Vec<String>,
    /// A field of the platform, repeatable: --set title="Lemon cake". It goes
    /// to every channel that has the field; for one channel only, write
    /// <channel id>:title=... `posta channels settings <id>` lists them.
    #[arg(long = "set", value_name = "KEY=VALUE", value_parser = parse_set)]
    pub set: Vec<Set>,
    /// Publish time, RFC 3339 (for example 2026-12-24T09:00:00+01:00).
    #[arg(long, value_parser = parse_time)]
    pub at: Option<DateTime<Utc>>,
}

#[derive(Args)]
pub struct EditArgs {
    pub id: String,
    /// The new text.
    #[arg(long)]
    text: Option<String>,
    /// Change a field of the platform, repeatable: --set title="Lemon cake".
    /// The other fields stay.
    #[arg(long = "set", value_name = "KEY=VALUE", value_parser = parse_set)]
    set: Vec<Set>,
    /// Empty a field of the platform, repeatable.
    #[arg(long, value_name = "KEY")]
    unset: Vec<String>,
    /// File or media id, repeatable: replaces everything attached. Give the
    /// same id again to take over a new cover or description.
    #[arg(long, conflicts_with = "no_media")]
    media: Vec<String>,
    /// Remove everything attached.
    #[arg(long)]
    no_media: bool,
    /// The new time, RFC 3339. A draft stays a draft without --schedule.
    #[arg(long, value_parser = parse_time)]
    at: Option<DateTime<Utc>>,
    /// Turn it back into a draft: it is not published.
    #[arg(long, conflicts_with = "schedule")]
    draft: bool,
    /// Publish it at its time. Sends a failed post again.
    #[arg(long)]
    schedule: bool,
}

#[derive(Args)]
#[command(group = clap::ArgGroup::new("what").args(["alt", "cover", "cover_at", "no_cover"]).multiple(true).required(true))]
pub struct DetailsArgs {
    id: String,
    /// Description for people who can't see it. Empty removes it.
    #[arg(long)]
    alt: Option<String>,
    /// For a video: a JPEG or PNG to use as its cover (a file or a media id).
    #[arg(long, conflicts_with_all = ["cover_at", "no_cover"])]
    cover: Option<String>,
    /// For a video: the second to use as its cover, for example 1.5.
    #[arg(long, value_name = "SECONDS", value_parser = parse_seconds, conflicts_with = "no_cover")]
    cover_at: Option<u64>,
    /// For a video: remove the chosen cover.
    #[arg(long)]
    no_cover: bool,
}

/// `[<channel id>:]key=value`
#[derive(Clone)]
pub struct Set {
    channel: Option<String>,
    key: String,
    value: String,
}

fn parse_set(s: &str) -> Result<Set, String> {
    let (key, value) = parse_kv(s)?;
    let (channel, key) = match key.split_once(':') {
        Some((c, k)) => (Some(c.to_string()), k.to_string()),
        None => (None, key),
    };
    Ok(Set {
        channel,
        key,
        value,
    })
}

/// Seconds, as milliseconds.
fn parse_seconds(s: &str) -> Result<u64, String> {
    match s.parse::<f64>() {
        Ok(n) if (0.0..=86_400.0).contains(&n) => Ok((n * 1000.0).round() as u64),
        _ => Err("expected seconds from the start, for example 1.5".into()),
    }
}

// ------------------------------------------------------------------- fields

/// A channel's platform.
async fn platform(posta: &Posta, id: &str) -> Result<(Channel, ProviderInfo)> {
    let ch = posta.get_channel(id).await?;
    let all = posta.providers().await;
    match all.into_iter().find(|p| p.id == ch.provider) {
        Some(p) => Ok((ch, p)),
        None => bail!("this build of Posta doesn't know {}", ch.provider),
    }
}

fn field<'a>(p: &'a ProviderInfo, key: &str) -> Option<&'a SettingField> {
    p.settings_fields.iter().find(|f| f.key == key)
}

fn no_field(p: &ProviderInfo, key: &str) -> String {
    let keys: Vec<_> = p.settings_fields.iter().map(|f| f.key.as_str()).collect();
    match keys.is_empty() {
        true => format!("{} has no field `{key}`; it has none.", p.name),
        false => format!(
            "{} has no field `{key}`. It has: {}.",
            p.name,
            keys.join(", ")
        ),
    }
}

/// The text as the kind of value the field holds.
fn typed(f: &SettingField, value: &str) -> Result<Value> {
    Ok(match f.kind {
        SettingKind::Checkbox => match value {
            "true" => json!(true),
            "false" => json!(false),
            _ => bail!("{} takes true or false, not `{value}`", f.key),
        },
        SettingKind::Number => match value.parse::<serde_json::Number>() {
            Ok(n) => Value::Number(n),
            Err(_) => bail!("{} takes a number, not `{value}`", f.key),
        },
        _ => json!(value),
    })
}

/// `--set` and `--text-for`, per channel.
async fn per_channel(posta: &Posta, d: &DraftArgs) -> Result<HashMap<String, ChannelOverride>> {
    let named = d.set.iter().filter_map(|s| s.channel.as_ref());
    if let Some(id) = named
        .chain(d.text_for.iter().map(|(c, _)| c))
        .find(|c| !d.channels.contains(*c))
    {
        bail!("{id} is not one of the --channel ids of this post");
    }
    let mut platforms = Vec::new();
    for id in &d.channels {
        platforms.push((id, platform(posta, id).await?.1));
    }
    let mut settings: HashMap<&String, Map<String, Value>> = HashMap::new();
    // What is meant for one channel wins, wherever it stands.
    let (all, own): (Vec<_>, Vec<_>) = d.set.iter().partition(|s| s.channel.is_none());
    for s in all.into_iter().chain(own) {
        let meant = platforms
            .iter()
            .filter(|(id, _)| s.channel.as_ref().is_none_or(|c| c == *id));
        let mut found = false;
        let mut said = Vec::new();
        for (id, p) in meant {
            match field(p, &s.key) {
                Some(f) => {
                    found = true;
                    let v = typed(f, &s.value)?;
                    settings.entry(id).or_default().insert(s.key.clone(), v);
                }
                None => said.push(no_field(p, &s.key)),
            }
        }
        if !found {
            said.dedup();
            bail!("{}", said.join(" "));
        }
    }
    let mut out: HashMap<String, ChannelOverride> = HashMap::new();
    for (id, map) in settings {
        out.entry(id.clone()).or_default().settings = Some(Value::Object(map));
    }
    for (id, text) in &d.text_for {
        out.entry(id.clone()).or_default().content = Some(text.clone());
    }
    Ok(out)
}

// -------------------------------------------------------------------- media

/// Media ids for `--media`, and which of them were imported for it.
struct Attached {
    ids: Vec<String>,
    new: Vec<String>,
}

impl Attached {
    async fn of(posta: &Posta, media: &[String]) -> Result<Self> {
        let mut a = Attached {
            ids: Vec::new(),
            new: Vec::new(),
        };
        for m in media {
            if posta.get_media(m).await.is_ok() {
                a.ids.push(m.clone());
                continue;
            }
            match posta.import_media(m).await {
                Ok(x) => {
                    a.ids.push(x.id.clone());
                    a.new.push(x.id);
                }
                Err(e) => {
                    a.forget(posta).await;
                    return Err(e.into());
                }
            }
        }
        Ok(a)
    }

    /// Takes the imported files out again: nothing came of the command.
    async fn forget(&self, posta: &Posta) {
        for id in &self.new {
            let _ = posta.delete_media(id).await;
        }
    }

    async fn unless<T>(&self, posta: &Posta, r: posta_core::Result<T>) -> Result<T> {
        if r.is_err() {
            self.forget(posta).await;
        }
        Ok(r?)
    }
}

pub async fn details(posta: &Posta, out: &Out, a: DetailsArgs) -> Result<()> {
    let picture = match &a.cover {
        Some(c) => Some(Attached::of(posta, std::slice::from_ref(c)).await?),
        None => None,
    };
    let mut input = MediaDetailsInput {
        alt: a.alt,
        ..Default::default()
    };
    // One cover at a time: a picture or a second.
    if a.no_cover || a.cover.is_some() || a.cover_at.is_some() {
        input.thumbnail_id = Some(picture.as_ref().map(|p| p.ids[0].clone()));
        input.thumbnail_ms = Some(a.cover_at);
    }
    let r = posta.set_media_details(&a.id, input).await;
    let m = match &picture {
        Some(p) => p.unless(posta, r).await?,
        None => r?,
    };
    out.print(&m, || {
        let mut s = format!("{}  {}", m.id, m.mime);
        if let Some(alt) = &m.alt {
            s.push_str(&format!("\n    description: {alt}"));
        }
        if let Some(c) = cover(m.thumbnail_id.as_deref(), m.thumbnail_ms) {
            s.push_str(&format!("\n    {c}"));
        }
        s
    })
}

fn cover(picture: Option<&str>, ms: Option<u64>) -> Option<String> {
    match (picture, ms) {
        (Some(id), _) => Some(format!("cover: {id}")),
        (None, Some(ms)) => Some(format!("cover: at {} s", ms as f64 / 1000.0)),
        (None, None) => None,
    }
}

// -------------------------------------------------------------------- posts

/// The post the arguments describe (a draft), with its files.
async fn draft(posta: &Posta, d: DraftArgs) -> Result<(NewPost, Attached)> {
    // First what can be wrong without importing anything.
    let per_channel = per_channel(posta, &d).await?;
    let media = Attached::of(posta, &d.media).await?;
    let new = NewPost {
        channel_ids: d.channels,
        content: d.text,
        per_channel,
        media: media.ids.clone(),
        publish_at: d.at,
        ..Default::default()
    };
    Ok((new, media))
}

/// Hands the post to `save`. Files imported for a post that was not saved
/// are taken out again.
pub async fn with_draft<T, F>(
    posta: &Posta,
    d: DraftArgs,
    save: impl FnOnce(NewPost) -> F,
) -> Result<T>
where
    F: Future<Output = posta_core::Result<T>>,
{
    let (new, media) = draft(posta, d).await?;
    let r = save(new).await;
    media.unless(posta, r).await
}

/// Every problem of a post, per channel. Saves nothing; `false`: there are
/// problems.
pub async fn check(posta: &Posta, out: &Out, d: DraftArgs) -> Result<bool> {
    let (new, media) = draft(posta, d).await?;
    let checks = posta.validate_post_all(&new).await;
    media.forget(posta).await;
    let (mut all_ok, mut channels, mut lines) = (true, Vec::new(), Vec::new());
    for c in checks? {
        let ch = posta.get_channel(&c.channel_id).await?;
        let mut problems: Vec<String> = c.problems.into_iter().map(|p| p.message).collect();
        if ch.disabled {
            problems.push("This channel is turned off in Posta.".into());
        }
        if ch.needs_reconnect {
            problems.push("This channel's sign-in has expired: connect it again.".into());
        }
        let own = new.per_channel.get(&ch.id);
        let text = own.and_then(|o| o.content.as_ref()).unwrap_or(&new.content);
        let settings = own.and_then(|o| o.settings.clone());
        let settings = settings.unwrap_or_else(|| json!({}));
        let count = posta
            .character_count(&ch.id, text, &settings, false)
            .await?;
        let ok = problems.is_empty();
        all_ok &= ok;
        lines.push(format!(
            "{}  {}",
            if ok { "ok     " } else { "problem" },
            ch.name
        ));
        lines.extend(problems.iter().map(|p| format!("    {p}")));
        channels.push(json!({
            "channelId": ch.id, "ok": ok, "problems": problems, "characters": count,
        }));
    }
    let v = json!({ "ok": all_ok, "channels": channels });
    out.print(&v, || lines.join("\n"))?;
    Ok(all_ok)
}

/// One post in full, with its thread and what happened when it was sent.
pub async fn show(posta: &Posta, out: &Out, id: &str) -> Result<()> {
    let post = posta.get_post(id).await?;
    let ch = posta.get_channel(&post.channel_id).await?;
    let mut thread = posta.post_family(id).await?.thread;
    thread.retain(|p| p.id != post.id);
    let attempts = posta.attempts(id).await?;
    let mut v = serde_json::to_value(&post)?;
    if !thread.is_empty() {
        v["thread"] = json!(thread);
    }
    if !attempts.is_empty() {
        let list = attempts.iter();
        v["attempts"] = list
            .map(|(n, outcome, m)| json!({ "attempt": n, "outcome": outcome, "message": m }))
            .collect();
    }
    out.print(&v, || full_text(&post, &ch, &thread))
}

fn full_text(p: &Post, ch: &Channel, thread: &[Post]) -> String {
    let mut l = vec![
        format!(
            "{}  {}  {}",
            p.id,
            p.status.as_str(),
            fmt_time(p.publish_at)
        ),
        format!("{} ({})", ch.name, ch.provider),
    ];
    l.extend(p.release_url.clone());
    l.extend(p.error.clone());
    l.extend(p.note.clone());
    l.extend([String::new(), p.content.clone(), String::new()]);
    for (k, v) in p.settings.as_object().into_iter().flatten() {
        let v = v
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| v.to_string());
        l.push(format!("{k}: {v}"));
    }
    for m in &p.media {
        let c = cover(m.thumbnail_id.as_deref(), m.thumbnail_ms);
        let c = c.map(|c| format!("  {c}")).unwrap_or_default();
        l.push(format!("media: {}  {}{c}", m.id, m.mime));
    }
    if !p.tags.is_empty() {
        l.push(format!("tags: {}", p.tags.join(", ")));
    }
    l.extend(thread.iter().map(|r| format!("thread: {}", post_line(r))));
    l.join("\n")
}

/// Changes a post that has not been sent; what is not named stays.
pub async fn edit(posta: &Posta, a: EditArgs) -> Result<Post> {
    let post = posta.get_post(&a.id).await?;
    let settings = if a.set.is_empty() && a.unset.is_empty() {
        None
    } else {
        let p = platform(posta, &post.channel_id).await?.1;
        let mut map = post.settings.as_object().cloned().unwrap_or_default();
        for key in &a.unset {
            if map.remove(key).is_none() && field(&p, key).is_none() {
                bail!("{}", no_field(&p, key));
            }
        }
        for s in &a.set {
            if s.channel.as_ref().is_some_and(|c| *c != post.channel_id) {
                bail!("this post is on another channel; write --set {}=...", s.key);
            }
            match field(&p, &s.key) {
                Some(f) => map.insert(s.key.clone(), typed(f, &s.value)?),
                None => bail!("{}", no_field(&p, &s.key)),
            };
        }
        Some(Value::Object(map))
    };
    let status = match (a.draft, a.schedule) {
        (true, _) => Some(PostStatus::Draft),
        (_, true) => Some(PostStatus::Scheduled),
        _ => None,
    };
    let media = Attached::of(posta, &a.media).await?;
    let patch = PostPatch {
        content: a.text,
        settings,
        media: (a.no_media || !a.media.is_empty()).then(|| media.ids.clone()),
        publish_at: a.at,
        status,
    };
    if patch == PostPatch::default() {
        bail!("Nothing to change. See `posta post edit --help`.");
    }
    let r = posta.update_post(&a.id, patch).await;
    media.unless(posta, r).await
}

// ----------------------------------------------------------------- settings

/// The fields a channel's platform adds to a post, or the choices of one.
pub async fn settings(posta: &Posta, out: &Out, id: &str, key: Option<&str>) -> Result<()> {
    let (_, p) = platform(posta, id).await?;
    let Some(key) = key else {
        return out.print(&p.settings_fields, || match p.settings_fields.is_empty() {
            true => format!("{} posts have no fields of their own.", p.name),
            false => {
                let lines = p.settings_fields.iter().map(|f| field_line(id, f));
                lines.collect::<Vec<_>>().join("\n")
            }
        });
    };
    let Some(f) = field(&p, key) else {
        bail!("{}", no_field(&p, key));
    };
    let choices = match &f.options_tool {
        Some(tool) => posta.run_provider_tool(id, tool, json!({})).await?,
        None if !f.options.is_empty() => json!(f.options),
        None => bail!("{key} takes {}, so there is no list of choices.", takes(f)),
    };
    out.print(&choices, || {
        let list = choices.as_array().into_iter().flatten();
        let text = |v: &Value| {
            v.as_str()
                .map(String::from)
                .unwrap_or_else(|| v.to_string())
        };
        let lines: Vec<_> = list
            .map(|c| format!("{}  {}", text(&c["value"]), text(&c["label"])))
            .collect();
        match lines.is_empty() {
            true => "No choices: the account has none.".into(),
            false => lines.join("\n"),
        }
    })
}

fn takes(f: &SettingField) -> String {
    match f.kind {
        SettingKind::Checkbox => "true or false".into(),
        SettingKind::Number => "a number".into(),
        SettingKind::Select => {
            let values: Vec<_> = f.options.iter().map(|o| o.value.as_str()).collect();
            values.join(" | ")
        }
        _ => match f.max_length {
            Some(n) => format!("any text up to {n} characters"),
            None => "any text".into(),
        },
    }
}

fn field_line(channel: &str, f: &SettingField) -> String {
    let what = match f.options_tool {
        Some(_) => format!("see `posta channels settings {channel} {}`", f.key),
        None => takes(f),
    };
    let required = if f.required { " (required)" } else { "" };
    let mut s = format!("{:<14} {}{required}: {what}", f.key, f.label);
    if let Some(d) = &f.default_value {
        let d = d
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| d.to_string());
        s.push_str(&format!("; {d} when left out"));
    }
    if let Some(h) = &f.hint {
        s.push_str(&format!("\n{:<14} {h}", ""));
    }
    s
}
