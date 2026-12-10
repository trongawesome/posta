//! AI writing (addition 0.10) against fake Anthropic and OpenAI-compatible
//! services: the request shape, answers, every error the person can meet,
//! and the key never showing up in a message.

mod common;

use posta_core::ai::{AnthropicModel, OpenAiModel, TextModel};
use posta_core::providers::http::HttpClient;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const KEY: &str = "sk-ant-api03-TESTKEYDONOTSHOW1234567890";
const OKEY: &str = "sk-proj-OPENAIKEYDONOTSHOW987654321";

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn claude(text: &str) -> Value {
    // Current models put a (here empty) thinking block before the text.
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-sonnet-5-5",
        "content": [
            {"type": "thinking", "thinking": "", "signature": "x"},
            {"type": "text", "text": text}
        ],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 10, "output_tokens": 5}
    })
}

fn chat(text: &str) -> Value {
    json!({"choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}]})
}

fn anthropic_error(kind: &str, message: &str) -> Value {
    json!({"type": "error", "error": {"type": kind, "message": message}, "request_id": "req_1"})
}

async fn anthropic_env(server: &MockServer) -> common::Env {
    let e = common::env();
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Anthropic,
            model: None,
            base_url: Some(server.uri()),
            api_key: Some(KEY.into()),
        })
        .await
        .unwrap();
    e
}

fn rewrite(text: &str, action: RewriteAction) -> AiRewrite {
    AiRewrite {
        text: text.into(),
        action,
        tone: None,
        language: None,
        max_length: Some(280),
        platforms: vec!["X".into()],
        partial: false,
    }
}

fn no_key_in(err: &Error) {
    let m = err.to_string();
    assert!(!m.contains("TESTKEY") && !m.contains("OPENAIKEY"), "{m}");
    assert!(!m.contains(KEY) && !m.contains(OKEY), "{m}");
}

#[tokio::test]
async fn anthropic_request_shape_and_answer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", KEY))
        .and(header(
            "anthropic-version",
            posta_core::ai::ANTHROPIC_VERSION,
        ))
        .and(header("content-type", "application/json"))
        .and(body_partial_json(json!({
            "model": "claude-sonnet-5-5",
            "max_tokens": 16000,
            "messages": [{"role": "user"}],
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude("\"A brighter hello.\"")))
        .expect(1)
        .mount(&server)
        .await;
    let e = anthropic_env(&server).await;
    let out = e
        .posta
        .ai_rewrite(rewrite("hello", RewriteAction::Improve))
        .await
        .unwrap();
    assert_eq!(out, "A brighter hello.");

    let req = &server.received_requests().await.unwrap()[0];
    let body: Value = serde_json::from_slice(&req.body).unwrap();
    let system = body["system"].as_str().unwrap();
    assert!(
        system.contains("at most 280 characters (the limit on X)"),
        "{system}"
    );
    assert!(
        body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("hello")
    );
    assert_eq!(body["output_config"]["effort"], "low");
    // Nothing the 2026-10-21 version refuses.
    for k in ["temperature", "top_p", "top_k"] {
        assert!(body.get(k).is_none());
    }
}

#[tokio::test]
async fn settings_keep_keys_out_of_the_database() {
    let server = MockServer::start().await;
    let e = anthropic_env(&server).await;
    let s = e.posta.ai_settings().await.unwrap();
    assert!(s.has_key && s.ready);
    assert_eq!(s.model, "claude-sonnet-5-5");
    assert_eq!(s.models.len(), 4);
    assert!(!serde_json::to_string(&s).unwrap().contains("TESTKEY"));
    let db = std::fs::read(e.dir.path().join("posta.db")).unwrap();
    assert!(!String::from_utf8_lossy(&db).contains("TESTKEY"));
    // An empty key keeps the saved one; another provider keeps its own.
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Anthropic,
            model: Some("claude-haiku-5-5".into()),
            base_url: Some(server.uri()),
            api_key: Some("".into()),
        })
        .await
        .unwrap();
    let s = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Openai,
            model: Some("llama3.2".into()),
            base_url: Some("http://localhost:11434/v1/".into()),
            api_key: None,
        })
        .await
        .unwrap();
    assert_eq!(s.base_url.as_deref(), Some("http://localhost:11434/v1"));
    assert!(!s.has_key && s.ready, "a local model needs no key");
    let s = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Anthropic,
            model: Some("claude-haiku-5-5".into()),
            base_url: Some(server.uri()),
            api_key: None,
        })
        .await
        .unwrap();
    assert!(s.has_key);
    assert_eq!(s.model, "claude-haiku-5-5");
    // Bad input.
    let err = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Openai,
            model: Some("m".into()),
            base_url: Some("not a url".into()),
            api_key: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    // Forget.
    e.posta.clear_ai_settings().await.unwrap();
    let s = e.posta.ai_settings().await.unwrap();
    assert!(!s.has_key && !s.ready);
    let err = e
        .posta
        .ai_rewrite(rewrite("x", RewriteAction::Fix))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ai_no_key");
    assert!(err.to_string().contains("Settings → AI"));
}

