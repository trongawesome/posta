//! Character counting, as Postiz's `libraries/helpers/src/utils/count.length.ts`.
//!
//! X counts with twitter-text's weighted length (most non-Latin characters and
//! every emoji count 2, every link counts 23); Threads counts code points; every
//! other platform counts UTF-16 code units (JavaScript's `string.length`).

use std::collections::HashMap;
use std::sync::LazyLock;

use twitter_text::extractor::{Extract, Extractor};
use unicode_normalization::UnicodeNormalization;

/// One weight range of twitter-text's config, in UTF-16 code units.
struct WeightRange {
    start: u16,
    end: u16,
    weight: i64,
}

/// twitter-text's v3 config, the one Postiz uses (default `parseTweet`, and
/// `textSlicer` with only the limit changed).
const SCALE: i64 = 100;
const DEFAULT_WEIGHT: i64 = 200;
const TRANSFORMED_URL_LENGTH: i64 = 23;
const RANGES: [WeightRange; 4] = [
    WeightRange {
        start: 0,
        end: 4351,
        weight: 100,
    },
    WeightRange {
        start: 8192,
        end: 8205,
        weight: 100,
    },
    WeightRange {
        start: 8208,
        end: 8223,
        weight: 100,
    },
    WeightRange {
        start: 8242,
        end: 8247,
        weight: 100,
    },
];

/// twemoji-parser 11.0.2's emoji pattern, rewritten to run on UTF-16 code
/// units mapped to chars by [`unit_char`] (see tests/fixtures/gen-twemoji.cjs).
static EMOJI: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    match fancy_regex::RegexBuilder::new(include_str!("twemoji_utf16.regex").trim_end())
        .delegate_size_limit(1 << 26)
        .build()
    {
        Ok(r) => r,
        // INFALLIBLE: a generated constant, compiled by every test run
        Err(e) => panic!("posta-text: bad emoji pattern: {e}"),
    }
});

/// A UTF-16 code unit as one char: a surrogate goes to U+F0000 + (u - 0xD800).
fn unit_char(u: u16) -> char {
    let cp = if (0xD800..=0xDFFF).contains(&u) {
        0xF0000 + u32::from(u - 0xD800)
    } else {
        u32::from(u)
    };
    char::from_u32(cp).unwrap_or('\u{FFFD}')
}

/// What twitter-text 3.1.0's `parseTweet` returns, the fields Postiz reads.
struct ParsedTweet {
    weighted_length: i64,
    valid: bool,
    valid_range_end: i64,
}

/// A port of twitter-text 3.1.0's `parseTweet` (dist/parseTweet.js) with the
/// v3 config and the given limit. Lengths and indices are UTF-16. URLs are
/// found by the `twitter-text` crate; emoji by twemoji-parser 11's pattern.
fn parse_tweet(text: &str, max_weighted_length: i64) -> ParsedTweet {
    let normalized: String = text.nfc().collect();
    let units: Vec<u16> = normalized.encode_utf16().collect();

    // url start -> url length, both in UTF-16 units
    let mut urls: HashMap<usize, usize> = HashMap::new();
    let extractor = Extractor::new();
    for entity in extractor.extract_urls_with_indices(&normalized) {
        let start = usize::try_from(entity.get_start()).unwrap_or(0);
        urls.insert(start, entity.get_value().encode_utf16().count());
    }
    let mapped: String = units.iter().map(|&u| unit_char(u)).collect();
    let mut emoji: HashMap<usize, usize> = HashMap::new();
    let byte_to_unit: HashMap<usize, usize> = mapped
        .char_indices()
        .enumerate()
        .map(|(unit, (byte, _))| (byte, unit))
        .collect();
    for m in EMOJI.find_iter(&mapped).flatten() {
        let start = byte_to_unit[&m.start()];
        emoji.insert(start, m.as_str().chars().count());
    }

    let mut weighted: i64 = 0;
    let mut valid_display_index: i64 = 0;
    let mut valid = true;
    let mut i = 0usize;
    while i < units.len() {
        if let Some(&len) = urls.get(&i) {
            weighted += TRANSFORMED_URL_LENGTH * SCALE;
            i += len - 1;
        } else if let Some(&len) = emoji.get(&i) {
            weighted += DEFAULT_WEIGHT;
            i += len - 1;
        } else {
            let high = (0xD800..=0xDBFF).contains(&units[i]);
            if i + 1 < units.len() && high && (0xDC00..=0xDFFF).contains(&units[i + 1]) {
                i += 1;
            }
            // the weight of the unit at i: the low surrogate of a pair
            let unit = units.get(i).copied().unwrap_or(0);
            weighted += RANGES
                .iter()
                .find(|r| unit >= r.start && unit <= r.end)
                .map_or(DEFAULT_WEIGHT, |r| r.weight);
        }
        if valid {
            valid = !matches!(units.get(i), Some(0xFFFE | 0xFEFF | 0xFFFF));
        }
        if valid && weighted <= max_weighted_length * SCALE {
            valid_display_index = i as i64;
        }
        i += 1;
    }

    // JavaScript divides; every weight is a multiple of the scale here
    let weighted_length = weighted / SCALE;
    let offset = text.encode_utf16().count() as i64 - units.len() as i64;
    ParsedTweet {
        weighted_length,
        valid: valid && weighted_length > 0 && weighted_length <= max_weighted_length,
        valid_range_end: valid_display_index + offset,
    }
}

/// X's weighted length of `text` (`weightedLength`, count.length.ts:37):
/// twitter-text `parseTweet(text).weightedLength` with the default (v3) config.
pub fn weighted_length(text: &str) -> i64 {
    parse_tweet(text, 280).weighted_length
}

/// The length Postiz shows and validates for a platform (`countLength`,
/// count.length.ts:41): `"x"` is [`weighted_length`], `"threads"` counts
/// Unicode code points, anything else counts UTF-16 code units.
pub fn count_length(integration_type: &str, text: &str) -> i64 {
    match integration_type {
        "x" => weighted_length(text),
        "threads" => text.chars().count() as i64,
        _ => text.encode_utf16().count() as i64,
    }
}

/// Where a preview cuts a post (`textSlicer`, count.length.ts:4). The range is
/// in UTF-16 code units. For `"x"`, a post over `end` weighted characters is cut
/// at twitter-text's `validRangeEnd`, which is the index of the last character
/// that fits (inclusive), so the cut drops that character: kept as in the
/// original. Other platforms get `0..end`.
pub fn text_slicer(integration_type: &str, end: i64, text: &str) -> (i64, i64) {
    if integration_type != "x" {
        return (0, end);
    }
    let parsed = parse_tweet(text, end);
    if parsed.valid {
        (0, end)
    } else {
        (0, parsed.valid_range_end)
    }
}
