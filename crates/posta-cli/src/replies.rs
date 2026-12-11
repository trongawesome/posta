//! `posta replies` (Additions 0.23): keyword replies to Instagram comments.
//! The checks run in the scheduler (`posta daemon` or the app);
//! `posta replies run` does one round now.

use anyhow::Result;
use clap::Subcommand;
use posta_core::{Posta, ReplyActivity, ReplyQuery, ReplyRule, ReplyRuleInput};

use crate::{Out, deleted, fmt_time};

#[derive(Subcommand)]
pub enum RepliesCmd {
    /// Rules, of one channel or all, in the order they are tried.
    Rules {
        #[arg(long)]
        channel: Option<String>,
    },
    /// Add a rule (at the end of the channel's list), or change one with
    /// `--id`. A comment with any of the keywords, as whole words, gets the
    /// reply, publicly. Only comments made from now on are answered.
    Set {
        channel: String,
        /// Keywords, separated by commas; may be repeated.
        #[arg(long = "keywords", required = true)]
        keywords: Vec<String>,
        /// The reply (plain text).
        #[arg(long)]
        reply: String,
        /// The rule to change.
        #[arg(long)]
        id: Option<String>,
        /// Save it turned off.
        #[arg(long)]
        off: bool,
    },
    /// Remove a rule (its replies not sent yet are cancelled).
    Remove { id: String },
    /// Replies, newest first.
    Activity {
        #[arg(long)]
        channel: Option<String>,
        /// Only replies still to be sent.
        #[arg(long)]
        open: bool,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Check comments and send the replies that are due now.
    Run,
    /// Answer a channel's comments from your relay, also while this
    /// computer is off (`on`), or only from this computer again (`off`);
    /// `status` says who answers now.
    Relay {
        #[command(subcommand)]
        cmd: RelayCmd,
    },
}

#[derive(Subcommand)]
pub enum RelayCmd {
    /// The relay answers the channel's comments with its rules. The
    /// channel's sign-in and rules are kept, encrypted, in your own
    /// Cloudflare account until you turn this off.
    On { channel: String },
    /// This computer answers again; the relay deletes the sign-in and rules.
    Off { channel: String },
    /// Who answers the channel's comments now.
    Status { channel: String },
}

fn relay_line(r: &posta_core::ReplyRelay) -> String {
    let who = match r.answerer.as_str() {
        "relay" => "your relay",
        "handing" => "being handed to your relay",
        _ => "this computer",
    };
    let mut s = format!(
        "channel {}: answered by {who} (\"also while this computer is off\" is {})",
        r.channel_id,
        if r.wanted { "on" } else { "off" }
    );
    if let Some(m) = r.message.as_ref().or(r.reason.as_ref()) {
        s.push_str(&format!("\n    {m}"));
    }
    s
}

fn rule_line(r: &ReplyRule) -> String {
    format!(
        "{}  {:<3} #{}  channel {}\n    when a comment says {}\n    reply “{}”",
        r.id,
        if r.enabled { "on" } else { "off" },
        r.position + 1,
        r.channel_id,
        r.keywords
            .iter()
            .map(|k| format!("“{k}”"))
            .collect::<Vec<_>>()
            .join(" or "),
        r.reply
    )
}

fn activity_line(a: &ReplyActivity) -> String {
    let mut s = format!(
        "{}  {:<9} @{}  {}",
        a.id,
        a.state.as_str(),
        a.author.as_deref().unwrap_or("?"),
        fmt_time(a.commented_at)
    );
    if let Some(t) = &a.comment_text {
        s.push_str(&format!("\n    comment “{t}”"));
    }
    s.push_str(&format!("\n    reply “{}”", a.reply));
    if let Some(u) = &a.media_url {
        s.push_str(&format!("\n    {u}"));
    }
    if let Some(m) = &a.message {
        s.push_str(&format!("\n    {m}"));
    }
    s
}

pub async fn run(posta: &Posta, out: &Out, cmd: RepliesCmd) -> Result<()> {
    match cmd {
        RepliesCmd::Rules { channel } => {
            let rs = posta.reply_rules(channel.as_deref())?;
            out.print(&rs, || {
                if rs.is_empty() {
                    "No rules.".into()
                } else {
                    rs.iter().map(rule_line).collect::<Vec<_>>().join("\n")
                }
            })
        }
        RepliesCmd::Set {
            channel,
            keywords,
            reply,
            id,
            off,
        } => {
            let keywords = keywords
                .iter()
                .flat_map(|k| k.split(','))
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect();
            let r = posta
                .save_reply_rule(ReplyRuleInput {
                    id,
                    channel_id: channel,
                    keywords,
                    reply,
                    enabled: Some(!off),
                })
                .await?;
            out.print(&r, || {
                format!(
                    "{}\nComments made from now on are answered while Posta runs.",
                    rule_line(&r)
                )
            })
        }
        RepliesCmd::Remove { id } => {
            posta.remove_reply_rule(&id).await?;
            deleted(out, &id)
        }
        RepliesCmd::Activity {
            channel,
            open,
            limit,
        } => {
            let a = posta.reply_activity(&ReplyQuery {
                channel_id: channel,
                open_only: open,
                limit,
            })?;
            out.print(&a, || {
                if a.is_empty() {
                    "Nothing yet.".into()
                } else {
                    a.iter().map(activity_line).collect::<Vec<_>>().join("\n")
                }
            })
        }
        RepliesCmd::Relay { cmd } => {
            let r = match cmd {
                RelayCmd::On { channel } => posta.set_reply_relay(&channel, true).await?,
                RelayCmd::Off { channel } => posta.set_reply_relay(&channel, false).await?,
                RelayCmd::Status { channel } => posta.reply_relay(&channel).await?,
            };
            out.print(&r, || relay_line(&r))
        }
        RepliesCmd::Run => {
            let r = posta.run_replies_once().await?;
            out.print(&r, || {
                format!(
                    "{} channel(s) checked, {} new comment(s), {} reply(ies) queued, {} sent.",
                    r.checked, r.seen, r.queued, r.sent
                )
            })
        }
    }
}