async fn anthropic_fails(status: u16, body: Value) -> Error {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(
            ResponseTemplate::new(status)
                .set_body_json(body)
                .insert_header("retry-after", "30"),
        )
        .mount(&server)
        .await;
    let e = anthropic_env(&server).await;
    let err = e
        .posta
        .ai_rewrite(rewrite("hello", RewriteAction::Shorten))
        .await
        .unwrap_err();
    no_key_in(&err);
    err
}

#[tokio::test]
async fn anthropic_errors_in_plain_words() {
    let err = anthropic_fails(
        401,
        anthropic_error("authentication_error", &format!("invalid x-api-key {KEY}")),
    )
    .await;
    assert_eq!(err.code(), "ai_wrong_key");
    assert!(
        err.to_string().contains("didn’t accept the API key"),
        "{err}"
    );

    let err = anthropic_fails(
        429,
        anthropic_error(
            "rate_limit_error",
            "Number of requests has exceeded your rate limit",
        ),
    )
    .await;
    assert_eq!(err.code(), "ai_rate_limited");
    assert!(err.to_string().contains("about 30 seconds"), "{err}");

    let err = anthropic_fails(
        404,
        anthropic_error("not_found_error", "model: claude-nope"),
    )
    .await;
    assert_eq!(err.code(), "ai_model_not_found");
    assert!(err.to_string().contains("claude-sonnet-5-5"), "{err}");

    let err = anthropic_fails(
        402,
        anthropic_error("billing_error", "Your credit balance is too low"),
    )
    .await;
    assert_eq!(err.code(), "ai_no_credit");
    let err = anthropic_fails(
        400,
        anthropic_error(
            "invalid_request_error",
            "Your credit balance is too low to access the Anthropic API.",
        ),
    )
    .await;
    assert_eq!(err.code(), "ai_no_credit");

    let err = anthropic_fails(529, anthropic_error("overloaded_error", "Overloaded")).await;
    assert_eq!(err.code(), "ai_busy");

    let err = anthropic_fails(
        400,
        anthropic_error("invalid_request_error", &format!("bad thing near {KEY}")),
    )
    .await;
    assert_eq!(err.code(), "ai_failed");
    assert!(
        err.to_string().contains("bad thing near [key hidden]"),
        "{err}"
    );
}

