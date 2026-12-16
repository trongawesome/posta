//! Additions 0.5: organizing channels, ported from Postiz's channel menu
//! (`apps/frontend/src/components/launches/menu/menu.tsx`).
//!
//! - Time slots: preferred posting times per channel ("Edit Time Slots",
//!   `launches/time.table.tsx`) and the next free one across channels
//!   (`findFreeDateTime` in `posts.service.ts`, `GET /posts/find-slot`).
//! - A local name and picture ("Rename channel", "Reset to original name",
//!   `PUT /integrations/:id/custom-name`). Postiz has no local picture; this
//!   is an addition.
//! - Customer groups ("Move / add to group", `launches/customer.modal.tsx`,
//!   `launches/select.customer.tsx`, the `Customer` model in
//!   `schema.prisma`).
//!
//! Where Posta differs on purpose (single user, on one computer):
//!
//! - Slots are minutes after midnight in the user's time zone, not UTC
//!   (Postiz stores UTC minutes, so a 09:00 slot moves to 10:00 or 08:00
//!   when daylight saving starts or ends). A slot in the hour that a
//!   daylight-saving change skips falls after the gap, at the same distance
//!   from the hour before it (02:30 -> 03:30, as JavaScript dates do); in
//!   the hour that repeats, the first of the two.
//! - A slot counts as taken when a post of one of the chosen channels is
//!   at that minute. Postiz counts any post of the organization, whatever
//!   its channel.
//! - With no slots on any chosen channel, Postiz's defaults apply (120, 400
//!   and 700 minutes: 02:00, 06:40 and 11:40), read as local times.
//! - Customer names are unique without regard to case; deleting a group
//!   leaves its channels ungrouped (Postiz never deletes customers).

use std::collections::HashSet;
use std::path::Path;

use base64::Engine;
use chrono::offset::LocalResult;
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::ts;
use crate::types::Channel;
use crate::{Error, Posta, Result};

/// Postiz's default posting times (`Integration.postingTimes` in
/// `schema.prisma`), in minutes after midnight.
pub const DEFAULT_TIME_SLOTS: [u16; 3] = [120, 400, 700];
/// At most this many slots per channel (one every quarter of an hour).
pub const MAX_TIME_SLOTS: usize = 96;
/// Longest local channel or group name, in characters.
pub const MAX_NAME_CHARS: usize = 100;
/// Side of the square a local picture is scaled and cropped to, in pixels.
pub const PICTURE_SIZE: u32 = 192;
/// Largest picture file accepted.
const MAX_PICTURE_BYTES: u64 = 20 * 1024 * 1024;
/// How far ahead `next_free_slot` looks (Postiz stops after a year too).
const SEARCH_DAYS: i64 = 366;

/// A customer group (Postiz `Customer`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Customer {
    pub id: String,
    pub name: String,
    /// How many channels are in the group.
    pub channel_count: u32,
    pub created_at: DateTime<Utc>,
}

/// Stored slots (JSON array or NULL) as the channel shows them.
pub(crate) fn parse_time_slots(stored: Option<&str>) -> Vec<u16> {
    match stored {
        None => DEFAULT_TIME_SLOTS.to_vec(),
        Some(s) => {
            let mut v: Vec<u16> = serde_json::from_str::<Vec<u16>>(s)
                .unwrap_or_else(|_| DEFAULT_TIME_SLOTS.to_vec())
                .into_iter()
                .filter(|m| *m < 1440)
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        }
    }
}

