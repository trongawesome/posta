#![allow(dead_code)]

pub mod pinterest;
pub mod platform;
pub mod relay;
pub mod upload;
pub mod worker;

use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use posta_core::providers::mock::MockProvider;
use posta_core::*;
use serde_json::json;

pub struct Env {
    pub posta: Posta,
    pub mock: Arc<MockProvider>,
    pub clock: MockClock,
    pub dir: tempfile::TempDir,
}

pub fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap()
}

pub fn open_at(
    dir: &Path,
    clock: MockClock,
    mock: Arc<MockProvider>,
    config: SchedulerConfig,
) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(mock);
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config,
        },
    )
    .unwrap()
}

pub fn env_with(mock: MockProvider, config: SchedulerConfig) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(t0());
    let mock = Arc::new(mock);
    let posta = open_at(dir.path(), clock.clone(), mock.clone(), config);
    Env {
        posta,
        mock,
        clock,
        dir,
    }
}

pub fn env() -> Env {
    env_with(MockProvider::new(), SchedulerConfig::default())
}

impl Env {
    pub async fn channel(&self, name: &str) -> Channel {
        let mut f = Fields::new();
        f.insert("name".into(), json!(name));
        self.posta.add_channel("mock", f).await.unwrap()
    }

    pub async fn schedule(&self, channel: &str, text: &str, at: DateTime<Utc>) -> Post {
        self.posta
            .create_post(NewPost {
                channel_ids: vec![channel.into()],
                content: text.into(),
                publish_at: Some(at),
                mode: PostMode::Schedule,
                ..Default::default()
            })
            .await
            .unwrap()
            .remove(0)
    }

    pub async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    pub fn advance_min(&self, m: i64) {
        self.clock.advance(chrono::Duration::minutes(m));
    }
}
