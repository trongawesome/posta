//! Additions 0.5 to the facade: templates, signatures, sets, tags, and
//! copying a post (republish, duplicate). See `docs/CONTRACT.md`.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::db::{self, ts};
use crate::types::*;
use crate::{Error, Posta, Result};

/// Colors given to new tags in turn.
pub const TAG_COLORS: [&str; 8] = [
    "#2563eb", "#16a34a", "#d97706", "#dc2626", "#7c3aed", "#0891b2", "#db2777", "#4b5563",
];

fn parse_ts(s: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })
}

fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn name_of(name: &str, what: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(Error::Invalid(format!("give the {what} a name")));
    }
    if n.chars().count() > 80 {
        return Err(Error::Invalid(format!(
            "a {what} name can be at most 80 characters"
        )));
    }
    Ok(n.to_string())
}

/// The tag named `name` (any case), created with the next palette color
/// when missing. Returns its id.
fn ensure_tag(c: &Connection, name: &str) -> Result<String> {
    let name = name_of(name, "tag")?;
    if let Some(id) = c
        .query_row("SELECT id FROM tags WHERE name = ?1", params![name], |r| {
            r.get(0)
        })
        .optional()?
    {
        return Ok(id);
    }
    let n: i64 = c.query_row("SELECT COUNT(*) FROM tags", [], |r| r.get(0))?;
    let id = Uuid::new_v4().to_string();
    c.execute(
        "INSERT INTO tags (id, name, color, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![
            id,
            name,
            TAG_COLORS[n as usize % TAG_COLORS.len()],
            ts(Utc::now())
        ],
    )?;
    Ok(id)
}

/// Replaces the tags of a post group by `names` (created when missing).
pub(crate) fn set_group_tags(c: &Connection, group_id: &str, names: &[String]) -> Result<()> {
    c.execute(
        "DELETE FROM post_tags WHERE group_id = ?1",
        params![group_id],
    )?;
    for name in names {
        if name.trim().is_empty() {
            continue;
        }
        let id = ensure_tag(c, name)?;
        c.execute(
            "INSERT OR IGNORE INTO post_tags (group_id, tag_id) VALUES (?1, ?2)",
            params![group_id, id],
        )?;
    }
    Ok(())
}

impl Posta {
    // ---------------------------------------------------------------- tags

