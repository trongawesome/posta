//! Additions 0.9: calendar views and search. Post search and the
//! "needs attention" list behind `query_posts`, moving a post to another
//! time (drag to reschedule), and media search by file name. See
//! `docs/CONTRACT.md`.
//!
//! Postiz reference (`reference/postiz-app`):
//! - search: `posts.repository.ts` `searchPosts` (keywords in the text,
//!   case ignored, markup left out; newest first; a thread found by any of
//!   its posts). Here the channel's name and the tags match too, and every
//!   word must match rather than the whole phrase.
//! - list view: `posts.repository.ts` `getPostsList` (tabs all, scheduled,
//!   draft, published). Here there is also a tab for posts that need a
//!   decision (failed, needs review, late).
//! - drag to reschedule: `calendar.tsx` drop handler and
//!   `posts.repository.ts` `changeDate`. Postiz can move a published post
//!   (it publishes it again); here published posts and posts being sent
//!   never move, and moving goes through `update_post`, so every rule of an
//!   edit holds (checks, the platform holding the post, a recurring
//!   post's occurrence detached from later series edits).

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, params_from_iter};

use crate::db::{self, MEDIA_COLS, POST_COLS, ts};
use crate::types::*;
use crate::{Error, Posta, Result, scheduler};

/// The words of a search, lower-cased; blank gives none.
pub fn search_words(search: Option<&str>) -> Vec<String> {
    search
        .unwrap_or("")
        .split_whitespace()
        .map(str::to_lowercase)
        .collect()
}

/// The name to keep for an imported file: its file name, if it has one.
pub fn media_file_name(path: &Path) -> Option<String> {
    path.file_name()
        .map(|n| n.to_string_lossy().trim().to_string())
        .filter(|n| !n.is_empty())
}

/// SQL conditions joined with AND, and their values in order (`?`).
#[derive(Default)]
struct Filter {
    cond: Vec<String>,
    vals: Vec<Sql>,
}

impl Filter {
    fn add(&mut self, cond: impl Into<String>, vals: impl IntoIterator<Item = Sql>) {
        self.cond.push(cond.into());
        self.vals.extend(vals);
    }

    fn sql(&self) -> String {
        if self.cond.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", self.cond.join(" AND "))
        }
    }
}

