//! `posta plugs` (Additions 0.16): like rules per channel and the actions
//! that follow posts. The checks and actions run in the scheduler
//! (`posta daemon` or the app); `posta plugs run` does one round now.

use anyhow::Result;
use clap::{Subcommand, ValueEnum};
use posta_core::{PlugActivity, PlugKind, PlugQuery, PlugRule, PlugRuleInput, Posta};

use crate::{Out, deleted, fmt_time};

#[derive(Clone, Copy, ValueEnum)]
pub enum RuleKind {
    Repost,
    Reply,
}

impl From<RuleKind> for PlugKind {
    fn from(k: RuleKind) -> Self {
        match k {
            RuleKind::Repost => PlugKind::Repost,
            RuleKind::Reply => PlugKind::Reply,
        }
    }
}

#[derive(Subcommand)]
pub enum PlugsCmd {
    /// Which platforms offer which plugs.
    Support,
    /// Like rules, of one channel or all.
    Rules {
        #[arg(long)]
        channel: Option<String>,
    },
    /// Repost or reply once a post of the channel has enough likes. One
    /// rule per channel and action: setting it again changes it.
    Set {
        channel: String,
        #[arg(value_enum)]
        action: RuleKind,
        /// Likes needed.
        #[arg(long)]
        likes: u32,
        /// The reply's text (for `reply`).
        #[arg(long)]
        text: Option<String>,
        /// Save it turned off.
        #[arg(long)]
        off: bool,
    },
    /// Remove a rule (checks under way are cancelled).
    Remove { id: String },
    /// Actions, planned, under way or past.
    Activity {
        #[arg(long)]
        channel: Option<String>,
        #[arg(long)]
        post: Option<String>,
        /// Only actions still to happen.
        #[arg(long)]
        open: bool,
    },
    /// Cancel an action that was not sent.
    Cancel { id: String },
    /// Check likes and send what is due now.
    Run,
}

fn rule_line(r: &PlugRule) -> String {
    let mut s = format!(
        "{}  {:<6} {:<3} at {} likes  channel {}",
        r.id,
        r.plug.as_str(),
        if r.enabled { "on" } else { "off" },
        r.likes,
        r.channel_id
    );
    if let Some(t) = &r.text {
        s.push_str(&format!("\n    “{t}”"));
    }
    s
}

fn activity_line(a: &PlugActivity) -> String {
    let what = match a.source {
        posta_core::PlugSource::Likes => {
            format!("{} at {} likes", a.plug.as_str(), a.threshold.unwrap_or(0))
        }
        posta_core::PlugSource::Post => {
            format!("{} by {}", a.plug.as_str(), a.channel_id)
        }
    };
    let id = if a.id.is_empty() { "(planned)" } else { &a.id };
    let mut s = format!(
        "{id}  {:<9} {what}  post {}  next {}",
        a.state.as_str(),
        a.post_id,
        fmt_time(a.next_at)
    );
    if let Some(n) = a.likes {
        s.push_str(&format!(
            "  {n} likes, check {} of {}",
            a.checks, a.max_checks
        ));
    }
    if let Some(m) = &a.message {
        s.push_str(&format!("\n    {m}"));
    }
    if let Some(u) = &a.result_url {
        s.push_str(&format!("\n    {u}"));
    }
    s
}

pub async fn run(posta: &Posta, out: &Out, cmd: PlugsCmd) -> Result<()> {
    match cmd {
        PlugsCmd::Support => {
            let s = posta.plug_support();
            out.print(&s, || {
                s.iter()
                    .map(|p| {
                        let mut what = Vec::new();
                        if p.caps.like_repost {
                            what.push("repost after likes");
                        }
                        if p.caps.like_reply {
                            what.push("reply after likes");
                        }
                        if p.caps.others_repost {
                            what.push("other accounts repost");
                        }
                        if p.caps.others_comment {
                            what.push("other accounts comment");
                        }
                        let mut line = format!("{:<10} {}", p.provider, what.join(", "));
                        if let Some(c) = &p.caps.read_cost {
                            line.push_str(&format!("\n    {c}."));
                        }
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        }
        PlugsCmd::Rules { channel } => {
            let rs = posta.plug_rules(channel.as_deref())?;
            out.print(&rs, || {
                if rs.is_empty() {
                    "No rules.".into()
                } else {
                    rs.iter().map(rule_line).collect::<Vec<_>>().join("\n")
                }
            })
        }
        PlugsCmd::Set {
            channel,
            action,
            likes,
            text,
            off,
        } => {
            let r = posta
                .save_plug_rule(PlugRuleInput {
                    channel_id: channel,
                    plug: action.into(),
                    likes,
                    text,
                    enabled: Some(!off),
                })
                .await?;
            out.print(&r, || {
                format!(
                    "{}\nPosts published from now on are checked while Posta runs.",
                    rule_line(&r)
                )
            })
        }
        PlugsCmd::Remove { id } => {
            posta.remove_plug_rule(&id)?;
            deleted(out, &id)
        }
        PlugsCmd::Activity {
            channel,
            post,
            open,
        } => {
            let a = match &post {
                Some(p) if channel.is_none() && !open => posta.post_plugs(p).await?,
                _ => posta.plug_activity(&PlugQuery {
                    channel_id: channel,
                    post_id: post,
                    open_only: open,
                    limit: None,
                })?,
            };
            out.print(&a, || {
                if a.is_empty() {
                    "Nothing yet.".into()
                } else {
                    a.iter().map(activity_line).collect::<Vec<_>>().join("\n")
                }
            })
        }
        PlugsCmd::Cancel { id } => {
            let a = posta.cancel_plug(&id)?;
            out.print(&a, || activity_line(&a))
        }
        PlugsCmd::Run => {
            let r = posta.run_plugs_once().await?;
            out.print(&r, || {
                format!("{} post(s) checked, {} action(s) sent.", r.checked, r.sent)
            })
        }
    }
}
