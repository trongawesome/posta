//! The AI commands with the frontend's JSON shapes, against a real `Posta`
//! and a fake Anthropic API. The key never comes back.

use posta_desktop_lib::ai_commands::{
    ops, GenerateArgs, RewriteArgs, SettingsArgs, SplitArgs, TestArgs,
};
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-ant-api03-DESKTOPKEYHIDDEN";

#[tokio::test]
async fn ai_commands() {
    std::env::set_var("POSTA_SECRETS", "file");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{"type": "text", "text": "Hello, friends!"}],
            "stop_reason": "end_turn"
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();

    // No key yet: the writing tools say where to add one.
    let s = ops::ai_settings(&posta).await.unwrap();
    assert!(!s.ready);
    let a: RewriteArgs = serde_json::from_value(json!({
        "request": {"text": "hello", "action": "tone", "tone": "friendly", "maxLength": 300, "platforms": ["Bluesky"]}
    }))
    .unwrap();
    let err = ops::ai_rewrite(&posta, a.clone()).await.unwrap_err();
    assert_eq!(err.code, "ai_no_key");

    let a: SettingsArgs = serde_json::from_value(json!({
        "settings": {"provider": "anthropic", "model": "claude-sonnet-5-5", "baseUrl": server.uri(), "apiKey": KEY}
    }))
    .unwrap();
    let s = ops::set_ai_settings(&posta, a).await.unwrap();
    let shown = serde_json::to_string(&s).unwrap();
    assert!(!shown.contains("DESKTOPKEY"), "{shown}");
    assert!(s.ready && s.has_key);

    let t: TestArgs = serde_json::from_value(json!({})).unwrap();
    assert!(ops::test_ai(&posta, t)
        .await
        .unwrap()
        .message
        .contains("It works"));

    assert_eq!(
        ops::ai_rewrite(&posta, a_rewrite()).await.unwrap(),
        "Hello, friends!"
    );

    let g: GenerateArgs = serde_json::from_value(json!({
        "request": {"topic": "spring", "tone": "playful", "audience": null, "channelIds": []}
    }))
    .unwrap();
    let drafts = ops::ai_generate(&posta, g).await.unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].platform, "Any platform");

    let s: SplitArgs = serde_json::from_value(json!({
        "request": {"text": "Word ".repeat(60), "channelIds": [], "maxLength": 50}
    }))
    .unwrap();
    let t = ops::ai_split(&posta, s).await.unwrap();
    assert!(t.posts.iter().all(|p| p.chars().count() <= 50));

    ops::clear_ai_settings(&posta).await.unwrap();
    let err = ops::ai_rewrite(&posta, a_rewrite()).await.unwrap_err();
    assert_eq!(err.code, "ai_no_key");
    assert!(!err.message.contains("DESKTOPKEY"));
}

fn a_rewrite() -> RewriteArgs {
    serde_json::from_value(json!({
        "request": {"text": "hello", "action": "improve", "partial": true}
    }))
    .unwrap()
}
