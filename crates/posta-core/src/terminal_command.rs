//! Making `posta` work in a terminal: the program ships inside the app
//! (`Posta.app/Contents/MacOS/posta`), where no terminal looks.
//!
//! macOS and Linux: a link in a folder new terminals search. That is
//! `/usr/local/bin`, or the person's own `~/.local/bin` when that needs no
//! password and their `PATH` has it. A link, not a copy: an updated app
//! needs nothing. A password is asked for by macOS itself, only when the
//! folder needs one. Posta never edits a shell's settings file.
//! Windows: the install folder on the person's own `PATH` ([`windows`]).
//!
//! "Added" is what a new terminal was found to start, never assumed. A
//! `posta` that isn't Posta's is never overwritten or removed; one in the
//! way is renamed, and only when asked.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::ai_cli::CliEnv;
use crate::assistant_setup::{NoServer, lasting};
use crate::messages::Msg;
use crate::{Posta, Result};

#[cfg(unix)]
mod unix;
#[cfg(any(windows, test))]
mod windows;

/// What typing `posta` in a new terminal does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum CommandState {
    NotAdded,
    /// It starts this copy of Posta: found the way a terminal finds it, and
    /// started once.
    Added {
        path: String,
    },
    /// In place, but new terminals don't look in its folder. `line` is what
    /// the person adds to `file`.
    NotOnPath {
        path: String,
        line: String,
        file: String,
    },
    /// In place, but the shell didn't say where it looks.
    Unchecked {
        path: String,
    },
    /// Another copy of Posta, often one that has moved.
    Moved {
        path: String,
        target: String,
    },
    /// Something that isn't Posta's. `kept` is the name it would be kept
    /// under if the person asks to replace it; `None` when it is in a
    /// folder Posta doesn't use, and so is left alone.
    Foreign {
        path: String,
        /// Where it points, when it is a link.
        target: Option<String>,
        kept: Option<String>,
    },
    /// It is this copy's, and it doesn't start.
    Broken {
        path: String,
        message: String,
    },
}

/// Everything the settings screen, `posta command` and `posta-mcp` show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandReport {
    /// The program inside this copy of Posta.
    pub program: Option<String>,
    /// Why this copy has none that could be used.
    pub no_command: Option<NoServer>,
    pub state: CommandState,
    /// The folder it is in, or would go to: `/usr/local/bin`.
    pub place: String,
    /// The next change makes macOS ask for a password. (Elsewhere Posta
    /// can't ask: the change is refused, and `by_hand` has `sudo`.)
    pub needs_password: bool,
    /// There is something of Posta's to remove.
    pub removable: bool,
    /// What to run in a terminal instead. Never something that would
    /// replace a command that isn't Posta's.
    pub by_hand: Option<String>,
}

impl CommandReport {
    /// The report in a sentence or two, with what to do, for `posta command`
    /// and `posta-mcp`.
    pub fn in_words(&self) -> String {
        let run = self.program.as_deref().unwrap_or("posta");
        let run = crate::assistant_setup::shell_quote(run);
        let password = if self.needs_password {
            " macOS asks for a password first."
        } else {
            ""
        };
        let place = &self.place;
        let missing = self.no_command.map(|why| {
            match why {
                NoServer::NotIncluded => Msg::CommandNotIncluded,
                NoServer::MoveToApplications => Msg::McpMoveApp,
                NoServer::AppImage => Msg::CommandAppImage,
            }
            .to_string()
        });
        match &self.state {
            CommandState::Added { path } => {
                format!("Typing posta in a new terminal starts this copy of Posta ({path}).")
            }
            CommandState::NotOnPath { line, file, .. } => format!(
                "The posta command is in {place}, but a new terminal doesn’t look there. Add this line to {file}, then open a new terminal:\n{line}"
            ),
            CommandState::Unchecked { path } => format!(
                "The posta command is there ({path}), but your shell didn’t say whether a new terminal finds it. Open one and run: posta status"
            ),
            CommandState::Broken { path, message } => {
                format!("The posta command is there ({path}), but it doesn’t start: {message}")
            }
            CommandState::Foreign {
                path, kept: None, ..
            } => format!(
                "Another command named posta comes first in a new terminal: {path}. Posta leaves it alone; rename or remove it to use this one."
            ),
            // Nothing below can be done without a program that stays put.
            _ if missing.is_some() => missing.unwrap_or_default(),
            CommandState::NotAdded => format!(
                "A new terminal doesn’t find posta yet. To add it to {place}, run: {run} command add{password}"
            ),
            CommandState::Moved { path, target } => format!(
                "Typing posta uses a different copy of Posta: {path} points to {target}. To use this one, run: {run} command add{password}"
            ),
            CommandState::Foreign {
                path,
                kept: Some(kept),
                ..
            } => format!(
                "There is already a command named posta that isn’t this app’s: {path}. To use Posta’s and keep the old one as {kept}, run: {run} command add --replace{password}"
            ),
        }
    }
}

/// What a look at the computer found, before the command is started.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    state: CommandState,
    place: String,
    needs_password: bool,
    removable: bool,
    by_hand: Option<String>,
}

