//! macOS and Linux: a link named `posta` in a folder terminals search.
//!
//! Every change is one small shell script that checks again, right before
//! it acts, that things are as they were seen. The same script runs as the
//! person or, in a folder that needs it, through macOS's password window.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{CommandState, Seen, Words};
use crate::Result;
use crate::ai_cli::{CliEnv, is_program, where_label};
use crate::assistant_setup::{same_file, shell_quote};
use crate::messages::Msg;

const NAME: &str = "posta";
/// Time to find and type a password.
const PASSWORD_TIMEOUT: Duration = Duration::from_secs(300);

/// What is at a path named `posta`.
enum Entry {
    Nothing,
    /// This copy's program, or a link to it.
    Ours,
    /// A link to another copy of Posta, there or gone.
    Copy {
        target: PathBuf,
    },
    Other {
        target: Option<PathBuf>,
    },
}

fn entry(path: &Path, program: &Path) -> Entry {
    if path.symlink_metadata().is_err() {
        return Entry::Nothing;
    }
    if program.is_file() && same_file(path, program) {
        return Entry::Ours;
    }
    let target = std::fs::read_link(path)
        .ok()
        .map(|t| path.with_file_name("").join(t));
    match target {
        Some(target) if is_posta(&target) => Entry::Copy { target },
        target => Entry::Other { target },
    }
}

/// Whether a link's target is Posta's program: next to its other programs,
/// or, when it is gone, where a Mac app keeps it.
fn is_posta(target: &Path) -> bool {
    let real = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    if real.exists() {
        return ["posta-mcp", "posta-desktop"]
            .iter()
            .all(|f| real.with_file_name(f).is_file());
    }
    real.ends_with("Contents/MacOS/posta")
        && real
            .ancestors()
            .nth(3)
            .is_some_and(|app| app.extension().is_some_and(|e| e == "app"))
}

