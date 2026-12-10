//! Every sign-in choice (`OAuthInfo.optionalScopes`) of the built-in
//! platforms says what to do first, in steps the app and the CLI share, and
//! points at a section of its setup guide that exists.

use std::sync::Arc;

use posta_core::providers::http::HttpClient;
use posta_core::{ProviderRegistry, RecordingSleeper};

/// The anchor GitHub gives a Markdown heading: lower case, spaces to `-`,
/// punctuation other than `-` and `_` dropped.
fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

#[test]
fn every_choice_has_steps_and_a_guide_section() {
    let reg = ProviderRegistry::with_defaults(HttpClient::new(Arc::new(RecordingSleeper::new())));
    let guides = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guides");
    let mut seen = 0;
    for p in reg.all() {
        // The test platforms (`POSTA_ENABLE_MOCK=1`) have no guide.
        if p.info().id.starts_with("mock") {
            continue;
        }
        let Some(spec) = p.oauth() else { continue };
        for o in spec.optional_scopes {
            let id = format!("{}:{}", p.info().id, o.key);
            seen += 1;
            assert!(!o.app.is_empty(), "{id}: app");
            assert!(o.steps.len() >= 2, "{id}: steps");
            // Every permission is named in the steps, as it is spelled.
            for s in &o.scopes {
                assert!(o.steps.iter().any(|t| t.contains(s.as_str())), "{id}: {s}");
            }
            let (file, anchor) = o
                .guide_anchor
                .split_once('#')
                .unwrap_or_else(|| panic!("{id}: guide_anchor {}", o.guide_anchor));
            let text = std::fs::read_to_string(guides.join(file))
                .unwrap_or_else(|e| panic!("{id}: {file}: {e}"));
            assert!(
                text.lines()
                    .filter_map(|l| l.strip_prefix('#'))
                    .any(|h| slug(h.trim_start_matches('#')) == anchor),
                "{id}: no heading for #{anchor} in {file}"
            );
            // The section names the permission.
            for s in &o.scopes {
                assert!(text.contains(s.as_str()), "{id}: {file} names {s}");
            }
        }
    }
    // Facebook 2, Instagram 2 + 2, Threads 1, TikTok 1.
    assert_eq!(seen, 8);
}
