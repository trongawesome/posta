//! The time zone Posta works in (Additions 0.12, see `docs/CONTRACT.md`).
//!
//! By default it is this computer's zone. The person can pick another IANA
//! zone (for example to plan posts for an audience elsewhere); it is then
//! used wherever a wall-clock time matters: channel time slots, the next
//! free slot and repeat rules. Times stored and exchanged stay UTC
//! instants; only the step from "09:00 every day" to an instant changes.
//!
//! [`Zone`] implements chrono's [`TimeZone`], so the zone-generic functions
//! (`series::next_slot`, `channel_org::first_free_slot`) take it as they
//! take `Local` or a named zone in tests.

use std::fmt;

use chrono::{FixedOffset, Local, MappedLocalTime, NaiveDate, NaiveDateTime, Offset, TimeZone};
use serde::{Deserialize, Serialize};

use crate::db;
use crate::{Error, Posta, Result};

/// Setting key: the chosen IANA zone name; absent means this computer's.
pub const TIME_ZONE_KEY: &str = "time_zone";

/// The name shown when the computer's zone has no IANA name.
const LOCAL_NAME: &str = "local time";

/// A time zone: a named IANA zone, or the computer's own when its name is
/// not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Named(chrono_tz::Tz),
    Local,
}

impl Zone {
    /// This computer's zone: `TZ` when it names a zone (as chrono's `Local`
    /// reads it), else the system setting.
    pub fn computer() -> Zone {
        computer_name()
            .and_then(|n| parse_zone(&n))
            .map(Zone::Named)
            .unwrap_or(Zone::Local)
    }

    /// The IANA name, or "local time".
    pub fn name(&self) -> String {
        match self {
            Zone::Named(tz) => tz.name().to_string(),
            Zone::Local => LOCAL_NAME.into(),
        }
    }
}

impl fmt::Display for Zone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// The computer's zone name, if it has one.
fn computer_name() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':').trim();
        if !tz.is_empty() {
            return Some(tz.to_string());
        }
    }
    iana_time_zone::get_timezone().ok()
}

/// A zone by IANA name, ignoring case (`europe/london` works).
pub fn parse_zone(name: &str) -> Option<chrono_tz::Tz> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    name.parse::<chrono_tz::Tz>().ok().or_else(|| {
        chrono_tz::TZ_VARIANTS
            .iter()
            .find(|z| z.name().eq_ignore_ascii_case(name))
            .copied()
    })
}

/// Every zone name Posta accepts, sorted. Includes old aliases
/// (`US/Pacific`) so a saved name never stops working.
pub fn zone_names() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = chrono_tz::TZ_VARIANTS.iter().map(|z| z.name()).collect();
    v.sort_unstable();
    v
}

/// The offset of a [`Zone`]: the fixed offset at that moment, and the zone
/// it came from (chrono needs to get the zone back from an offset).
#[derive(Debug, Clone, Copy)]
pub struct ZoneOffset {
    zone: Zone,
    fixed: FixedOffset,
}

impl Offset for ZoneOffset {
    fn fix(&self) -> FixedOffset {
        self.fixed
    }
}

impl fmt::Display for ZoneOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.fixed, f)
    }
}

impl TimeZone for Zone {
    type Offset = ZoneOffset;