/// `"HH:MM"` for a slot.
pub fn format_slot(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Parses `"HH:MM"` (or `"H:MM"`) into minutes after midnight.
pub fn parse_slot(s: &str) -> std::result::Result<u16, String> {
    let bad = || format!("`{s}` is not a time of day like 09:30");
    let (h, m) = s.trim().split_once(':').ok_or_else(bad)?;
    let h: u16 = h.parse().map_err(|_| bad())?;
    let m: u16 = m.parse().map_err(|_| bad())?;
    if h > 23 || m > 59 || s.trim().len() > 5 {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

fn clean_name(name: &str, what: &str) -> Result<String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        return Err(Error::Invalid(format!("the {what} can't be empty")));
    }
    if n.chars().count() > MAX_NAME_CHARS {
        return Err(Error::Invalid(format!(
            "the {what} can be at most {MAX_NAME_CHARS} characters"
        )));
    }
    Ok(n)
}

/// The moment a slot is on `date` in `tz`. A wall time the clocks skip is
/// read with the offset from before the change (02:30 becomes 03:30); a
/// wall time that happens twice is the first.
pub fn slot_instant<Tz: TimeZone>(tz: &Tz, date: NaiveDate, minutes: u16) -> Option<DateTime<Utc>> {
    let naive = date.and_hms_opt(u32::from(minutes / 60), u32::from(minutes % 60), 0)?;
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(t) => Some(t.with_timezone(&Utc)),
        LocalResult::Ambiguous(a, b) => Some(a.with_timezone(&Utc).min(b.with_timezone(&Utc))),
        LocalResult::None => {
            // In the gap: the offset in effect a few hours before it.
            let before = tz
                .from_local_datetime(&(naive - Duration::hours(3)))
                .earliest()?;
            let offset = before.fixed_offset().offset().local_minus_utc();
            Some((naive - Duration::seconds(i64::from(offset))).and_utc())
        }
    }
}

/// The first slot strictly after `now` that is not in `taken` (minutes since
/// the epoch), looking at most a year ahead. `slots` are minutes after local
/// midnight in `tz`.
pub fn first_free_slot<Tz: TimeZone>(
    tz: &Tz,
    now: DateTime<Utc>,
    slots: &[u16],
    taken: &HashSet<i64>,
) -> Option<DateTime<Utc>> {
    if slots.is_empty() {
        return None;
    }
    let today = now.with_timezone(tz).date_naive();
    for day in 0..=SEARCH_DAYS {
        let date = today + Duration::days(day);
        let mut moments: Vec<DateTime<Utc>> = slots
            .iter()
            .filter_map(|m| slot_instant(tz, date, *m))
            .collect();
        moments.sort();
        moments.dedup();
        if let Some(t) = moments
            .into_iter()
            .find(|t| *t > now && !taken.contains(&t.timestamp().div_euclid(60)))
        {
            return Some(t);
        }
    }
    None
}

impl Posta {
    // ---------------------------------------------------------- name, picture

