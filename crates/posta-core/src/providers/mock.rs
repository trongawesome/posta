//! A provider that talks to nothing. It records every publish and can be
//! told to fail with any error class. Registered only when
//! `POSTA_ENABLE_MOCK=1`, or explicitly by tests.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;

use super::{
    AccountDetails, Connected, OutgoingPost, Provider, ProviderError, Release, ReplyTo, Secrets,
    field,
};
use crate::types::{AuthKind, FieldKind, FieldSpec, Fields, ProviderInfo};

/// What the next publish call does.
#[derive(Debug, Clone)]
pub enum MockBehavior {
    Succeed,
    Fail(ProviderError),
    /// Never returns (for timeout tests).
    Hang,
    /// Waits, then succeeds.
    Delay(Duration),
    Panic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MockCall {
    pub post_id: String,
    pub content: String,
    pub media: usize,
    /// Release id of the post this replies to, for thread replies.
    pub reply_to: Option<String>,
    pub thread_root: Option<String>,
    pub token: Option<String>,
}

pub struct MockProvider {
    id: String,
    queue: Mutex<VecDeque<MockBehavior>>,
    default_delay: Mutex<Option<Duration>>,
    calls: Mutex<Vec<MockCall>>,
    attempts: AtomicUsize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    max_concurrent: usize,
    refresh_ok: Mutex<bool>,
    refreshes: AtomicUsize,
}

impl Default for MockProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MockProvider {
    pub fn new() -> Self {
        Self::with_id("mock", 2)
    }

    pub fn with_id(id: &str, max_concurrent: usize) -> Self {
        Self {
            id: id.into(),
            queue: Mutex::new(VecDeque::new()),
            default_delay: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            attempts: AtomicUsize::new(0),
            in_flight: AtomicUsize::new(0),
            max_in_flight: AtomicUsize::new(0),
            max_concurrent,
            refresh_ok: Mutex::new(true),
            refreshes: AtomicUsize::new(0),
        }
    }

    /// Queues the behavior of the next publish/comment call.
    pub fn push(&self, b: MockBehavior) {
        self.queue.lock().unwrap().push_back(b);
    }

    pub fn fail_next(&self, e: ProviderError) {
        self.push(MockBehavior::Fail(e));
    }

    /// Every successful call waits this long first.
    pub fn set_default_delay(&self, d: Option<Duration>) {
        *self.default_delay.lock().unwrap() = d;
    }

    pub fn set_refresh_ok(&self, ok: bool) {
        *self.refresh_ok.lock().unwrap() = ok;
    }

    /// Successful publishes, in order.
    pub fn published(&self) -> Vec<MockCall> {
        self.calls.lock().unwrap().clone()
    }

    /// All publish/comment calls, successful or not.
    pub fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }

    pub fn refreshes(&self) -> usize {
        self.refreshes.load(Ordering::SeqCst)
    }

    pub fn max_in_flight(&self) -> usize {
        self.max_in_flight.load(Ordering::SeqCst)
    }

    async fn run(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply: Option<&ReplyTo>,
    ) -> Result<Release, ProviderError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(now, Ordering::SeqCst);
        struct Guard<'a>(&'a AtomicUsize);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let _g = Guard(&self.in_flight);

        let behavior = self
            .queue
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(MockBehavior::Succeed);
        let default_delay = *self.default_delay.lock().unwrap();
        match behavior {
            MockBehavior::Fail(e) => return Err(e),
            MockBehavior::Hang => std::future::pending::<()>().await,
            MockBehavior::Panic => panic!("mock provider panic"),
            MockBehavior::Delay(d) => tokio::time::sleep(d).await,
            MockBehavior::Succeed => {
                if let Some(d) = default_delay {
                    tokio::time::sleep(d).await;
                }
            }
        }
        let mut calls = self.calls.lock().unwrap();
        calls.push(MockCall {
            post_id: post.post_id.clone(),
            content: post.content.clone(),
            media: post.media.len(),
            reply_to: reply.map(|r| r.parent.id.clone()),
            thread_root: reply.map(|r| r.root.id.clone()),
            token: secrets
                .get("token")
                .and_then(|v| v.as_str())
                .map(String::from),
        });
        let n = calls.len();
        Ok(Release {
            id: format!("mock-{n}"),
            url: format!("https://mock.invalid/post/{n}"),
            meta: json!({ "postId": post.post_id }),
        })
    }
}

/// Registered only with `POSTA_ENABLE_MOCK=1`.
pub fn register(env: &super::ProviderEnv) -> Option<std::sync::Arc<dyn Provider>> {
    env.mock_enabled
        .then(|| std::sync::Arc::new(MockProvider::new()) as std::sync::Arc<dyn Provider>)
}

#[async_trait]
impl Provider for MockProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            name: "Mock (testing)".into(),
            auth_kind: AuthKind::Fields,
            fields: vec![FieldSpec::new(
                "name",
                "Account name",
                FieldKind::Text,
                Some("Any name; nothing is sent anywhere"),
            )],
            max_length: 500,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }

    fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    fn validate(&self, post: &OutgoingPost, _is_reply: bool) -> Result<(), String> {
        if post.content.chars().count() > 500 {
            return Err("Mock posts can be at most 500 characters".into());
        }
        Ok(())
    }

    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let name = field(fields, "name")?;
        let mut secrets = Secrets::new();
        secrets.insert("token".into(), json!(format!("mock-token-{name}")));
        Ok(Connected {
            account: AccountDetails {
                external_id: format!("mock:{name}"),
                name: name.into(),
                username: Some(name.to_lowercase()),
                avatar_url: None,
            },
            secrets,
        })
    }

    async fn refresh(&self, secrets: &Secrets) -> Result<Secrets, ProviderError> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        if !*self.refresh_ok.lock().unwrap() {
            return Err(ProviderError::Disconnected("mock refresh refused".into()));
        }
        let mut s = secrets.clone();
        s.insert(
            "token".into(),
            json!(format!("refreshed-{}", self.refreshes())),
        );
        Ok(s)
    }

    async fn publish(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<Release, ProviderError> {
        self.run(secrets, post, None).await
    }

    async fn comment(
        &self,
        secrets: &Secrets,
        post: &OutgoingPost,
        reply_to: &ReplyTo,
    ) -> Result<Release, ProviderError> {
        self.run(secrets, post, Some(reply_to)).await
    }
}
