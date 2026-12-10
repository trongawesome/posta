//! Outgoing webhooks: Posta tells another program when a post was
//! published, failed or needs attention.
//!
//! - Delivery never touches publishing: the scheduler records the post's
//!   outcome first, then starts deliveries in the background; a slow or
//!   failing receiver only fills the delivery log.
//! - Each delivery is a `POST` with a JSON body (see `docs/CONTRACT.md`),
//!   retried after [`WEBHOOK_RETRY_WAITS`] on network errors, timeouts,
//!   408, 429 and 5xx answers; other answers are final. Redirects are not
//!   followed.
//! - With a signing secret (kept in the keychain), `X-Posta-Signature` is
//!   `sha256=` and the hex HMAC-SHA256 of `<X-Posta-Timestamp>.<body>`.
//! - The log keeps the last [`MAX_DELIVERY_LOG`] deliveries per webhook:
//!   event, post, outcome, status code and a sentence. No bodies, no
//!   secrets.
//!
//! Differences from Postiz: Postiz sends the post on publish only, once,
//! without a signature or a log; it filters by channel, as here.

use std::time::Duration;

use chrono::Utc;
use reqwest::Method;
use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::fetch::{self, Limits, Reach};
use super::{Webhook, WebhookDelivery, WebhookEvent, WebhookInput};
use crate::db::ts;
use crate::types::Post;
use crate::{Error, Posta, Result};

/// Waits before the second, third and fourth attempt.
pub const WEBHOOK_RETRY_WAITS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(120),
];
/// Deliveries kept per webhook.
pub const MAX_DELIVERY_LOG: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(10);
const MIN_SECRET_LEN: usize = 16;

