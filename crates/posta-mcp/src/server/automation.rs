//! Automation tools (Additions 0.11): media from a web address, and
//! read-only views of feeds and webhooks. Nothing here connects channels,
//! changes webhooks or reveals a secret: webhook addresses are shown as
//! scheme and host only, since an address can itself be a credential.

use posta_core::{FeedMode, Reach};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::tool;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{PostaServer, ToolResult, core_message, json_result, tool_error};
use crate::time;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MediaFromUrlArgs {
    /// http(s) address of an image or video on the public web.
    pub url: String,
}

/// `https://hooks.example.com/abc/secret` -> `https://hooks.example.com`.
fn site_only(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return "(not a web address)".into();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Drop any user:password@ part.
    let host = authority.rsplit('@').next().unwrap_or("");
    format!("{}://{host}", scheme.to_ascii_lowercase())
}

#[rmcp::tool_router(router = automation_router, vis = "pub(super)")]
impl PostaServer {
    /// Download an image or video from a public http(s) address into the
    /// media library; returns the media id to pass in mediaIds. Addresses on
    /// this computer or a private network are refused, as are pages that are
    /// not an image or video and files over 100 MB.
    #[tool(annotations(
        title = "Upload media from a URL",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    async fn upload_media_from_url(
        &self,
        Parameters(args): Parameters<MediaFromUrlArgs>,
    ) -> ToolResult {
        let m = match self
            .posta
            .upload_media_from_url(args.url.trim(), Reach::PublicOnly)
            .await
        {
            Ok(m) => m,
            Err(e) => return tool_error(core_message(&e)),
        };
        json_result(&json!({
            "id": m.id,
            "mime": m.mime,
            "size": m.size,
            "width": m.width,
            "height": m.height,
        }))
    }

    /// The RSS and Atom feeds Posta turns into posts (set up in the Posta
    /// app): address, channels, whether new items become drafts or are
    /// scheduled, and the last check.
    #[tool(annotations(title = "List feeds", read_only_hint = true, open_world_hint = false))]
    async fn list_feeds(&self) -> ToolResult {
        let feeds = match self.posta.feeds().await {
            Ok(f) => f,
            Err(e) => return tool_error(core_message(&e)),
        };
        let items: Vec<Value> = feeds
            .iter()
            .map(|f| {
                json!({
                    "id": f.id,
                    "title": f.title,
                    "url": f.url,
                    "channelIds": f.channel_ids,
                    "newItems": match f.mode {
                        FeedMode::Draft => "draft",
                        FeedMode::NextSlot => "scheduled at the next free slot",
                    },
                    "enabled": f.enabled,
                    "everyMinutes": f.interval_minutes,
                    "postsMade": f.posted_count,
                    "lastCheckedAt": f.checked_at.map(time::utc),
                    "problem": f.last_error,
                })
            })
            .collect();
        json_result(&json!({ "feeds": items }))
    }

    /// The webhooks Posta notifies when posts are published, fail or need
    /// attention (set up in the Posta app). Addresses are shown as site
    /// only; signing secrets are never shown.
    #[tool(annotations(
        title = "List webhooks",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_webhooks(&self) -> ToolResult {
        let hooks = match self.posta.webhooks().await {
            Ok(h) => h,
            Err(e) => return tool_error(core_message(&e)),
        };
        let items: Vec<Value> = hooks
            .iter()
            .map(|h| {
                json!({
                    "id": h.id,
                    "name": h.name,
                    "site": site_only(&h.url),
                    "events": h.events,
                    "channelIds": h.channel_ids,
                    "enabled": h.enabled,
                    "signed": h.has_secret,
                    "lastDelivery": h.last_delivery.as_ref().map(|d| json!({
                        "event": d.event,
                        "outcome": d.outcome,
                        "at": time::utc(d.created_at),
                    })),
                })
            })
            .collect();
        json_result(&json!({ "webhooks": items }))
    }
}

pub(super) fn router() -> ToolRouter<PostaServer> {
    PostaServer::automation_router()
}

#[cfg(test)]
mod tests {
    #[test]
    fn webhook_addresses_show_the_site_only() {
        assert_eq!(
            super::site_only("https://hooks.example.com/services/T0/B0/secret?x=1"),
            "https://hooks.example.com"
        );
        assert_eq!(
            super::site_only("http://user:pw@127.0.0.1:9000/h#f"),
            "http://127.0.0.1:9000"
        );
        assert_eq!(super::site_only("nonsense"), "(not a web address)");
    }
}
