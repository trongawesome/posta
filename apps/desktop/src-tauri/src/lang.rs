//! The interface language on the Rust side: the tray menu, system
//! notifications and the start-up dialog are written here, not by the page.
//!
//! - The catalogues are the app's own (`src/i18n/locales/*.json`), embedded at
//!   build time, so there is one source of strings.
//! - The choice is the page's (`posta.language` in localStorage); the page
//!   also saves it in `interface-language` in the data folder
//!   ([`set_language`]), so it can be read before the window exists. "system"
//!   (or no file) follows the computer's languages.
//! - Sentences from the core are translated through their code
//!   ([`posta_core::messages::recognise`]) and `coreMsg.<code>`; text without
//!   a code stays as the core wrote it.

use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use posta_core::messages::{recognise, Coded};
use serde_json::{Map, Value};

/// The supported languages and their catalogues (the list in
/// `src/i18n/languages.ts`).
const CATALOGUES: &[(&str, &str)] = &[
    ("en", include_str!("../../src/i18n/locales/en.json")),
    ("ar", include_str!("../../src/i18n/locales/ar.json")),
    ("bn", include_str!("../../src/i18n/locales/bn.json")),
    ("de", include_str!("../../src/i18n/locales/de.json")),
    ("es", include_str!("../../src/i18n/locales/es.json")),
    ("fr", include_str!("../../src/i18n/locales/fr.json")),
    ("he", include_str!("../../src/i18n/locales/he.json")),
    ("it", include_str!("../../src/i18n/locales/it.json")),
    ("ja", include_str!("../../src/i18n/locales/ja.json")),
    ("ko", include_str!("../../src/i18n/locales/ko.json")),
    ("pt", include_str!("../../src/i18n/locales/pt.json")),
    ("ru", include_str!("../../src/i18n/locales/ru.json")),
    ("tr", include_str!("../../src/i18n/locales/tr.json")),
    ("vi", include_str!("../../src/i18n/locales/vi.json")),
    ("zh", include_str!("../../src/i18n/locales/zh.json")),
];

/// The file in the data folder that keeps the choice.
pub const SETTING_FILE: &str = "interface-language";

static CURRENT: RwLock<&'static str> = RwLock::new("en");

fn catalogue(code: &str) -> &'static Map<String, Value> {
    static PARSED: OnceLock<Vec<Map<String, Value>>> = OnceLock::new();
    let all = PARSED.get_or_init(|| {
        CATALOGUES
            .iter()
            .map(|(_, json)| serde_json::from_str(json).unwrap_or_default())
            .collect()
    });
    let i = CATALOGUES.iter().position(|(c, _)| *c == code).unwrap_or(0);
    &all[i]
}

/// Whether `code` is a supported language.
pub fn is_supported(code: &str) -> bool {
    CATALOGUES.iter().any(|(c, _)| *c == code)
}

/// The supported language closest to a list of locale names ("pt-PT",
/// "zh_Hant_TW", "iw"); English when none is. The same rule as the page's
/// `matchLanguage`.
pub fn match_language<S: AsRef<str>>(wanted: impl IntoIterator<Item = S>) -> &'static str {
    for w in wanted {
        let lower = w.as_ref().to_lowercase();
        let base = lower.split(['-', '_', '.', '@']).next().unwrap_or("");
        let base = if base == "iw" { "he" } else { base };
        if let Some((c, _)) = CATALOGUES.iter().find(|(c, _)| *c == base) {
            return c;
        }
    }
    "en"
}

/// The language a saved choice stands for: the choice itself, or the
/// computer's for "system".
pub fn resolve(choice: &str) -> &'static str {
    match CATALOGUES.iter().find(|(c, _)| *c == choice) {
        Some((c, _)) => c,
        None => match_language(sys_locale::get_locales()),
    }
}

fn setting_path(root: &Path) -> PathBuf {
    root.join(SETTING_FILE)
}

