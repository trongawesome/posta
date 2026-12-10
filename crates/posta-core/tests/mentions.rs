//! Mention search across platforms: which platforms search, and what the
//! facade answers for one that doesn't. The searches themselves are tested
//! against fake platforms in `x.rs` and `bluesky.rs`.

mod common;

use posta_core::providers::http::HttpClient;
use posta_core::providers::{ProviderEnv, ProviderRegistry, describe};
use posta_core::*;

#[test]
fn platforms_with_search_follow_postiz() {
    let r = ProviderRegistry::with_env(&ProviderEnv {
        http: HttpClient::default(),
        mock_enabled: false,
    });
    let mut searching: Vec<String> = r
        .all()
        .filter(|p| describe(p.as_ref()).mention_search)
        .map(|p| p.info().id)
        .collect();
    searching.sort();
    // Postiz has `mention` for X, Bluesky, LinkedIn and Discord; LinkedIn's
    // needs a permission Posta doesn't ask for, and Discord isn't in Posta.
    assert_eq!(searching, ["bluesky", "x"]);
    for id in ["linkedin", "threads", "mastodon"] {
        let info = describe(r.get(id).unwrap().as_ref());
        assert!(!info.mention_search, "{id}");
        assert!(info.mention_hint.is_some(), "{id}");
    }
    let li = describe(r.get("linkedin").unwrap().as_ref());
    assert!(li.mention_hint.unwrap().contains("Only company pages"));
}

#[tokio::test]
async fn a_platform_without_search_says_so() {
    let e = common::env();
    let ch = e.channel("Mine").await;
    let err = e.posta.search_mentions(&ch.id, "ada").await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    assert!(err.to_string().contains("can't search"), "{err}");
    let err = e.posta.search_mentions("nope", "ada").await.unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[test]
fn queries_are_cleaned() {
    assert_eq!(mentions::clean_query("  @ada "), "ada");
    assert_eq!(mentions::clean_query("@"), "");
    assert_eq!(MIN_MENTION_QUERY, 2);
    assert_eq!(MAX_MENTION_RESULTS, 10);
}
