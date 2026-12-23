//! A test platform that takes a post in pieces, one a second, and can hold
//! it until its time, as YouTube does. It talks to nothing. Registered only
//! with `POSTA_ENABLE_MOCK=1`: the CLI's tests use it, and it shows the app's
//! upload and held-post screens without an account.

use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{
    Abandoned, AccountDetails, Connected, HeldResult, HeldState, OutgoingPost, PendingCheck,
    Provider, ProviderContext, ProviderError, PublishResult, Release, Secrets, UploadProgress,
    field,
};
use crate::types::{AuthKind, FieldKind, FieldSpec, Fields, PlatformScheduling, ProviderInfo};

const PIECE: u64 = 8 * 1024 * 1024;

pub struct MockUpload;

/// Registered only with `POSTA_ENABLE_MOCK=1`.
pub fn register(env: &super::ProviderEnv) -> Option<std::sync::Arc<dyn Provider>> {
    env.mock_enabled
        .then(|| std::sync::Arc::new(MockUpload) as std::sync::Arc<dyn Provider>)
}

#[async_trait]
impl Provider for MockUpload {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "mock-upload".into(),
            name: "Mock uploads (testing)".into(),
            auth_kind: AuthKind::Fields,
            fields: vec![
                FieldSpec::new("name", "Account name", FieldKind::Text, None),
                FieldSpec::new(
                    "pieces",
                    "Pieces",
                    FieldKind::Text,
                    Some("How many seconds an upload takes"),
                ),
            ],
            max_length: 500,
            supports_media: true,
            ..Default::default()
        }
    }

    fn text_length(&self, text: &str) -> usize {
        text.chars().count()
    }

    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let name = field(fields, "name")?;
        let pieces: u64 = field(fields, "pieces")?.parse().unwrap_or(3);
        let mut secrets = Secrets::new();
        secrets.insert("pieces".into(), json!(pieces));
        Ok(Connected {
            account: AccountDetails {
                external_id: format!("mock-upload:{name}"),
                name: name.into(),
                username: None,
                avatar_url: None,
            },
            secrets,
        })
    }

    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        Some(PlatformScheduling {
            min_lead_minutes: 15,
            max_lead_minutes: 365 * 24 * 60,
        })
    }

    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        secrets: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        let pieces = secrets.get("pieces").and_then(Value::as_u64).unwrap_or(3);
        Ok(PublishResult::Pending(json!({
            "id": post.post_id,
            "sent": 0,
            "total": pieces * PIECE,
            "at": ctx.scheduled_for(),
        })))
    }

    fn pending_check_after(&self, _: &Value) -> Option<Duration> {
        Some(Duration::from_secs(1))
    }

    fn upload_progress(&self, p: &Value) -> Option<UploadProgress> {
        let (sent, total) = (p["sent"].as_u64()?, p["total"].as_u64()?);
        Some(UploadProgress {
            sent,
            total,
            may_exist: sent >= total,
        })
    }

    async fn check_status(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        p: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        Ok(if p["sent"].as_u64() < p["total"].as_u64() {
            PendingCheck::Ready(p.clone())
        } else {
            let id = p["id"].as_str().unwrap_or_default();
            PendingCheck::Completed(Release {
                id: id.into(),
                url: format!("https://mock.invalid/video/{id}"),
                meta: json!({}),
            })
        })
    }

    async fn finalize(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        p: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        let mut p = p.clone();
        p["sent"] = json!(p["sent"].as_u64().unwrap_or(0) + PIECE);
        Ok(PendingCheck::Pending(p))
    }

    async fn abandon_upload(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        _: &Value,
    ) -> Result<Abandoned, ProviderError> {
        Ok(Abandoned::Nothing)
    }

    fn manages_held(&self) -> bool {
        true
    }

    async fn change_held(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        held: &Release,
        _: &OutgoingPost,
        _: &OutgoingPost,
        _: Option<DateTime<Utc>>,
    ) -> Result<HeldResult, ProviderError> {
        Ok(HeldResult::Done(held.clone()))
    }

    async fn held_state(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        held: &Release,
    ) -> Result<HeldState, ProviderError> {
        Ok(HeldState::Public {
            release: held.clone(),
            at: None,
        })
    }

    async fn cancel_held(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        held: &Release,
    ) -> Result<HeldResult, ProviderError> {
        Ok(HeldResult::Done(held.clone()))
    }
}