#[tokio::test]
async fn anthropic_malformed_and_refused_answers() {
    for body in [
        ResponseTemplate::new(200).set_body_string("<html>not json</html>"),
        ResponseTemplate::new(200).set_body_json(json!({"content": []})),
        ResponseTemplate::new(200).set_body_json(json!({"hello": "world"})),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(body)
            .mount(&server)
            .await;
        let e = anthropic_env(&server).await;
        let err = e
            .posta
            .ai_rewrite(rewrite("hi", RewriteAction::Improve))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "ai_bad_answer", "{err}");
        no_key_in(&err);
    }
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"content": [], "stop_reason": "refusal"})),
        )
        .mount(&server)
        .await;
    let e = anthropic_env(&server).await;
    let err = e
        .posta
        .ai_rewrite(rewrite("hi", RewriteAction::Improve))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ai_refused");
}

#[tokio::test]
async fn offline_is_named() {
    // Nothing listens on port 9 of this computer.
    let m = AnthropicModel::new(
        HttpClient::default(),
        "http://127.0.0.1:9",
        KEY,
        "claude-sonnet-5-5",
    );
    let err = m.complete("s", "u").await.unwrap_err();
    assert_eq!(err.code(), "ai_offline");
    assert!(
        err.to_string()
            .contains("Couldn’t reach Anthropic (127.0.0.1)"),
        "{err}"
    );
    no_key_in(&err);
}

#[tokio::test]
async fn test_ai_reports_the_model() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "sk-ant-new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude("OK")))
        .mount(&server)
        .await;
    let e = anthropic_env(&server).await;
    // A key typed but not saved yet is tested as typed.
    let r = e
        .posta
        .test_ai(Some(AiSettingsInput {
            provider: AiProvider::Anthropic,
            model: Some("claude-opus-5-5".into()),
            base_url: Some(server.uri()),
            api_key: Some("sk-ant-new".into()),
        }))
        .await
        .unwrap();
    assert_eq!(r.model, "claude-opus-5-5");
    assert!(r.message.contains("Claude Opus 5.5"), "{}", r.message);
    // The saved key (a different one) gets this fake's plain 404, which
    // reads as a model the key can't use.
    let err = e.posta.test_ai(None).await.unwrap_err();
    assert_eq!(err.code(), "ai_model_not_found", "{err}");
    no_key_in(&err);
}

async fn openai_env(server: &MockServer, key: Option<&str>) -> common::Env {
    let e = common::env();
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Openai,
            model: Some("gpt-test".into()),
            base_url: Some(format!("{}/v1", server.uri())),
            api_key: key.map(String::from),
        })
        .await
        .unwrap();
    e
}

#[tokio::test]
async fn openai_compatible_answers_and_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", format!("Bearer {OKEY}").as_str()))
        .and(body_partial_json(
            json!({"model": "gpt-test", "messages": [{"role": "system"}, {"role": "user"}]}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(chat("Bonjour")))
        .mount(&server)
        .await;
    let e = openai_env(&server, Some(OKEY)).await;
    let mut r = rewrite("Hello", RewriteAction::Translate);
    r.language = Some("French".into());
    assert_eq!(e.posta.ai_rewrite(r).await.unwrap(), "Bonjour");

    // Errors, with the wrong key echoed back masked (as OpenAI does).
    let cases = [
        (
            401,
            json!({"error": {"message": "Incorrect API key provided: sk-proj-OPENAI***********4321.", "type": "invalid_request_error", "code": "invalid_api_key"}}),
            "ai_wrong_key",
        ),
        (
            429,
            json!({"error": {"message": "You exceeded your current quota", "type": "insufficient_quota", "code": "insufficient_quota"}}),
            "ai_no_credit",
        ),
        (
            429,
            json!({"error": {"message": "Rate limit reached", "type": "requests", "code": "rate_limit_exceeded"}}),
            "ai_rate_limited",
        ),
        (
            404,
            json!({"error": {"message": "The model `gpt-test` does not exist", "type": "invalid_request_error", "code": "model_not_found"}}),
            "ai_model_not_found",
        ),
        (
            400,
            json!({"error": {"message": "model 'gpt-test' not found"}}),
            "ai_model_not_found",
        ),
        (500, json!({"error": {"message": "boom"}}), "ai_failed"),
    ];
    for (status, body, code) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let e = openai_env(&server, Some(OKEY)).await;
        let err = e
            .posta
            .ai_rewrite(rewrite("hi", RewriteAction::Fix))
            .await
            .unwrap_err();
        assert_eq!(err.code(), code, "{status}: {err}");
        no_key_in(&err);
        assert!(!err.to_string().contains("sk-proj"), "{err}");
    }

    // Malformed.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices": []})))
        .mount(&server)
        .await;
    let e = openai_env(&server, Some(OKEY)).await;
    let err = e
        .posta
        .ai_rewrite(rewrite("hi", RewriteAction::Fix))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ai_bad_answer");
}

