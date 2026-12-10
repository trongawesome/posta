//! `posta settings timezone`: the time zone Posta plans in (Additions 0.12).

use anyhow::Result;
use clap::Subcommand;
use posta_core::{Posta, TimeZoneSetting};

use crate::Out;

#[derive(Subcommand)]
pub enum SettingsCmd {
    /// Show or set the time zone for time slots, repeats and the app's
    /// calendar: `posta settings timezone Europe/London`, or `--reset` to
    /// follow this computer again.
    Timezone {
        /// An IANA time zone name, such as America/New_York. None: show it.
        zone: Option<String>,
        /// Follow this computer's time zone again.
        #[arg(long, conflicts_with = "zone")]
        reset: bool,
    },
}

fn zone_line(s: &TimeZoneSetting) -> String {
    match &s.zone {
        Some(z) if *z != s.computer => {
            format!("{z} (chosen; this computer is in {})", s.computer)
        }
        Some(z) => format!("{z} (chosen)"),
        None => format!("{} (this computer's)", s.computer),
    }
}

pub async fn run(posta: &Posta, out: &Out, cmd: SettingsCmd) -> Result<()> {
    match cmd {
        SettingsCmd::Timezone { zone, reset } => {
            let s = if reset {
                posta.set_time_zone(None)?
            } else if let Some(z) = zone {
                posta.set_time_zone(Some(&z))?
            } else {
                posta.time_zone()?
            };
            out.print(&s, || zone_line(&s))
        }
    }
}
