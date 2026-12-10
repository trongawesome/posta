//! AI on this computer: model apps (Ollama, LM Studio...) played by
//! wiremock on 127.0.0.1, and Apple Intelligence through a fake bridge.
//! Detection's loopback-only rule, the model list, chat, and every error a
//! person can meet.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use posta_core::ai::TextModel;
use posta_core::ai_apple::{AppleBridge, AppleStatus, AppleUnavailable};
use posta_core::ai_local::{self, LocalApp, LocalModel};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn chat(text: &str) -> Value {
    json!({"choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}]})
}

fn rewrite(text: &str) -> AiRewrite {
    AiRewrite {
        text: text.into(),
        action: RewriteAction::Shorten,
        tone: None,
        language: None,
        max_length: Some(280),
        platforms: vec!["X".into()],
        partial: false,
    }
}

/// An address on this computer where nothing listens (wiremock keeps its
/// servers in a pool, so a dropped one still answers).
fn closed_port() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("http://127.0.0.1:{port}/v1")
}

async fn local_env(server: &MockServer, model: &str) -> common::Env {
    let e = common::env();
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Local,
            model: Some(model.into()),
            base_url: Some(format!("{}/v1", server.uri())),
            api_key: None,
        })
        .await
        .unwrap();
    e
}

#[tokio::test]
async fn detection_reads_the_models_and_leaves_out_embeddings() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "object": "list",
            "data": [
                {"id": "llama3.2:latest", "object": "model", "owned_by": "library"},
                {"id": "nomic-embed-text:latest", "object": "model", "owned_by": "library"},
                {"id": "qwen3:8b", "object": "model", "owned_by": "library"}
            ]
        })))
        .mount(&server)
        .await;
    let found = ai_local::probe(&format!("{}/v1/", server.uri()))
        .await
        .unwrap()
        .expect("a server");
    let ids: Vec<&str> = found.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["llama3.2:latest", "qwen3:8b"]);
    assert!(!found.needs_key);
    assert_eq!(found.base_url, format!("{}/v1", server.uri()));
    // Only GETs, and no text.
    for r in server.received_requests().await.unwrap() {
        assert_eq!(r.method.as_str(), "GET");
        assert!(r.body.is_empty());
    }
}

#[tokio::test]
async fn detection_says_when_a_server_wants_a_key_or_isnt_one() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error": "no key"})))
        .mount(&server)
        .await;
    let s = ai_local::probe(&format!("{}/v1", server.uri()))
        .await
        .unwrap()
        .unwrap();
    assert!(s.needs_key);

    // A web page on that port is not a model server.
    let web = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>hello</html>"))
        .mount(&web)
        .await;
    assert!(
        ai_local::probe(&format!("{}/v1", web.uri()))
            .await
            .unwrap()
            .is_none()
    );

    // Nothing listening: nothing found, no error.
    assert!(ai_local::probe(&closed_port()).await.unwrap().is_none());
}

#[tokio::test]
async fn detection_and_settings_refuse_addresses_off_this_computer() {
    // Refused before any connection: these hosts are never contacted.
    for bad in [
        "http://192.168.1.20:11434/v1",
        "http://10.1.2.3:1234/v1",
        "https://api.openai.com/v1",
        "http://ollama.example.com:11434/v1",
    ] {
        let err = ai_local::probe(bad).await.unwrap_err();
        assert!(err.to_string().contains("on this computer"), "{bad}: {err}");
        let e = common::env();
        let err = e
            .posta
            .set_ai_settings(AiSettingsInput {
                provider: AiProvider::Local,
                model: Some("llama3.2".into()),
                base_url: Some(bad.into()),
                api_key: None,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid", "{bad}");
        assert!(LocalModel::new(bad, "llama3.2").is_err());
    }
    // The detected ports are all on this computer.
    for (_, port) in ai_local::KNOWN_PORTS {
        ai_local::loopback_base(&format!("http://127.0.0.1:{port}/v1")).unwrap();
    }
}

#[tokio::test]
async fn lm_studio_lists_chat_models_and_whether_they_are_loaded() {
    // LM Studio's own list, as `/api/v0/models` documents it.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [{"id": "qwen2.5-7b-instruct"}, {"id": "text-embedding-nomic-embed-text-v1.5"}]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v0/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"object": "list", "data": [
            {"id": "qwen2.5-7b-instruct", "type": "llm", "state": "loaded"},
            {"id": "gemma-3-4b", "type": "vlm", "state": "not-loaded"},
            {"id": "text-embedding-nomic-embed-text-v1.5", "type": "embeddings", "state": "not-loaded"}
        ]})))
        .mount(&server)
        .await;
    // `probe` names the app by port; this fake is on a random port, so ask
    // as LM Studio through the address's port check below instead.
    let found = ai_local::probe(&format!("{}/v1", server.uri()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.app, LocalApp::Other);
    assert_eq!(found.models.len(), 1, "embedding model left out");
    let lm = ai_local::probe_as_app(LocalApp::Lmstudio, &format!("{}/v1", server.uri()))
        .await
        .unwrap()
        .unwrap();
    let got: Vec<(&str, Option<bool>)> = lm
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.loaded))
        .collect();
    assert_eq!(
        got,
        [
            ("qwen2.5-7b-instruct", Some(true)),
            ("gemma-3-4b", Some(false))
        ]
    );
    assert_eq!(lm.name, "LM Studio");
}