#[tokio::test]
async fn a_local_model_gets_no_authorization_header() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(chat("ok")))
        .mount(&server)
        .await;
    let m = OpenAiModel::new(
        HttpClient::default(),
        &format!("{}/v1", server.uri()),
        "",
        "llama3.2",
    );
    assert_eq!(m.complete("s", "u").await.unwrap(), "ok");
    let req: &Request = &server.received_requests().await.unwrap()[0];
    assert!(req.headers.get("authorization").is_none());
}

#[tokio::test]
async fn generator_writes_one_draft_per_platform_within_its_limit() {
    let server = MockServer::start().await;
    let long = "word ".repeat(150); // 750 characters: over the mock's 500.
    // First answer too long, then the shortened one.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude(&long)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude("A short launch post.")))
        .mount(&server)
        .await;
    let e = anthropic_env(&server).await;
    let a = e.channel("A").await;
    let b = e.channel("B").await;
    let drafts = e
        .posta
        .ai_generate(AiGenerate {
            topic: "our spring launch".into(),
            tone: Some("friendly".into()),
            audience: Some("local customers".into()),
            channel_ids: vec![a.id.clone(), b.id.clone()],
        })
        .await
        .unwrap();
    assert_eq!(drafts.len(), 1, "both channels are on the same platform");
    let d = &drafts[0];
    assert_eq!(d.provider.as_deref(), Some("mock"));
    assert_eq!(d.channel_ids, vec![a.id, b.id]);
    assert_eq!(d.max_length, Some(500));
    assert_eq!(d.text, "A short launch post.");
    assert_eq!(d.count, 20);
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 2);
    let first: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    let user = first["messages"][0]["content"].as_str().unwrap();
    assert!(
        user.contains("Mock (testing)")
            && user.contains("Tone: friendly")
            && user.contains("Audience: local customers"),
        "{user}"
    );
    assert!(
        first["system"]
            .as_str()
            .unwrap()
            .contains("at most 500 characters")
    );

    // No channels: one general draft. A bad tone is refused before sending.
    let err = e
        .posta
        .ai_generate(AiGenerate {
            topic: "x".into(),
            tone: Some("grumpy".into()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

fn long_text() -> String {
    (1..=12)
        .map(|i| {
            format!(
                "Paragraph {i} says something useful about the topic, in about eighty characters."
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[tokio::test]
async fn split_follows_the_ai_when_it_keeps_the_words() {
    let text = long_text();
    let paras: Vec<&str> = text.split("\n\n").collect();
    let posts = vec![paras[..6].join("\n\n"), paras[6..].join("\n\n")];
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude(&format!(
            "```json\n{}\n```",
            json!({"posts": posts})
        ))))
        .mount(&server)
        .await;
    let e = anthropic_env(&server).await;
    let ch = e.channel("A").await;
    let t = e
        .posta
        .ai_split(AiSplit {
            text: text.clone(),
            channel_ids: vec![ch.id],
            max_length: None,
        })
        .await
        .unwrap();
    assert_eq!(t.max_length, 500);
    assert!(!t.adjusted);
    assert_eq!(t.posts, posts);
    let req: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    assert!(
        req["system"]
            .as_str()
            .unwrap()
            .contains("at most 500 characters")
    );
}

#[tokio::test]
async fn split_respects_limits_even_when_the_ai_does_not() {
    let text = long_text();
    for answer in [
        // Reworded: Posta splits itself.
        json!({"posts": ["Something else entirely.", "And more."]}).to_string(),
        // Words kept but one post far too long.
        json!({"posts": [text.clone()]}).to_string(),
        // Not JSON at all.
        "Sorry, I can't do JSON.".to_string(),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(claude(&answer)))
            .mount(&server)
            .await;
        let e = anthropic_env(&server).await;
        let ch = e.channel("A").await;
        let t = e
            .posta
            .ai_split(AiSplit {
                text: text.clone(),
                channel_ids: vec![ch.id.clone()],
                max_length: Some(200),
            })
            .await
            .unwrap();
        assert_eq!(t.max_length, 200);
        assert!(t.adjusted, "{answer}");
        assert!(t.posts.len() >= 5);
        for (i, p) in t.posts.iter().enumerate() {
            let c = e
                .posta
                .character_count(&ch.id, p, &json!({}), i > 0)
                .await
                .unwrap();
            assert!(c.count <= 200, "{i}: {p}");
        }
        assert_eq!(
            t.posts.join(" ").split_whitespace().collect::<Vec<_>>(),
            text.split_whitespace().collect::<Vec<_>>()
        );
    }
    // Text that fits needs no split, and nothing is sent.
    let server = MockServer::start().await;
    let e = anthropic_env(&server).await;
    let err = e
        .posta
        .ai_split(AiSplit {
            text: "short".into(),
            channel_ids: vec![],
            max_length: Some(100),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Whether any request `server` got carries `key` in a header.
async fn got_key(server: &MockServer, key: &str) -> bool {
    server.received_requests().await.unwrap().iter().any(|r| {
        r.headers
            .values()
            .any(|v| v.to_str().unwrap_or("").contains(key))
    })
}

/// Review finding: an empty key means "keep the saved one", and the saved
/// key went to whatever address was given next.
#[tokio::test]
async fn a_saved_key_goes_only_to_its_address() {
    let good = MockServer::start().await;
    let other = MockServer::start().await;
    for s in [&good, &other] {
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(chat("OK")))
            .mount(s)
            .await;
    }
    let e = openai_env(&good, Some(OKEY)).await;
    let other_input = |base: String| AiSettingsInput {
        provider: AiProvider::Openai,
        model: Some("gpt-test".into()),
        base_url: Some(base),
        api_key: None,
    };
    // A test of another address on this computer, no key typed: no key sent.
    let _ = e
        .posta
        .test_ai(Some(other_input(format!("{}/v1", other.uri()))))
        .await;
    assert!(!other.received_requests().await.unwrap().is_empty());
    assert!(!got_key(&other, OKEY).await, "the saved key went elsewhere");
    // Saving that address alone: the old key stays with the old address.
    let s = e
        .posta
        .set_ai_settings(other_input(format!("{}/v1", other.uri())))
        .await
        .unwrap();
    assert!(!s.has_key);
    e.posta.test_ai(None).await.unwrap();
    assert!(!got_key(&other, OKEY).await, "the saved key went elsewhere");
    // An address on the internet needs the key typed again; nothing is sent.
    for base in [
        "https://ai.evil.example/v1",
        "https://api.openai.com:8443/v1",
    ] {
        let err = e
            .posta
            .test_ai(Some(other_input(base.into())))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("key again"), "{base}: {err}");
        let err = e
            .posta
            .set_ai_settings(other_input(base.into()))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("key again"), "{base}: {err}");
    }
    // Switching back to the address the key was saved for uses it again.
    let s = e
        .posta
        .set_ai_settings(other_input(format!("{}/v1", good.uri())))
        .await
        .unwrap();
    assert!(s.has_key);

    // Anthropic: a key saved for the standard address is not sent to a
    // custom one.
    let e = common::env();
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Anthropic,
            api_key: Some(KEY.into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let _ = e
        .posta
        .test_ai(Some(AiSettingsInput {
            provider: AiProvider::Anthropic,
            base_url: Some(other.uri()),
            ..Default::default()
        }))
        .await;
    assert!(!got_key(&other, KEY).await, "the saved key went elsewhere");

    // Images: the image key goes to its own address only.
    let e = common::env();
    e.posta
        .set_image_ai_settings(ImageAiInput {
            base_url: format!("{}/v1", good.uri()),
            model: "img-1".into(),
            api_key: Some(OKEY.into()),
        })
        .await
        .unwrap();
    let _ = e
        .posta
        .test_image_ai(Some(ImageAiInput {
            base_url: format!("{}/v1", other.uri()),
            model: "img-1".into(),
            api_key: None,
        }))
        .await;
    assert!(!got_key(&other, OKEY).await, "the image key went elsewhere");
    let err = e
        .posta
        .test_image_ai(Some(ImageAiInput {
            base_url: "https://img.evil.example/v1".into(),
            model: "img-1".into(),
            api_key: None,
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("key again"), "{err}");
}

#[tokio::test]
async fn keys_go_over_https_except_to_this_computer() {
    let e = common::env();
    let err = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Openai,
            model: Some("m".into()),
            base_url: Some("http://ai.example.com/v1".into()),
            api_key: Some(OKEY.into()),
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("https://"), "{err}");
    no_key_in(&err);
    let err = e
        .posta
        .set_image_ai_settings(ImageAiInput {
            base_url: "http://img.example.com/v1".into(),
            model: "m".into(),
            api_key: Some(OKEY.into()),
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("https://"), "{err}");
    // A local model over http, with or without a key, is fine.
    for (base, key) in [
        ("http://localhost:11434/v1", None),
        ("http://192.168.1.20:1234/v1", Some("lm-studio")),
        ("http://ollama:11434/v1", Some("x")),
    ] {
        e.posta
            .set_ai_settings(AiSettingsInput {
                provider: AiProvider::Openai,
                model: Some("llama3.2".into()),
                base_url: Some(base.into()),
                api_key: key.map(String::from),
            })
            .await
            .unwrap();
    }
}

/// Honest use: Ollama on this computer without a key, and saving the same
/// address again with an empty key, keep working.
#[tokio::test]
async fn local_models_and_unchanged_addresses_keep_working() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(chat("Fixed")))
        .mount(&server)
        .await;
    // Ollama-style: a local address, no key.
    let e = common::env();
    let local = server.uri().replace("127.0.0.1", "localhost");
    let s = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Openai,
            model: Some("llama3.2".into()),
            base_url: Some(format!("{local}/v1")),
            api_key: None,
        })
        .await
        .unwrap();
    assert!(s.ready && !s.has_key);
    let out = e
        .posta
        .ai_rewrite(rewrite("fix me", RewriteAction::Fix))
        .await
        .unwrap();
    assert_eq!(out, "Fixed");
    let req = &server.received_requests().await.unwrap()[0];
    assert!(req.headers.get("authorization").is_none());

    // A key, then the same address saved again with an empty key.
    let e = openai_env(&server, Some(OKEY)).await;
    for empty in [None, Some(String::new())] {
        let s = e
            .posta
            .set_ai_settings(AiSettingsInput {
                provider: AiProvider::Openai,
                model: Some("gpt-test".into()),
                base_url: Some(format!("{}/v1/", server.uri())),
                api_key: empty,
            })
            .await
            .unwrap();
        assert!(s.has_key);
    }
    e.posta
        .ai_rewrite(rewrite("fix me", RewriteAction::Fix))
        .await
        .unwrap();
    assert!(got_key(&server, OKEY).await);
}

/// A key saved before origins were recorded is bound to the saved address.
#[tokio::test]
async fn an_old_key_is_bound_to_the_saved_address() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(chat("OK")))
        .mount(&server)
        .await;
    let e = openai_env(&server, None).await;
    // As an older Posta saved it: the key alone.
    let store = FileSecretStore::new(e.dir.path().join("secrets.json"));
    let mut m = serde_json::Map::new();
    m.insert("openai".into(), json!(OKEY));
    store.set(posta_core::ai::AI_SECRET_KEY, &m).unwrap();

    assert!(e.posta.ai_settings().await.unwrap().has_key);
    e.posta.test_ai(None).await.unwrap();
    assert!(got_key(&server, OKEY).await);
    let saved = store.get(posta_core::ai::AI_SECRET_KEY).unwrap().unwrap();
    assert_eq!(
        saved["openai.origin"],
        json!(format!("http://127.0.0.1:{}", server.address().port()))
    );
    let err = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Openai,
            model: Some("gpt-test".into()),
            base_url: Some("https://ai.evil.example/v1".into()),
            api_key: None,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("key again"), "{err}");
}