/// The saved choice in `root` (a language code or "system").
pub fn saved_choice(root: &Path) -> String {
    std::fs::read_to_string(setting_path(root))
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| s == "system" || is_supported(s))
        .unwrap_or_else(|| "system".into())
}

/// Saves a choice in `root` and makes its language the current one.
pub fn save_choice(root: &Path, choice: &str) -> std::io::Result<&'static str> {
    let choice = if is_supported(choice) {
        choice
    } else {
        "system"
    };
    std::fs::create_dir_all(root)?;
    std::fs::write(setting_path(root), choice)?;
    Ok(set_current(resolve(choice)))
}

/// Makes `code` the current language (English when it is not supported).
pub fn set_current(code: &str) -> &'static str {
    let code = CATALOGUES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(c, _)| *c)
        .unwrap_or("en");
    if let Ok(mut c) = CURRENT.write() {
        *c = code;
    }
    code
}

/// The current language.
pub fn current() -> &'static str {
    CURRENT.read().map(|c| *c).unwrap_or("en")
}

/// The CLDR plural category of a whole number in `code`, as the page's
/// `Intl.PluralRules` gives it.
pub fn plural_category(code: &str, n: i64) -> &'static str {
    let n = n.unsigned_abs();
    let (m10, m100) = (n % 10, n % 100);
    match code {
        "ja" | "ko" | "vi" | "zh" => "other",
        "ar" => match n {
            0 => "zero",
            1 => "one",
            2 => "two",
            _ if (3..=10).contains(&m100) => "few",
            _ if (11..=99).contains(&m100) => "many",
            _ => "other",
        },
        "he" => match n {
            1 => "one",
            2 => "two",
            _ => "other",
        },
        "ru" => {
            if m10 == 1 && m100 != 11 {
                "one"
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                "few"
            } else {
                "many"
            }
        }
        "bn" => {
            if n <= 1 {
                "one"
            } else {
                "other"
            }
        }
        "fr" | "pt" => match n {
            0 | 1 => "one",
            _ if n.is_multiple_of(1_000_000) => "many",
            _ => "other",
        },
        "es" | "it" => match n {
            1 => "one",
            _ if n.is_multiple_of(1_000_000) => "many",
            _ => "other",
        },
        _ => {
            if n == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

fn entry(code: &str, key: &str, count: Option<i64>) -> Option<String> {
    let lookup = |c: &str| -> Option<String> {
        match catalogue(c).get(key)? {
            Value::String(s) => Some(s.clone()),
            Value::Object(forms) => {
                let form = count.map(|n| plural_category(c, n)).unwrap_or("other");
                forms
                    .get(form)
                    .or_else(|| forms.get("other"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            }
            _ => None,
        }
    };
    lookup(code).or_else(|| lookup("en"))
}

/// A number as Posta writes it here: plain ASCII digits (the page groups
/// digits and uses the language's own digits; notifications keep it simple).
fn number(n: i64) -> String {
    n.to_string()
}

fn fill(text: &str, params: &Map<String, Value>, code: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close)
                if after[..close]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && params.contains_key(&after[..close]) =>
            {
                out.push_str(&param_text(&params[&after[..close]], code));
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn param_text(v: &Value, code: &str) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_i64().map(number).unwrap_or_else(|| n.to_string()),
        Value::Object(o) => match (o.get("code").and_then(Value::as_str), o.get("params")) {
            (Some(c), Some(Value::Object(p))) => coded_in(
                code,
                &Coded {
                    code: c.to_string(),
                    params: p.clone(),
                },
            )
            .unwrap_or_default(),
            _ => String::new(),
        },
        other => other.to_string(),
    }
}

fn coded_in(code: &str, c: &Coded) -> Option<String> {
    let count = c.params.get("count").and_then(Value::as_i64);
    let text = entry(code, &format!("coreMsg.{}", c.code), count)?;
    Some(fill(&text, &c.params, code))
}

/// The text of catalogue `key` in the current language, `{name}`s filled.
pub fn t(key: &str, params: &[(&str, Value)]) -> String {
    let code = current();
    let params: Map<String, Value> = params
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    let count = params.get("count").and_then(Value::as_i64);
    match entry(code, key, count) {
        Some(text) => fill(&text, &params, code),
        None => key.to_string(),
    }
}

/// A sentence from the core in `code`: its translation when it has a code,
/// otherwise as it is. English is always the core's own sentence.
pub fn core_in(code: &str, english: &str) -> String {
    if code == "en" {
        return english.to_string();
    }
    let Some(c) = recognise(english) else {
        return english.to_string();
    };
    let Some(text) = coded_in(code, &c) else {
        return english.to_string();
    };
    // The core writes sentences with a capital first letter.
    let mut first = english.chars();
    match (first.next(), text.chars().next()) {
        (Some(e), Some(t)) if e.is_uppercase() && t.is_lowercase() => {
            let mut s: String = t.to_uppercase().collect();
            s.push_str(&text[t.len_utf8()..]);
            s
        }
        _ => text,
    }
}

/// [`core_in`] in the current language.
pub fn core(english: &str) -> String {
    core_in(current(), english)
}

#[cfg(test)]
mod tests {
    use super::*;
    use posta_core::messages::Msg;

    #[test]
    fn catalogues_parse_and_have_the_tray() {
        for (code, _) in CATALOGUES {
            let c = catalogue(code);
            assert!(c.len() > 100, "{code}.json parses");
            for key in ["tray.open", "tray.quit"] {
                assert!(
                    c.get(key).and_then(Value::as_str).is_some(),
                    "{code}: {key}"
                );
            }
        }
    }

    #[test]
    fn languages_match_like_the_page() {
        assert_eq!(match_language(["pt-PT"]), "pt");
        assert_eq!(match_language(["zh_Hant_TW"]), "zh");
        assert_eq!(match_language(["iw"]), "he");
        assert_eq!(match_language(["xx", "de-AT"]), "de");
        assert_eq!(match_language(["xx"]), "en");
    }

    #[test]
    fn plural_categories() {
        assert_eq!(plural_category("en", 1), "one");
        assert_eq!(plural_category("en", 0), "other");
        assert_eq!(plural_category("ru", 21), "one");
        assert_eq!(plural_category("ru", 22), "few");
        assert_eq!(plural_category("ru", 25), "many");
        assert_eq!(plural_category("ar", 0), "zero");
        assert_eq!(plural_category("ar", 2), "two");
        assert_eq!(plural_category("ar", 103), "few");
        assert_eq!(plural_category("ar", 111), "many");
        assert_eq!(plural_category("ar", 100), "other");
        assert_eq!(plural_category("fr", 0), "one");
        assert_eq!(plural_category("ja", 1), "other");
    }

    #[test]
    fn core_sentences_are_translated_through_their_code() {
        let english = Msg::NoticePublishedMany { count: 3 }.to_string();
        assert_eq!(core_in("en", &english), "3 posts published");
        let de = core_in("de", &english);
        assert_ne!(de, english);
        assert!(de.contains('3'), "{de}");
        // Nested: the workspace's name around a title.
        let titled = Msg::WorkspaceNotice {
            workspace: "Shop".into(),
            title: english.as_str().into(),
        }
        .to_string();
        assert!(
            core_in("de", &titled).contains(&de),
            "{}",
            core_in("de", &titled)
        );
        // Text without a code stays as it is.
        assert_eq!(core_in("de", "Rate limit exceeded"), "Rate limit exceeded");
    }

    #[test]
    fn the_choice_is_kept_in_the_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(saved_choice(dir.path()), "system");
        assert_eq!(save_choice(dir.path(), "ja").unwrap(), "ja");
        assert_eq!(saved_choice(dir.path()), "ja");
        save_choice(dir.path(), "nonsense").unwrap();
        assert_eq!(saved_choice(dir.path()), "system");
        set_current("en");
    }
}
