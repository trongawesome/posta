//! Windows: the folder Posta is installed in goes on the person's own
//! `PATH` (`HKEY_CURRENT_USER\Environment`), which needs no administrator.
//! Nothing is copied, so an update needs nothing.
//!
//! The rules are ordinary code over [`Paths`], so they are tested on every
//! system; only [`Registry`] is Windows.

use std::io;
use std::path::{Path, PathBuf};

use super::{CommandState, Seen};
use crate::Result;
use crate::messages::Msg;

/// The two `PATH`s a new terminal is given, unexpanded: the computer's
/// first, then the person's.
pub(super) trait Paths {
    fn machine(&self) -> io::Result<String>;
    fn user(&self) -> io::Result<String>;
    fn set_user(&self, path: &str) -> io::Result<()>;
}

/// The entries of a `PATH`, each exactly as it is written.
fn entries(path: &str) -> Vec<&str> {
    let mut quoted = false;
    path.split(|c| {
        quoted ^= c == '"';
        c == ';' && !quoted
    })
    .collect()
}

/// `%NAME%` filled in from this program's environment.
fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        let value = after
            .split_once('%')
            .and_then(|(name, tail)| Some((std::env::var(name).ok()?, tail)));
        match value {
            Some((value, tail)) => {
                out.push_str(&value);
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// The folder an entry names; `None` for an empty one.
fn folder(entry: &str) -> Option<PathBuf> {
    let s = expand(entry.trim().trim_matches('"'));
    let s = s.trim_end_matches(['/', '\\']);
    (!s.is_empty()).then(|| PathBuf::from(s))
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    plain(a) == plain(b)
}

/// Another copy of Posta: its programs are there, or it is a folder named
/// `Posta` that is gone.
fn is_posta(dir: &Path) -> bool {
    if !dir.exists() {
        return dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("posta"));
    }
    ["posta.exe", "posta-mcp.exe", "posta-desktop.exe"]
        .iter()
        .all(|f| dir.join(f).is_file())
}

/// What `posta` starts from `dir`, by Windows' own order.
fn command_in(dir: &Path) -> Option<PathBuf> {
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    exts.split(';')
        .filter(|e| !e.is_empty())
        .map(|e| dir.join(format!("posta{}", e.to_lowercase())))
        .find(|f| f.is_file())
}

fn failed(e: io::Error) -> crate::Error {
    let error = e.to_string();
    Msg::CommandFailed { error }.into()
}

fn home_of(program: &Path) -> &Path {
    program.parent().unwrap_or(program)
}

pub(super) fn look(paths: &dyn Paths, program: &Path) -> Result<Seen> {
    let ours = home_of(program);
    let (machine, user) = (
        paths.machine().map_err(failed)?,
        paths.user().map_err(failed)?,
    );
    let user: Vec<PathBuf> = entries(&user).into_iter().filter_map(folder).collect();
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let first = entries(&machine)
        .into_iter()
        .filter_map(folder)
        .map(|d| (d, false))
        .chain(user.iter().map(|d| (d.clone(), true)))
        .find_map(|(dir, own)| command_in(&dir).map(|f| (dir, f, own)));
    let moved = |dir: &Path| CommandState::Moved {
        path: text(dir),
        target: text(&dir.join("posta.exe")),
    };
    let state = match first {
        Some((dir, file, _)) if same_folder(&dir, ours) => {
            CommandState::Added { path: text(&file) }
        }
        Some((dir, _, true)) if is_posta(&dir) => moved(&dir),
        Some((_, file, _)) => CommandState::Foreign {
            path: text(&file),
            target: None,
            kept: None,
        },
        None => match user.iter().find(|d| !same_folder(d, ours) && is_posta(d)) {
            Some(gone) => moved(gone),
            None => CommandState::NotAdded,
        },
    };
    let removable =
        matches!(state, CommandState::Moved { .. }) || user.iter().any(|d| same_folder(d, ours));
    Ok(Seen {
        state,
        place: text(ours),
        needs_password: false,
        removable,
        by_hand: None,
    })
}

/// The person's `PATH` with `change` applied to each entry: kept as it is
/// written, written anew, or left out.
fn rewrite<'a>(path: &'a str, change: impl FnMut(&'a str) -> Option<String>) -> String {
    let kept: Vec<String> = entries(path).into_iter().filter_map(change).collect();
    kept.join(";")
}

pub(super) fn add(paths: &dyn Paths, program: &Path) -> Result<()> {
    let ours = home_of(program);
    let written = match ours.to_string_lossy() {
        s if s.contains(';') => format!("\"{s}\""),
        s => s.into_owned(),
    };
    let user = paths.user().map_err(failed)?;
    let next = match look(paths, program)?.state {
        CommandState::NotAdded if user.is_empty() || user.ends_with(';') => user + &written,
        CommandState::NotAdded => format!("{user};{written}"),
        CommandState::Moved { path, .. } => rewrite(&user, |e| {
            let it = folder(e).is_some_and(|d| same_folder(&d, Path::new(&path)));
            Some(if it { written.clone() } else { e.to_string() })
        }),
        CommandState::Foreign { path, .. } => return Err(Msg::CommandHidden { path }.into()),
        _ => return Ok(()),
    };
    paths.set_user(&next).map_err(failed)
}

pub(super) fn remove(paths: &dyn Paths, program: &Path) -> Result<()> {
    let ours = home_of(program);
    let user = paths.user().map_err(failed)?;
    let seen = look(paths, program)?;
    if !seen.removable {
        return match seen.state {
            CommandState::Foreign { path, .. } => Err(Msg::CommandNotOurs { path }.into()),
            CommandState::Added { path } => Err(Msg::CommandPackaged { path }.into()),
            _ => Ok(()),
        };
    }
    // Only what the screen showed: this copy's folder, or the moved one.
    let shown = match &seen.state {
        CommandState::Moved { path, .. } => Path::new(path),
        _ => ours,
    };
    let next = rewrite(&user, |e| {
        let it = folder(e).is_some_and(|d| same_folder(&d, shown));
        (!it).then(|| e.to_string())
    });
    paths.set_user(&next).map_err(failed)
}

/// The real thing. `user` is a key of `HKEY_CURRENT_USER`, so a test can
/// use one of its own.
#[cfg(windows)]
pub(super) struct Registry {
    user: String,
}

#[cfg(windows)]
impl Registry {
    pub(super) fn new() -> Self {
        Registry {
            user: "Environment".into(),
        }
    }

    /// `Path` in `key`, with `%NAME%` left as it is, and its type.
    fn read(
        root: &windows_registry::Key,
        key: &str,
    ) -> io::Result<(String, windows_registry::Type)> {
        use windows_registry::Type;
        /// `ERROR_FILE_NOT_FOUND`: no such key or value.
        const MISSING: i32 = 0x8007_0002_u32 as i32;
        match root.open(key).and_then(|k| k.get_value("Path")) {
            Ok(v) if matches!(v.ty(), Type::String | Type::ExpandString) => {
                let text = String::from_utf16(v.as_wide()).map_err(io::Error::other)?;
                Ok((text.trim_end_matches('\0').to_string(), v.ty()))
            }
            Ok(_) => Err(io::Error::other("Path in the registry is not text")),
            Err(e) if e.code().0 == MISSING => Ok((String::new(), Type::ExpandString)),
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }
}

#[cfg(windows)]
impl Paths for Registry {
    fn machine(&self) -> io::Result<String> {
        let key = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
        Ok(Self::read(windows_registry::LOCAL_MACHINE, key)?.0)
    }

    fn user(&self) -> io::Result<String> {
        Ok(Self::read(windows_registry::CURRENT_USER, &self.user)?.0)
    }

    /// Not `setx`, which cuts a `PATH` at 1,024 characters and fills in its
    /// `%NAME%`s. New terminals see it at once: Explorer is told.
    fn set_user(&self, path: &str) -> io::Result<()> {
        use windows_registry::{CURRENT_USER, Type};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
        };
        let (_, ty) = Self::read(CURRENT_USER, &self.user)?;
        CURRENT_USER
            .create(&self.user)
            .and_then(|k| match ty {
                Type::String => k.set_string("Path", path),
                _ => k.set_expand_string("Path", path),
            })
            .map_err(|e| io::Error::other(e.to_string()))?;
        let what: Vec<u16> = "Environment\0".encode_utf16().collect();
        let mut answer = 0;
        // SAFETY: `what` is null-terminated and outlives the call, which
        // waits for each window at most a second.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                what.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                1000,
                &mut answer,
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        machine: String,
        user: RefCell<String>,
        locked: bool,
    }

    impl Paths for Fake {
        fn machine(&self) -> io::Result<String> {
            Ok(self.machine.clone())
        }
        fn user(&self) -> io::Result<String> {
            Ok(self.user.borrow().clone())
        }
        fn set_user(&self, path: &str) -> io::Result<()> {
            if self.locked {
                return Err(io::Error::other("the registry is locked"));
            }
            *self.user.borrow_mut() = path.into();
            Ok(())
        }
    }

    struct Pc {
        dir: tempfile::TempDir,
        paths: Fake,
    }

    impl Pc {
        fn new(user: &str) -> Self {
            let pc = Pc {
                dir: tempfile::tempdir().unwrap(),
                paths: Fake::default(),
            };
            pc.install("Posta");
            pc.has(user);
            pc
        }
        /// `~` stands for the test's folder.
        fn has(&self, user: &str) {
            *self.paths.user.borrow_mut() = user.replace('~', &self.s(""));
        }
        fn at(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }
        fn s(&self, rel: &str) -> String {
            let s = self.at(rel).to_string_lossy().into_owned();
            s.trim_end_matches(['/', '\\']).to_string()
        }
        fn file(&self, rel: &str) {
            std::fs::create_dir_all(self.at(rel).parent().unwrap()).unwrap();
            std::fs::write(self.at(rel), "").unwrap();
        }
        fn install(&self, rel: &str) {
            for f in ["posta.exe", "posta-mcp.exe", "posta-desktop.exe"] {
                self.file(&format!("{rel}/{f}"));
            }
        }
        fn exe(&self) -> PathBuf {
            self.at("Posta").join("posta.exe")
        }
        fn look(&self) -> Seen {
            look(&self.paths, &self.exe()).unwrap()
        }
        fn add(&self) -> Result<()> {
            add(&self.paths, &self.exe())
        }
        fn remove(&self) -> Result<()> {
            remove(&self.paths, &self.exe())
        }
        /// With `~` and `/`, so it reads the same on every system.
        fn user(&self) -> String {
            let raw = self.paths.user.borrow().replace(&self.s(""), "~");
            raw.replace('\\', "/")
        }
        fn is_added(&self) -> bool {
            matches!(self.look().state, CommandState::Added { .. })
        }
    }

    #[test]
    fn adds_the_install_folder_and_keeps_the_rest_as_it_was() {
        let pc = Pc::new(r"%USERPROFILE%\bin;C:\Tools\;;~/x");
        assert_eq!(pc.look().state, CommandState::NotAdded);
        pc.add().unwrap();
        assert!(pc.is_added() && pc.look().removable);
        assert_eq!(pc.user(), "%USERPROFILE%/bin;C:/Tools/;;~/x;~/Posta");
        let raw = pc.paths.user.borrow().clone();
        assert!(raw.starts_with(r"%USERPROFILE%\bin;C:\Tools\;;"), "{raw}");
        pc.add().unwrap();
        assert_eq!(pc.user().matches("Posta").count(), 1, "{}", pc.user());
        pc.remove().unwrap();
        assert_eq!(pc.user(), "%USERPROFILE%/bin;C:/Tools/;;~/x");
        assert_eq!(pc.look().state, CommandState::NotAdded);
    }

    #[test]
    fn an_empty_path_and_a_last_semicolon() {
        for (before, after) in [("", "~/Posta"), ("~/x;", "~/x;~/Posta")] {
            let pc = Pc::new(before);
            pc.add().unwrap();
            assert_eq!(pc.user(), after);
        }
    }

    #[test]
    fn finds_the_folder_however_it_is_written() {
        for entry in ["~/Posta/", "~/Posta\\", "\"~/Posta\"", " ~/Posta "] {
            let pc = Pc::new(entry);
            assert!(pc.is_added(), "{entry}");
            pc.remove().unwrap();
            assert_eq!(pc.user(), "", "{entry}");
        }
    }

    #[test]
    fn a_folder_with_a_semicolon_is_quoted() {
        let pc = Pc::new("~/x");
        pc.install("a;b/Posta");
        let exe = pc.at("a;b/Posta/posta.exe");
        add(&pc.paths, &exe).unwrap();
        assert_eq!(pc.user(), "~/x;\"~/a;b/Posta\"");
        let s = look(&pc.paths, &exe).unwrap().state;
        assert!(matches!(s, CommandState::Added { .. }), "{s:?}");
    }

    #[test]
    fn a_moved_posta_is_repaired_in_its_place() {
        // Gone, and another copy that is still there.
        for other in ["~/old/Posta", "~/second/Posta"] {
            let pc = Pc::new(&format!("~/a;{other};~/b"));
            pc.install("second/Posta");
            let s = pc.look();
            assert!(matches!(s.state, CommandState::Moved { .. }), "{s:?}");
            assert!(s.removable);
            pc.add().unwrap();
            assert_eq!(pc.user(), "~/a;~/Posta;~/b");
            assert!(pc.is_added());
            assert!(pc.at("second/Posta/posta.exe").is_file());
        }
    }

    /// A folder that is only away (another drive) isn't taken off the
    /// `PATH` unless it is what the screen showed.
    #[test]
    fn remove_takes_only_what_was_shown() {
        let pc = Pc::new("~/Posta;~/away/Posta");
        assert!(pc.is_added());
        pc.remove().unwrap();
        assert_eq!(pc.user(), "~/away/Posta");
        assert!(matches!(pc.look().state, CommandState::Moved { .. }));
        pc.remove().unwrap();
        assert_eq!(pc.user(), "");

        let pc = Pc::new("~/mail;~/away/Posta");
        pc.file("mail/posta.exe");
        assert!(!pc.look().removable);
        assert!(pc.remove().is_err());
        assert_eq!(pc.user(), "~/mail;~/away/Posta");
    }

    #[test]
    fn someone_elses_command_is_never_touched() {
        for f in ["mail/posta.exe", "mail/posta.cmd"] {
            let pc = Pc::new("~/mail");
            pc.file(f);
            let s = pc.look();
            assert!(
                matches!(&s.state, CommandState::Foreign { path, kept: None, .. } if Path::new(path) == pc.at(f)),
                "{s:?}"
            );
            assert!(!s.removable);
            assert!(pc.add().is_err() && pc.remove().is_err());
            assert_eq!(pc.user(), "~/mail");
        }
    }

    /// The computer's `PATH` comes first in a new terminal.
    #[test]
    fn a_command_on_the_computers_path_hides_ours() {
        let mut pc = Pc::new("~/Posta");
        pc.file("mail/posta.exe");
        pc.paths.machine = pc.s("mail");
        let s = pc.look();
        assert!(matches!(s.state, CommandState::Foreign { .. }), "{s:?}");
        assert!(s.removable, "ours can still go");
        pc.remove().unwrap();
        assert_eq!(pc.user(), "");
    }

    #[test]
    fn on_the_computers_path_it_is_added_but_not_ours_to_remove() {
        let mut pc = Pc::new("~/x");
        pc.paths.machine = pc.s("Posta");
        assert!(pc.is_added() && !pc.look().removable);
        assert!(pc.remove().is_err());
        assert_eq!(pc.user(), "~/x");
    }

    #[test]
    fn a_failed_change_says_why() {
        let mut pc = Pc::new("~/x");
        pc.paths.locked = true;
        let e = pc.add().unwrap_err().to_string();
        assert!(e.contains("the registry is locked"), "{e}");
        assert_eq!(pc.look().state, CommandState::NotAdded);
    }

    /// The real registry, in a key of the test's own.
    #[cfg(windows)]
    #[test]
    fn the_registry_keeps_a_path_and_its_kind() {
        use windows_registry::{CURRENT_USER, Type};
        let key = format!(r"Software\PostaTest-{}", std::process::id());
        let r = Registry { user: key.clone() };
        assert_eq!(r.user().unwrap(), "");
        assert!(!r.machine().unwrap().is_empty());
        r.set_user(r"%USERPROFILE%\bin;C:\Posta").unwrap();
        assert_eq!(r.user().unwrap(), r"%USERPROFILE%\bin;C:\Posta");
        let k = CURRENT_USER.create(&key).unwrap();
        assert_eq!(k.get_type("Path").unwrap(), Type::ExpandString);
        k.set_string("Path", r"C:\é").unwrap();
        r.set_user(r"C:\é;C:\Posta").unwrap();
        assert_eq!(k.get_type("Path").unwrap(), Type::String);
        assert_eq!(r.user().unwrap(), r"C:\é;C:\Posta");
        CURRENT_USER.remove_tree(&key).unwrap();
    }
}