    /// Every tag, by name, with how many posts carry it.
    pub async fn list_tags(&self) -> Result<Vec<Tag>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT t.id, t.name, t.color, \
                   (SELECT COUNT(*) FROM post_tags pt WHERE pt.tag_id = t.id) \
                 FROM tags t ORDER BY t.name COLLATE NOCASE",
            )?;
            let rows = st.query_map([], |r| {
                Ok(Tag {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color: r.get(2)?,
                    posts: r.get::<_, i64>(3)? as usize,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Creates a tag, or renames / recolors one (`id`).
    pub async fn save_tag(&self, input: TagInput) -> Result<Tag> {
        let name = name_of(&input.name, "tag")?;
        if let Some(color) = &input.color
            && !is_color(color)
        {
            return Err(Error::Invalid("the color should look like #2563eb".into()));
        }
        let id = self.db(|c| {
            // One write transaction: the name check holds until the write.
            let tx = crate::db::write_tx(c)?;
            let c: &Connection = &tx;
            let id = (|| -> Result<String> {
                let clash: Option<String> = c
                    .query_row("SELECT id FROM tags WHERE name = ?1", params![name], |r| {
                        r.get(0)
                    })
                    .optional()?;
                if clash.is_some() && clash != input.id {
                    return Err(Error::Invalid(format!(
                        "a tag named “{name}” already exists"
                    )));
                }
                match &input.id {
                    Some(id) => {
                        let n = c.execute(
                            "UPDATE tags SET name = ?2, color = COALESCE(?3, color) WHERE id = ?1",
                            params![id, name, input.color],
                        )?;
                        if n == 0 {
                            return Err(Error::NotFound(format!("tag {id}")));
                        }
                        Ok(id.clone())
                    }
                    None => {
                        let id = ensure_tag(c, &name)?;
                        if let Some(color) = &input.color {
                            c.execute(
                                "UPDATE tags SET color = ?2 WHERE id = ?1",
                                params![id, color],
                            )?;
                        }
                        Ok(id)
                    }
                }
            })()?;
            tx.commit()?;
            Ok(id)
        })?;
        self.changed();
        self.list_tags()
            .await?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Error::NotFound(format!("tag {id}")))
    }

    /// Deletes a tag; posts lose it, nothing else changes.
    pub async fn delete_tag(&self, id: &str) -> Result<()> {
        let n = self.db(|c| Ok(c.execute("DELETE FROM tags WHERE id = ?1", params![id])?))?;
        if n == 0 {
            return Err(Error::NotFound(format!("tag {id}")));
        }
        self.changed();
        Ok(())
    }

    /// Sets the tags of the post's group (the same post on every channel):
    /// `names` replace the current ones; missing tags are created.
    pub async fn set_post_tags(&self, post_id: &str, names: Vec<String>) -> Result<Post> {
        let post = self.get_post(post_id).await?;
        self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            set_group_tags(&tx, &post.group_id, &names)?;
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        self.get_post(post_id).await
    }

    // ----------------------------------------------------------- templates

    pub async fn list_templates(&self) -> Result<Vec<Template>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT id, name, content, created_at, updated_at FROM templates \
                 ORDER BY name COLLATE NOCASE",
            )?;
            let rows = st.query_map([], |r| {
                Ok(Template {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    content: r.get(2)?,
                    created_at: parse_ts(&r.get::<_, String>(3)?)?,
                    updated_at: parse_ts(&r.get::<_, String>(4)?)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Creates a template, or changes one (`id`).
    pub async fn save_template(&self, input: TemplateInput) -> Result<Template> {
        let name = name_of(&input.name, "template")?;
        if input.content.trim().is_empty() {
            return Err(Error::Invalid("write the template's text".into()));
        }
        let now = ts(self.now());
        let id = self.upsert(
            "templates",
            input.id.as_deref(),
            "INSERT INTO templates (id, name, content, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?4)",
            "UPDATE templates SET name = ?2, content = ?3, updated_at = ?4 WHERE id = ?1",
            &[&name, &input.content, &now],
        )?;
        self.list_templates()
            .await?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Error::NotFound(format!("template {id}")))
    }

    pub async fn delete_template(&self, id: &str) -> Result<()> {
        self.delete_row("templates", "template", id)
    }

    // ---------------------------------------------------------- signatures

    /// Every signature: those for every channel first, then by name.
    pub async fn list_signatures(&self) -> Result<Vec<Signature>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT id, name, content, channel_id, auto_add, created_at, updated_at \
                 FROM signatures ORDER BY channel_id IS NOT NULL, name COLLATE NOCASE",
            )?;
            let rows = st.query_map([], |r| {
                Ok(Signature {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    content: r.get(2)?,
                    channel_id: r.get(3)?,
                    auto_add: r.get(4)?,
                    created_at: parse_ts(&r.get::<_, String>(5)?)?,
                    updated_at: parse_ts(&r.get::<_, String>(6)?)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Creates a signature, or changes one (`id`). Turning on `autoAdd`
    /// turns it off for the other signature of the same scope (every
    /// channel, or that channel), as in Postiz.
    pub async fn save_signature(&self, input: SignatureInput) -> Result<Signature> {
        let name = name_of(&input.name, "signature")?;
        if input.content.trim().is_empty() {
            return Err(Error::Invalid("write the signature's text".into()));
        }
        if let Some(cid) = &input.channel_id {
            self.get_channel(cid).await?;
        }
        let now = ts(self.now());
        let id = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let id = match &input.id {
                Some(id) => {
                    let n = tx.execute(
                        "UPDATE signatures SET name = ?2, content = ?3, channel_id = ?4, \
                         auto_add = ?5, updated_at = ?6 WHERE id = ?1",
                        params![
                            id,
                            name,
                            input.content,
                            input.channel_id,
                            input.auto_add,
                            now
                        ],
                    )?;
                    if n == 0 {
                        return Err(Error::NotFound(format!("signature {id}")));
                    }
                    id.clone()
                }
                None => {
                    let id = Uuid::new_v4().to_string();
                    tx.execute(
                        "INSERT INTO signatures (id, name, content, channel_id, auto_add, \
                         created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                        params![
                            id,
                            name,
                            input.content,
                            input.channel_id,
                            input.auto_add,
                            now
                        ],
                    )?;
                    id
                }
            };
            if input.auto_add {
                tx.execute(
                    "UPDATE signatures SET auto_add = 0 WHERE id != ?1 AND channel_id IS ?2",
                    params![id, input.channel_id],
                )?;
            }
            tx.commit()?;
            Ok(id)
        })?;
        self.changed();
        self.list_signatures()
            .await?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| Error::NotFound(format!("signature {id}")))
    }

    pub async fn delete_signature(&self, id: &str) -> Result<()> {
        self.delete_row("signatures", "signature", id)
    }

    // ---------------------------------------------------------------- sets

    /// Every set, by name. Channels removed since are left out of each.
    pub async fn list_sets(&self) -> Result<Vec<PostSet>> {
        let channels: Vec<String> = self.channels().await?.into_iter().map(|c| c.id).collect();
        let rows: Vec<(String, String, String, String, String)> = self.db(|c| {
            let mut st = c.prepare(
                "SELECT id, name, content, created_at, updated_at FROM sets \
                 ORDER BY name COLLATE NOCASE",
            )?;
            let rows = st.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut out = Vec::new();
        for (id, name, content, created, updated) in rows {
            let mut post: SetPost = serde_json::from_str(&content).unwrap_or_default();
            post.channel_ids.retain(|c| channels.contains(c));
            post.per_channel.retain(|c, _| channels.contains(c));
            out.push(PostSet {
                id,
                name,
                post,
                created_at: parse_ts(&created)?,
                updated_at: parse_ts(&updated)?,
            });
        }
        Ok(out)
    }

    /// Creates a set, or changes one (`id`).
    pub async fn save_set(&self, input: PostSetInput) -> Result<PostSet> {
        let name = name_of(&input.name, "set")?;
        if input.post.channel_ids.is_empty() {
            return Err(Error::Invalid(
                "pick at least one channel for the set".into(),
            ));
        }
        for cid in &input.post.channel_ids {
            self.get_channel(cid).await?;
        }
        let content = serde_json::to_string(&input.post)?;
        let now = ts(self.now());
        let id = self.upsert(
            "sets",
            input.id.as_deref(),
            "INSERT INTO sets (id, name, content, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            "UPDATE sets SET name = ?2, content = ?3, updated_at = ?4 WHERE id = ?1",
            &[&name, &content, &now],
        )?;
        self.list_sets()
            .await?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| Error::NotFound(format!("set {id}")))
    }

    pub async fn delete_set(&self, id: &str) -> Result<()> {
        self.delete_row("sets", "set", id)
    }

    // ------------------------------------------------------------ copying

    /// Copies a post into a new one: its text, media, settings, thread
    /// (with the waits) and tags, linked back to it (`sourcePostId`).
    /// `republish` takes a published, failed or needs-review post;
    /// `duplicate` any post. With `allChannels`, the post on every channel
    /// of its group. The copy is a draft unless `mode` says otherwise, and
    /// gets the same checks as `create_post`. Media deleted from the
    /// library since is left out.
    pub async fn copy_post(&self, id: &str, opts: CopyPost) -> Result<Vec<Post>> {
        let mut root = self.get_post(id).await?;
        while let Some(parent) = root.parent_id.clone() {
            root = self.get_post(&parent).await?;
        }
        if opts.kind == CopyKind::Republish
            && !matches!(
                root.status,
                PostStatus::Published | PostStatus::Failed | PostStatus::NeedsReview
            )
        {
            return Err(Error::Invalid(
                "only a published or failed post can be republished; duplicate it instead".into(),
            ));
        }
        let roots: Vec<Post> = if opts.all_channels {
            self.db(|c| {
                let mut st = c.prepare(&format!(
                    "SELECT {} FROM posts WHERE group_id = ?1 AND parent_id IS NULL \
                     ORDER BY channel_id",
                    db::POST_COLS
                ))?;
                let rows = st.query_map(params![root.group_id], db::post_row)?;
                Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
            })?
        } else {
            vec![root.clone()]
        };
        let known = |mid: &str| {
            self.db(|c| {
                Ok(c.query_row(
                    "SELECT 1 FROM media WHERE id = ?1",
                    params![mid],
                    |_| Ok(()),
                )
                .optional()?
                .is_some())
            })
            .unwrap_or(false)
        };
        let media_ids = |m: &[MediaRef]| -> Vec<String> {
            m.iter()
                .filter(|r| known(&r.id))
                .map(|r| r.id.clone())
                .collect()
        };
        let replies = self.post_family(&root.id).await?.thread;
        let new = NewPost {
            channel_ids: roots.iter().map(|p| p.channel_id.clone()).collect(),
            content: root.content.clone(),
            per_channel: roots
                .iter()
                .map(|p| {
                    (
                        p.channel_id.clone(),
                        ChannelOverride {
                            content: Some(p.content.clone()),
                            settings: Some(p.settings.clone()),
                        },
                    )
                })
                .collect::<HashMap<_, _>>(),
            thread: replies
                .iter()
                .filter(|p| p.parent_id.is_some())
                .map(|p| ThreadItem {
                    content: p.content.clone(),
                    media: media_ids(&p.media),
                    delay_minutes: Some(p.delay_minutes),
                })
                .collect(),
            media: media_ids(&root.media),
            publish_at: if opts.mode == PostMode::Now {
                None
            } else {
                opts.publish_at
            },
            mode: opts.mode,
        };
        let (status, publish_at) = self.mode_of(&new).await?;
        let plans = self.plan_posts(&new, status, publish_at).await?;
        let tags = root.tags.clone();
        let (_, ids) = self
            .insert_planned(&new, status, publish_at, &plans, |tx, group| {
                tx.execute(
                    "UPDATE posts SET source_post_id = ?2, source_kind = ?3 WHERE group_id = ?1",
                    params![group, root.id, opts.kind.as_str()],
                )?;
                set_group_tags(tx, group, &tags)?;
                Ok(true)
            })?
            .expect("nothing to roll back");
        self.changed();
        self.inner.notify.notify_one();
        let mut out = Vec::new();
        for pid in ids {
            out.push(self.get_post(&pid).await?);
        }
        Ok(out)
    }

    // ------------------------------------------------------------ helpers

    /// Inserts (no `id`) or updates a row; the statements take the id as
    /// `?1` and `rest` as `?2`...
    fn upsert(
        &self,
        table: &str,
        id: Option<&str>,
        insert: &str,
        update: &str,
        rest: &[&dyn rusqlite::ToSql],
    ) -> Result<String> {
        let what = table.trim_end_matches('s');
        let id = self.db(|c| {
            let (sql, id) = match id {
                Some(id) => (update, id.to_string()),
                None => (insert, Uuid::new_v4().to_string()),
            };
            let mut args: Vec<&dyn rusqlite::ToSql> = vec![&id];
            args.extend_from_slice(rest);
            if c.execute(sql, args.as_slice())? == 0 {
                return Err(Error::NotFound(format!("{what} {id}")));
            }
            Ok(id)
        })?;
        self.changed();
        Ok(id)
    }

    fn delete_row(&self, table: &str, what: &str, id: &str) -> Result<()> {
        let n = self
            .db(|c| Ok(c.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?))?;
        if n == 0 {
            return Err(Error::NotFound(format!("{what} {id}")));
        }
        self.changed();
        Ok(())
    }
}
