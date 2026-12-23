//! `posta command`: typing `posta` in a terminal starts this copy of Posta
//! (`posta_core::terminal_command`). Opens no data. The first time it is run
//! by its full path, inside the app.

use anyhow::{Result, bail};
use clap::Subcommand;
use posta_core::ai_cli::CliEnv;
use posta_core::terminal_command::{self as command, CommandState};

use crate::Out;

#[derive(Subcommand)]
pub enum CommandCmd {
    /// What a new terminal does with `posta` now.
    Status,
    /// Add it, or point an old one at this copy of Posta. macOS asks for a
    /// password when the folder needs one.
    Add {
        /// Also when another program has the name; that one is kept beside
        /// it as `posta-old`.
        #[arg(long)]
        replace: bool,
    },
    /// Remove it. The app, and a `posta` that isn't Posta's, stay.
    Remove,
}

pub async fn run(out: &Out, cmd: CommandCmd) -> Result<()> {
    // The program itself, not the link it may have been started through.
    let exe = std::fs::canonicalize(std::env::current_exe()?)?;
    let env = CliEnv::system();
    let words = |s: &str| s.to_string();
    let report = match cmd {
        CommandCmd::Status => command::status(&env, &exe).await?,
        CommandCmd::Add { replace } => match command::add(&env, &exe, replace, &words).await {
            Ok(r) => r,
            Err(e) => {
                let now = command::status(&env, &exe).await?;
                match (&now.state, &now.by_hand) {
                    (CommandState::Foreign { .. }, _) if !replace => bail!("{}", now.in_words()),
                    (_, Some(line)) => bail!("{e}\nOr run this yourself:\n{line}"),
                    _ => return Err(e.into()),
                }
            }
        },
        CommandCmd::Remove => command::remove(&env, &exe, &words).await?,
    };
    out.print(&report, || report.in_words())
}