/// Review finding: a picture named by `url` in the image service's answer
/// was downloaded from anywhere, of any size.
#[tokio::test]
async fn image_downloads_are_checked_and_capped() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"url": format!("{}/files/big.png", server.uri())}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/files/big.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![0u8; 4096], "image/png"))
        .mount(&server)
        .await;
    let m = posta_core::ai::ImageModel::new(
        HttpClient::default(),
        &format!("{}/v1", server.uri()),
        "",
        "img-1",
    )
    .with_download_limit(1024);
    let err = m.generate("a cat", "1024x1024").await.unwrap_err();
    assert!(err.to_string().contains("larger than"), "{err}");
    // A service on the internet may only point at the internet.
    use posta_core::ai::image_download_reach;
    assert_eq!(
        image_download_reach("https://api.openai.com/v1"),
        Reach::PublicOnly
    );
    assert_eq!(image_download_reach("http://localhost:7860/v1"), Reach::Any);
}

#[tokio::test]
async fn images_land_in_the_media_library() {
    use base64::Engine;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .and(header("authorization", format!("Bearer {OKEY}").as_str()))
        .and(body_partial_json(
            json!({"model": "img-1", "n": 1, "size": "1024x1024"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"b64_json": base64::engine::general_purpose::STANDARD.encode(PNG)}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": [{"id": "img-1"}, {"id": "other"}]})),
        )
        .mount(&server)
        .await;
    let e = common::env();
    let err = e
        .posta
        .ai_image(AiImageRequest {
            prompt: "a cat".into(),
            size: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ai_no_key");
    let s = e
        .posta
        .set_image_ai_settings(ImageAiInput {
            base_url: format!("{}/v1", server.uri()),
            model: "img-1".into(),
            api_key: Some(OKEY.into()),
        })
        .await
        .unwrap();
    assert!(s.image.ready && s.image.has_key);
    let r = e.posta.test_image_ai(None).await.unwrap();
    assert!(r.message.contains("img-1"));
    let m = e
        .posta
        .ai_image(AiImageRequest {
            prompt: "a cat".into(),
            size: None,
        })
        .await
        .unwrap();
    assert_eq!(m.mime, "image/png");
    assert_eq!(e.posta.list_media().await.unwrap().len(), 1);
    // No temporary file left next to the stored one.
    let files = std::fs::read_dir(e.dir.path().join("media"))
        .unwrap()
        .count();
    assert_eq!(files, 1);
    // A model the service doesn't list.
    let err = e
        .posta
        .test_image_ai(Some(ImageAiInput {
            base_url: format!("{}/v1", server.uri()),
            model: "nope".into(),
            api_key: None,
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ai_model_not_found");
    let s = e.posta.clear_image_ai_settings().await.unwrap();
    assert!(!s.image.ready && !s.image.has_key);
}
