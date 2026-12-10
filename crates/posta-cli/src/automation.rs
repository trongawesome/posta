//! `posta feeds`, `posta webhooks` and `posta media add-url` (Additions
//! 0.11). The webhook signing secret is read from `POSTA_WEBHOOK_SECRET`
//! or stdin, never a flag, and never printed.

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use posta_core::{
    Feed, FeedInput, FeedMode, Posta, Reach, Webhook, WebhookDelivery, WebhookEvent, WebhookInput,
};

use crate::{Out, deleted, fmt_time};

#[derive(Subcommand)]
pub enum FeedsCmd {
    List,
    /// Post new items of an RSS or Atom feed. Items already in the feed
    /// are not posted; new ones become drafts unless --schedule.
    Add {
        url: String,
        /// Channel id to post to, repeatable.
        #[arg(long = "channel", required = true)]
        channels: Vec<String>,
        /// Text of each post, with {title}, {link} and {summary}.
        #[arg(long)]
        template: Option<String>,
        /// Schedule new items at the channels' next free time slot.
        #[arg(long)]
        schedule: bool,
        /// Minutes between checks (15 to 1440, default 60).
        #[arg(long)]
        every: Option<u32>,
    },
    /// Check a feed now.
    Check {
        id: String,
    },
    /// Turn a feed off or on.
    Pause {
        id: String,
    },
    Resume {
        id: String,
    },
    Remove {
        id: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum EventArg {
    Published,
    Failed,
    NeedsAttention,
}

impl From<EventArg> for WebhookEvent {
    fn from(e: EventArg) -> Self {
        match e {
            EventArg::Published => WebhookEvent::PostPublished,
            EventArg::Failed => WebhookEvent::PostFailed,
            EventArg::NeedsAttention => WebhookEvent::PostNeedsAttention,
        }
    }
}

#[derive(Subcommand)]
pub enum WebhooksCmd {
    List,
    /// Send events to an address. With --secret-from-stdin (or
    /// POSTA_WEBHOOK_SECRET) each request is signed (X-Posta-Signature).
    Add {
        url: String,
        /// Repeatable; default: all three.
        #[arg(long = "event", value_enum)]
        events: Vec<EventArg>,
        /// Only posts on this channel, repeatable; default: every channel.
        #[arg(long = "channel")]
        channels: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        /// Read the signing secret from the first line of stdin.
        #[arg(long)]
        secret_from_stdin: bool,
    },
    /// Send a test event now and show how it went.
    Test {
        id: String,
    },
    /// The last deliveries.
    Log {
        id: String,
    },
    Remove {
        id: String,
    },
}

fn feed_line(f: &Feed) -> String {
    let mut s = format!(
        "{}  {:<4} {:<9} every {} min  {}",
        f.id,
        if f.enabled { "on" } else { "off" },
        match f.mode {
            FeedMode::Draft => "drafts",
            FeedMode::NextSlot => "next slot",
        },
        f.interval_minutes,
        f.url
    );
    if let Some(e) = &f.last_error {
        s.push_str(&format!("\n    {e}"));
    }
    if let Some(n) = &f.note {
        s.push_str(&format!("\n    {n}"));
    }
    s
}

fn hook_line(h: &Webhook) -> String {
    let events: Vec<&str> = h.events.iter().map(|e| e.as_str()).collect();
    format!(
        "{}  {:<4} {}  {}{}",
        h.id,
        if h.enabled { "on" } else { "off" },
        h.url,
        events.join(","),
        if h.has_secret { "  signed" } else { "" }
    )
}

fn delivery_line(d: &WebhookDelivery) -> String {
    format!(
        "{}  {:<20} {:<9} tries {}  {}{}",
        fmt_time(Some(d.created_at)),
        d.event,
        d.outcome,
        d.attempts,
        d.status_code.map(|c| c.to_string()).unwrap_or_default(),
        d.message
            .as_ref()
            .map(|m| format!("  {m}"))
            .unwrap_or_default()
    )
}

async fn set_enabled(posta: &Posta, id: &str, on: bool) -> Result<Feed> {
    let f = posta.get_feed(id).await?;
    Ok(posta
        .save_feed(FeedInput {
            id: Some(f.id),
            url: f.url,
            channel_ids: f.channel_ids,
            template: Some(f.template),
            mode: f.mode,
            enabled: Some(on),
            interval_minutes: Some(f.interval_minutes),
        })
        .await?)
}

pub async fn run_feeds(posta: &Posta, out: &Out, cmd: FeedsCmd) -> Result<()> {
    match cmd {
        FeedsCmd::List => {
            let fs = posta.feeds().await?;
            out.print(&fs, || {
                fs.iter().map(feed_line).collect::<Vec<_>>().join("\n")
            })
        }
        FeedsCmd::Add {
            url,
            channels,
            template,
            schedule,
            every,
        } => {
            let f = posta
                .save_feed(FeedInput {
                    url,
                    channel_ids: channels,
                    template,
                    mode: if schedule {
                        FeedMode::NextSlot
                    } else {
                        FeedMode::Draft
                    },
                    interval_minutes: every,
                    ..Default::default()
                })
                .await?;
            out.print(&f, || {
                format!(
                    "{}\nItems already in “{}” are not posted; new ones will be.",
                    feed_line(&f),
                    f.title
                )
            })
        }
        FeedsCmd::Check { id } => {
            let c = posta.check_feed(&id).await?;
            out.print(&c, || {
                if c.not_modified {
                    "The feed has not changed.".to_string()
                } else {
                    format!(
                        "{} new item(s), {} post(s) made, {} skipped.",
                        c.new_items,
                        c.posts.len(),
                        c.skipped
                    )
                }
            })
        }
        FeedsCmd::Pause { id } => {
            let f = set_enabled(posta, &id, false).await?;
            out.print(&f, || feed_line(&f))
        }
        FeedsCmd::Resume { id } => {
            let f = set_enabled(posta, &id, true).await?;
            out.print(&f, || feed_line(&f))
        }
        FeedsCmd::Remove { id } => {
            posta.remove_feed(&id).await?;
            deleted(out, &id)
        }
    }
}

pub async fn run_webhooks(posta: &Posta, out: &Out, cmd: WebhooksCmd) -> Result<()> {
    match cmd {
        WebhooksCmd::List => {
            let hs = posta.webhooks().await?;
            out.print(&hs, || {
                hs.iter().map(hook_line).collect::<Vec<_>>().join("\n")
            })
        }
        WebhooksCmd::Add {
            url,
            events,
            channels,
            name,
            secret_from_stdin,
        } => {
            let secret = if secret_from_stdin {
                let mut s = String::new();
                std::io::stdin().read_line(&mut s)?;
                let s = s.trim().to_string();
                if s.is_empty() {
                    bail!("no secret on stdin");
                }
                Some(s)
            } else {
                std::env::var("POSTA_WEBHOOK_SECRET")
                    .ok()
                    .filter(|s| !s.is_empty())
            };
            let events: Vec<WebhookEvent> = if events.is_empty() {
                vec![
                    WebhookEvent::PostPublished,
                    WebhookEvent::PostFailed,
                    WebhookEvent::PostNeedsAttention,
                ]
            } else {
                events.into_iter().map(Into::into).collect()
            };
            let h = posta
                .save_webhook(WebhookInput {
                    name: name.unwrap_or_default(),
                    url,
                    events,
                    channel_ids: channels,
                    secret,
                    ..Default::default()
                })
                .await?;
            out.print(&h, || hook_line(&h))
        }
        WebhooksCmd::Test { id } => {
            let d = posta.test_webhook(&id).await?;
            out.print(&d, || delivery_line(&d))?;
            if d.outcome != "delivered" {
                bail!("the test was not delivered");
            }
            Ok(())
        }
        WebhooksCmd::Log { id } => {
            let ds = posta.webhook_deliveries(&id).await?;
            out.print(&ds, || {
                ds.iter().map(delivery_line).collect::<Vec<_>>().join("\n")
            })
        }
        WebhooksCmd::Remove { id } => {
            posta.remove_webhook(&id).await?;
            deleted(out, &id)
        }
    }
}

/// `posta media add-url <url>`: addresses on this computer or a private
/// network only with `--allow-local`.
pub async fn add_url(posta: &Posta, out: &Out, url: &str, allow_local: bool) -> Result<()> {
    let reach = if allow_local {
        Reach::Any
    } else {
        Reach::PublicOnly
    };
    let m = posta.upload_media_from_url(url, reach).await?;
    out.print(&m, || format!("{}  {}  {} bytes", m.id, m.mime, m.size))
}