#[tokio::test]
async fn a_local_model_writes_with_no_key_and_a_token_budget() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({
            "model": "llama3.2",
            "stream": false,
            "max_tokens": 2048,
            "messages": [{"role": "system"}, {"role": "user"}]
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(chat("<think>short it</think>\n\nShorter")),
        )
        .mount(&server)
        .await;
    let e = local_env(&server, "llama3.2").await;
    let s = e.posta.ai_settings().await.unwrap();
    assert_eq!(s.provider, AiProvider::Local);
    assert!(s.ready && !s.has_key);
    assert_eq!(
        e.posta.ai_rewrite(rewrite("A longer text")).await.unwrap(),
        "Shorter"
    );
    let req: &Request = &server.received_requests().await.unwrap()[0];
    assert!(req.headers.get("authorization").is_none());

    let t = e.posta.test_ai(None).await.unwrap();
    assert!(
        t.message.contains("llama3.2") && t.message.contains("on this computer"),
        "{}",
        t.message
    );
}

#[tokio::test]
async fn local_errors_are_named_with_codes() {
    let cases = [
        (
            404,
            json!({"error": {"message": "model \"llama9\" not found, try pulling it first", "type": "api_error"}}),
            "ai_local_model_missing",
        ),
        (
            400,
            json!({"error": "model 'llama9' not found"}),
            "ai_local_model_missing",
        ),
        (
            400,
            json!({"error": {"message": "No models loaded. Please load a model in the developer page or use the `lms load` command."}}),
            "ai_local_not_loaded",
        ),
        (
            503,
            json!({"error": {"code": 503, "message": "Loading model", "type": "unavailable_error"}}),
            "ai_local_not_loaded",
        ),
        (
            500,
            json!({"error": {"message": "model requires more system memory (18.2 GiB) than is available (6.1 GiB)"}}),
            "ai_local_out_of_memory",
        ),
        (401, json!({"error": "unauthorized"}), "ai_local_needs_key"),
        (
            500,
            json!({"error": {"message": "boom"}}),
            "ai_local_failed",
        ),
    ];
    for (status, body, code) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let e = local_env(&server, "llama9").await;
        let err = e.posta.ai_rewrite(rewrite("hi")).await.unwrap_err();
        assert_eq!(err.code(), code, "{status}: {err}");
        // Each sentence is a coded message the app translates.
        let coded = messages::recognise(&err.to_string()).expect("coded");
        assert_eq!(coded.code, code);
    }

    // Not running.
    let m = LocalModel::new(&closed_port(), "llama3.2").unwrap();
    let err = m.complete("s", "u").await.unwrap_err();
    assert_eq!(err.code(), "ai_local_not_running");

    // Too slow (a short limit for the test).
    let slow = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(chat("late"))
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&slow)
        .await;
    let m = LocalModel::with_timeout(
        &format!("{}/v1", slow.uri()),
        "llama3.2",
        Duration::from_millis(300),
    )
    .unwrap();
    assert_eq!(
        m.complete("s", "u").await.unwrap_err().code(),
        "ai_local_timeout"
    );
}

#[tokio::test]
async fn local_settings_keep_other_choices_and_need_a_model() {
    let server = MockServer::start().await;
    let e = common::env();
    let err = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Local,
            model: None,
            base_url: Some(format!("{}/v1", server.uri())),
            api_key: None,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Pick a model"), "{err}");
    // A typed key is never saved or sent for this choice.
    let s = e
        .posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Local,
            model: Some("m".into()),
            base_url: Some("http://localhost:11434/v1".into()),
            api_key: Some("sk-should-not-be-kept-1234".into()),
        })
        .await
        .unwrap();
    assert_eq!(s.base_url.as_deref(), Some("http://127.0.0.1:11434/v1"));
    assert!(!s.has_key);
    let secrets = std::fs::read_to_string(e.dir.path().join("secrets.json")).unwrap_or_default();
    assert!(!secrets.contains("should-not-be-kept"), "{secrets}");
}

// ------------------------------------------------------------------ Apple

#[derive(Default)]
struct FakeApple {
    status: Mutex<Option<AppleStatus>>,
    answer: Mutex<Option<Result<String>>>,
    asked: Mutex<Vec<(String, String, u32)>>,
}

#[async_trait]
impl AppleBridge for FakeApple {
    async fn status(&self) -> AppleStatus {
        self.status
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| AppleStatus::available(Some(4096)))
    }
    async fn respond(&self, instructions: &str, prompt: &str, max_tokens: u32) -> Result<String> {
        self.asked
            .lock()
            .unwrap()
            .push((instructions.into(), prompt.into(), max_tokens));
        match self.answer.lock().unwrap().take() {
            Some(r) => r,
            None => Ok("ok".into()),
        }
    }
}

