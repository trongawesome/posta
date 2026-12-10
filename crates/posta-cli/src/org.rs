//! `posta channels rename|picture|slots|group|next-slot` and `posta groups`:
//! organizing channels (posta-core 0.5).

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Subcommand;
use posta_core::channel_org::{format_slot, parse_slot};
use posta_core::{Channel, Posta};

use crate::Out;

#[derive(Subcommand)]
pub enum OrgCmd {
    /// Show a channel under another name in Posta (the platform is not told):
    /// `posta channels rename <id> "Client feed"`, or `--reset`.
    Rename {
        id: String,
        name: Option<String>,
        /// Use the platform's name again.
        #[arg(long, conflicts_with = "name")]
        reset: bool,
    },
    /// Show a picture for a channel in Posta: `posta channels picture <id> logo.png`, or `--reset`.
    Picture {
        id: String,
        path: Option<PathBuf>,
        /// Use the platform's picture again.
        #[arg(long, conflicts_with = "path")]
        reset: bool,
    },
    /// Show or set a channel's preferred posting times, in Posta's time
    /// zone (`posta settings timezone`): `posta channels slots <id> 09:00 12:30 17:00`.
    Slots {
        id: String,
        /// Times of day, HH:MM. None: show the current ones.
        times: Vec<String>,
        /// Go back to the defaults (02:00, 06:40, 11:40).
        #[arg(long, conflicts_with_all = ["times", "clear"])]
        reset: bool,
        /// Remove every slot.
        #[arg(long, conflicts_with = "times")]
        clear: bool,
    },
    /// Put a channel in a customer group (made if new): `posta channels group <id> Acme`, or `--none`.
    Group {
        id: String,
        name: Option<String>,
        /// Take the channel out of its group.
        #[arg(long, conflicts_with = "name")]
        none: bool,
    },
    /// The next time slot of the channels that no post is at yet (all
    /// channels that are on when none are given).
    NextSlot {
        /// Channel id, repeatable.
        #[arg(long = "channel")]
        channels: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum GroupsCmd {
    List,
    Rename {
        id: String,
        name: String,
    },
    /// Delete a group. Its channels stay, without a group.
    Delete {
        id: String,
    },
}

fn channel_line(c: &Channel) -> String {
    let mut s = format!("{}  {}", c.id, c.name);
    if c.custom_name.is_some() {
        s.push_str(&format!(" (on the platform: {})", c.platform_name));
    }
    s
}

fn slots_line(c: &Channel) -> String {
    if c.time_slots.is_empty() {
        return format!("{}: no time slots", c.name);
    }
    let list: Vec<String> = c.time_slots.iter().map(|m| format_slot(*m)).collect();
    format!("{}: {}", c.name, list.join(" "))
}

pub async fn run_org(posta: &Posta, out: &Out, cmd: OrgCmd) -> Result<()> {
    match cmd {
        OrgCmd::Rename { id, name, reset } => {
            if name.is_none() && !reset {
                bail!("give a name, or --reset for the platform's name");
            }
            let c = posta.set_channel_name(&id, name.as_deref()).await?;
            out.print(&c, || channel_line(&c))
        }
        OrgCmd::Picture { id, path, reset } => {
            if path.is_none() && !reset {
                bail!("give a picture file, or --reset for the platform's picture");
            }
            let c = posta.set_channel_picture(&id, path.as_deref()).await?;
            out.print(&c, || {
                if c.custom_picture {
                    format!("{}: picture set", c.name)
                } else {
                    format!("{}: the platform's picture", c.name)
                }
            })
        }
        OrgCmd::Slots {
            id,
            times,
            reset,
            clear,
        } => {
            let c = if reset {
                posta.set_time_slots(&id, None).await?
            } else if clear {
                posta.set_time_slots(&id, Some(vec![])).await?
            } else if times.is_empty() {
                posta.get_channel(&id).await?
            } else {
                let slots = times
                    .iter()
                    .map(|t| parse_slot(t))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(anyhow::Error::msg)?;
                posta.set_time_slots(&id, Some(slots)).await?
            };
            let view = serde_json::json!({
                "id": c.id,
                "name": c.name,
                "timeSlots": c.time_slots.iter().map(|m| format_slot(*m)).collect::<Vec<_>>(),
            });
            out.print(&view, || slots_line(&c))
        }
        OrgCmd::Group { id, name, none } => {
            let c = match (name, none) {
                (Some(n), _) => {
                    let g = posta.create_customer(&n).await?;
                    posta.set_channel_customer(&id, Some(&g.id)).await?
                }
                (None, true) => posta.set_channel_customer(&id, None).await?,
                (None, false) => bail!("give a group name, or --none"),
            };
            let group = match &c.customer_id {
                Some(g) => Some(posta.get_customer(g).await?.name),
                None => None,
            };
            out.print(&c, || match &group {
                Some(g) => format!("{} is in {g}", c.name),
                None => format!("{} is in no group", c.name),
            })
        }
        OrgCmd::NextSlot { channels } => {
            let at = posta.next_free_slot(&channels).await?;
            // In Posta's time zone (the setting, else this computer's).
            let local = at.with_timezone(&posta.zone());
            out.print(
                &serde_json::json!({
                    "at": at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    "local": local.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
                }),
                || local.format("%a %d %b %Y %H:%M (%:z)").to_string(),
            )
        }
    }
}

pub async fn run_groups(posta: &Posta, out: &Out, cmd: GroupsCmd) -> Result<()> {
    match cmd {
        GroupsCmd::List => {
            let gs = posta.customers().await?;
            out.print(&gs, || {
                if gs.is_empty() {
                    return "No groups. Put a channel in one with `posta channels group <id> <name>`."
                        .into();
                }
                gs.iter()
                    .map(|g| format!("{}  {} ({} channels)", g.id, g.name, g.channel_count))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        }
        GroupsCmd::Rename { id, name } => {
            let g = posta.rename_customer(&id, &name).await?;
            out.print(&g, || format!("Renamed to {}", g.name))
        }
        GroupsCmd::Delete { id } => {
            posta.delete_customer(&id).await?;
            out.print(&serde_json::json!({ "deleted": id }), || {
                format!("Deleted group {id}; its channels stay")
            })
        }
    }
}
