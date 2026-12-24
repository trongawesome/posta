//! Recurring posts (Postiz's "repeat"). Additions 0.5; see `docs/CONTRACT.md`.
//!
//! A series stores the post to repeat and a rule. Each occurrence is a real
//! post created from it, so it is published once under the scheduler's
//! usual rules (one attempt at a time, unknown outcomes go to review, late
//! posts wait for the user). Only the next occurrence exists ahead of time:
//! when its time comes, the scheduler creates the one after it.
//!
//! - `series.last_at` (the newest occurrence's time) only moves forward, by
//!   compare-and-set in the transaction that inserts the occurrence, and a
//!   unique index allows one occurrence per series, channel and time. A
//!   restart, a second process or the clock going back never creates an
//!   occurrence twice.
//! - Times missed while the computer was off are created as late posts (at
//!   most [`MAX_MISSED`], the most recent): nothing is sent on its own, the
//!   user sends or skips each one as with any late post.
//! - Editing one occurrence detaches it: series edits leave it alone.
//!   Deleting one is final; the series goes on.
//! - An occurrence already handed to the platform (Facebook's own
//!   scheduling) can't be changed from here; series edits and stops report
//!   it instead.

use chrono::{DateTime, Datelike, Duration, Months, NaiveDate, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use crate::db::{self, POST_COLS, ts};
use crate::messages::Msg;
use crate::types::*;
use crate::{Error, Posta, Result};

/// Missed times created as late posts when a series catches up; older ones
/// are skipped.
pub const MAX_MISSED: usize = 10;

/// Checks a rule; returns it normalised (weekdays sorted, once each).
pub fn check_repeat(r: &Repeat) -> Result<Repeat> {
    match r {
        Repeat::Days { every } if !(1..=365).contains(every) => {
            Err(Error::Invalid("repeat every 1 to 365 days".into()))
        }
        Repeat::Weekly { weekdays } => {
            let mut w = weekdays.clone();
            w.sort_unstable();
            w.dedup();
            if w.is_empty() {
                return Err(Error::Invalid("pick at least one day of the week".into()));
            }
            if w.iter().any(|d| *d > 6) {
                return Err(Error::Invalid(
                    "weekdays go from 0 (Monday) to 6 (Sunday)".into(),
                ));
            }
            Ok(Repeat::Weekly { weekdays: w })
        }
        other => Ok(other.clone()),
    }
}

/// Plain words for a rule: "every day", "every 2 weeks"...
pub fn describe(r: &Repeat) -> String {
    const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    match r {
        Repeat::Days { every: 1 } => "every day".into(),
        Repeat::Days { every: 7 } => "every week".into(),
        Repeat::Days { every: 14 } => "every two weeks".into(),
        Repeat::Days { every } => format!("every {every} days"),
        Repeat::Weekly { weekdays } => {
            let names: Vec<&str> = weekdays
                .iter()
                .filter_map(|d| DAYS.get(*d as usize).copied())
                .collect();
            format!("every {}", names.join(", "))
        }
        Repeat::Monthly => "every month".into(),
    }
}

/// `date` at `time` in `tz`, as UTC. A time skipped by a clock change
/// moves an hour later; a repeated one takes the first.
fn at_local<Tz: TimeZone>(
    tz: &Tz,
    date: NaiveDate,
    time: chrono::NaiveTime,
) -> Option<DateTime<Utc>> {
    let naive = date.and_time(time);
    tz.from_local_datetime(&naive)
        .earliest()
        .or_else(|| {
            tz.from_local_datetime(&(naive + Duration::hours(1)))
                .earliest()
        })
        .map(|d| d.with_timezone(&Utc))
}

fn add_months(date: NaiveDate, months: u32) -> Option<NaiveDate> {
    date.checked_add_months(Months::new(months))
}

/// The first time of the series strictly after `after`. The series' times
/// are `anchor` and the times the rule gives from it, all at the anchor's
/// wall-clock time in `tz`.
pub fn next_slot<Tz: TimeZone>(
    rule: &Repeat,
    anchor: DateTime<Utc>,
    after: DateTime<Utc>,
    tz: &Tz,
) -> Option<DateTime<Utc>> {
    if after < anchor {
        return Some(anchor);
    }
    let a = anchor.with_timezone(tz);
    let time = a.time();
    let start = a.date_naive();
    let from = after.with_timezone(tz).date_naive();
    let ok = |d: DateTime<Utc>| (d > after).then_some(d);
    match rule {
        Repeat::Days { every } => {
            let n = (*every).max(1) as i64;
            let k = (from - start).num_days().max(0) / n;
            (k..k + 3).find_map(|i| at_local(tz, start + Duration::days(i * n), time).and_then(ok))
        }
        Repeat::Weekly { weekdays } => (0..15).find_map(|i| {
            let d = from + Duration::days(i - 1);
            if d <= start || !weekdays.contains(&(d.weekday().num_days_from_monday() as u8)) {
                return None;
            }
            at_local(tz, d, time).and_then(ok)
        }),
        Repeat::Monthly => {
            let months =
                (from.year() - start.year()) * 12 + from.month() as i32 - start.month() as i32;
            let k = (months - 1).max(0) as u32;
            (k..k + 4).find_map(|m| {
                // Clamp to the month's last day (Jan 31 -> Feb 28).
                let d = add_months(start, m)?;
                at_local(tz, d, time).and_then(ok)
            })
        }
    }
}

/// The next `n` times after `after`.
pub fn upcoming<Tz: TimeZone>(
    rule: &Repeat,
    anchor: DateTime<Utc>,
    after: DateTime<Utc>,
    n: usize,
    tz: &Tz,
) -> Vec<DateTime<Utc>> {
    let mut out = Vec::new();
    let mut t = after;
    while out.len() < n {
        match next_slot(rule, anchor, t, tz) {
            Some(s) => {
                out.push(s);
                t = s;
            }
            None => break,
        }
    }
    out
}

/// Marks `id` (an occurrence's first post) as edited on its own.
pub(crate) fn detach(c: &Connection, id: &str) -> Result<()> {
    c.execute(
        "UPDATE posts SET series_detached = 1 WHERE id = ?1 AND series_id IS NOT NULL",
        params![id],
    )?;
    Ok(())
}

struct Row {
    id: String,
    rule: Repeat,
    template: NewPost,
    tags: Vec<String>,
    anchor: DateTime<Utc>,
    last_at: DateTime<Utc>,
    stopped_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const SERIES_COLS: &str =
    "id, rule, template, tags, anchor, last_at, stopped_at, created_at, updated_at";

fn parse(s: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })
}