impl Posta {
    /// `query_posts`: every filter of [`PostQuery`], in time order.
    pub(crate) async fn find_posts(&self, q: &PostQuery) -> Result<Page<Post>> {
        let time = "COALESCE(publish_at, created_at)";
        let mut f = Filter::default();
        if let Some(from) = q.from {
            f.add(format!("{time} >= ?"), [Sql::Text(ts(from))]);
        }
        if let Some(to) = q.to {
            f.add(format!("{time} <= ?"), [Sql::Text(ts(to))]);
        }
        if let Some(s) = q.status {
            f.add("status = ?", [Sql::Text(s.as_str().into())]);
        }
        if let Some(c) = &q.channel_id {
            f.add("channel_id = ?", [Sql::Text(c.clone())]);
        }
        if q.roots_only {
            f.add("parent_id IS NULL", []);
        }
        if let Some(tag) = q.tag.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            f.add(
                "EXISTS (SELECT 1 FROM post_tags pt JOIN tags t ON t.id = pt.tag_id \
                 WHERE pt.group_id = posts.group_id AND t.name = ?)",
                [Sql::Text(tag.into())],
            );
        }
        if q.needs_attention {
            // Late as `late_posts` decides it: due before the window, not
            // already allowed, and next in its thread.
            let window = Duration::minutes(self.late_window_minutes().await?);
            f.add(
                "(status IN ('failed', 'needs_review') \
                  OR (status = 'scheduled' AND handed_off = 0 AND late_ok = 0 \
                      AND COALESCE(retry_at, publish_at) < ? \
                      AND (parent_id IS NULL OR (SELECT pp.status FROM posts pp \
                           WHERE pp.id = posts.parent_id) = 'published')))",
                [Sql::Text(ts(self.now() - window))],
            );
        }
        for word in search_words(q.search.as_deref()) {
            // A thread is found by any of its posts on the channel.
            f.add(
                "(EXISTS (SELECT 1 FROM posts th WHERE th.group_id = posts.group_id \
                      AND th.channel_id = posts.channel_id \
                      AND instr(posta_text(th.content), ?) > 0) \
                  OR EXISTS (SELECT 1 FROM channels ch WHERE ch.id = posts.channel_id \
                      AND instr(posta_lower(COALESCE(ch.custom_name, ch.name)), ?) > 0) \
                  OR EXISTS (SELECT 1 FROM post_tags pt JOIN tags t ON t.id = pt.tag_id \
                      WHERE pt.group_id = posts.group_id AND instr(posta_lower(t.name), ?) > 0))",
                [
                    Sql::Text(word.clone()),
                    Sql::Text(word.clone()),
                    Sql::Text(word),
                ],
            );
        }
        let dir = if q.newest_first { "DESC" } else { "ASC" };
        let limit = q.limit.map(|l| l as i64).unwrap_or(-1);
        self.db(|c| {
            let wh = f.sql();
            let total: i64 = c.query_row(
                &format!("SELECT COUNT(*) FROM posts {wh}"),
                params_from_iter(f.vals.iter()),
                |r| r.get(0),
            )?;
            let mut st = c.prepare(&format!(
                "SELECT {POST_COLS} FROM posts {wh} \
                 ORDER BY {time} {dir}, group_id, channel_id, thread_index \
                 LIMIT ? OFFSET ?"
            ))?;
            let mut vals = f.vals.clone();
            vals.push(Sql::Integer(limit));
            vals.push(Sql::Integer(q.offset as i64));
            let rows = st.query_map(params_from_iter(vals.iter()), db::post_row)?;
            Ok(Page {
                items: rows.collect::<rusqlite::Result<Vec<_>>>()?,
                total: total as usize,
            })
        })
    }

    /// One page of the media library, newest first. `search`: words to find
    /// in the file name or the alt text, case ignored; each word must match.
    /// Files imported before 0.9 have no name, so only their alt text is
    /// searched.
    pub async fn search_media(
        &self,
        search: Option<&str>,
        limit: Option<usize>,
        offset: usize,
    ) -> Result<Page<Media>> {
        let mut f = Filter::default();
        for word in search_words(search) {
            f.add(
                "(instr(posta_lower(COALESCE(name, '')), ?) > 0 \
                  OR instr(posta_lower(COALESCE(alt, '')), ?) > 0)",
                [Sql::Text(word.clone()), Sql::Text(word)],
            );
        }
        let limit = limit.map(|l| l as i64).unwrap_or(-1);
        self.db(|c| {
            let wh = f.sql();
            let total: i64 = c.query_row(
                &format!("SELECT COUNT(*) FROM media {wh}"),
                params_from_iter(f.vals.iter()),
                |r| r.get(0),
            )?;
            let mut st = c.prepare(&format!(
                "SELECT {MEDIA_COLS} FROM media {wh} \
                 ORDER BY created_at DESC, id LIMIT ? OFFSET ?"
            ))?;
            let mut vals = f.vals.clone();
            vals.push(Sql::Integer(limit));
            vals.push(Sql::Integer(offset as i64));
            let rows = st.query_map(params_from_iter(vals.iter()), db::media_row)?;
            Ok(Page {
                items: rows.collect::<rusqlite::Result<Vec<_>>>()?,
                total: total as usize,
            })
        })
    }

    /// Moves a post to another time: the calendar's drag and "Move to".
    ///
    /// Only the first post of a thread moves (its replies keep their waits:
    /// unsent replies shift by the same amount), and only drafts and
    /// scheduled posts. A scheduled post can't move to a time that has
    /// passed. The change goes through [`Posta::update_post`], so its rules
    /// hold too: nothing being sent or published, nothing the platform
    /// already holds, the same checks as saving, and an occurrence of a
    /// recurring post is detached from later series edits. `at: None`
    /// takes the time off a draft (an undated draft).
    pub async fn move_post(&self, id: &str, at: Option<DateTime<Utc>>) -> Result<Post> {
        let mut post = self.get_post(id).await?;
        if self.is_uploading(id)? {
            post.status = PostStatus::Scheduled; // `update_post` stops it
        }
        if post.parent_id.is_some() {
            return Err(Error::Invalid(
                "a reply moves with its thread. Move the first post of the thread".into(),
            ));
        }
        match post.status {
            PostStatus::Draft | PostStatus::Scheduled => {}
            PostStatus::Publishing => {
                return Err(Error::Invalid(
                    "the post is being sent right now, so it can't move".into(),
                ));
            }
            PostStatus::Published => {
                return Err(Error::Invalid(
                    "a published post can't move. Use \"Publish again\" to post it at another time"
                        .into(),
                ));
            }
            PostStatus::Failed | PostStatus::NeedsReview => {
                return Err(Error::Invalid(format!(
                    "only scheduled posts and drafts can move; this one is {}. Open it to send it again",
                    post.status.as_str().replace('_', " ")
                )));
            }
        }
        match at {
            None if post.status == PostStatus::Scheduled => {
                return Err(Error::Invalid("a scheduled post needs a time".into()));
            }
            Some(t) if post.status == PostStatus::Scheduled && t < self.now() => {
                return Err(Error::Invalid(
                    "that time has passed. Choose a later time".into(),
                ));
            }
            _ => {}
        }
        self.update_post(
            id,
            PostPatch {
                publish_at: at,
                ..Default::default()
            },
        )
        .await?;
        let before = post.publish_at;
        self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let replies = scheduler::descendants(&tx, id)?;
            match (at, before) {
                (None, _) => {
                    tx.execute(
                        "UPDATE posts SET publish_at = NULL WHERE id = ?1",
                        rusqlite::params![id],
                    )?;
                    for r in &replies {
                        tx.execute(
                            "UPDATE posts SET publish_at = NULL WHERE id = ?1 \
                             AND status NOT IN ('published', 'publishing')",
                            rusqlite::params![r],
                        )?;
                    }
                }
                (Some(to), Some(from)) => {
                    let delta = to - from;
                    for r in &replies {
                        let at: Option<String> = tx
                            .query_row(
                                "SELECT publish_at FROM posts WHERE id = ?1 \
                                 AND status NOT IN ('published', 'publishing')",
                                rusqlite::params![r],
                                |row| row.get(0),
                            )
                            .optional()?
                            .flatten();
                        if let Some(t) = at.and_then(|s| DateTime::parse_from_rfc3339(&s).ok()) {
                            tx.execute(
                                "UPDATE posts SET publish_at = ?2 WHERE id = ?1",
                                rusqlite::params![r, ts(t.with_timezone(&Utc) + delta)],
                            )?;
                        }
                    }
                }
                // An undated draft gets a time: its replies follow their
                // delays from it.
                (Some(to), None) => {
                    let mut t = to;
                    for r in &replies {
                        let delay: i64 = tx.query_row(
                            "SELECT delay_minutes FROM posts WHERE id = ?1",
                            rusqlite::params![r],
                            |row| row.get(0),
                        )?;
                        t += Duration::minutes(delay);
                        tx.execute(
                            "UPDATE posts SET publish_at = ?2 WHERE id = ?1 \
                             AND status NOT IN ('published', 'publishing')",
                            rusqlite::params![r, ts(t)],
                        )?;
                    }
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        self.get_post(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_lower_cased_and_blank_is_none() {
        assert_eq!(search_words(Some("  Café  LAUNCH ")), ["café", "launch"]);
        assert!(search_words(Some("   ")).is_empty());
        assert!(search_words(None).is_empty());
    }

    #[test]
    fn file_names_come_from_the_path() {
        assert_eq!(
            media_file_name(Path::new("/tmp/Team Photo.JPG")).as_deref(),
            Some("Team Photo.JPG")
        );
        assert_eq!(media_file_name(Path::new("/")), None);
    }
}