    fn from_offset(offset: &ZoneOffset) -> Self {
        offset.zone
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<ZoneOffset> {
        let zone = *self;
        match self {
            Zone::Named(tz) => tz.offset_from_local_date(local).map(|o| ZoneOffset {
                zone,
                fixed: o.fix(),
            }),
            Zone::Local => Local
                .offset_from_local_date(local)
                .map(|o| ZoneOffset { zone, fixed: o }),
        }
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<ZoneOffset> {
        let zone = *self;
        match self {
            Zone::Named(tz) => tz.offset_from_local_datetime(local).map(|o| ZoneOffset {
                zone,
                fixed: o.fix(),
            }),
            Zone::Local => Local
                .offset_from_local_datetime(local)
                .map(|o| ZoneOffset { zone, fixed: o }),
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> ZoneOffset {
        let fixed = match self {
            Zone::Named(tz) => tz.offset_from_utc_date(utc).fix(),
            Zone::Local => Local.offset_from_utc_date(utc),
        };
        ZoneOffset { zone: *self, fixed }
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> ZoneOffset {
        let fixed = match self {
            Zone::Named(tz) => tz.offset_from_utc_datetime(utc).fix(),
            Zone::Local => Local.offset_from_utc_datetime(utc),
        };
        ZoneOffset { zone: *self, fixed }
    }
}

/// The time zone setting, as shown in Settings and by `posta settings
/// timezone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeZoneSetting {
    /// The zone picked by the person; `None` follows the computer.
    pub zone: Option<String>,
    /// The zone in use: `zone`, else the computer's.
    pub effective: String,
    /// This computer's zone.
    pub computer: String,
}

impl Posta {
    /// The zone wall-clock times are in: the chosen one, else this
    /// computer's. A saved name that no longer parses falls back to the
    /// computer's zone.
    pub fn zone(&self) -> Zone {
        match self.db(|c| db::get_setting(c, TIME_ZONE_KEY)) {
            Ok(Some(name)) => parse_zone(&name)
                .map(Zone::Named)
                .unwrap_or_else(Zone::computer),
            _ => Zone::computer(),
        }
    }

    /// The setting, with the zone in use and the computer's.
    pub fn time_zone(&self) -> Result<TimeZoneSetting> {
        let saved = self.db(|c| db::get_setting(c, TIME_ZONE_KEY))?;
        let zone = saved
            .as_deref()
            .and_then(parse_zone)
            .map(|z| z.name().to_string());
        let computer = Zone::computer().name();
        Ok(TimeZoneSetting {
            effective: zone.clone().unwrap_or_else(|| computer.clone()),
            zone,
            computer,
        })
    }

    /// Picks the zone (an IANA name such as `Europe/Paris`, case ignored);
    /// `None` or blank follows the computer again. Times already planned
    /// keep their moment; the slots, next free slot and repeats that come
    /// next follow the new zone. Unknown names are `invalid`.
    pub fn set_time_zone(&self, zone: Option<&str>) -> Result<TimeZoneSetting> {
        let zone = zone.map(str::trim).filter(|z| !z.is_empty());
        match zone {
            Some(name) => {
                let tz = parse_zone(name).ok_or_else(|| {
                    Error::Invalid(format!(
                        "Unknown time zone `{name}`. Use a name such as Europe/London or America/New_York."
                    ))
                })?;
                self.db(|c| db::set_setting(c, TIME_ZONE_KEY, tz.name()))?;
            }
            None => self.db(|c| db::delete_setting(c, TIME_ZONE_KEY))?,
        }
        self.changed();
        self.time_zone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};

    #[test]
    fn names_parse_ignoring_case() {
        assert_eq!(parse_zone("Europe/London"), Some(chrono_tz::Europe::London));
        assert_eq!(
            parse_zone(" europe/london "),
            Some(chrono_tz::Europe::London)
        );
        assert_eq!(parse_zone("Mars/Olympus"), None);
        assert_eq!(parse_zone(""), None);
        assert!(zone_names().contains(&"America/New_York"));
    }

    #[test]
    fn a_named_zone_converts_like_chrono_tz() {
        let z = Zone::Named(chrono_tz::Europe::London);
        let t: DateTime<Utc> = "2026-07-01T08:00:00Z".parse().unwrap();
        assert_eq!(t.with_timezone(&z).format("%H:%M").to_string(), "09:00");
        let w: DateTime<Utc> = "2026-01-15T08:00:00Z".parse().unwrap();
        assert_eq!(w.with_timezone(&z).format("%H:%M").to_string(), "08:00");
        // Round trip through the offset keeps the zone.
        assert_eq!(t.with_timezone(&z).timezone(), z);
    }
}
