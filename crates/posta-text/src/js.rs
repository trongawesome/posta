//! JavaScript regex and string semantics the port needs to match exactly.

use regex::Regex;

/// JavaScript's `\s` (WhiteSpace and LineTerminator), as a class body.
/// Unlike Rust's `\s` it holds U+FEFF.
pub const SPACE_CLASS: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// JavaScript's `.` without the `s` flag: anything but a line terminator.
pub const DOT: &str = r"[^\n\r\x{2028}\x{2029}]";

/// Whether `c` is in JavaScript's `\s`.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JavaScript's `String.prototype.trim`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// A literal for a regex with JavaScript's `i` flag and no `u` flag: ASCII
/// letters match either case, nothing else is case folded (so `s` does not
/// match `ſ` and `k` does not match the Kelvin sign, as in V8).
pub fn ci(literal: &str) -> String {
    let mut out = String::new();
    for c in literal.chars() {
        if c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_lowercase());
            out.push(c.to_ascii_uppercase());
            out.push(']');
        } else {
            out.push_str(&regex::escape(&c.to_string()));
        }
    }
    out
}

/// Compiles a pattern written in this crate; the patterns are constants, so a
/// failure is a bug in the crate.
pub fn re(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(r) => r,
        // INFALLIBLE: every pattern is a constant covered by the tests
        Err(e) => panic!("posta-text: bad pattern {pattern}: {e}"),
    }
}

/// `value.replace(/literal/gi, to)`: ASCII case-insensitive, every match.
pub fn replace_ci(value: &str, literal: &str, to: &str) -> String {
    re(&ci(literal))
        .replace_all(value, regex::NoExpand(to))
        .into_owned()
}