    /// Shows the channel under `name` in Posta (Postiz "Rename channel").
    /// `None` or blank goes back to the platform's name ("Reset name"). The
    /// platform is not told. Survives reconnecting and token refreshes.
    pub async fn set_channel_name(&self, id: &str, name: Option<&str>) -> Result<Channel> {
        self.get_channel(id).await?;
        let name = match name.map(str::trim) {
            None | Some("") => None,
            Some(n) => Some(clean_name(n, "channel name")?),
        };
        self.db(|c| {
            c.execute(
                "UPDATE channels SET custom_name = ?2 WHERE id = ?1",
                params![id, name],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_channel(id).await
    }

    /// Shows the picture in `path` for the channel in Posta (scaled and
    /// cropped to a square, stored in the database). `None` goes back to
    /// the platform's picture. The platform is not told.
    /// The platform's picture link as a picture kept in Posta: Facebook,
    /// Instagram, Threads and TikTok sign their links and they stop working
    /// after a while. None when it can't be read now (the link is kept).
    pub(crate) async fn keep_picture(&self, url: &str) -> Option<String> {
        if url.starts_with("data:") {
            return Some(url.to_string());
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return None;
        }
        let resp = self
            .inner
            .http
            .send_once(|c| c.get(url).timeout(std::time::Duration::from_secs(10)))
            .await
            .ok()?;
        if resp.status != 200 || resp.body.len() as u64 > MAX_PICTURE_BYTES {
            return None;
        }
        picture_bytes_data_url(&resp.body).ok()
    }

    /// Keeps every channel picture that is still a platform link, while the
    /// link works. Run when the scheduler starts; one that fails stays as it
    /// is (the app shows initials once it expires; reconnecting refreshes it).
    pub async fn keep_channel_pictures(&self) {
        let links: Vec<(String, String)> = self
            .db(|c| {
                let mut st = c.prepare(
                    "SELECT id, avatar_url FROM channels \
                     WHERE avatar_url LIKE 'http%'",
                )?;
                let rows = st
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .unwrap_or_default();
        for (id, link) in links {
            if let Some(kept) = self.keep_picture(&link).await {
                // Only where the link is still the one read: a reconnect meanwhile wins.
                let _ = self.db(|c| {
                    c.execute(
                        "UPDATE channels SET avatar_url = ?2 WHERE id = ?1 AND avatar_url = ?3",
                        params![id, kept, link],
                    )?;
                    Ok(())
                });
            }
        }
    }

    pub async fn set_channel_picture(&self, id: &str, path: Option<&Path>) -> Result<Channel> {
        self.get_channel(id).await?;
        let picture = path.map(picture_data_url).transpose()?;
        self.db(|c| {
            c.execute(
                "UPDATE channels SET custom_picture = ?2 WHERE id = ?1",
                params![id, picture],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_channel(id).await
    }

    // ---------------------------------------------------------- time slots

    /// Sets the channel's preferred posting times, in minutes after
    /// midnight in the user's time zone (Postiz "Edit Time Slots"). Order
    /// and repeats don't matter. `None` goes back to the defaults; an empty
    /// list leaves the channel without slots.
    pub async fn set_time_slots(&self, id: &str, slots: Option<Vec<u16>>) -> Result<Channel> {
        self.get_channel(id).await?;
        let stored = match slots {
            None => None,
            Some(mut v) => {
                if let Some(bad) = v.iter().find(|m| **m >= 1440) {
                    return Err(Error::Invalid(format!(
                        "a time slot is minutes after midnight, below 1440 (got {bad})"
                    )));
                }
                v.sort_unstable();
                v.dedup();
                if v.len() > MAX_TIME_SLOTS {
                    return Err(Error::Invalid(format!(
                        "a channel can have at most {MAX_TIME_SLOTS} time slots"
                    )));
                }
                Some(serde_json::to_string(&v)?)
            }
        };
        self.db(|c| {
            c.execute(
                "UPDATE channels SET time_slots = ?2 WHERE id = ?1",
                params![id, stored],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_channel(id).await
    }

    /// The next time slot of the channels, in Posta's time zone (the
    /// time zone setting, else this computer's), that no post of these
    /// channels is at already (Postiz "Add to next free slot",
    /// `findFreeDateTime`). Never in the past. With no channel ids, every
    /// channel that is turned on.
    pub async fn next_free_slot(&self, channel_ids: &[String]) -> Result<DateTime<Utc>> {
        let zone = self.zone();
        self.next_free_slot_in(channel_ids, &zone).await
    }

    /// `next_free_slot` in the time zone `tz` (tests, or a zone the user
    /// picked).
    pub async fn next_free_slot_in<Tz: TimeZone>(
        &self,
        channel_ids: &[String],
        tz: &Tz,
    ) -> Result<DateTime<Utc>> {
        let channels: Vec<Channel> = if channel_ids.is_empty() {
            self.channels()
                .await?
                .into_iter()
                .filter(|c| !c.disabled)
                .collect()
        } else {
            let mut out = Vec::new();
            for id in channel_ids {
                out.push(self.get_channel(id).await?);
            }
            out
        };
        let mut slots: Vec<u16> = channels
            .iter()
            .flat_map(|c| c.time_slots.iter().copied())
            .collect();
        if slots.is_empty() {
            slots = DEFAULT_TIME_SLOTS.to_vec();
        }
        slots.sort_unstable();
        slots.dedup();
        let now = self.now();
        let ids: Vec<String> = channels.into_iter().map(|c| c.id).collect();
        let taken = self.taken_minutes(&ids, now)?;
        first_free_slot(tz, now, &slots, &taken)
            .ok_or_else(|| Error::Invalid("every time slot of the next year is taken".into()))
    }

    /// Minutes (since the epoch) at which a first post of one of `ids` is
    /// planned, from `from` on.
    fn taken_minutes(&self, ids: &[String], from: DateTime<Utc>) -> Result<HashSet<i64>> {
        let start = ts(from - Duration::minutes(1));
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT publish_at FROM posts WHERE channel_id = ?1 AND parent_id IS NULL \
                 AND publish_at IS NOT NULL AND publish_at >= ?2",
            )?;
            let mut out = HashSet::new();
            for id in ids {
                let rows = st.query_map(params![id, start], |r| r.get::<_, String>(0))?;
                for s in rows {
                    if let Ok(t) = DateTime::parse_from_rfc3339(&s?) {
                        out.insert(t.timestamp().div_euclid(60));
                    }
                }
            }
            Ok(out)
        })
    }

    // ---------------------------------------------------------- customers

    /// Every customer group, by name.
    pub async fn customers(&self) -> Result<Vec<Customer>> {
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT cu.id, cu.name, cu.created_at, \
                 (SELECT COUNT(*) FROM channels ch WHERE ch.customer_id = cu.id) \
                 FROM customers cu ORDER BY cu.name COLLATE NOCASE",
            )?;
            let rows = st.query_map([], customer_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub async fn get_customer(&self, id: &str) -> Result<Customer> {
        self.db(|c| {
            c.query_row(
                "SELECT cu.id, cu.name, cu.created_at, \
                 (SELECT COUNT(*) FROM channels ch WHERE ch.customer_id = cu.id) \
                 FROM customers cu WHERE cu.id = ?1",
                params![id],
                customer_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("group {id}")))
        })
    }

    /// Creates a customer group, or returns the one with this name (case
    /// ignored), as Postiz does when a channel is moved to a typed name.
    pub async fn create_customer(&self, name: &str) -> Result<Customer> {
        let name = clean_name(name, "group name")?;
        let existing: Option<String> = self.db(|c| {
            Ok(c.query_row(
                "SELECT id FROM customers WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        let id = match existing {
            Some(id) => id,
            None => {
                let id = Uuid::new_v4().to_string();
                let now = ts(self.now());
                self.db(|c| {
                    c.execute(
                        "INSERT INTO customers (id, name, created_at) VALUES (?1, ?2, ?3)",
                        params![id, name, now],
                    )?;
                    Ok(())
                })?;
                self.changed();
                id
            }
        };
        self.get_customer(&id).await
    }

    /// Renames a customer group. Refused when another group has the name.
    pub async fn rename_customer(&self, id: &str, name: &str) -> Result<Customer> {
        self.get_customer(id).await?;
        let name = clean_name(name, "group name")?;
        let clash: Option<String> = self.db(|c| {
            Ok(c.query_row(
                "SELECT id FROM customers WHERE name = ?1 AND id <> ?2",
                params![name, id],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        if clash.is_some() {
            return Err(Error::Invalid(format!(
                "there is already a group named {name}"
            )));
        }
        self.db(|c| {
            c.execute(
                "UPDATE customers SET name = ?2 WHERE id = ?1",
                params![id, name],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_customer(id).await
    }

    /// Deletes a customer group. Its channels stay, without a group.
    pub async fn delete_customer(&self, id: &str) -> Result<()> {
        self.get_customer(id).await?;
        self.db(|c| {
            let tx = crate::db::write_tx(c)?;
            tx.execute(
                "UPDATE channels SET customer_id = NULL WHERE customer_id = ?1",
                params![id],
            )?;
            tx.execute("DELETE FROM customers WHERE id = ?1", params![id])?;
            tx.commit()?;
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    /// Puts the channel in a customer group, or in none with `None`.
    pub async fn set_channel_customer(
        &self,
        channel_id: &str,
        customer_id: Option<&str>,
    ) -> Result<Channel> {
        self.get_channel(channel_id).await?;
        if let Some(cid) = customer_id {
            self.get_customer(cid).await?;
        }
        self.db(|c| {
            c.execute(
                "UPDATE channels SET customer_id = ?2 WHERE id = ?1",
                params![channel_id, customer_id],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_channel(channel_id).await
    }
}

fn customer_row(r: &rusqlite::Row) -> rusqlite::Result<Customer> {
    let created: String = r.get(2)?;
    Ok(Customer {
        id: r.get(0)?,
        name: r.get(1)?,
        created_at: DateTime::parse_from_rfc3339(&created)
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_default(),
        channel_count: r.get::<_, i64>(3)?.max(0) as u32,
    })
}

/// A picture file as a square PNG `data:` URL.
fn picture_data_url(path: &Path) -> Result<String> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_PICTURE_BYTES {
        return Err(Error::Invalid(format!(
            "the picture is too large ({} MB); pick one under 20 MB",
            size / (1024 * 1024)
        )));
    }
    let bytes = std::fs::read(path)?;
    picture_bytes_data_url(&bytes).map_err(|_| {
        Error::Invalid(format!(
            "the file {} isn't a picture Posta can read (JPEG, PNG, GIF or WebP)",
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ))
    })
}

/// Picture bytes (JPEG, PNG, GIF or WebP) as a square PNG `data:` URL.
fn picture_bytes_data_url(bytes: &[u8]) -> Result<String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| Error::Invalid(format!("not a picture: {e}")))?;
    let square = img.resize_to_fill(
        PICTURE_SIZE,
        PICTURE_SIZE,
        image::imageops::FilterType::Lanczos3,
    );
    let mut out = std::io::Cursor::new(Vec::new());
    square
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| Error::Invalid(format!("could not convert the picture: {e}")))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn slots_parse_and_format() {
        assert_eq!(parse_slot("09:30"), Ok(570));
        assert_eq!(parse_slot("9:05"), Ok(545));
        assert_eq!(parse_slot("00:00"), Ok(0));
        assert_eq!(parse_slot("23:59"), Ok(1439));
        for bad in ["24:00", "12:60", "noon", "12", "-1:00", "012:000"] {
            assert!(parse_slot(bad).is_err(), "{bad}");
        }
        assert_eq!(format_slot(570), "09:30");
        assert_eq!(parse_time_slots(None), DEFAULT_TIME_SLOTS.to_vec());
        assert_eq!(
            parse_time_slots(Some("[700, 120, 120, 5000]")),
            vec![120, 700]
        );
        assert_eq!(parse_time_slots(Some("[]")), Vec::<u16>::new());
    }

    async fn picture_test_posta(dir: &std::path::Path) -> Posta {
        use std::sync::Arc;
        let mut registry = crate::ProviderRegistry::new();
        registry.register(Arc::new(crate::providers::mock::MockProvider::new()));
        Posta::open_with(
            dir,
            crate::PostaOptions {
                clock: Arc::new(crate::MockClock::new(Utc::now())),
                secrets: Box::new(crate::MemorySecretStore::default()),
                registry,
                config: crate::SchedulerConfig::default(),
            },
        )
        .unwrap()
    }

    fn png_bytes() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(400, 400, image::Rgb([20, 120, 200]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[tokio::test]
    async fn platform_picture_is_kept_so_it_cannot_expire() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        Mock::given(path("/pic.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(png_bytes()))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let posta = picture_test_posta(dir.path()).await;
        let mut f = crate::Fields::new();
        f.insert("name".into(), serde_json::json!("Alice"));
        f.insert(
            "avatar".into(),
            serde_json::json!(format!("{}/pic.png", server.uri())),
        );
        let ch = posta.add_channel("mock", f).await.unwrap();
        let url = ch.avatar_url.unwrap();
        assert!(
            url.starts_with("data:image/png;base64,"),
            "kept as a picture, not a link: {url}"
        );
        assert!(!ch.custom_picture, "still the platform's picture");
    }

    #[tokio::test]
    async fn platform_picture_link_stays_when_it_cannot_be_fetched() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        Mock::given(path("/gone.png"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let posta = picture_test_posta(dir.path()).await;
        let link = format!("{}/gone.png", server.uri());
        let mut f = crate::Fields::new();
        f.insert("name".into(), serde_json::json!("Bob"));
        f.insert("avatar".into(), serde_json::json!(link.clone()));
        let ch = posta.add_channel("mock", f).await.unwrap();
        assert_eq!(ch.avatar_url.as_deref(), Some(link.as_str()));
    }

    #[tokio::test]
    async fn saved_links_are_turned_into_kept_pictures() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let posta = picture_test_posta(dir.path()).await;
        // Connected while the platform's link could not be read; it works now.
        let mut f = crate::Fields::new();
        f.insert("name".into(), serde_json::json!("Cleo"));
        f.insert(
            "avatar".into(),
            serde_json::json!(format!("{}/later.png", server.uri())),
        );
        let ch = posta.add_channel("mock", f).await.unwrap();
        assert!(ch.avatar_url.as_deref().unwrap().starts_with("http"));
        Mock::given(path("/later.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(png_bytes()))
            .mount(&server)
            .await;
        posta.keep_channel_pictures().await;
        let got = posta.get_channel(&ch.id).await.unwrap();
        assert!(
            got.avatar_url
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
    }

    #[tokio::test]
    async fn local_picture_is_square_and_survives_reconnect() {
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let mut registry = crate::ProviderRegistry::new();
        registry.register(Arc::new(crate::providers::mock::MockProvider::new()));
        let posta = Posta::open_with(
            dir.path(),
            crate::PostaOptions {
                clock: Arc::new(crate::MockClock::new(Utc::now())),
                secrets: Box::new(crate::MemorySecretStore::default()),
                registry,
                config: crate::SchedulerConfig::default(),
            },
        )
        .unwrap();
        let mut f = crate::Fields::new();
        f.insert("name".into(), serde_json::json!("Alice"));
        let ch = posta.add_channel("mock", f.clone()).await.unwrap();

        let wide = dir.path().join("wide.png");
        image::RgbImage::from_pixel(300, 100, image::Rgb([200, 30, 30]))
            .save(&wide)
            .unwrap();
        let got = posta
            .set_channel_picture(&ch.id, Some(&wide))
            .await
            .unwrap();
        assert!(got.custom_picture);
        let url = got.avatar_url.clone().unwrap();
        let b64 = url.strip_prefix("data:image/png;base64,").unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (PICTURE_SIZE, PICTURE_SIZE));

        // Reconnecting keeps it.
        let again = posta.add_channel("mock", f).await.unwrap();
        assert_eq!(again.avatar_url.as_deref(), Some(url.as_str()));

        // Not a picture: refused, the old one stays.
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, "hello").unwrap();
        let err = posta
            .set_channel_picture(&ch.id, Some(&text))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid");
        assert!(err.to_string().contains("notes.txt"), "{err}");
        assert!(posta.get_channel(&ch.id).await.unwrap().custom_picture);

        let reset = posta.set_channel_picture(&ch.id, None).await.unwrap();
        assert!(!reset.custom_picture);
        assert_eq!(reset.avatar_url, reset.platform_avatar_url);
    }

    /// The migration applied to a database made with the schema before it,
    /// with channels and posts in it.
    #[test]
    #[allow(clippy::disallowed_methods)] // an old database, made by hand
    fn migration_upgrades_an_existing_database() {
        let at = crate::db::MIGRATIONS
            .iter()
            .position(|m| m.sql == crate::db::CHANNEL_ORGANIZATION)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("posta.db");
        {
            let c = Connection::open(&path).unwrap();
            for (i, m) in crate::db::MIGRATIONS[..at].iter().enumerate() {
                c.execute_batch(m.sql).unwrap();
                c.pragma_update(None, "user_version", (i + 1) as i64)
                    .unwrap();
            }
            c.execute_batch(
                "INSERT INTO channels (id, provider, external_id, name, username, avatar_url, created_at) \
                   VALUES ('c1', 'mock', 'e1', 'Old Name', 'old', 'https://x/a.png', '2026-01-01T00:00:00.000Z'); \
                 INSERT INTO posts (id, group_id, channel_id, content, status, publish_at, created_at, updated_at) \
                   VALUES ('p1', 'g', 'c1', 'hi', 'scheduled', '2026-01-02T00:00:00.000Z', \
                           '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z');",
            )
            .unwrap();
        }
        let c = crate::db::open(&path).unwrap();
        assert_eq!(
            crate::db::schema_version(&c).unwrap(),
            crate::db::MIGRATIONS.len() as i64
        );
        let ch = c
            .query_row(
                &format!("SELECT {} FROM channels", crate::db::CHANNEL_COLS),
                [],
                crate::db::channel_row,
            )
            .unwrap();
        assert_eq!(ch.name, "Old Name");
        assert_eq!(ch.platform_name, "Old Name");
        assert_eq!(ch.custom_name, None);
        assert_eq!(ch.avatar_url.as_deref(), Some("https://x/a.png"));
        assert!(!ch.custom_picture);
        assert_eq!(ch.customer_id, None);
        assert_eq!(ch.time_slots, DEFAULT_TIME_SLOTS.to_vec());
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM posts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM customers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
