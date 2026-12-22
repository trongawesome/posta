//! Additions 0.3 to the facade: editing a saved thread, reading a post's
//! family, paged lists, character counts, every problem of a post, and
//! removing a channel with a best-effort revoke. See `docs/CONTRACT.md`.

use std::collections::HashSet;

use rusqlite::params;
use serde_json::Value;
use uuid::Uuid;

use crate::db::{self, POST_COLS, ts};
use crate::providers::{self, Provider};
use crate::types::*;
use crate::{Error, Posta, Result, check_settings, insert_post, plan_send_from, scheduler, text};

impl Posta {
    // ------------------------------------------------------------ threads

    /// Replaces the replies of the thread that starts with `root_id`, in one
    /// transaction: `items` is the whole list of replies, in order. An item
    /// with an `id` is that existing reply, edited and moved to this place;
    /// one without is a new reply; existing replies not listed are deleted.
    /// Reply times are recalculated from the first post's time and the
    /// delays. Scheduled threads get the same checks `create_post` runs.
    /// Refused once any post of the thread is publishing or published, or
    /// when the first post is already handed to the platform. Returns the
    /// whole thread, first post first.
    pub async fn save_thread(&self, root_id: &str, items: Vec<ThreadEdit>) -> Result<Vec<Post>> {
        let root = self.get_post(root_id).await?;
        if root.parent_id.is_some() {
            return Err(Error::Invalid(
                "pass the first post of the thread, not a reply".into(),
            ));
        }
        let existing = self.thread_replies(root_id)?;
        // Nothing to change: a post on its way or held stays as it is.
        if items.is_empty()
            && existing.is_empty()
            && (self.is_uploading(root_id)?
                || (self.is_handed_off(root_id)? && self.holds_for_us(&root).await?))
        {
            return Ok(vec![root]);
        }
        if let Some(sent) = std::iter::once(&root)
            .chain(&existing)
            .find(|p| matches!(p.status, PostStatus::Publishing | PostStatus::Published))
        {
            return Err(Error::Invalid(format!(
                "this thread can't be changed because part of it is already {}",
                sent.status.as_str()
            )));
        }
        self.relay_take_back(root_id).await?;
        if self.is_handed_off(root_id)? {
            return Err(Error::Invalid(
                "this post is already scheduled on the platform. Change it there, or delete it there and here and create a new one"
                    .into(),
            ));
        }
        let known: HashSet<&str> = existing.iter().map(|p| p.id.as_str()).collect();
        let mut seen = HashSet::new();
        for it in &items {
            if let Some(id) = &it.id {
                if !known.contains(id.as_str()) {
                    return Err(Error::Invalid(format!(
                        "reply {id} is not part of this thread"
                    )));
                }
                if !seen.insert(id.as_str()) {
                    return Err(Error::Invalid(format!("reply {id} is listed twice")));
                }
            }
        }

        let ch = self.get_channel(&root.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let info = p.info();
        if !items.is_empty() && !info.supports_threads {
            return Err(Error::Invalid(format!(
                "{} does not support threads",
                info.name
            )));
        }
        let media = items
            .iter()
            .map(|t| self.media_refs(&t.media))
            .collect::<Result<Vec<_>>>()?;
        if media.iter().any(|m| !m.is_empty()) && !info.supports_media {
            return Err(Error::Invalid(format!(
                "{} does not support media",
                info.name
            )));
        }
        if root.status == PostStatus::Scheduled {
            let base = self.validation_ctx(&root.channel_id, &root.settings)?;
            let empty = Value::Object(Default::default());
            for (t, m) in items.iter().zip(&media) {
                self.check_one(p.as_ref(), &base, &t.content, m, &empty, true)?;
            }
        }

        let (send_from, handoff_at) = if root.status == PostStatus::Scheduled {
            plan_send_from(
                p.as_ref(),
                &root.settings,
                root.publish_at,
                !items.is_empty(),
                self.now(),
            )
        } else {
            (root.send_from, None)
        };
        let now = self.now();
        let keep: HashSet<&str> = items.iter().filter_map(|t| t.id.as_deref()).collect();
        self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            // Hang every kept reply on the first post, so deleting the
            // others can't cascade into them.
            for id in &keep {
                tx.execute(
                    "UPDATE posts SET parent_id = ?2 WHERE id = ?1",
                    params![id, root_id],
                )?;
            }
            for old in &existing {
                if !keep.contains(old.id.as_str()) {
                    tx.execute("DELETE FROM posts WHERE id = ?1", params![old.id])?;
                }
            }
            let mut prev = root_id.to_string();
            let mut at = root.publish_at;
            for (i, (t, m)) in items.iter().zip(&media).enumerate() {
                let delay = t.delay_minutes.unwrap_or(0);
                at = at.map(|a| a + chrono::Duration::minutes(delay as i64));
                let index = i as i64 + 1;
                match &t.id {
                    Some(id) => {
                        tx.execute(
                            "UPDATE posts SET parent_id = ?2, thread_index = ?3, delay_minutes = ?4, \
                             content = ?5, media = ?6, publish_at = ?7, updated_at = ?8 WHERE id = ?1",
                            params![
                                id,
                                prev,
                                index,
                                delay as i64,
                                t.content,
                                serde_json::to_string(m)?,
                                at.map(ts),
                                ts(now)
                            ],
                        )?;
                        prev = id.clone();
                    }
                    None => {
                        let id = Uuid::new_v4().to_string();
                        insert_post(
                            &tx,
                            &crate::PostInsert {
                                id: &id,
                                group_id: &root.group_id,
                                channel_id: &root.channel_id,
                                parent_id: Some(&prev),
                                thread_index: index,
                                delay_minutes: delay as i64,
                                content: &t.content,
                                media: m,
                                settings: &Value::Object(Default::default()),
                                status: root.status,
                                publish_at: at,
                                now,
                                send_from: SendFrom::ThisComputer,
                                handoff_at: None,
                            },
                        )?;
                        prev = id;
                    }
                }
            }
            tx.execute(
                "UPDATE posts SET send_from = ?2, handoff_at = ?3, updated_at = ?4 WHERE id = ?1",
                params![root_id, send_from.as_str(), handoff_at.map(ts), ts(now)],
            )?;
            crate::series::detach(&tx, root_id)?;
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        self.inner.notify.notify_one();
        let mut out = vec![self.get_post(root_id).await?];
        out.extend(self.thread_replies(root_id)?);
        Ok(out)
    }

    /// The replies after `root_id`, in order.
    fn thread_replies(&self, root_id: &str) -> Result<Vec<Post>> {
        self.db(|c| {
            scheduler::descendants(c, root_id)?
                .iter()
                .map(|id| db::get_post(c, id)?.ok_or_else(|| Error::NotFound(format!("post {id}"))))
                .collect()
        })
    }

    /// The thread `id` belongs to (first post first, replies carrying their
    /// `delayMinutes`) and the first posts of the same group on the other
    /// channels. Works for any post of the thread.
    pub async fn post_family(&self, id: &str) -> Result<PostFamily> {
        let mut root = self.get_post(id).await?;
        while let Some(parent) = root.parent_id.clone() {
            root = self.get_post(&parent).await?;
        }
        let mut thread = vec![root.clone()];
        thread.extend(self.thread_replies(&root.id)?);
        let siblings = self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {POST_COLS} FROM posts \
                 WHERE group_id = ?1 AND parent_id IS NULL AND id != ?2 \
                 ORDER BY channel_id"
            ))?;
            let rows = st.query_map(params![root.group_id, root.id], db::post_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        Ok(PostFamily { thread, siblings })
    }

