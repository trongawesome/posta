//! `posta workspaces`: separate sets of channels, posts, media, settings
//! and secrets (Additions 0.17). Every other command works on the current
//! workspace, or the one named with `--workspace`.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::Subcommand;
use posta_core::{WorkspaceInfo, WorkspaceInput, Workspaces};

use crate::Out;

#[derive(Subcommand)]
pub enum WorkspacesCmd {
    /// List the workspaces; `*` marks the current one.
    List,
    /// Make a new, empty workspace (it does not become current).
    Create {
        name: String,
        /// gray, blue, green, amber, orange or red.
        #[arg(long)]
        color: Option<String>,
        /// A single emoji shown before the name.
        #[arg(long)]
        emoji: Option<String>,
    },
    /// Rename a workspace: `posta workspaces rename "Client A" "Client Alpha"`.
    Rename { name: String, new_name: String },
    /// Delete a workspace with its channels, posts, media, settings and
    /// saved keys. The Default workspace can't be deleted. Asks you to type
    /// the name unless `--yes` is given.
    Delete {
        name: String,
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
    /// Make a workspace the current one, for the CLI, the MCP server and the
    /// app (at its next start).
    Use { name: String },
    /// Write a workspace's marker file (workspace.json) again, when Posta
    /// refuses to open or delete its folder because the file is missing or
    /// names another workspace (a folder restored from a backup, say). Only
    /// do this for the workspace that folder really holds.
    Repair { name: String },
}

/// The data folder other commands use: `--data-dir` wins, then
/// `--workspace`, then the current workspace.
pub fn data_dir(data_dir: Option<PathBuf>, workspace: Option<&str>) -> Result<PathBuf> {
    if let Some(d) = data_dir {
        return Ok(d);
    }
    let ws = Workspaces::from_env();
    Ok(match workspace {
        Some(name) => ws.find(name)?.path,
        None => ws.current()?.path,
    })
}

fn label(w: &WorkspaceInfo) -> String {
    match &w.workspace.emoji {
        Some(e) => format!("{e} {}", w.name()),
        None => w.name().to_string(),
    }
}

fn line(w: &Listed) -> String {
    let mut s = format!(
        "{} {:<28} {}",
        if w.info.current { "*" } else { " " },
        label(&w.info),
        w.info.path.display()
    );
    if let Some(p) = &w.scheduler_problem {
        s.push_str("\n    ");
        s.push_str(&posta_core::scheduler_state::problem_sentence(
            w.info.name(),
            &p.reason,
        ));
    }
    s
}

/// A workspace in `list`, with why its posts are not being sent, if they
/// are not (`scheduler-problem.json`).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    #[serde(flatten)]
    info: WorkspaceInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    scheduler_problem: Option<posta_core::scheduler_state::SchedulerProblem>,
}

/// `root` is `--data-dir` when given (the folder holding the workspaces),
/// else the default data folder.
pub async fn run(root: &Path, out: &Out, cmd: WorkspacesCmd) -> Result<()> {
    let ws = Workspaces::at(root);
    match cmd {
        WorkspacesCmd::List => {
            let list: Vec<Listed> = ws
                .list()?
                .into_iter()
                .map(|info| Listed {
                    scheduler_problem: posta_core::scheduler_state::scheduler_problem(&info.path),
                    info,
                })
                .collect();
            out.print(&list, || {
                list.iter().map(line).collect::<Vec<_>>().join("\n")
            })?;
        }
        WorkspacesCmd::Create { name, color, emoji } => {
            let w = ws.create(WorkspaceInput { name, color, emoji })?;
            out.print(&w, || {
                format!(
                    "Created workspace {}. Use it with `posta workspaces use {:?}` or `--workspace {:?}`.",
                    label(&w),
                    w.name(),
                    w.name()
                )
            })?;
        }
        WorkspacesCmd::Rename { name, new_name } => {
            let id = ws.find(&name)?.workspace.id;
            let w = ws.rename(&id, &new_name)?;
            out.print(&w, || format!("Renamed to {}.", label(&w)))?;
        }
        WorkspacesCmd::Use { name } => {
            let id = ws.find(&name)?.workspace.id;
            let w = ws.set_current(&id)?;
            out.print(&w, || {
                format!(
                    "{} is now the current workspace. The Posta app opens it at its next start.",
                    label(&w)
                )
            })?;
        }
        WorkspacesCmd::Repair { name } => {
            let w = ws.find(&name)?;
            let w = ws.repair(&w.workspace.id)?;
            out.print(&w, || {
                format!(
                    "Repaired the {} workspace: {} names it again.",
                    label(&w),
                    w.path.join(posta_core::workspace::MARKER_FILE).display()
                )
            })?;
        }
        WorkspacesCmd::Delete { name, yes } => {
            let w = ws.find(&name)?;
            if w.is_default {
                bail!("The Default workspace can't be deleted.");
            }
            if !yes {
                if !std::io::stdin().is_terminal() {
                    bail!(
                        "Deleting a workspace removes its channels, posts, media and saved keys. Add --yes to confirm."
                    );
                }
                eprint!(
                    "This deletes the {} workspace: its channels, posts, media, settings and saved keys. Type its name to confirm: ",
                    w.name()
                );
                std::io::stderr().flush()?;
                let mut typed = String::new();
                std::io::stdin().lock().read_line(&mut typed)?;
                if typed.trim() != w.name() {
                    bail!("The name didn't match; nothing was deleted.");
                }
            }
            let gone = ws.delete(&w.workspace.id).await?;
            out.print(&gone, || format!("Deleted the {} workspace.", gone.name()))?;
        }
    }
    Ok(())
}