async fn apple_env() -> (common::Env, Arc<FakeApple>) {
    let e = common::env();
    let fake = Arc::new(FakeApple::default());
    e.posta.set_apple_bridge(fake.clone());
    e.posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Apple,
            ..Default::default()
        })
        .await
        .unwrap();
    (e, fake)
}

#[tokio::test]
async fn apple_writes_through_the_bridge() {
    let (e, fake) = apple_env().await;
    let s = e.posta.ai_settings().await.unwrap();
    assert_eq!(s.provider, AiProvider::Apple);
    assert!(s.ready);
    *fake.answer.lock().unwrap() = Some(Ok("Shorter".into()));
    assert_eq!(
        e.posta.ai_rewrite(rewrite("A longer text")).await.unwrap(),
        "Shorter"
    );
    let asked = fake.asked.lock().unwrap().clone();
    assert!(asked[0].0.contains("social media post"));
    assert!(asked[0].1.contains("A longer text"));
    assert_eq!(asked[0].2, 512);
    assert!(
        e.posta
            .test_ai(None)
            .await
            .unwrap()
            .message
            .contains("on this Mac")
    );
}

#[tokio::test]
async fn apple_refuses_long_text_instead_of_cutting_it() {
    let (e, fake) = apple_env().await;
    let long = "word ".repeat(3000);
    let err = e.posta.ai_rewrite(rewrite(&long)).await.unwrap_err();
    assert_eq!(err.code(), "ai_apple_too_long");
    assert!(fake.asked.lock().unwrap().is_empty(), "nothing was sent");
    // The helper's own refusal (its exact token count) reads the same.
    *fake.answer.lock().unwrap() = Some(Err(posta_core::ai_apple::read_answer(
        &json!({"error": "tooLong"}),
    )
    .unwrap_err()));
    let err = e.posta.ai_rewrite(rewrite("medium")).await.unwrap_err();
    assert_eq!(err.code(), "ai_apple_too_long");
}

#[tokio::test]
async fn apple_unavailable_reasons_are_named() {
    let (e, fake) = apple_env().await;
    for (reason, code) in [
        (AppleUnavailable::DeviceNotEligible, "ai_apple_not_eligible"),
        (
            AppleUnavailable::AppleIntelligenceNotEnabled,
            "ai_apple_turned_off",
        ),
        (AppleUnavailable::ModelNotReady, "ai_apple_not_ready"),
        (AppleUnavailable::OsTooOld, "ai_apple_os_too_old"),
        (AppleUnavailable::NotInBuild, "ai_apple_not_in_build"),
    ] {
        *fake.status.lock().unwrap() = Some(AppleStatus::unavailable(reason));
        let st = e.posta.apple_ai_status().await;
        assert!(!st.available);
        assert_eq!(
            messages::recognise(st.message.as_deref().unwrap())
                .unwrap()
                .code,
            code
        );
        let err = e.posta.test_ai(None).await.unwrap_err();
        assert_eq!(err.code(), code);
    }
}

#[tokio::test]
async fn the_real_helper_is_missing_in_tests_and_says_so() {
    // No helper next to the test binary: on a Mac "not in this build",
    // elsewhere "not a Mac". Nothing is started.
    let st = posta_core::ai_apple::HelperBridge::locate().status().await;
    assert!(!st.available);
    if cfg!(target_os = "macos") {
        if std::env::var_os(posta_core::ai_apple::HELPER_ENV).is_none() {
            assert_eq!(st.reason, Some(AppleUnavailable::NotInBuild));
        }
    } else {
        assert_eq!(st.reason, Some(AppleUnavailable::NotMac));
    }
}

/// Builds the real helper with `swiftc` and asks Apple's model for one
/// word. Run by hand on a Mac with Apple Intelligence:
/// `cargo test -p posta-core --test ai_local -- --ignored --nocapture`.
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "needs a Mac with Apple Intelligence and Xcode's swiftc"]
async fn the_real_apple_model_answers() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("posta-apple-ai");
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src-tauri/apple-ai/main.swift");
    let ok = std::process::Command::new("xcrun")
        .args([
            "swiftc",
            "-O",
            "-swift-version",
            "5",
            "-Xlinker",
            "-weak_framework",
            "-Xlinker",
            "FoundationModels",
        ])
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .status()
        .unwrap()
        .success();
    assert!(ok, "swiftc failed");
    let bridge = posta_core::ai_apple::HelperBridge::at(out);
    let st = bridge.status().await;
    println!("status: {st:?}");
    if !st.available {
        println!("Apple Intelligence isn't available here; nothing more to try.");
        return;
    }
    let answer = bridge.respond("Reply with one word.", "Say OK", 16).await;
    println!("answer: {answer:?}");
    assert!(answer.is_ok());
}
