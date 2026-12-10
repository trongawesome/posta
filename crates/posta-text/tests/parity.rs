//! Replays every case recorded from Postiz's original TypeScript
//! (`fixtures/cases.jsonl`, written by `fixtures/record.mjs`) against the port
//! and fails on any difference.

use posta_text::{
    convert_images, convert_mention, convert_to_ascii, count_length, has_links,
    strip_html_validation, strip_links, text_slicer, weighted_length, Editor, MentionFormat,
    StripOptions,
};
use serde_json::{json, Value};

fn mention(v: &Value) -> Option<MentionFormat> {
    match v.as_str() {
        Some("linkedin") => Some(MentionFormat::LinkedIn),
        Some("x") => Some(MentionFormat::Handle),
        Some("discord") => Some(MentionFormat::Discord),
        _ => None,
    }
}

fn s(v: &Value) -> &str {
    v.as_str()
        .unwrap_or_else(|| panic!("expected a string, got {v}"))
}

fn run(fn_name: &str, a: &[Value]) -> Value {
    match fn_name {
        "stripHtmlValidation" => {
            let editor = match s(&a[0]) {
                "none" => Editor::None,
                "normal" => Editor::Normal,
                "markdown" => Editor::Markdown,
                "html" => Editor::Html,
                other => panic!("unknown editor {other}"),
            };
            let m = mention(&a[5]);
            let f = m.map(|m| move |id: &str, name: &str| m.format(id, name));
            json!(strip_html_validation(
                editor,
                s(&a[1]),
                StripOptions {
                    replace_bold: a[2].as_bool().unwrap_or(false),
                    none: a[3].as_bool().unwrap_or(false),
                    plain: a[4].as_bool().unwrap_or(false),
                    mention: f.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String),
                    inline_images: a[6].as_bool().unwrap_or(false),
                },
            ))
        }
        "convertMention" => {
            let m = mention(&a[1]);
            let f = m.map(|m| move |id: &str, name: &str| m.format(id, name));
            json!(convert_mention(
                s(&a[0]),
                f.as_ref().map(|f| f as &dyn Fn(&str, &str) -> String)
            ))
        }
        "convertToAscii" => json!(convert_to_ascii(s(&a[0]))),
        "convertImages" => json!(convert_images(s(&a[0]))),
        "stripLinks" => json!(strip_links(s(&a[0]))),
        "hasLinks" => json!(has_links(s(&a[0]))),
        "isPlainText" => json!(posta_text::is_plain_text(s(&a[0]))),
        "countLength" => json!(count_length(s(&a[0]), s(&a[1]))),
        "weightedLength" => json!(weighted_length(s(&a[0]))),
        "textSlicer" => {
            let (start, end) = text_slicer(s(&a[0]), a[1].as_i64().unwrap_or(0), s(&a[2]));
            json!({ "start": start, "end": end })
        }
        other => panic!("no port for {other}"),
    }
}

#[test]
fn recorded_cases_match() {
    let cases = include_str!("fixtures/cases.jsonl");
    let mut total = 0;
    let mut failures = Vec::new();
    for line in cases.lines().filter(|l| !l.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("valid case line");
        total += 1;
        let fn_name = s(&case["fn"]);
        let args = case["args"].as_array().expect("args array");
        // every recorded case returned; none threw (record.mjs writes `err` otherwise)
        let expected = case.get("ok").cloned().expect("recorded result");
        let actual = run(fn_name, args);
        if actual != expected {
            failures.push(format!(
                "{fn_name}({})\n  expected {expected}\n  actual   {actual}",
                serde_json::to_string(args).unwrap_or_default()
            ));
        }
    }
    assert!(total >= 300, "only {total} recorded cases");
    if !failures.is_empty() {
        let shown: Vec<_> = failures.iter().take(40).cloned().collect();
        panic!(
            "{} of {total} cases differ:\n{}",
            failures.len(),
            shown.join("\n")
        );
    }
    eprintln!("{total}/{total} recorded cases match");
}