fn secret_key(id: &str) -> String {
    format!("webhook-secret-{id}")
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// The `X-Posta-Signature` value for `body` sent at `timestamp` (Unix
/// seconds): `sha256=<hex HMAC-SHA256 of "<timestamp>.<body>">`.
pub fn sign(secret: &str, timestamp: i64, body: &[u8]) -> String {
    let mut msg = format!("{timestamp}.").into_bytes();
    msg.extend_from_slice(body);
    format!(
        "sha256={}",
        hex::encode(hmac_sha256(secret.as_bytes(), &msg))
    )
}

const HOOK_COLS: &str =
    "id, name, url, events, channel_ids, enabled, has_secret, created_at, updated_at";
const DELIVERY_COLS: &str = "id, webhook_id, delivery_id, event, post_id, outcome, attempts, \
     status_code, message, created_at, finished_at";

fn time(s: Option<String>) -> Option<chrono::DateTime<Utc>> {
    s.and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
        .map(|d| d.with_timezone(&Utc))
}

fn hook_row(r: &Row) -> rusqlite::Result<Webhook> {
    Ok(Webhook {
        id: r.get(0)?,
        name: r.get(1)?,
        url: r.get(2)?,
        events: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
        channel_ids: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        enabled: r.get(5)?,
        has_secret: r.get(6)?,
        last_delivery: None,
        created_at: time(r.get(7)?).unwrap_or_default(),
        updated_at: time(r.get(8)?).unwrap_or_default(),
    })
}

fn delivery_row(r: &Row) -> rusqlite::Result<WebhookDelivery> {
    Ok(WebhookDelivery {
        id: r.get(0)?,
        webhook_id: r.get(1)?,
        delivery_id: r.get(2)?,
        event: r.get(3)?,
        post_id: r.get(4)?,
        outcome: r.get(5)?,
        attempts: r.get::<_, i64>(6)?.max(0) as u32,
        status_code: r.get::<_, Option<i64>>(7)?.map(|c| c as u16),
        message_coded: crate::messages::recognise_opt(r.get::<_, Option<String>>(8)?.as_deref()),
        message: r.get(8)?,
        created_at: time(r.get(9)?).unwrap_or_default(),
        finished_at: time(r.get(10)?),
    })
}

/// The JSON a receiver gets about a post.
fn post_body(p: &Post, channel: Option<&crate::Channel>) -> Value {
    json!({
        "id": p.id,
        "groupId": p.group_id,
        "parentId": p.parent_id,
        "channel": {
            "id": p.channel_id,
            "name": channel.map(|c| c.name.clone()),
            "platform": channel.map(|c| c.provider.clone()),
        },
        "content": p.content,
        "status": p.status.as_str(),
        "publishAt": p.publish_at,
        "publishedAt": p.published_at,
        "url": p.release_url,
        "error": p.error,
        "tags": p.tags,
    })
}

/// One attempt's result: delivered, or failed and whether to retry.
enum Attempt {
    Delivered(u16),
    Failed {
        status: Option<u16>,
        message: String,
        retry: bool,
    },
}

impl Posta {
    pub async fn webhooks(&self) -> Result<Vec<Webhook>> {
        let mut hooks = self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {HOOK_COLS} FROM webhooks ORDER BY created_at"
            ))?;
            let rows = st.query_map([], hook_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        for h in &mut hooks {
            h.last_delivery = self.webhook_deliveries(&h.id).await?.into_iter().next();
        }
        Ok(hooks)
    }

    pub async fn get_webhook(&self, id: &str) -> Result<Webhook> {
        let mut h = self.db(|c| {
            c.query_row(
                &format!("SELECT {HOOK_COLS} FROM webhooks WHERE id = ?1"),
                params![id],
                hook_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("webhook {id}")))
        })?;
        h.last_delivery = self.webhook_deliveries(id).await?.into_iter().next();
        Ok(h)
    }

    /// Adds (no `id`) or changes a webhook. The address must be `http(s)`;
    /// at least one event other than `test`. See [`WebhookInput::secret`].
    pub async fn save_webhook(&self, input: WebhookInput) -> Result<Webhook> {
        let url = fetch::check_url(&input.url)?.to_string();
        let mut events: Vec<WebhookEvent> = input
            .events
            .iter()
            .copied()
            .filter(|e| *e != WebhookEvent::Test)
            .collect();
        events.dedup();
        if events.is_empty() {
            return Err(Error::Invalid("pick at least one event to send".into()));
        }
        for cid in &input.channel_ids {
            self.get_channel(cid).await?;
        }
        let secret = match input.secret.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() && s.chars().count() < MIN_SECRET_LEN => {
                return Err(Error::Invalid(format!(
                    "the signing secret needs at least {MIN_SECRET_LEN} characters"
                )));
            }
            other => other.map(str::to_string),
        };
        let old = match &input.id {
            Some(id) => Some(self.get_webhook(id).await?),
            None => None,
        };
        let id = old
            .as_ref()
            .map(|o| o.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let name = match input.name.trim() {
            "" => fetch::check_url(&url)?
                .host_str()
                .unwrap_or("Webhook")
                .to_string(),
            n => n.chars().take(100).collect(),
        };
        // The keychain first: a webhook row never claims a secret it lacks.
        let has_secret = match &secret {
            None => old.as_ref().is_some_and(|o| o.has_secret),
            Some(s) if s.is_empty() => {
                self.inner.secrets.delete(&secret_key(&id))?;
                false
            }
            Some(s) => {
                let mut m = serde_json::Map::new();
                m.insert("secret".into(), Value::String(s.clone()));
                self.inner.secrets.set(&secret_key(&id), &m)?;
                true
            }
        };
        let now = ts(self.now());
        let enabled = input
            .enabled
            .unwrap_or_else(|| old.as_ref().is_none_or(|o| o.enabled));
        self.db(|c| {
            c.execute(
                "INSERT INTO webhooks (id, name, url, events, channel_ids, enabled, has_secret, \
                 created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8) \
                 ON CONFLICT(id) DO UPDATE SET name = ?2, url = ?3, events = ?4, \
                 channel_ids = ?5, enabled = ?6, has_secret = ?7, updated_at = ?8",
                params![
                    id,
                    name,
                    url,
                    serde_json::to_string(&events)?,
                    serde_json::to_string(&input.channel_ids)?,
                    enabled,
                    has_secret,
                    now
                ],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_webhook(&id).await
    }

    /// Removes a webhook, its secret and its log.
    pub async fn remove_webhook(&self, id: &str) -> Result<()> {
        self.get_webhook(id).await?;
        self.inner.secrets.delete(&secret_key(id))?;
        self.db(|c| {
            c.execute(
                "DELETE FROM webhook_deliveries WHERE webhook_id = ?1",
                params![id],
            )?;
            c.execute("DELETE FROM webhooks WHERE id = ?1", params![id])?;
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    /// The last deliveries of a webhook, newest first.
    pub async fn webhook_deliveries(&self, id: &str) -> Result<Vec<WebhookDelivery>> {
        self.db(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {DELIVERY_COLS} FROM webhook_deliveries WHERE webhook_id = ?1 \
                 ORDER BY id DESC LIMIT ?2"
            ))?;
            let rows = st.query_map(params![id, MAX_DELIVERY_LOG as i64], delivery_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Sends a `test` event once, without retries, and returns how it went
    /// ("Send test"). Works for a webhook that is turned off.
    pub async fn test_webhook(&self, id: &str) -> Result<WebhookDelivery> {
        let hook = self.get_webhook(id).await?;
        Ok(self.deliver(&hook, WebhookEvent::Test, None, false).await)
    }

    /// Waits for deliveries started in the background (tests, and the CLI
    /// before it exits).
    pub async fn flush_webhooks(&self) {
        loop {
            let pending: Vec<_> = self
                .inner
                .automation
                .deliveries
                .lock()
                .unwrap()
                .drain(..)
                .collect();
            if pending.is_empty() {
                return;
            }
            for h in pending {
                let _ = h.await;
            }
        }
    }

    /// Starts deliveries of `event` about `post_id` to the webhooks that
    /// want it. Returns at once; never fails (errors are logged).
    pub(crate) fn post_event(&self, post_id: &str, event: WebhookEvent) {
        let any: bool = self
            .db(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM webhooks WHERE enabled = 1)",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap_or(false);
        if !any {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let this = self.clone();
        let post_id = post_id.to_string();
        let task = rt.spawn(async move {
            if let Err(e) = this.send_event(&post_id, event).await {
                tracing::warn!("webhooks: {e}");
            }
        });
        let mut tasks = self.inner.automation.deliveries.lock().unwrap();
        tasks.retain(|t| !t.is_finished());
        tasks.push(task);
    }

    async fn send_event(&self, post_id: &str, event: WebhookEvent) -> Result<()> {
        let post = self.get_post(post_id).await?;
        let hooks = self.webhooks().await?;
        for hook in hooks.iter().filter(|h| {
            h.enabled
                && h.events.contains(&event)
                && (h.channel_ids.is_empty() || h.channel_ids.contains(&post.channel_id))
        }) {
            self.deliver(hook, event, Some(&post), true).await;
        }
        Ok(())
    }

    /// Delivers one event to one webhook, logging each attempt.
    async fn deliver(
        &self,
        hook: &Webhook,
        event: WebhookEvent,
        post: Option<&Post>,
        retries: bool,
    ) -> WebhookDelivery {
        let delivery_id = uuid::Uuid::new_v4().to_string();
        let channel = match post {
            Some(p) => self.get_channel(&p.channel_id).await.ok(),
            None => None,
        };
        let mut body = json!({
            "event": event.as_str(),
            "deliveryId": delivery_id,
            "sentAt": Utc::now(),
            "webhook": { "id": hook.id, "name": hook.name },
            "post": post.map(|p| post_body(p, channel.as_ref())),
        });
        if event == WebhookEvent::Test {
            body["message"] = json!("This is a test from Posta. Your webhook works.");
        }
        let body = serde_json::to_vec(&body).unwrap_or_default();
        let secret = if hook.has_secret {
            self.inner
                .secrets
                .get(&secret_key(&hook.id))
                .ok()
                .flatten()
                .and_then(|m| m.get("secret").and_then(Value::as_str).map(str::to_string))
        } else {
            None
        };
        let row = self.log_delivery(hook, &delivery_id, event, post.map(|p| p.id.as_str()));
        let waits: &[Duration] = if retries { &WEBHOOK_RETRY_WAITS } else { &[] };
        let mut attempt = 0;
        loop {
            attempt += 1;
            let now = Utc::now().timestamp();
            let mut headers = vec![
                ("Content-Type", "application/json".to_string()),
                ("X-Posta-Event", event.as_str().to_string()),
                ("X-Posta-Delivery", delivery_id.clone()),
                ("X-Posta-Timestamp", now.to_string()),
            ];
            if let Some(s) = &secret {
                headers.push(("X-Posta-Signature", sign(s, now, &body)));
            }
            let result = fetch::request(
                Method::POST,
                &hook.url,
                &headers,
                Some(body.clone()),
                &Limits {
                    max_bytes: 64 * 1024,
                    timeout: TIMEOUT,
                    reach: Reach::Any,
                    follow_redirects: false,
                },
            )
            .await;
            let outcome = match result {
                Ok(r) if (200..300).contains(&r.status) => Attempt::Delivered(r.status),
                Ok(r) => Attempt::Failed {
                    status: Some(r.status),
                    message: crate::messages::Msg::WebhookStatus {
                        status: r.status.into(),
                    }
                    .to_string(),
                    retry: r.status >= 500 || r.status == 408 || r.status == 429,
                },
                Err(e) => Attempt::Failed {
                    status: None,
                    message: e.to_string(),
                    retry: true,
                },
            };
            let wait = match &outcome {
                Attempt::Failed { retry: true, .. } => waits.get(attempt - 1).copied(),
                _ => None,
            };
            let (state, status, message) = match &outcome {
                Attempt::Delivered(s) => ("delivered", Some(*s), None),
                Attempt::Failed {
                    status, message, ..
                } => (
                    if wait.is_some() { "sending" } else { "failed" },
                    *status,
                    Some(if wait.is_some() {
                        format!("{message} Trying again.")
                    } else {
                        message.clone()
                    }),
                ),
            };
            self.update_delivery(row, state, attempt as u32, status, message.as_deref());
            match wait {
                Some(w) => self.automation_sleeper().sleep(w).await,
                None => break,
            }
        }
        self.db(|c| {
            c.query_row(
                &format!("SELECT {DELIVERY_COLS} FROM webhook_deliveries WHERE id = ?1"),
                params![row],
                delivery_row,
            )
            .optional()
            .map_err(Into::into)
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| WebhookDelivery {
            id: row,
            webhook_id: hook.id.clone(),
            delivery_id,
            event: event.as_str().into(),
            post_id: post.map(|p| p.id.clone()),
            outcome: "failed".into(),
            attempts: attempt as u32,
            status_code: None,
            message: Some(crate::messages::Msg::DeliveryLogUnreadable.to_string()),
            message_coded: Some(crate::messages::Msg::DeliveryLogUnreadable.coded()),
            created_at: Utc::now(),
            finished_at: None,
        })
    }

    fn log_delivery(
        &self,
        hook: &Webhook,
        delivery_id: &str,
        event: WebhookEvent,
        post_id: Option<&str>,
    ) -> i64 {
        let now = ts(self.now());
        let r = self.db(|c| {
            c.execute(
                "INSERT INTO webhook_deliveries (webhook_id, delivery_id, event, post_id, outcome, \
                 created_at) VALUES (?1, ?2, ?3, ?4, 'sending', ?5)",
                params![hook.id, delivery_id, event.as_str(), post_id, now],
            )?;
            let id = c.last_insert_rowid();
            c.execute(
                "DELETE FROM webhook_deliveries WHERE webhook_id = ?1 AND id NOT IN \
                 (SELECT id FROM webhook_deliveries WHERE webhook_id = ?1 ORDER BY id DESC LIMIT ?2)",
                params![hook.id, MAX_DELIVERY_LOG as i64],
            )?;
            Ok(id)
        });
        self.changed();
        r.unwrap_or(0)
    }

    fn update_delivery(
        &self,
        row: i64,
        outcome: &str,
        attempts: u32,
        status: Option<u16>,
        message: Option<&str>,
    ) {
        let now = ts(self.now());
        let finished = (outcome != "sending").then_some(now);
        // What the receiver answered: kept through a busy database. A
        // delivery is never sent again from its log row, so a row that
        // still can't be saved only stays "sending" in the log (and the
        // failure is logged).
        let _ = self.db_record(
            &format!("webhook delivery {row}: its outcome ({outcome})"),
            |c| {
                c.execute(
                    "UPDATE webhook_deliveries SET outcome = ?2, attempts = ?3, status_code = ?4, \
                 message = ?5, finished_at = ?6 WHERE id = ?1",
                    params![row, outcome, attempts, status, message, finished],
                )?;
                Ok(())
            },
        );
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231 test case 2 and a key longer than a block (case 6).
    #[test]
    fn hmac_matches_rfc_4231() {
        assert_eq!(
            hex::encode(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex::encode(hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn signature_covers_timestamp_and_body() {
        let a = sign("0123456789abcdef", 1, b"{}");
        assert!(a.starts_with("sha256="));
        assert_ne!(a, sign("0123456789abcdef", 2, b"{}"));
        assert_ne!(a, sign("0123456789abcdef", 1, b"{ }"));
    }
}
