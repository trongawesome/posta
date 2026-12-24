//! Putting the `posta` command on the `PATH` (macOS and Linux), in temporary
//! folders only: `CliEnv::new` never looks at the real `/usr/local/bin`.
//! macOS's password window is played by a script. The Windows rules are
//! tested in `src/terminal_command/windows.rs`.
#![cfg(unix)]

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use posta_core::ai_cli::{CliEnv, Output, ProcessRunner, Run, SystemRunner};
use posta_core::assistant_setup::NoServer;
use posta_core::terminal_command::{self as command, CommandReport, CommandState};

/// Real programs, except that `/usr/bin/osascript` is the test's script.
struct Fake(PathBuf);

#[async_trait::async_trait]
impl ProcessRunner for Fake {
    async fn run(&self, mut run: Run) -> std::io::Result<Option<Output>> {
        if run.program == Path::new("/usr/bin/osascript") {
            run.program = self.0.clone();
        }
        SystemRunner.run(run).await
    }
}

struct Mac {
    dir: tempfile::TempDir,
    /// What a new terminal's `PATH` is.
    path: Vec<&'static str>,
}

const APP: &str = "Applications/Posta.app/Contents/MacOS";

impl Mac {
    /// `bin` stands for `/usr/local/bin`, `home/.local/bin` for the person's.
    fn new() -> Self {
        let m = Mac {
            dir: tempfile::tempdir().unwrap(),
            path: vec!["bin", "sys"],
        };
        for d in ["bin", "sys", "home"] {
            std::fs::create_dir_all(m.at(d)).unwrap();
        }
        m.app(APP);
        m
    }
    fn at(&self, rel: &str) -> PathBuf {
        // The real path: macOS keeps temporary folders behind a link.
        self.dir.path().canonicalize().unwrap().join(rel)
    }
    fn program(&self, rel: &str, body: &str) {
        let p = self.at(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn app(&self, rel: &str) {
        self.program(&format!("{rel}/posta"), "echo 'posta 0.1.0'");
        self.program(&format!("{rel}/posta-mcp"), "echo 'posta-mcp 0.1.0'");
        self.program(&format!("{rel}/posta-desktop"), "exit 0");
    }
    fn exe(&self) -> PathBuf {
        self.at(APP).join("posta-desktop")
    }
    fn link(&self, target: &Path, rel: &str) {
        symlink(target, self.at(rel)).unwrap();
    }
    fn target(&self, rel: &str) -> Option<PathBuf> {
        std::fs::read_link(self.at(rel)).ok()
    }
    fn mode(&self, rel: &str, mode: u32) {
        std::fs::set_permissions(self.at(rel), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    fn env(&self) -> CliEnv {
        let path: Vec<_> = self
            .path
            .iter()
            .map(|p| self.at(p).to_string_lossy().into_owned())
            .collect();
        let home = self.at("home");
        let vars = vec![
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("SHELL".to_string(), "/bin/zsh".to_string()),
        ];
        let runner = Arc::new(Fake(self.at("osascript")));
        let mut env = CliEnv::new(runner, home, path.join(":"), vars);
        env.bins = vec![self.at("bin"), self.at("home/.local/bin")];
        env
    }
    async fn status(&self) -> CommandReport {
        command::status(&self.env(), &self.exe()).await.unwrap()
    }
    async fn add(&self, replace: bool) -> posta_core::Result<CommandReport> {
        command::add(&self.env(), &self.exe(), replace, &|s| s.to_string()).await
    }
    async fn remove(&self) -> posta_core::Result<CommandReport> {
        command::remove(&self.env(), &self.exe(), &|s| s.to_string()).await
    }
    fn s(&self, rel: &str) -> String {
        self.at(rel).to_string_lossy().into_owned()
    }
    fn added(&self, rel: &str) -> CommandState {
        CommandState::Added { path: self.s(rel) }
    }
}

#[tokio::test]
async fn adds_a_link_and_a_new_terminal_finds_it() {
    let m = Mac::new();
    let s = m.status().await;
    assert_eq!(s.state, CommandState::NotAdded);
    assert!(!s.needs_password && !s.removable, "{s:?}");
    assert_eq!(s.place, m.s("bin"));

    let s = m.add(false).await.unwrap();
    assert_eq!(s.state, m.added("bin/posta"));
    assert!(s.removable);
    assert_eq!(m.target("bin/posta"), Some(m.at(APP).join("posta")));
    // What the person does next.
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", "posta --version"])
        .env("PATH", m.at("bin"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "posta 0.1.0\n");
    // Again changes nothing.
    assert_eq!(m.add(false).await.unwrap(), s);
}

#[tokio::test]
async fn removes_its_own_link() {
    let m = Mac::new();
    m.add(false).await.unwrap();
    let s = m.remove().await.unwrap();
    assert_eq!(s.state, CommandState::NotAdded);
    assert!(!m.at("bin/posta").is_symlink());
    assert!(m.at(APP).join("posta").is_file(), "the program stays");
    assert_eq!(m.remove().await.unwrap().state, CommandState::NotAdded);
}

#[tokio::test]
async fn a_moved_app_is_repaired() {
    let m = Mac::new();
    let old = m.at("Downloads/Posta.app/Contents/MacOS/posta");
    m.link(&old, "bin/posta");
    let moved = CommandState::Moved {
        path: m.s("bin/posta"),
        target: old.to_string_lossy().into_owned(),
    };
    let s = m.status().await;
    assert_eq!(s.state, moved);
    assert!(s.removable);
    assert_eq!(m.add(false).await.unwrap().state, m.added("bin/posta"));
    assert_eq!(m.target("bin/posta"), Some(m.at(APP).join("posta")));
}

#[tokio::test]
async fn a_second_copy_of_the_app_is_said_so() {
    let m = Mac::new();
    m.app("Other/Posta.app/Contents/MacOS");
    let other = m.at("Other/Posta.app/Contents/MacOS/posta");
    m.link(&other, "bin/posta");
    let s = m.status().await.state;
    assert!(
        matches!(&s, CommandState::Moved { target, .. } if *target == other.to_string_lossy()),
        "{s:?}"
    );
    assert_eq!(m.remove().await.unwrap().state, CommandState::NotAdded);
    assert!(other.is_file());
}

#[tokio::test]
async fn an_updated_app_needs_nothing() {
    let m = Mac::new();
    m.add(false).await.unwrap();
    std::fs::remove_dir_all(m.at("Applications")).unwrap();
    m.app(APP);
    assert_eq!(m.status().await.state, m.added("bin/posta"));
}

#[tokio::test]
async fn someone_elses_command_is_left_alone_until_asked() {
    let m = Mac::new();
    m.program("bin/posta", "echo 'a mail server'");
    let s = m.status().await;
    let foreign = CommandState::Foreign {
        path: m.s("bin/posta"),
        target: None,
        kept: Some("posta-old".into()),
    };
    assert_eq!(s.state, foreign);
    assert!(!s.removable && s.by_hand.is_none(), "{s:?}");
    let e = m.add(false).await.unwrap_err().to_string();
    assert!(e.contains(&m.s("bin/posta")), "{e}");
    assert!(m.remove().await.is_err());
    assert_eq!(m.status().await.state, foreign);

    // Asked for: the old one is kept beside it, and never over another.
    std::fs::write(m.at("bin/posta-old"), "older").unwrap();
    assert_eq!(m.add(true).await.unwrap().state, m.added("bin/posta"));
    let old = std::fs::read_to_string(m.at("bin/posta-old-2")).unwrap();
    assert!(old.contains("a mail server"));
    let older = std::fs::read_to_string(m.at("bin/posta-old")).unwrap();
    assert_eq!(older, "older");
}

#[tokio::test]
async fn a_link_to_another_program_is_not_ours() {
    let m = Mac::new();
    m.program("mail/posta", "echo mail");
    for target in [m.at("mail/posta"), m.at("gone/posta")] {
        m.link(&target, "bin/posta");
        let s = m.status().await;
        let target = Some(target.to_string_lossy().into_owned());
        assert!(
            matches!(&s.state, CommandState::Foreign { target: t, kept: Some(_), .. } if *t == target),
            "{s:?}"
        );
        assert!(m.add(false).await.is_err() && m.remove().await.is_err());
        std::fs::remove_file(m.at("bin/posta")).unwrap();
    }
}

#[tokio::test]
async fn a_folder_in_the_way_is_not_ours() {
    let m = Mac::new();
    std::fs::create_dir(m.at("bin/posta")).unwrap();
    assert!(matches!(
        m.status().await.state,
        CommandState::Foreign { .. }
    ));
    assert!(m.add(false).await.is_err());
    assert_eq!(std::fs::read_dir(m.at("bin/posta")).unwrap().count(), 0);
}

#[tokio::test]
async fn a_command_that_comes_first_is_never_called_added() {
    let mut m = Mac::new();
    m.add(false).await.unwrap();
    m.path = vec!["sys", "bin"];
    m.program("sys/posta", "echo mail");
    let s = m.status().await;
    let first = CommandState::Foreign {
        path: m.s("sys/posta"),
        target: None,
        kept: None,
    };
    assert_eq!(s.state, first);
    assert!(m.add(true).await.is_err(), "it is in another folder");
    assert!(m.at("sys/posta").is_file());
    // Ours, behind it, can still go.
    assert!(s.removable);
    assert_eq!(m.remove().await.unwrap().state, first);
    assert!(!m.at("bin/posta").is_symlink());
}

#[tokio::test]
async fn a_command_that_does_not_start_is_not_added() {
    let m = Mac::new();
    m.add(false).await.unwrap();
    m.program(&format!("{APP}/posta"), "echo 'bad data' >&2; exit 1");
    let s = m.status().await;
    assert!(
        matches!(&s.state, CommandState::Broken { message, .. } if message.contains("bad data")),
        "{s:?}"
    );
    m.remove().await.unwrap();
    let e = m.add(false).await.unwrap_err().to_string();
    assert!(e.contains("bad data"), "{e}");
    assert!(!m.at("bin/posta").is_symlink());
}

#[tokio::test]
async fn a_folder_no_terminal_searches_is_said_so() {
    let mut m = Mac::new();
    m.path = vec!["sys"];
    let s = m.add(false).await.unwrap();
    let CommandState::NotOnPath { path, line, file } = &s.state else {
        panic!("{s:?}");
    };
    assert_eq!(*path, m.s("bin/posta"));
    assert_eq!(*line, format!("export PATH=\"{}:$PATH\"", m.s("bin")));
    assert_eq!(file, "~/.zshrc");
    // The person does as told.
    m.path = vec!["bin", "sys"];
    assert_eq!(m.status().await.state, m.added("bin/posta"));
}

/// A shell that didn't say what it searches: never "Added".
#[tokio::test]
async fn an_unknown_path_is_unchecked() {
    let mut m = Mac::new();
    m.path = vec![];
    let s = m.add(false).await.unwrap();
    let path = m.s("bin/posta");
    assert_eq!(s.state, CommandState::Unchecked { path });
    assert_eq!(m.remove().await.unwrap().state, CommandState::NotAdded);
}

#[tokio::test]
async fn a_folder_that_needs_no_password_is_used_when_terminals_search_it() {
    let mut m = Mac::new();
    m.mode("bin", 0o555);
    let s = m.status().await;
    assert_eq!(s.place, m.s("bin"));
    assert_eq!(s.needs_password, cfg!(target_os = "macos"));
    assert!(s.by_hand.unwrap().starts_with("sudo ln -s "));

    m.path = vec!["home/.local/bin", "bin", "sys"];
    let s = m.status().await;
    assert_eq!(
        (s.place.as_str(), s.needs_password),
        ("~/.local/bin", false)
    );
    let s = m.add(false).await.unwrap();
    assert_eq!(s.state, m.added("home/.local/bin/posta"));
    m.mode("bin", 0o755);
}

#[tokio::test]
async fn a_disk_image_or_a_build_without_it_adds_nothing() {
    let m = Mac::new();
    std::fs::remove_file(m.at(APP).join("posta")).unwrap();
    assert_eq!(m.status().await.no_command, Some(NoServer::NotIncluded));
    assert!(m.add(false).await.is_err());
    if cfg!(target_os = "macos") {
        let exe = Path::new("/Volumes/Posta/Posta.app/Contents/MacOS/posta-desktop");
        let s = command::status(&m.env(), exe).await.unwrap();
        assert_eq!(s.no_command, Some(NoServer::MoveToApplications));
        let e = command::add(&m.env(), exe, false, &|s| s.to_string()).await;
        assert!(e.unwrap_err().to_string().contains("Applications"));
    }
    assert!(!m.at("bin/posta").is_symlink());
}

#[tokio::test]
async fn paths_with_spaces_and_quotes_work() {
    let m = Mac::new();
    let app = "It's $HOME `x`/Posta.app/Contents/MacOS";
    m.app(app);
    let exe = m.at(app).join("posta-desktop");
    let s = command::add(&m.env(), &exe, false, &|s| s.to_string()).await;
    assert_eq!(s.unwrap().state, m.added("bin/posta"));
    assert_eq!(m.target("bin/posta"), Some(m.at(app).join("posta")));
}

/// The package's own `/usr/bin/posta` is not a link Posta made.
#[tokio::test]
async fn an_installed_package_is_added_and_not_removable() {
    let m = Mac::new();
    m.app("sys");
    let exe = m.at("sys/posta-desktop");
    let s = command::status(&m.env(), &exe).await.unwrap();
    assert_eq!(s.state, m.added("sys/posta"));
    assert!(!s.removable);
    let s = command::remove(&m.env(), &exe, &|s| s.to_string()).await;
    assert!(s.is_err());
    assert!(m.at("sys/posta").is_file());
}

#[tokio::test]
async fn two_clicks_at_once_are_one_change() {
    let m = Mac::new();
    let (a, b) = tokio::join!(m.add(false), m.add(false));
    assert_eq!(a.unwrap(), b.unwrap());
}

// ------------------------------------------------- with a password (macOS)

/// Runs what it is given with the folder unlocked, as an administrator
/// could; `cancel` answers as macOS does when the person clicks Cancel.
#[cfg(target_os = "macos")]
fn password_window(m: &Mac, how: &str) {
    let (bin, log) = (m.s("bin"), m.s("log"));
    let run = match how {
        "cancel" => "echo '7:30: execution error: User canceled. (-128)' >&2; exit 1".to_string(),
        "slip" => format!(
            "chmod 755 '{bin}'; echo mail > '{bin}/posta'; /bin/sh -c \"$1\"; c=$?; chmod 555 '{bin}'; exit $c"
        ),
        _ => format!("chmod 755 '{bin}'; /bin/sh -c \"$1\"; c=$?; chmod 555 '{bin}'; exit $c"),
    };
    m.program(
        "osascript",
        &format!("PATH=/usr/bin:/bin\nwhile [ \"$1\" = -e ]; do echo \"$2\" >> '{log}'; shift 2; done\necho \"$2\" >> '{log}'\n{run}"),
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn asks_macos_for_a_password_when_the_folder_needs_one() {
    let m = Mac::new();
    m.mode("bin", 0o555);
    password_window(&m, "");
    let s = m.add(false).await.unwrap();
    assert_eq!(s.state, m.added("bin/posta"));
    assert!(s.needs_password, "removing needs it too");
    let log = std::fs::read_to_string(m.at("log")).unwrap();
    assert!(log.contains("with administrator privileges"), "{log}");
    assert!(
        log.contains("Posta wants to add the posta command"),
        "{log}"
    );
    assert_eq!(m.remove().await.unwrap().state, CommandState::NotAdded);
    m.mode("bin", 0o755);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn no_password_changes_nothing_and_leaves_a_way() {
    let m = Mac::new();
    m.mode("bin", 0o555);
    password_window(&m, "cancel");
    let e = m.add(false).await.unwrap_err().to_string();
    assert!(e.contains("No password was given"), "{e}");
    let s = m.status().await;
    assert_eq!(s.state, CommandState::NotAdded);
    let by_hand = s.by_hand.unwrap();
    assert!(by_hand.starts_with("sudo ln -s "), "{by_hand}");
    assert!(
        !by_hand.contains("ln -sf"),
        "never over something: {by_hand}"
    );
    m.mode("bin", 0o755);
}

/// Another program took the name while the password window was open.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_command_that_appears_meanwhile_is_not_overwritten() {
    let m = Mac::new();
    m.mode("bin", 0o555);
    password_window(&m, "slip");
    assert!(m.add(false).await.is_err());
    assert_eq!(
        std::fs::read_to_string(m.at("bin/posta")).unwrap(),
        "mail\n"
    );
    m.mode("bin", 0o755);
}

/// The person has their own folder; the clean Mac's doesn't exist yet.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_clean_macs_missing_folder_is_made() {
    let m = Mac::new();
    std::fs::create_dir(m.at("local")).unwrap();
    m.mode("local", 0o555);
    let mut env = m.env();
    env.path = format!("{}:{}", m.s("local/bin"), m.s("sys"));
    env.bins = vec![m.at("local/bin")];
    let s = command::status(&env, &m.exe()).await.unwrap();
    assert!(s.needs_password);
    let local = m.s("local");
    m.program(
        "osascript",
        &format!("PATH=/usr/bin:/bin\nwhile [ \"$1\" = -e ]; do shift 2; done\nchmod 755 '{local}'; /bin/sh -c \"$1\""),
    );
    let s = command::add(&env, &m.exe(), false, &|s| s.to_string()).await;
    assert_eq!(s.unwrap().state, m.added("local/bin/posta"));
}
