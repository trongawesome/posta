//! A provider that talks to nothing. It records every publish and can be
//! told to fail with any error class. Registered only when
//! `POSTA_ENABLE_MOCK=1`, or explicitly by tests.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::{
    AccountDetails, Connected, OutgoingPost, PROVISIONAL, Provider, ProviderContext,
    ProviderError, Release, ReleaseCheck, RemotePost, ReplyTo, Secrets, field,
};
use crate::types::{AuthKind, FieldKind, FieldSpec, Fields, LiveEditInfo, PlatformPostsInfo, ProviderInfo};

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
    /// The account's posts on the "platform", newest first
    /// (`recent_posts`). Addition (0.18).
    platform: Mutex<Vec<RemotePost>>,
    listings: AtomicUsize,
    listing_cost: Mutex<Option<String>>,
    live_edit: AtomicBool,
    edits: Mutex<Vec<(String, String)>>,
    edit_answers: Mutex<VecDeque<Result<(), ProviderError>>>,
    provisional: AtomicBool,
    release_answers: Mutex<VecDeque<Result<ReleaseCheck, ProviderError>>>,
    release_checks: AtomicUsize,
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
            platform: Mutex::new(Vec::new()),
            listings: AtomicUsize::new(0),
            listing_cost: Mutex::new(None),
            live_edit: AtomicBool::new(true),
            edits: Mutex::new(Vec::new()),
            edit_answers: Mutex::new(VecDeque::new()),
            provisional: AtomicBool::new(false),
            release_answers: Mutex::new(VecDeque::new()),
            release_checks: AtomicUsize::new(0),
        }
    }

    /// The posts `recent_posts` lists, newest first.
    pub fn set_platform_posts(&self, posts: Vec<RemotePost>) {
        *self.platform.lock().unwrap() = posts;
    }

    /// How many times the posts were listed.
    pub fn listings(&self) -> usize {
        self.listings.load(Ordering::SeqCst)
    }

    /// Makes every listing "cost money" (as X): `platform_posts` gets this
    /// cost note.
    pub fn set_listing_cost(&self, note: Option<&str>) {
        *self.listing_cost.lock().unwrap() = note.map(String::from);
    }

    /// Whether live posts can be changed (default yes).
    pub fn set_live_edit(&self, on: bool) {
        self.live_edit.store(on, Ordering::SeqCst);
    }

    /// The answer of the next `edit_live` (default: done).
    pub fn push_edit_answer(&self, r: Result<(), ProviderError>) {
        self.edit_answers.lock().unwrap().push_back(r);
    }

    /// Live edits asked for: (release id, new text).
    pub fn edits(&self) -> Vec<(String, String)> {
        self.edits.lock().unwrap().clone()
    }

    /// Published posts get a provisional release (as TikTok's before
    /// moderation).
    pub fn set_provisional(&self, on: bool) {
        self.provisional.store(on, Ordering::SeqCst);
    }

    /// The answer of the next `resolve_release` (default: not yet).
    pub fn push_release_answer(&self, r: Result<ReleaseCheck, ProviderError>) {
        self.release_answers.lock().unwrap().push_back(r);
    }

    /// How many times a final id was asked for.
    pub fn release_checks(&self) -> usize {
        self.release_checks.load(Ordering::SeqCst)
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
        let mut meta = json!({ "postId": post.post_id });
        if self.provisional.load(Ordering::SeqCst) {
            meta[PROVISIONAL] = json!(true);
        }
        Ok(Release {
            id: format!("mock-{n}"),
            url: format!("https://mock.invalid/post/{n}"),
            meta,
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

    /// Characters; the core checks `max_length` (500).
    fn length_rule(&self) -> String {
        "Unicode characters (code points)".into()
    }

    fn text_length(&self, text: &str) -> usize {
        text.chars().count()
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
                // Tests pass "avatar" to stand in for the platform's picture link.
                avatar_url: fields.get("avatar").and_then(|v| v.as_str()).map(str::to_string),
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

    fn platform_posts(&self) -> PlatformPostsInfo {
        PlatformPostsInfo {
            available: true,
            cost_note: self.listing_cost.lock().unwrap().clone(),
            ..Default::default()
        }
    }

    async fn recent_posts(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        limit: usize,
    ) -> Result<Vec<RemotePost>, ProviderError> {
        self.listings.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .platform
            .lock()
            .unwrap()
            .iter()
            .take(limit)
            .cloned()
            .collect())
    }

    fn live_edit(&self) -> LiveEditInfo {
        if self.live_edit.load(Ordering::SeqCst) {
            LiveEditInfo {
                available: true,
                reason: None,
                replies: true,
            }
        } else {
            LiveEditInfo {
                available: false,
                reason: Some("Mock doesn't let apps change a post after it is published".into()),
                replies: false,
            }
        }
    }

    async fn edit_live(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        release: &Release,
        post: &OutgoingPost,
    ) -> Result<(), ProviderError> {
        self.edits
            .lock()
            .unwrap()
            .push((release.id.clone(), post.content.clone()));
        self.edit_answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(()))
    }

    async fn resolve_release(
        &self,
        _ctx: &ProviderContext,
        _secrets: &Secrets,
        _release: &Release,
        _settings: &Value,
    ) -> Result<ReleaseCheck, ProviderError> {
        self.release_checks.fetch_add(1, Ordering::SeqCst);
        self.release_answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(ReleaseCheck::NotYet))
    }
}
