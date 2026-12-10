//! The shared HTTP helper's retry and classification rule.

use std::sync::Arc;
use std::time::Duration;

use posta_core::RecordingSleeper;
use posta_core::providers::ProviderError;
use posta_core::providers::http::{Classified, Effect, HttpClient, no_classifier};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> (HttpClient, RecordingSleeper) {
    let s = RecordingSleeper::new();
    (HttpClient::new(Arc::new(s.clone())), s)
}

async fn get(c: &HttpClient, url: &str, effect: Effect) -> Result<String, ProviderError> {
    c.send(effect, no_classifier, |h| h.get(url))
        .await
        .map(|r| r.text())
}

#[tokio::test]
async fn retries_429_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/x"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/x"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
        .mount(&server)
        .await;
    let (c, s) = client();
    let r = get(&c, &format!("{}/x", server.uri()), Effect::Safe).await;
    assert_eq!(r.unwrap(), "ok");
    assert_eq!(s.waits(), vec![Duration::from_secs(5); 2]);
}

#[tokio::test]
async fn gives_up_after_three_retries_with_bad_body() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500).set_body_string(r#"{"error":"boom"}"#))
        .expect(4)
        .mount(&server)
        .await;
    let (c, s) = client();
    let r = get(&c, &format!("{}/x", server.uri()), Effect::Safe).await;
    match r {
        Err(ProviderError::BadBody(m)) => assert!(m.contains("boom"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.waits().len(), 3);
}

// ------------------------------------------------- publish at most once

async fn publish_once_with(status: u16, effect: Effect) -> (Result<String, ProviderError>, usize) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(status).set_body_string(r#"{"error":"upstream"}"#))
        .mount(&server)
        .await;
    let (c, _) = client();
    let url = format!("{}/x", server.uri());
    let r = c
        .send(effect, no_classifier, |h| h.post(&url))
        .await
        .map(|r| r.text());
    (r, server.received_requests().await.unwrap().len())
}

#[tokio::test]
async fn publish_answered_with_a_5xx_is_unknown_and_never_sent_again() {
    for status in [500, 502, 503, 504, 599] {
        for effect in [Effect::Publish, Effect::PublishDeduplicated] {
            let (r, sent) = publish_once_with(status, effect).await;
            assert_eq!(sent, 1, "HTTP {status} {effect:?}: sent once");
            match r {
                Err(ProviderError::Unknown(m)) => {
                    assert!(m.contains(&format!("HTTP {status}")), "{m}")
                }
                other => panic!("HTTP {status} {effect:?}: {other:?}"),
            }
        }
    }
}

#[tokio::test]
async fn rate_limited_publish_is_refused_and_not_sent_again() {
    let (r, sent) = publish_once_with(429, Effect::Publish).await;
    assert_eq!(sent, 1);
    match r {
        Err(ProviderError::BadBody(m)) => {
            assert!(m.contains("Nothing was published"), "{m}");
            assert!(m.contains("429"), "{m}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn rate_limited_deduplicated_publish_is_sent_again() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
        .mount(&server)
        .await;
    let (c, s) = client();
    let url = format!("{}/x", server.uri());
    let r = c
        .send(Effect::PublishDeduplicated, no_classifier, |h| h.post(&url))
        .await;
    assert_eq!(r.unwrap().text(), "ok");
    assert_eq!(s.waits().len(), 1);
}

fn unclear(body: &str, _status: u16) -> Option<Classified> {
    body.contains("unknown error")
        .then(|| Classified::Unclear("the platform had an unknown error".into()))
}

#[tokio::test]
async fn unclear_answer_is_unknown_for_a_publish_and_retried_for_a_read() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_string("An unknown error occurred"))
        .mount(&server)
        .await;
    let (c, s) = client();
    let url = format!("{}/x", server.uri());
    let r = c.send(Effect::Publish, unclear, |h| h.post(&url)).await;
    assert!(matches!(r, Err(ProviderError::Unknown(_))), "{r:?}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert!(s.waits().is_empty());
    let r = c.send(Effect::Safe, unclear, |h| h.post(&url)).await;
    assert!(matches!(r, Err(ProviderError::BadBody(_))), "{r:?}");
    assert_eq!(server.received_requests().await.unwrap().len(), 5);
}

#[tokio::test]
async fn refusal_the_provider_recognises_is_sent_again_for_a_publish() {
    // LinkedIn's "Unable to obtain activity" (a 4xx classified `Retry`):
    // the platform refused it, so it is safe to send again.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_string("not ready"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201).set_body_string("ok"))
        .mount(&server)
        .await;
    fn refused(body: &str, _: u16) -> Option<Classified> {
        body.contains("not ready")
            .then(|| Classified::Retry("not ready yet".into()))
    }
    let (c, s) = client();
    let url = format!("{}/x", server.uri());
    let r = c.send(Effect::Publish, refused, |h| h.post(&url)).await;
    assert_eq!(r.unwrap().text(), "ok");
    assert_eq!(s.waits().len(), 1);
}

#[tokio::test]
async fn rate_limit_text_in_body_is_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(400).set_body_string("Rate limit hit"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(201).set_body_string("ok"))
        .mount(&server)
        .await;
    let (c, s) = client();
    assert_eq!(
        get(&c, &format!("{}/x", server.uri()), Effect::Safe)
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(s.waits().len(), 1);
}

#[tokio::test]
async fn status_401_is_refresh_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let (c, s) = client();
    let r = get(&c, &format!("{}/x", server.uri()), Effect::Safe).await;
    assert_eq!(r, Err(ProviderError::RefreshToken));
    assert!(s.waits().is_empty());
}

#[tokio::test]
async fn other_4xx_is_bad_body_with_platform_message() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(422).set_body_string(r#"{"error":"Text too long"}"#))
        .expect(1)
        .mount(&server)
        .await;
    let (c, _) = client();
    let r = get(&c, &format!("{}/x", server.uri()), Effect::Safe).await;
    assert_eq!(
        r,
        Err(ProviderError::BadBody("HTTP 422: Text too long".into()))
    );
}

fn classify(body: &str, status: u16) -> Option<Classified> {
    if body.contains("suspended") {
        return Some(Classified::Disconnect("suspended".into()));
    }
    if status == 503 {
        return Some(Classified::Retry("maintenance".into()));
    }
    if status == 500 {
        return Some(Classified::BadBody("classified 500".into()));
    }
    None
}

#[tokio::test]
async fn provider_classification() {
    let server = MockServer::start().await;
    Mock::given(path("/d"))
        .respond_with(ResponseTemplate::new(403).set_body_string("account suspended"))
        .mount(&server)
        .await;
    Mock::given(path("/r"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    Mock::given(path("/b"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    let (c, s) = client();
    let u = server.uri();
    let d = c
        .send(Effect::Safe, classify, |h| h.get(format!("{u}/d")))
        .await;
    assert_eq!(
        d.unwrap_err(),
        ProviderError::Disconnected("suspended".into())
    );
    let r = c
        .send(Effect::Safe, classify, |h| h.get(format!("{u}/r")))
        .await;
    match r.unwrap_err() {
        ProviderError::BadBody(m) => assert!(m.starts_with("maintenance"), "{m}"),
        e => panic!("{e:?}"),
    }
    assert_eq!(s.waits().len(), 3);
    // A 500 the provider classifies is not retried.
    let b = c
        .send(Effect::Safe, classify, |h| h.get(format!("{u}/b")))
        .await;
    assert_eq!(
        b.unwrap_err(),
        ProviderError::BadBody("classified 500".into())
    );
}

#[tokio::test]
async fn connection_refused_is_retryable_even_for_publish() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let (c, _) = client();
    let r = get(&c, &format!("http://127.0.0.1:{port}/x"), Effect::Publish).await;
    assert!(matches!(r, Err(ProviderError::Retryable(_))), "{r:?}");
}

#[tokio::test]
async fn timeout_after_sending_is_unknown_for_publish_only() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(3)))
        .mount(&server)
        .await;
    let (c, _) = client();
    let c = c.with_timeout(Duration::from_millis(300));
    let url = format!("{}/x", server.uri());
    let r = get(&c, &url, Effect::Publish).await;
    assert!(matches!(r, Err(ProviderError::Unknown(_))), "{r:?}");
    let r = get(&c, &url, Effect::Safe).await;
    assert!(matches!(r, Err(ProviderError::Retryable(_))), "{r:?}");
}