/// Puts a sentence of the core in the person's language (macOS shows one in
/// its password window).
pub type Words<'a> = &'a (dyn Fn(&str) -> String + Send + Sync);

/// One change at a time: two quick clicks must not cross.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn beside(app_exe: &Path) -> PathBuf {
    app_exe.with_file_name(format!("posta{}", std::env::consts::EXE_SUFFIX))
}

fn this_command(app_exe: &Path) -> std::result::Result<PathBuf, NoServer> {
    let appimage = std::env::var_os("APPIMAGE").is_some();
    lasting(app_exe, beside(app_exe), appimage)
}

async fn look(env: &CliEnv, program: &Path) -> Result<Seen> {
    #[cfg(unix)]
    return unix::look(env, program).await;
    #[cfg(windows)]
    {
        let _ = env;
        windows::look(&windows::Registry::new(), program)
    }
}

/// Starts `program` once; what went wrong when it isn't `posta`.
async fn starts(env: &CliEnv, program: &Path) -> std::result::Result<(), String> {
    match env.run_setup(program, vec!["--version".into()], None).await {
        Ok(Some(out)) if out.code == Some(0) && out.stdout.starts_with("posta ") => Ok(()),
        Ok(Some(out)) => {
            let said = [out.stderr.trim(), out.stdout.trim()];
            let said = said.into_iter().find(|s| !s.is_empty());
            Err(said
                .unwrap_or("it gave no answer")
                .chars()
                .take(300)
                .collect())
        }
        Ok(None) => Err("it took too long to answer".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// What a new terminal does with `posta`, for the app (or `posta`,
/// `posta-mcp`) at `app_exe`.
pub async fn status(env: &CliEnv, app_exe: &Path) -> Result<CommandReport> {
    let found = this_command(app_exe);
    let Seen {
        mut state,
        place,
        needs_password,
        removable,
        by_hand,
    } = look(env, &beside(app_exe)).await?;
    if let CommandState::Added { path }
    | CommandState::NotOnPath { path, .. }
    | CommandState::Unchecked { path } = &state
        && let Err(message) = starts(env, Path::new(path)).await
    {
        let path = path.clone();
        state = CommandState::Broken { path, message };
    }
    Ok(CommandReport {
        by_hand: by_hand.filter(|_| found.is_ok()),
        program: found
            .as_ref()
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
        no_command: found.err(),
        state,
        place,
        needs_password,
        removable,
    })
}

/// Adds the command, or points an old one at this copy. A command that
/// isn't Posta's is moved aside only with `replace`.
pub async fn add(
    env: &CliEnv,
    app_exe: &Path,
    replace: bool,
    words: Words<'_>,
) -> Result<CommandReport> {
    let _one = CHANGING.lock().await;
    let program = this_command(app_exe).map_err(|why| match why {
        NoServer::NotIncluded => Msg::CommandNotIncluded,
        NoServer::MoveToApplications => Msg::McpMoveApp,
        NoServer::AppImage => Msg::CommandAppImage,
    })?;
    starts(env, &program)
        .await
        .map_err(|error| Msg::CommandBroken { error })?;
    #[cfg(unix)]
    unix::add(env, &program, replace, words).await?;
    #[cfg(windows)]
    {
        let _ = (replace, words);
        windows::add(&windows::Registry::new(), &program)?;
    }
    let after = status(env, app_exe).await?;
    match &after.state {
        CommandState::Added { .. }
        | CommandState::NotOnPath { .. }
        | CommandState::Unchecked { .. } => Ok(after),
        CommandState::Broken { message, .. } => Err(Msg::CommandFailed {
            error: message.clone(),
        }
        .into()),
        _ => Err(Msg::CommandFailed {
            error: "a new terminal still doesn’t find it".into(),
        }
        .into()),
    }
}

/// Removes Posta's own link (or `PATH` entry); anything else stays.
pub async fn remove(env: &CliEnv, app_exe: &Path, words: Words<'_>) -> Result<CommandReport> {
    let _one = CHANGING.lock().await;
    let program = beside(app_exe);
    #[cfg(unix)]
    unix::remove(env, &program, words).await?;
    #[cfg(windows)]
    {
        let _ = words;
        windows::remove(&windows::Registry::new(), &program)?;
    }
    status(env, app_exe).await
}

impl Posta {
    /// [`status`] on this computer.
    pub async fn terminal_command_status(&self, app_exe: &Path) -> Result<CommandReport> {
        status(&self.cli_env(), app_exe).await
    }
    /// [`add`] on this computer.
    pub async fn terminal_command_add(
        &self,
        app_exe: &Path,
        replace: bool,
        words: Words<'_>,
    ) -> Result<CommandReport> {
        add(&self.cli_env(), app_exe, replace, words).await
    }
    /// [`remove`] on this computer.
    pub async fn terminal_command_remove(
        &self,
        app_exe: &Path,
        words: Words<'_>,
    ) -> Result<CommandReport> {
        remove(&self.cli_env(), app_exe, words).await
    }
}