fn json<T: serde::de::DeserializeOwned>(s: &str) -> rusqlite::Result<T> {
    serde_json::from_str(s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        rule: json(&r.get::<_, String>(1)?)?,
        template: json(&r.get::<_, String>(2)?)?,
        tags: json(&r.get::<_, String>(3)?)?,
        anchor: parse(&r.get::<_, String>(4)?)?,
        last_at: parse(&r.get::<_, String>(5)?)?,
        stopped_at: r
            .get::<_, Option<String>>(6)?
            .map(|s| parse(&s))
            .transpose()?,
        created_at: parse(&r.get::<_, String>(7)?)?,
        updated_at: parse(&r.get::<_, String>(8)?)?,
    })
}

fn view(r: Row, zone: &crate::zone::Zone) -> Series {
    let upcoming = if r.stopped_at.is_some() {
        Vec::new()
    } else {
        upcoming(&r.rule, r.anchor, r.last_at, 5, zone)
    };
    Series {
        id: r.id,
        repeat: r.rule,
        post: r.template,
        tags: r.tags,
        starts_at: r.anchor,
        last_at: r.last_at,
        upcoming,
        stopped_at: r.stopped_at,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

/// The first posts of a series' occurrences matching `filter` (SQL on `posts`).
fn occurrences(c: &Connection, series_id: &str, filter: &str) -> Result<Vec<Post>> {
    let mut st = c.prepare(&format!(
        "SELECT {POST_COLS} FROM posts WHERE series_id = ?1 AND parent_id IS NULL AND {filter} \
         ORDER BY occurrence_at, channel_id"
    ))?;
    let rows = st.query_map(params![series_id], db::post_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Whether an occurrence of the series at `at` exists (on any channel).
fn has_occurrence(c: &Connection, series_id: &str, at: DateTime<Utc>) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM posts WHERE series_id = ?1 AND occurrence_at = ?2 LIMIT 1",
        params![series_id, ts(at)],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

impl Posta {
    fn series_row(&self, id: &str) -> Result<Row> {
        self.db(|c| {
            c.query_row(
                &format!("SELECT {SERIES_COLS} FROM series WHERE id = ?1"),
                params![id],
                row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("recurring post {id}")))
        })
    }

    /// Refuses channels whose posts can't repeat (YouTube).
    async fn check_can_repeat(&self, new: &NewPost) -> Result<()> {
        for id in &new.channel_ids {
            let p = self.provider(&self.get_channel(id).await?.provider)?;
            if !p.repeats() {
                let platform = p.info().name;
                return Err(Error::Invalid(Msg::NoRepeats { platform }.into()));
            }
        }
        Ok(())
    }

    /// Creates a recurring post: `new` must be scheduled (`mode` schedule
    /// with `publishAt`, the first time). The first occurrence is created
    /// and checked like any `create_post`; later ones are created as their
    /// time comes. `tags` go on every occurrence.
    pub async fn create_series(
        &self,
        new: NewPost,
        repeat: Repeat,
        tags: Vec<String>,
    ) -> Result<SeriesCreated> {
        let repeat = check_repeat(&repeat)?;
        self.check_can_repeat(&new).await?;
        if new.mode != PostMode::Schedule || new.publish_at.is_none() {
            return Err(Error::Invalid(
                "a repeating post needs its first time: schedule it with publishAt".into(),
            ));
        }
        let (status, at) = self.mode_of(&new).await?;
        let at = at.expect("scheduled");
        let plans = self.plan_posts(&new, status, Some(at)).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = ts(self.now());
        let mut template = new.clone();
        template.publish_at = None;
        let rule_json = serde_json::to_string(&repeat)?;
        let template_json = serde_json::to_string(&template)?;
        let tags_json = serde_json::to_string(&tags)?;
        let (_, ids) = self
            .insert_planned(&new, status, Some(at), &plans, |tx, group| {
                tx.execute(
                    &format!("INSERT INTO series ({SERIES_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?5, NULL, ?6, ?6)"),
                    params![id, rule_json, template_json, tags_json, ts(at), now],
                )?;
                tx.execute(
                    "UPDATE posts SET series_id = ?2, occurrence_at = ?3 WHERE group_id = ?1",
                    params![group, id, ts(at)],
                )?;
                crate::library::set_group_tags(tx, group, &tags)?;
                Ok(true)
            })?
            .expect("nothing to roll back");
        self.changed();
        self.inner.notify.notify_one();
        let mut posts = Vec::new();
        for pid in ids {
            posts.push(self.get_post(&pid).await?);
        }
        Ok(SeriesCreated {
            series: self.get_series(&id).await?,
            posts,
        })
    }

    pub async fn get_series(&self, id: &str) -> Result<Series> {
        Ok(view(self.series_row(id)?, &self.zone()))
    }

    /// Every series, repeating ones first, newest first.
    pub async fn list_series(&self) -> Result<Vec<Series>> {
        let rows = self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {SERIES_COLS} FROM series \
                 ORDER BY stopped_at IS NOT NULL, created_at DESC"
            ))?;
            let rows = st.query_map([], row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        let zone = self.zone();
        Ok(rows.into_iter().map(|r| view(r, &zone)).collect())
    }

    /// Changes the post, rule or tags of every occurrence not sent yet.
    /// Upcoming occurrences are replaced, except those edited on their own
    /// (`keptEdited`) and those already handed to the platform
    /// (`onPlatform`: change or delete them there). Late and sent ones stay
    /// as they are. A `publishAt` in `post` moves the next occurrence there,
    /// and later ones keep its time of day.
    pub async fn update_series(&self, id: &str, patch: SeriesPatch) -> Result<SeriesChange> {
        let s = self.series_row(id)?;
        if s.stopped_at.is_some() {
            return Err(Error::Invalid("this post no longer repeats".into()));
        }
        let now = self.now();
        let rule = match &patch.repeat {
            Some(r) => check_repeat(r)?,
            None => s.rule.clone(),
        };
        let mut template = patch.post.clone().unwrap_or_else(|| s.template.clone());
        let new_anchor = template.publish_at.take();
        if let Some(a) = new_anchor
            && a <= now
        {
            return Err(Error::Invalid("the next time must be in the future".into()));
        }
        template.mode = PostMode::Schedule;
        self.check_can_repeat(&template).await?;
        // Check the new post as it will be sent.
        let check_at = new_anchor
            .or_else(|| next_slot(&rule, s.anchor, now, &self.zone()))
            .unwrap_or(now + Duration::days(1));
        let mut probe = template.clone();
        probe.publish_at = Some(check_at);
        self.plan_posts(&probe, PostStatus::Scheduled, Some(check_at))
            .await?;
        let tags = patch.tags.clone().unwrap_or_else(|| s.tags.clone());
        let anchor = new_anchor.unwrap_or(s.anchor);
        let stamp = ts(now);
        let (replaced, on_platform, kept_edited) = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let future = format!("status = 'scheduled' AND publish_at > '{}'", ts(now));
            let on_platform = occurrences(&tx, id, &format!("{future} AND handed_off = 1"))?;
            let kept = occurrences(
                &tx,
                id,
                &format!("{future} AND handed_off = 0 AND series_detached = 1"),
            )?;
            let n = tx.execute(
                "DELETE FROM posts WHERE series_id = ?1 AND parent_id IS NULL \
                 AND status = 'scheduled' AND publish_at > ?2 AND handed_off = 0 \
                 AND series_detached = 0",
                params![id, stamp],
            )?;
            // Occurrences are created again from now (or from the new time).
            let last = match new_anchor {
                Some(a) => (a - Duration::seconds(1)).min(now),
                None => now,
            };
            tx.execute(
                "UPDATE series SET rule = ?2, template = ?3, tags = ?4, anchor = ?5, \
                 last_at = ?6, updated_at = ?7 WHERE id = ?1",
                params![
                    id,
                    serde_json::to_string(&rule)?,
                    serde_json::to_string(&template)?,
                    serde_json::to_string(&tags)?,
                    ts(anchor),
                    ts(last),
                    stamp
                ],
            )?;
            // Tags apply to every occurrence still to come, kept ones too.
            let groups: Vec<String> = {
                let mut st = tx.prepare(
                    "SELECT DISTINCT group_id FROM posts WHERE series_id = ?1 \
                     AND status = 'scheduled'",
                )?;
                let rows = st.query_map(params![id], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for g in groups {
                crate::library::set_group_tags(&tx, &g, &tags)?;
            }
            tx.commit()?;
            Ok((n, on_platform, kept))
        })?;
        self.materialize_one(id).await?;
        self.changed();
        self.inner.notify.notify_one();
        Ok(SeriesChange {
            series: self.get_series(id).await?,
            replaced,
            on_platform,
            kept_edited,
        })
    }

    /// Stops a series: no more occurrences are created and the unsent ones
    /// are deleted (late ones too), except those edited on their own
    /// (`keptEdited`) and those already handed to the platform
    /// (`onPlatform`: delete them there). Sent ones stay in the history.
    pub async fn stop_series(&self, id: &str) -> Result<SeriesChange> {
        let s = self.series_row(id)?;
        let now = ts(self.now());
        let (replaced, on_platform, kept_edited) = self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            let on_platform = occurrences(&tx, id, "status = 'scheduled' AND handed_off = 1")?;
            let kept = occurrences(
                &tx,
                id,
                "status IN ('scheduled', 'draft') AND handed_off = 0 AND series_detached = 1",
            )?;
            let n = tx.execute(
                "DELETE FROM posts WHERE series_id = ?1 AND parent_id IS NULL \
                 AND status = 'scheduled' AND handed_off = 0 AND series_detached = 0",
                params![id],
            )?;
            if s.stopped_at.is_none() {
                tx.execute(
                    "UPDATE series SET stopped_at = ?2, updated_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
            }
            tx.commit()?;
            Ok((n, on_platform, kept))
        })?;
        self.changed();
        Ok(SeriesChange {
            series: self.get_series(id).await?,
            replaced,
            on_platform,
            kept_edited,
        })
    }

    /// Creates the occurrences whose turn came: for every repeating series
    /// whose newest occurrence's time has passed, each later time up to now
    /// (missed ones become late posts, at most [`MAX_MISSED`]) and the next
    /// one after now. The scheduler calls this before sending.
    pub async fn materialize_series(&self) -> Result<usize> {
        // Every active series: one whose `last_at` is ahead of now is
        // checked for a clock that jumped forward and came back.
        let due: Vec<String> = self.db(|c| {
            let mut st = c.prepare("SELECT id FROM series WHERE stopped_at IS NULL")?;
            let rows = st.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut n = 0;
        for id in due {
            match self.materialize_one(&id).await {
                Ok(k) => n += k,
                Err(e) => tracing::error!("recurring post {id}: {e}"),
            }
        }
        if n > 0 {
            self.changed();
        }
        Ok(n)
    }

    async fn materialize_one(&self, id: &str) -> Result<usize> {
        let mut s = self.series_row(id)?;
        let now = self.now();
        if s.stopped_at.is_some() {
            return Ok(0);
        }
        if s.last_at > now {
            // Normally `last_at` is the first time after now. Further ahead
            // means the clock was ahead when it was set (a wrong clock, put
            // right since): without this the series would wait for that
            // time. It is moved back to now and the times from now on are
            // created; times that already have an occurrence (the one made
            // while the clock was ahead) only move `last_at`.
            let zone = self.zone();
            let ahead = next_slot(&s.rule, s.anchor, now, &zone).is_some_and(|n| n < s.last_at);
            if !ahead {
                return Ok(0);
            }
            let moved = self.db(|c| {
                Ok(c.execute(
                    "UPDATE series SET last_at = ?3, updated_at = ?3 WHERE id = ?1 AND last_at = ?2",
                    params![s.id, ts(s.last_at), ts(now)],
                )? == 1)
            })?;
            if !moved {
                return Ok(0); // another process moved it
            }
            tracing::warn!("recurring post {id}: its next time was ahead of the clock; caught up");
            s.last_at = now;
        }
        // Every time after last_at up to now, and the first one after now.
        let mut slots = Vec::new();
        let mut t = s.last_at;
        let zone = self.zone();
        while t <= now {
            match next_slot(&s.rule, s.anchor, t, &zone) {
                Some(n) => {
                    slots.push(n);
                    t = n;
                }
                None => break,
            }
            if slots.len() > 10_000 {
                break; // a clock far in the future: catch up from the end
            }
        }
        let skip = slots.len().saturating_sub(MAX_MISSED + 1);
        let mut expected = s.last_at;
        let mut made = 0;
        for slot in slots.into_iter().skip(skip) {
            match self.make_occurrence(&s, slot, expected).await? {
                Some(k) => made += k,
                None => break, // another process moved the series on
            }
            expected = slot;
        }
        Ok(made)
    }

    /// Creates the occurrence of `s` at `at`, moving `last_at` from
    /// `expected` to `at`. `None` when `last_at` was no longer `expected`.
    /// A slot already taken (an occurrence kept through a series edit) only
    /// moves `last_at`. An occurrence that fails the checks is created as
    /// failed, with the reason, so the user sees it.
    async fn make_occurrence(
        &self,
        s: &Row,
        at: DateTime<Utc>,
        expected: DateTime<Utc>,
    ) -> Result<Option<usize>> {
        let cas = |tx: &Connection| -> Result<bool> {
            Ok(tx.execute(
                "UPDATE series SET last_at = ?3, updated_at = ?4 WHERE id = ?1 AND last_at = ?2",
                params![s.id, ts(expected), ts(at), ts(self.now())],
            )? == 1)
        };
        if self.db(|c| has_occurrence(c, &s.id, at))? {
            return Ok(self.db(|c| cas(c))?.then_some(0));
        }
        let mut new = s.template.clone();
        new.mode = PostMode::Schedule;
        new.publish_at = Some(at);
        let channels = self.channels().await?;
        new.channel_ids
            .retain(|cid| channels.iter().any(|c| &c.id == cid));
        new.per_channel
            .retain(|cid, _| new.channel_ids.contains(cid));
        if new.channel_ids.is_empty() {
            // Every channel of the series was removed.
            let now = ts(self.now());
            self.db(|c| {
                Ok(c.execute(
                    "UPDATE series SET stopped_at = ?2, updated_at = ?2 WHERE id = ?1",
                    params![s.id, now],
                )?)
            })?;
            return Ok(None);
        }
        // Media deleted from the library since: leave it out.
        let exists = |mid: &String| {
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
        new.media.retain(exists);
        for t in &mut new.thread {
            t.media.retain(exists);
        }
        let (status, plans, error) =
            match self.plan_posts(&new, PostStatus::Scheduled, Some(at)).await {
                Ok(p) => (PostStatus::Scheduled, p, None),
                Err(e) => {
                    let Ok(plans) = self.plan_posts(&new, PostStatus::Draft, Some(at)).await else {
                        // Not even a record can be made (a platform gone from
                        // this build): skip this time rather than retry it.
                        tracing::error!("recurring post {}: skipped {at}: {e}", s.id);
                        return Ok(self.db(|c| cas(c))?.then_some(0));
                    };
                    (
                        PostStatus::Failed,
                        plans,
                        Some(format!("This repeat could not be scheduled: {e}")),
                    )
                }
            };
        let done = self.insert_planned(&new, status, Some(at), &plans, |tx, group| {
            if !cas(tx)? {
                return Ok(false);
            }
            tx.execute(
                "UPDATE posts SET series_id = ?2, occurrence_at = ?3, error = ?4 WHERE group_id = ?1",
                params![group, s.id, ts(at), error],
            )?;
            crate::library::set_group_tags(tx, group, &s.tags)?;
            Ok(true)
        })?;
        Ok(done.map(|(_, ids)| ids.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn days_keep_the_wall_clock_time() {
        let tz = FixedOffset::east_opt(2 * 3600).unwrap();
        let a = utc("2026-06-01T07:00:00Z"); // 09:00 local
        let r = Repeat::Days { every: 2 };
        assert_eq!(next_slot(&r, a, a - Duration::hours(1), &tz), Some(a));
        assert_eq!(next_slot(&r, a, a, &tz), Some(utc("2026-06-03T07:00:00Z")));
        assert_eq!(
            next_slot(&r, a, utc("2026-06-10T08:00:00Z"), &tz),
            Some(utc("2026-06-11T07:00:00Z"))
        );
        assert_eq!(
            next_slot(&r, a, utc("2026-06-11T07:00:00Z"), &tz),
            Some(utc("2026-06-13T07:00:00Z"))
        );
    }

    #[test]
    fn weekly_picks_the_listed_days() {
        let tz = Utc;
        // 2026-06-01 is a Monday.
        let a = utc("2026-06-01T09:00:00Z");
        let r = Repeat::Weekly {
            weekdays: vec![0, 3], // Monday, Thursday
        };
        let got = upcoming(&r, a, a, 4, &tz);
        assert_eq!(
            got,
            vec![
                utc("2026-06-04T09:00:00Z"),
                utc("2026-06-08T09:00:00Z"),
                utc("2026-06-11T09:00:00Z"),
                utc("2026-06-15T09:00:00Z"),
            ]
        );
    }

    #[test]
    fn monthly_clamps_to_the_last_day() {
        let a = utc("2026-01-31T09:00:00Z");
        let got = upcoming(&Repeat::Monthly, a, a, 3, &Utc);
        assert_eq!(
            got,
            vec![
                utc("2026-02-28T09:00:00Z"),
                utc("2026-03-31T09:00:00Z"),
                utc("2026-04-30T09:00:00Z"),
            ]
        );
    }

    #[test]
    fn rules_are_checked() {
        assert!(check_repeat(&Repeat::Days { every: 0 }).is_err());
        assert!(check_repeat(&Repeat::Weekly { weekdays: vec![] }).is_err());
        assert!(check_repeat(&Repeat::Weekly { weekdays: vec![7] }).is_err());
        assert_eq!(
            check_repeat(&Repeat::Weekly {
                weekdays: vec![4, 1, 4]
            })
            .unwrap(),
            Repeat::Weekly {
                weekdays: vec![1, 4]
            }
        );
        assert_eq!(describe(&Repeat::Days { every: 1 }), "every day");
        assert_eq!(
            describe(&Repeat::Weekly {
                weekdays: vec![0, 4]
            }),
            "every Monday, Friday"
        );
    }

    #[test]
    fn rules_serialize_as_tagged_json() {
        let r: Repeat = serde_json::from_str(r#"{"kind":"days","every":3}"#).unwrap();
        assert_eq!(r, Repeat::Days { every: 3 });
        assert_eq!(
            serde_json::to_string(&Repeat::Monthly).unwrap(),
            r#"{"kind":"monthly"}"#
        );
    }
}