    // -------------------------------------------------------------- lists

    /// `list_posts` with more filters and paging. Same order as
    /// `list_posts` (or latest first with `newest_first`); `total` counts
    /// every match. Search and the attention filter: `calendar.rs`.
    pub async fn query_posts(&self, q: &PostQuery) -> Result<Page<Post>> {
        self.find_posts(q).await
    }

    /// One page of the media library, newest first.
    pub async fn list_media_page(
        &self,
        limit: Option<usize>,
        offset: usize,
    ) -> Result<Page<Media>> {
        self.search_media(None, limit, offset).await
    }

    // ------------------------------------------------------------- checks

    /// `text`'s length as the channel's platform counts it, after the same
    /// conversion `create_post` applies, and the limit for this post (which
    /// can depend on `settings`, a reply, or the account, as with X Premium).
    pub async fn character_count(
        &self,
        channel_id: &str,
        text: &str,
        settings: &Value,
        is_reply: bool,
    ) -> Result<CharacterCount> {
        let ch = self.get_channel(channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let base = self.validation_ctx(channel_id, settings)?;
        Ok(count_with(p.as_ref(), &base, text, settings, is_reply))
    }

    /// Every problem `create_post` would refuse `new` for, per channel,
    /// instead of only the first one. Drafts are checked as if scheduled,
    /// like `validate_post`. Problems that concern the whole request (no
    /// channel, a time in the past) are still returned as an error.
    pub async fn validate_post_all(&self, new: &NewPost) -> Result<Vec<ChannelCheck>> {
        let mut n = new.clone();
        if n.mode == PostMode::Draft {
            n.mode = if n.publish_at.is_some() {
                PostMode::Schedule
            } else {
                PostMode::Now
            };
        }
        self.mode_of(&n).await?;
        let mut media_problems = Vec::new();
        let root_media = self.media_refs_lenient(&n.media, 0, &mut media_problems);
        let thread_media: Vec<Vec<MediaRef>> = n
            .thread
            .iter()
            .enumerate()
            .map(|(i, t)| self.media_refs_lenient(&t.media, i + 1, &mut media_problems))
            .collect();
        let has_media = !n.media.is_empty() || n.thread.iter().any(|t| !t.media.is_empty());
        let mut out = Vec::new();
        for cid in &n.channel_ids {
            let mut problems = media_problems.clone();
            let ch = match self.get_channel(cid).await {
                Ok(ch) => ch,
                Err(e) => {
                    problems.push(problem(&e, None));
                    out.push(ChannelCheck {
                        channel_id: cid.clone(),
                        problems,
                    });
                    continue;
                }
            };
            let p = match self.provider(&ch.provider) {
                Ok(p) => p,
                Err(e) => {
                    problems.push(problem(&e, None));
                    out.push(ChannelCheck {
                        channel_id: cid.clone(),
                        problems,
                    });
                    continue;
                }
            };
            let info = p.info();
            let ov = n.per_channel.get(cid).cloned().unwrap_or_default();
            let content = ov.content.unwrap_or_else(|| n.content.clone());
            let settings = ov
                .settings
                .unwrap_or_else(|| Value::Object(Default::default()));
            if !n.thread.is_empty() && !info.supports_threads {
                problems.push(invalid(
                    crate::messages::Msg::NoThreads {
                        platform: info.name.clone(),
                    }
                    .into(),
                    None,
                ));
            }
            if has_media && !info.supports_media {
                problems.push(invalid(
                    crate::messages::Msg::NoMedia {
                        platform: info.name.clone(),
                    }
                    .into(),
                    None,
                ));
            }
            for f in p.settings_fields() {
                if let Err(m) = check_settings(std::slice::from_ref(&f), &settings) {
                    problems.push(invalid(
                        crate::messages::Msg::PlatformProblem {
                            platform: info.name.clone(),
                            detail: m.into(),
                        }
                        .into(),
                        Some(0),
                    ));
                }
            }
            let base = self.validation_ctx(cid, &settings)?;
            if let Err(e) =
                self.check_one(p.as_ref(), &base, &content, &root_media, &settings, false)
            {
                problems.push(problem(&e, Some(0)));
            }
            let empty = Value::Object(Default::default());
            for (i, (t, m)) in n.thread.iter().zip(&thread_media).enumerate() {
                if let Err(e) = self.check_one(p.as_ref(), &base, &t.content, m, &empty, true) {
                    problems.push(problem(&e, Some(i + 1)));
                }
            }
            out.push(ChannelCheck {
                channel_id: cid.clone(),
                problems,
            });
        }
        Ok(out)
    }

    /// The media that exist; a problem for each id that doesn't.
    fn media_refs_lenient(
        &self,
        ids: &[String],
        index: usize,
        problems: &mut Vec<PostProblem>,
    ) -> Vec<MediaRef> {
        let mut out = Vec::new();
        for id in ids {
            match self.media_refs(std::slice::from_ref(id)) {
                Ok(mut m) => out.append(&mut m),
                Err(e) => problems.push(problem(&e, Some(index))),
            }
        }
        out
    }

    // ----------------------------------------------------------- channels

    /// Removes the channel like `remove_channel`, after asking the platform
    /// to end Posta's access where the platform documents a way to do that
    /// (`ProviderInfo::revokes_access`). Revoking is best effort: when it
    /// fails, the channel is still removed and the result says why.
    pub async fn disconnect_channel(&self, id: &str) -> Result<ChannelRemoval> {
        // Posts the relay holds come back first, so none is sent after the
        // channel is gone.
        self.relay_take_back_channel(id).await?;
        let ch = self.get_channel(id).await?;
        let mut result = ChannelRemoval {
            revoke_supported: false,
            revoked: false,
            revoke_error: None,
            still_held: self.held_count(id).await?,
        };
        if let Ok(p) = self.provider(&ch.provider)
            && p.supports_revoke()
        {
            result.revoke_supported = true;
            match self.inner.secrets.get(id) {
                Ok(Some(secrets)) => {
                    let secrets = self
                        .fresh_secrets(&p, id, secrets.clone())
                        .await
                        .unwrap_or(secrets);
                    let ctx = self.provider_ctx(p.as_ref());
                    match p.revoke(&ctx, &secrets).await {
                        Ok(()) => result.revoked = true,
                        Err(e) => result.revoke_error = Some(Error::from(e).to_string()),
                    }
                }
                Ok(None) => {
                    result.revoke_error = Some("the channel's sign-in was already gone".into())
                }
                Err(e) => result.revoke_error = Some(e.to_string()),
            }
        }
        let n = self.db(|c| Ok(c.execute("DELETE FROM channels WHERE id = ?1", params![id])?))?;
        if n == 0 {
            return Err(Error::NotFound(format!("channel {id}")));
        }
        self.inner.secrets.delete(id)?;
        self.changed();
        Ok(result)
    }
}

/// The count and limit `check_length` would use for this text.
pub(crate) fn count_with(
    p: &dyn Provider,
    base: &providers::ValidationContext,
    content: &str,
    settings: &Value,
    is_reply: bool,
) -> CharacterCount {
    let mut out =
        scheduler::outgoing_preview(&text::for_provider(p, content, settings, !is_reply), &[]);
    out.settings = settings.clone();
    let ctx = providers::ValidationContext {
        is_reply,
        ..base.clone()
    };
    CharacterCount {
        count: p.text_length(&out.content),
        max: p.max_length_for(&ctx, &out),
        counted_as: p.length_rule(),
    }
}

fn problem(e: &Error, post_index: Option<usize>) -> PostProblem {
    let message = e.to_string();
    PostProblem {
        code: e.code().into(),
        coded: crate::messages::recognise(&message),
        message,
        post_index,
    }
}

fn invalid(m: String, post_index: Option<usize>) -> PostProblem {
    problem(&Error::Invalid(m), post_index)
}