/// Whether this person can put a file in `dir`, or make it.
fn writable(dir: &Path) -> bool {
    let there = dir.ancestors().find(|d| d.exists()).unwrap_or(dir);
    let Ok(path) = std::ffi::CString::new(there.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is null-terminated; `access` only reads it.
    there.is_dir() && unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

struct Look {
    seen: Seen,
    /// The folder a new command goes in.
    place: PathBuf,
    /// Posta's own link, if there is one: the one a terminal finds first.
    own: Option<PathBuf>,
}

pub(super) async fn look(env: &CliEnv, program: &Path) -> Result<Seen> {
    Ok(find(env, program).await.seen)
}

async fn find(env: &CliEnv, program: &Path) -> Look {
    let searched: Option<Vec<PathBuf>> = env.terminal_path().await.map(|p| {
        let dirs = p.split(':').filter(|d| d.starts_with('/'));
        dirs.map(PathBuf::from).collect()
    });
    let on_path = |d: &Path| {
        searched
            .as_ref()
            .is_some_and(|dirs| dirs.iter().any(|x| x == d))
    };
    let usual = env.bins.first().cloned().unwrap_or_default();
    let mut good = env.bins.iter().filter(|d| on_path(d));
    let place = good
        .clone()
        .find(|d| writable(d))
        .or_else(|| good.next())
        .cloned()
        .unwrap_or(usual);

    let text = |p: &Path| p.to_string_lossy().into_owned();
    let foreign = |path: &Path, target: Option<PathBuf>| CommandState::Foreign {
        path: text(path),
        target: target.as_deref().map(text),
        kept: (path.parent() == Some(&*place)).then(|| kept_name(&place)),
    };
    let moved = |path: &Path, target: &Path| CommandState::Moved {
        path: text(path),
        target: text(target),
    };
    let dirs: Vec<&PathBuf> = searched.iter().flatten().chain(&env.bins).collect();
    let own = dirs
        .iter()
        .map(|d| d.join(NAME))
        .find(|p| p.is_symlink() && matches!(entry(p, program), Entry::Ours | Entry::Copy { .. }));

    let first = searched
        .iter()
        .flatten()
        .map(|d| d.join(NAME))
        .find(|p| is_program(p));
    let state = match &first {
        Some(p) => match entry(p, program) {
            Entry::Ours => CommandState::Added { path: text(p) },
            Entry::Copy { target } => moved(p, &target),
            Entry::Other { target } => foreign(p, target),
            // Gone since: the next look says so.
            Entry::Nothing => CommandState::NotAdded,
        },
        // A terminal finds nothing. Something can still be there: a link to
        // an app that is gone, or in a folder that isn't searched.
        None => match own.as_deref().map(|p| (p, entry(p, program))) {
            Some((p, Entry::Copy { target })) => moved(p, &target),
            Some((p, _)) if searched.is_none() => CommandState::Unchecked { path: text(p) },
            Some((p, _)) => not_on_path(env, p),
            None => match entry(&place.join(NAME), program) {
                Entry::Other { target } => foreign(&place.join(NAME), target),
                _ => CommandState::NotAdded,
            },
        },
    };
    let at = match &state {
        CommandState::NotAdded | CommandState::Foreign { .. } => place.join(NAME),
        CommandState::Added { path }
        | CommandState::NotOnPath { path, .. }
        | CommandState::Unchecked { path }
        | CommandState::Moved { path, .. }
        | CommandState::Broken { path, .. } => PathBuf::from(path),
    };
    let dir = at.parent().unwrap_or(&at);
    let locked = !writable(dir);
    let sudo = if locked { "sudo " } else { "" };
    let (from, to) = (quote(program), quote(&at));
    let by_hand = match &state {
        CommandState::NotAdded if dir.is_dir() => Some(format!("{sudo}ln -s {from} {to}")),
        CommandState::NotAdded => Some(format!(
            "{sudo}mkdir -p {} && {sudo}ln -s {from} {to}",
            quote(dir)
        )),
        CommandState::Moved { .. } => Some(format!("{sudo}ln -sf {from} {to}")),
        _ => None,
    };
    Look {
        seen: Seen {
            state,
            place: where_label(&at, env.home()),
            needs_password: locked && cfg!(target_os = "macos"),
            removable: own.is_some(),
            by_hand,
        },
        place,
        own,
    }
}

/// What the person adds to their shell's settings file, themselves.
fn not_on_path(env: &CliEnv, link: &Path) -> CommandState {
    let dir = link.parent().unwrap_or(link).to_string_lossy();
    let shell = env.vars.iter().find(|(k, _)| k == "SHELL");
    let shell = shell.and_then(|(_, v)| v.rsplit('/').next()).unwrap_or("");
    let (line, file) = match shell {
        "fish" => (
            format!("fish_add_path {}", shell_quote(&dir)),
            "~/.config/fish/config.fish",
        ),
        "zsh" => (format!("export PATH=\"{dir}:$PATH\""), "~/.zshrc"),
        "bash" if cfg!(target_os = "macos") => {
            (format!("export PATH=\"{dir}:$PATH\""), "~/.bash_profile")
        }
        "bash" => (format!("export PATH=\"{dir}:$PATH\""), "~/.bashrc"),
        _ => (format!("export PATH=\"{dir}:$PATH\""), "~/.profile"),
    };
    CommandState::NotOnPath {
        path: link.to_string_lossy().into_owned(),
        line,
        file: file.into(),
    }
}

/// `posta-old`, or the first number after it that is free.
fn kept_name(dir: &Path) -> String {
    let free = |n: &String| dir.join(n).symlink_metadata().is_err();
    std::iter::once("posta-old".to_string())
        .chain((2..).map(|i| format!("posta-old-{i}")))
        .find(free)
        .expect("some number is free")
}

fn quote(p: &Path) -> String {
    shell_quote(&p.to_string_lossy())
}

/// Stops the script when something is at `p`.
fn must_be_free(p: &Path) -> String {
    let q = quote(p);
    format!("if [ -e {q} ] || [ -L {q} ]; then echo {q} 'is already there' >&2; exit 1; fi")
}

/// Stops the script when `p` is no longer the link it was.
fn must_be_same(p: &Path) -> std::io::Result<String> {
    let (q, was) = (quote(p), quote(&std::fs::read_link(p)?));
    Ok(format!(
        "if [ \"$(readlink {q})\" != {was} ]; then echo {q} 'has changed' >&2; exit 1; fi"
    ))
}

fn failed(e: impl ToString) -> crate::Error {
    let error = e.to_string();
    Msg::CommandFailed { error }.into()
}

/// Runs `lines` as the person, or as an administrator when `dir` needs it.
async fn change(env: &CliEnv, dir: &Path, lines: &[String], prompt: String) -> Result<()> {
    let script = format!("set -e\nPATH=/usr/bin:/bin\n{}", lines.join("\n"));
    let ran = if writable(dir) {
        env.run_setup(Path::new("/bin/sh"), vec!["-c".into(), script], None)
            .await
    } else if cfg!(target_os = "macos") {
        // The script and the sentence are arguments, never part of the
        // AppleScript.
        let args = [
            "-e",
            "on run argv",
            "-e",
            "do shell script (item 1 of argv) with prompt (item 2 of argv) with administrator privileges",
            "-e",
            "end run",
            &script,
            &prompt,
        ];
        let args = args.map(String::from).to_vec();
        env.run_setup_for(
            Path::new("/usr/bin/osascript"),
            args,
            None,
            PASSWORD_TIMEOUT,
        )
        .await
    } else {
        let place = dir.to_string_lossy().into_owned();
        return Err(Msg::CommandNeedsAdmin { place }.into());
    };
    match ran.map_err(failed)? {
        Some(out) if out.code == Some(0) => Ok(()),
        // AppleScript's "User canceled", in every language.
        Some(out) if out.stderr.contains("(-128)") => Err(Msg::CommandNoPassword.into()),
        Some(out) => Err(failed(out.stderr.trim())),
        None => Err(Msg::CommandNoPassword.into()),
    }
}

pub(super) async fn add(
    env: &CliEnv,
    program: &Path,
    replace: bool,
    words: Words<'_>,
) -> Result<()> {
    let found = find(env, program).await;
    let from = quote(program);
    let (link, lines) = match found.seen.state {
        CommandState::NotAdded => {
            let link = found.place.join(NAME);
            let lines = vec![
                format!("mkdir -p {}", quote(&found.place)),
                must_be_free(&link),
                format!("ln -s {from} {}", quote(&link)),
            ];
            (link, lines)
        }
        // A new link takes the old one's place in one step.
        CommandState::Moved { path, .. } => {
            let link = PathBuf::from(path);
            let new = link.with_file_name(format!(".posta-{}", uuid::Uuid::new_v4()));
            let lines = vec![
                must_be_same(&link).map_err(failed)?,
                format!("ln -s {from} {}", quote(&new)),
                format!("mv -f {} {}", quote(&new), quote(&link)),
            ];
            (link, lines)
        }
        CommandState::Foreign {
            path, kept: None, ..
        } => return Err(Msg::CommandHidden { path }.into()),
        CommandState::Foreign {
            path,
            kept: Some(kept),
            ..
        } => {
            if !replace {
                return Err(Msg::CommandNotOurs { path }.into());
            }
            let link = PathBuf::from(path);
            let kept = link.with_file_name(kept);
            let (at, old) = (quote(&link), quote(&kept));
            let lines = vec![
                must_be_free(&kept),
                format!("mv {at} {old}"),
                format!("ln -s {from} {at} || {{ mv {old} {at}; exit 1; }}"),
            ];
            (link, lines)
        }
        CommandState::Added { .. }
        | CommandState::NotOnPath { .. }
        | CommandState::Unchecked { .. }
        | CommandState::Broken { .. } => return Ok(()),
    };
    let dir = link.parent().unwrap_or(&link);
    let place = where_label(&link, env.home());
    let prompt = words(&Msg::CommandAsksToAdd { place }.to_string());
    change(env, dir, &lines, prompt).await
}

pub(super) async fn remove(env: &CliEnv, program: &Path, words: Words<'_>) -> Result<()> {
    let found = find(env, program).await;
    let Some(link) = found.own else {
        return match found.seen.state {
            CommandState::Foreign { path, .. } => Err(Msg::CommandNotOurs { path }.into()),
            CommandState::Added { path } => Err(Msg::CommandPackaged { path }.into()),
            _ => Ok(()),
        };
    };
    let lines = [
        must_be_same(&link).map_err(failed)?,
        format!("rm {}", quote(&link)),
    ];
    let place = where_label(&link, env.home());
    let prompt = words(&Msg::CommandAsksToRemove { place }.to_string());
    change(env, link.parent().unwrap_or(&link), &lines, prompt).await
}
