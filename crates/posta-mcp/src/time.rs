//! Times the assistant sends and receives.
//!
//! Rule (stated in every tool description that takes a time): a time is
//! ISO 8601 / RFC 3339 with an explicit offset, such as
//! `2026-12-24T09:00:00+07:00` or `2026-12-24T02:00:00Z`. A time without an
//! offset is ambiguous and rejected, with a suggestion in this computer's
//! timezone (the one the user is most likely in: the server runs on the
//! user's own computer). Times returned are UTC (`...Z`) plus the same
//! moment in this computer's timezone.

use chrono::offset::LocalResult;
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use posta_core::zone::Zone;
use serde_json::{Value, json};

/// This computer's timezone name (IANA, for example `Europe/Paris`). `TZ`
/// wins when set, as it does for the offset itself.
pub fn tz_name() -> String {
    Zone::computer().name()
}

pub fn utc(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn local(t: DateTime<Utc>) -> String {
    // The core's zone, not chrono's `Local`: on Windows `Local` ignores `TZ`,
    // so the name and the offset could disagree.
    t.with_timezone(&Zone::computer())
        .to_rfc3339_opts(SecondsFormat::Secs, false)
}

/// The current time, for the assistant to compute "tomorrow at 9".
pub fn now_view() -> Value {
    let now = Utc::now();
    json!({
        "utc": utc(now),
        "local": local(now),
        "timezone": tz_name(),
    })
}

fn example_local() -> String {
    let tomorrow = Utc::now()
        .with_timezone(&Zone::computer())
        .date_naive()
        .succ_opt()
        .unwrap_or_default();
    suggest_local(tomorrow.and_hms_opt(9, 0, 0).unwrap_or_default())
        .unwrap_or_else(|| "2026-12-24T09:00:00+01:00".into())
}

fn suggest_local(n: NaiveDateTime) -> Option<String> {
    match Zone::computer().from_local_datetime(&n) {
        LocalResult::Single(t) => Some(t.to_rfc3339_opts(SecondsFormat::Secs, false)),
        LocalResult::Ambiguous(t, _) => Some(t.to_rfc3339_opts(SecondsFormat::Secs, false)),
        LocalResult::None => None,
    }
}

/// Parses a time with an explicit offset. The error is a sentence that says
/// how to fix the value.
pub fn parse(field: &str, s: &str) -> Result<DateTime<Utc>, String> {
    let t = s.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(t) {
        return Ok(dt.with_timezone(&Utc));
    }
    // Common ISO 8601 forms RFC 3339 does not allow (no seconds, `+0700`).
    for f in [
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%dT%H:%M%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M%:z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(t, f) {
            return Ok(dt.with_timezone(&Utc));
        }
    }
    if let Some(naive) = t.strip_suffix(['Z', 'z'])
        && let Ok(n) = NaiveDateTime::parse_from_str(naive, "%Y-%m-%dT%H:%M")
    {
        return Ok(Utc.from_utc_datetime(&n));
    }
    let naive = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ]
    .iter()
    .find_map(|f| NaiveDateTime::parse_from_str(t, f).ok());
    if let Some(n) = naive {
        return Err(no_offset(field, s, n));
    }
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        let nine = d.and_hms_opt(9, 0, 0).unwrap_or_default();
        return Err(format!(
            "{field} {s:?} is a date without a time of day. Give a full time with an offset, for example {} for 09:00 in this computer's timezone ({}).",
            suggest_local(nine).unwrap_or_else(example_local),
            tz_name()
        ));
    }
    Err(format!(
        "{field} {s:?} is not a time Posta understands. Use ISO 8601 with an offset, for example {} (this computer's timezone, {}) or {} (UTC).",
        example_local(),
        tz_name(),
        utc(Utc::now())
    ))
}

fn no_offset(field: &str, s: &str, n: NaiveDateTime) -> String {
    let tz = tz_name();
    let as_utc = utc(Utc.from_utc_datetime(&n));
    match Zone::computer().from_local_datetime(&n) {
        LocalResult::Single(t) => format!(
            "{field} {s:?} has no timezone offset, so it is ambiguous. If the user means this computer's local time ({tz}), send {}; if they mean UTC, send {as_utc}.",
            t.to_rfc3339_opts(SecondsFormat::Secs, false)
        ),
        LocalResult::Ambiguous(a, b) => format!(
            "{field} {s:?} has no timezone offset, and in {tz} that time happens twice (the clocks change). Send {} for the first or {} for the second.",
            a.to_rfc3339_opts(SecondsFormat::Secs, false),
            b.to_rfc3339_opts(SecondsFormat::Secs, false)
        ),
        LocalResult::None => format!(
            "{field} {s:?} has no timezone offset, and that time does not exist in {tz} (the clocks skip it). Pick another time and include the offset, or send UTC such as {as_utc}."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_offsets_and_utc() {
        let a = parse("t", "2030-01-02T09:00:00+07:00").unwrap();
        assert_eq!(utc(a), "2030-01-02T02:00:00Z");
        assert_eq!(
            utc(parse("t", "2030-01-02T02:00Z").unwrap()),
            "2030-01-02T02:00:00Z"
        );
        assert_eq!(
            utc(parse("t", "2030-01-02T09:00+0700").unwrap()),
            "2030-01-02T02:00:00Z"
        );
        assert_eq!(
            utc(parse("t", "2030-01-02T09:00:00.5+07:00").unwrap()),
            "2030-01-02T02:00:00Z"
        );
    }

    #[test]
    fn rejects_naive_and_dates_with_a_suggestion() {
        let e = parse("publishAt", "2030-01-02T09:00").unwrap_err();
        assert!(e.contains("no timezone offset"), "{e}");
        assert!(e.contains("2030-01-02T09:00:00Z"), "{e}");
        let e = parse("publishAt", "2030-01-02").unwrap_err();
        assert!(e.contains("without a time of day"), "{e}");
        let e = parse("publishAt", "tomorrow 9am").unwrap_err();
        assert!(e.contains("ISO 8601"), "{e}");
    }
}
