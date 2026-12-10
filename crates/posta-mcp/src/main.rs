//! `posta-mcp`: Model Context Protocol server for Posta over stdio.
//!
//! Assistants (Claude Code, Codex, Cursor) launch it as a local command. It
//! opens the same data directory as the desktop app and never runs the
//! scheduler loop itself.

mod config;
mod server;
mod time;
mod view;

use std::process::ExitCode;

use rmcp::ServiceExt;
use rmcp::transport::stdio;

const USAGE: &str = "\
posta-mcp: Model Context Protocol server for Posta (stdio)

Usage:
  posta-mcp [--workspace <name>]     Serve MCP over stdin/stdout
  posta-mcp --print-config <client> [--workspace <name>]
                                     Print setup for claude, codex or cursor
  posta-mcp --help | --version

Each process serves one Posta workspace: the one named with --workspace (name
or id), else the current one (`posta workspaces use`). Register one server per
workspace to reach several.

Environment:
  POSTA_DATA_DIR   Data folder holding the workspaces (default: the Posta
                   app's data directory)
";

/// Takes `--workspace <name>` (or `--workspace=<name>`) out of `args`.
fn take_workspace(args: &mut Vec<String>) -> Result<Option<String>, String> {
    let mut found = None;
    let mut i = 0;
    while i < args.len() {
        if let Some(v) = args[i].strip_prefix("--workspace=") {
            found = Some(v.to_string());
            args.remove(i);
        } else if args[i] == "--workspace" {
            if i + 1 >= args.len() {
                return Err("--workspace needs a workspace name".into());
            }
            found = Some(args.remove(i + 1));
            args.remove(i);
        } else {
            i += 1;
        }
    }
    match found {
        Some(w) if w.trim().is_empty() => Err("--workspace needs a workspace name".into()),
        other => Ok(other),
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let workspace = match take_workspace(&mut args) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("posta-mcp: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match args.first().map(String::as_str) {
        None => match serve(workspace) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("posta-mcp: {e:#}");
                ExitCode::FAILURE
            }
        },
        Some("--help" | "-h") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("--version" | "-V") => {
            println!("posta-mcp {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--print-config") => print_config(args.get(1).map(String::as_str), workspace),
        Some(other) => {
            eprintln!("posta-mcp: unknown argument {other:?}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn print_config(client: Option<&str>, workspace: Option<String>) -> ExitCode {
    let Some(client) = client.and_then(config::Client::parse) else {
        eprintln!("posta-mcp: --print-config needs one of: claude, codex, cursor");
        return ExitCode::from(2);
    };
    let exe = match std::env::current_exe().and_then(std::fs::canonicalize) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("posta-mcp: cannot find this program's path: {e}");
            return ExitCode::FAILURE;
        }
    };
    let data_dir = std::env::var("POSTA_DATA_DIR")
        .ok()
        .filter(|s| !s.is_empty());
    print!(
        "{}",
        config::render_for(client, &exe, data_dir.as_deref(), workspace.as_deref())
    );
    ExitCode::SUCCESS
}

#[tokio::main]
async fn serve(workspace: Option<String>) -> anyhow::Result<()> {
    // stdout carries the protocol; logs and errors go to stderr only.
    let workspaces = posta_core::Workspaces::from_env();
    let chosen = match workspace.as_deref() {
        Some(name) => workspaces.find(name),
        None => workspaces.current(),
    }
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let data_dir = chosen.path;
    let posta = posta_core::Posta::open(&data_dir)
        .map_err(|e| anyhow::anyhow!("cannot open Posta data at {}: {e}", data_dir.display()))?;
    let service = server::PostaServer::new(posta).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
