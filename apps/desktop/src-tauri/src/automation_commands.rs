//! Tauri commands for automation (posta-core 0.11): feeds that become
//! posts, webhooks, the local HTTP API and media from a web address. Same
//! rules as `commands.rs`: one `args` object each, the work in [`ops`].

use posta_core::{
    Feed, FeedCheck, FeedInput, LocalApiChange, LocalApiStatus, Media, Posta, Reach, Webhook,
    WebhookDelivery, WebhookInput,
};
use serde::Deserialize;
use tauri::State;
use tokio::sync::watch;

use crate::commands::{message, CmdResult, IdArgs, NoArgs};

#[derive(Debug, Clone, Deserialize)]
pub struct SaveFeedArgs {
    pub feed: FeedInput,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveWebhookArgs {
    pub webhook: WebhookInput,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetLocalApiArgs {
    pub enabled: bool,
    /// Absent: keep the current port.
    #[serde(default)]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UrlArgs {
    pub url: String,
}

/// Starts the local HTTP API if the user turned it on, and stops it when
/// the app quits (`stop` turns true).
pub async fn run_local_api(posta: Posta, mut stop: watch::Receiver<bool>) {
    // A failure (port taken) is kept and shown in Settings.
    let _ = posta.apply_local_api().await;
    let _ = stop.wait_for(|v| *v).await;
    posta.stop_local_api().await;
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub async fn feeds(p: &Posta) -> CmdResult<Vec<Feed>> {
        p.feeds().await.map_err(message)
    }

    pub async fn save_feed(p: &Posta, a: SaveFeedArgs) -> CmdResult<Feed> {
        p.save_feed(a.feed).await.map_err(message)
    }

    pub async fn remove_feed(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.remove_feed(&a.id).await.map_err(message)
    }

    pub async fn check_feed(p: &Posta, a: IdArgs) -> CmdResult<FeedCheck> {
        p.check_feed(&a.id).await.map_err(message)
    }

    pub async fn webhooks(p: &Posta) -> CmdResult<Vec<Webhook>> {
        p.webhooks().await.map_err(message)
    }

    pub async fn save_webhook(p: &Posta, a: SaveWebhookArgs) -> CmdResult<Webhook> {
        p.save_webhook(a.webhook).await.map_err(message)
    }

    pub async fn remove_webhook(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.remove_webhook(&a.id).await.map_err(message)
    }

    pub async fn test_webhook(p: &Posta, a: IdArgs) -> CmdResult<WebhookDelivery> {
        p.test_webhook(&a.id).await.map_err(message)
    }

    pub async fn webhook_deliveries(p: &Posta, a: IdArgs) -> CmdResult<Vec<WebhookDelivery>> {
        p.webhook_deliveries(&a.id).await.map_err(message)
    }

    pub async fn local_api_status(p: &Posta) -> CmdResult<LocalApiStatus> {
        p.local_api_status().await.map_err(message)
    }

    pub async fn set_local_api(p: &Posta, a: SetLocalApiArgs) -> CmdResult<LocalApiChange> {
        p.set_local_api(a.enabled, a.port).await.map_err(message)
    }

    /// The new key, shown once.
    pub async fn regenerate_local_api_token(p: &Posta) -> CmdResult<String> {
        p.regenerate_local_api_token().await.map_err(message)
    }

    /// The person at the computer typed the address, so addresses on this
    /// computer and the local network are allowed (unlike the MCP server
    /// and the local HTTP API).
    pub async fn upload_media_from_url(p: &Posta, a: UrlArgs) -> CmdResult<Media> {
        p.upload_media_from_url(a.url.trim(), Reach::Any)
            .await
            .map_err(message)
    }
}

#[tauri::command]
pub async fn feeds(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<Feed>> {
    let _ = args;
    ops::feeds(&posta).await
}

#[tauri::command]
pub async fn save_feed(posta: State<'_, Posta>, args: SaveFeedArgs) -> CmdResult<Feed> {
    ops::save_feed(&posta, args).await
}

#[tauri::command]
pub async fn remove_feed(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::remove_feed(&posta, args).await
}

#[tauri::command]
pub async fn check_feed(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<FeedCheck> {
    ops::check_feed(&posta, args).await
}

#[tauri::command]
pub async fn webhooks(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<Webhook>> {
    let _ = args;
    ops::webhooks(&posta).await
}

#[tauri::command]
pub async fn save_webhook(posta: State<'_, Posta>, args: SaveWebhookArgs) -> CmdResult<Webhook> {
    ops::save_webhook(&posta, args).await
}

#[tauri::command]
pub async fn remove_webhook(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::remove_webhook(&posta, args).await
}

#[tauri::command]
pub async fn test_webhook(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<WebhookDelivery> {
    ops::test_webhook(&posta, args).await
}

#[tauri::command]
pub async fn webhook_deliveries(
    posta: State<'_, Posta>,
    args: IdArgs,
) -> CmdResult<Vec<WebhookDelivery>> {
    ops::webhook_deliveries(&posta, args).await
}

#[tauri::command]
pub async fn local_api_status(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<LocalApiStatus> {
    let _ = args;
    ops::local_api_status(&posta).await
}

#[tauri::command]
pub async fn set_local_api(
    posta: State<'_, Posta>,
    args: SetLocalApiArgs,
) -> CmdResult<LocalApiChange> {
    ops::set_local_api(&posta, args).await
}

#[tauri::command]
pub async fn regenerate_local_api_token(
    posta: State<'_, Posta>,
    args: NoArgs,
) -> CmdResult<String> {
    let _ = args;
    ops::regenerate_local_api_token(&posta).await
}

#[tauri::command]
pub async fn upload_media_from_url(posta: State<'_, Posta>, args: UrlArgs) -> CmdResult<Media> {
    ops::upload_media_from_url(&posta, args).await
}
