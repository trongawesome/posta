//! Separate workspaces (Additions 0.17): fully separate sets of channels,
//! posts, media, settings and secrets.
//!
//! Layout under the data root (`default_data_dir()`, or `POSTA_DATA_DIR`):
//!
//! - The root itself is the **Default** workspace, exactly as before:
//!   `posta.db`, `media/`, keychain service `posta`. Nothing is moved.
//! - Every other workspace is `<root>/workspaces/<id>/` with its own
//!   `posta.db` and `media/`, and a marker file `workspace.json` (`{"id"}`).
//!   Its secrets are under the keychain service `posta.workspace.<id>`,
//!   taken from the folder's name, never from the marker (see
//!   [`keychain_service`]). A folder there whose marker is missing or names
//!   another id is not opened or deleted ([`check_workspace_folder`]) until
//!   repaired (`posta workspaces repair`).
//! - `<root>/workspaces.json` lists the workspaces and which one is current.
//!   It is written only once a second workspace is created; without it the
//!   root is the only, current workspace.
//!
//! Each workspace folder has a `scheduler.lock` file. [`SchedulerLock`]
//! holds an OS lock on it while a scheduler runs for that folder, so the app
//! and `posta daemon` never send for the same workspace at once.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::providers::Secrets;
use crate::secrets::SecretStore;
use crate::{Posta, PostaOptions, default_data_dir};

/// The id of the workspace that lives in the data root.
pub const DEFAULT_WORKSPACE_ID: &str = "default";
/// Its name until renamed.
pub const DEFAULT_WORKSPACE_NAME: &str = "Default";
/// The registry, in the data root.
pub const REGISTRY_FILE: &str = "workspaces.json";
/// The folder holding the other workspaces, in the data root.
pub const WORKSPACES_DIR: &str = "workspaces";
/// In a workspace folder (not the root): `{"id": "..."}`.
pub const MARKER_FILE: &str = "workspace.json";
/// In every workspace folder: locked while a scheduler runs for it.
pub const SCHEDULER_LOCK_FILE: &str = "scheduler.lock";
/// In a workspace folder: the names (never the values) of the keychain
/// entries saved for it, so deleting the workspace finds them all.
pub const SECRET_NAMES_FILE: &str = "secret-names.json";
/// The keychain service of the Default workspace (unchanged since 0.1).
pub const DEFAULT_KEYCHAIN_SERVICE: &str = "posta";
/// Colours a workspace can have (the app maps them to its colour tokens).
pub const WORKSPACE_COLORS: &[&str] = &["gray", "blue", "green", "amber", "orange", "red"];
/// Longest workspace name, in characters.
pub const MAX_NAME_CHARS: usize = 60;

/// Fixed keychain names a workspace may use, besides channel ids,
/// `oauth-app:<platform>` and `webhook-secret-<id>`.
const FIXED_SECRET_NAMES: &[&str] = &[
    crate::ai::AI_SECRET_KEY,
    crate::email::EMAIL_PASSWORD_KEY,
    crate::links::shortener::SECRET_KEY,
    crate::MEDIA_BUCKET_KEY,
    crate::automation::local_api::LOCAL_API_TOKEN_KEY,
];

/// One workspace as listed in the registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    /// One of [`WORKSPACE_COLORS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// A single emoji shown before the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTime<Utc>>,
}

/// A workspace with where it lives and whether it is the current one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    #[serde(flatten)]
    pub workspace: Workspace,
    /// The registry's current workspace (the app opens it at start; the CLI
    /// and MCP server use it unless told otherwise).
    pub current: bool,
    /// The Default workspace (the data root; can't be deleted).
    pub is_default: bool,
    /// Its data folder.
    pub path: PathBuf,
}

impl WorkspaceInfo {
    pub fn id(&self) -> &str {
        &self.workspace.id
    }
    pub fn name(&self) -> &str {
        &self.workspace.name
    }
}

/// Name and look of a workspace to create or change. `color` and `emoji`
/// `None` (or blank) remove them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInput {
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub emoji: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    current: Option<String>,
    #[serde(default)]
    workspaces: Vec<Workspace>,
}

#[derive(Serialize, Deserialize)]
struct Marker {
    id: String,
}

/// Ids are made by Posta: lower-case letters, digits and `-`. Anything
/// else in a hand-edited registry is ignored, so no id can name a folder
/// outside `workspaces/`.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The workspace id recorded in `data_dir`'s marker file; `None` for the
/// Default workspace (the data root) and for any folder without a marker.
pub fn marker_id(data_dir: &Path) -> Option<String> {
    let bytes = std::fs::read(data_dir.join(MARKER_FILE)).ok()?;
    let m: Marker = serde_json::from_slice(&bytes).ok()?;
    (valid_id(&m.id) && m.id != DEFAULT_WORKSPACE_ID).then_some(m.id)
}

/// The workspace a data folder is by where it is: for any folder directly
/// inside a folder named `workspaces` (`<root>/workspaces/<name>/`), its
/// folder name; `None` for any other folder (the data root, which is the
/// Default workspace, and a `--data-dir` folder elsewhere). Symbolic links
/// are followed. The marker file plays no part.
pub fn folder_workspace_name(data_dir: &Path) -> Option<String> {
    let p = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let parent = p.parent()?;
    if parent.file_name()? != WORKSPACES_DIR {
        return None;
    }
    Some(p.file_name()?.to_string_lossy().into_owned())
}

/// The keychain service the secrets of `data_dir` are saved under, from
/// where the folder is (see [`folder_workspace_name`]):
/// `posta.workspace.<name>` for every folder inside a `workspaces` folder,
/// whatever its marker file says or whether it has one; `posta` only for
/// any other folder: the data root (the Default workspace, unchanged since
/// 0.1) and standalone `--data-dir` folders.
pub fn keychain_service(data_dir: &Path) -> String {
    match folder_workspace_name(data_dir) {
        Some(name) => format!("{DEFAULT_KEYCHAIN_SERVICE}.workspace.{name}"),
        None => DEFAULT_KEYCHAIN_SERVICE.to_string(),
    }
}

/// Checks that a folder inside `workspaces/` is a sound workspace folder
/// before it is opened or deleted: its name is a workspace id and its
/// marker file exists and names the same id. Other folders pass. The
/// message says how to repair it (`posta workspaces repair`).
pub fn check_workspace_folder(data_dir: &Path) -> Result<()> {
    let Some(name) = folder_workspace_name(data_dir) else {
        return Ok(());
    };
    if !valid_id(&name) || name == DEFAULT_WORKSPACE_ID {
        return Err(Error::Invalid(format!(
            "The folder {} is inside Posta's workspaces folder but is not a workspace Posta made. Move it elsewhere to use it.",
            data_dir.display()
        )));
    }
    let problem = match std::fs::read(data_dir.join(MARKER_FILE)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "has no workspace.json file",
        Err(_) => "has a workspace.json file Posta can't read",
        Ok(bytes) => match serde_json::from_slice::<Marker>(&bytes) {
            Err(_) => "has a damaged workspace.json file",
            Ok(m) if m.id != name => "has a workspace.json file naming another workspace",
            Ok(_) => return Ok(()),
        },
    };
    Err(Error::Invalid(format!(
        "The workspace folder {} {problem}, so Posta won't open or delete it (its saved keys could be mixed up with another workspace's). If this folder is the workspace {name:?}, repair it with `posta workspaces repair {name}`.",
        data_dir.display()
    )))
}

fn clean_input(input: &WorkspaceInput) -> Result<WorkspaceInput> {
    let name = input.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(Error::Invalid("Give the workspace a name.".into()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(Error::Invalid(format!(
            "Keep the workspace name under {MAX_NAME_CHARS} characters."
        )));
    }
    let color = match input.color.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(c) => {
            let c = c.to_ascii_lowercase();
            if !WORKSPACE_COLORS.contains(&c.as_str()) {
                return Err(Error::Invalid(format!(
                    "Unknown colour `{c}`. Use one of: {}.",
                    WORKSPACE_COLORS.join(", ")
                )));
            }
            Some(c)
        }
    };
    let emoji = match input.emoji.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(e) => {
            use unicode_segmentation::UnicodeSegmentation;
            if e.graphemes(true).count() != 1
                || e.len() > 32
                || e.chars().any(char::is_alphanumeric)
            {
                return Err(Error::Invalid("Use a single emoji.".into()));
            }
            Some(e.to_string())
        }
    };
    Ok(WorkspaceInput { name, color, emoji })
}

/// The registry of workspaces under one data root.
#[derive(Debug, Clone)]
pub struct Workspaces {
    root: PathBuf,
}

/// Serializes registry changes made in this process.
static REGISTRY_LOCK: Mutex<()> = Mutex::new(());

impl Workspaces {
    /// The workspaces under `root` (the Default workspace's folder).
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The workspaces under [`default_data_dir`].
    pub fn from_env() -> Self {
        Self::at(default_data_dir())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The data folder of workspace `id` (which must be a known id).
    fn dir(&self, id: &str) -> PathBuf {
        if id == DEFAULT_WORKSPACE_ID {
            self.root.clone()
        } else {
            self.root.join(WORKSPACES_DIR).join(id)
        }
    }

    fn load(&self) -> Result<RegistryFile> {
        let mut f: RegistryFile = match std::fs::read(self.root.join(REGISTRY_FILE)) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| {
                Error::Invalid(format!(
                    "The workspace list {} can't be read ({e}). Fix or remove the file.",
                    self.root.join(REGISTRY_FILE).display()
                ))
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => RegistryFile::default(),
            Err(e) => return Err(e.into()),
        };
        let mut seen = BTreeSet::new();
        f.workspaces
            .retain(|w| valid_id(&w.id) && seen.insert(w.id.clone()));
        if let Some(pos) = f
            .workspaces
            .iter()
            .position(|w| w.id == DEFAULT_WORKSPACE_ID)
        {
            let d = f.workspaces.remove(pos);
            f.workspaces.insert(0, d);
        } else {
            f.workspaces.insert(
                0,
                Workspace {
                    id: DEFAULT_WORKSPACE_ID.into(),
                    name: DEFAULT_WORKSPACE_NAME.into(),
                    color: None,
                    emoji: None,
                    created_at: None,
                },
            );
        }
        if !f
            .current
            .as_deref()
            .is_some_and(|c| f.workspaces.iter().any(|w| w.id == c))
        {
            f.current = Some(DEFAULT_WORKSPACE_ID.into());
        }
        Ok(f)
    }

    /// Writes a new file and renames it into place.
    fn save(&self, f: &RegistryFile) -> Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(&self.root)?;
        let path = self.root.join(REGISTRY_FILE);
        let tmp = self.root.join(format!("{REGISTRY_FILE}.tmp"));
        let mut file = File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(&RegistryFile {
            version: 1,
            current: f.current.clone(),
            workspaces: f.workspaces.clone(),
        })?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    fn info(&self, f: &RegistryFile, w: &Workspace) -> WorkspaceInfo {
        WorkspaceInfo {
            workspace: w.clone(),
            current: f.current.as_deref() == Some(w.id.as_str()),
            is_default: w.id == DEFAULT_WORKSPACE_ID,
            path: self.dir(&w.id),
        }
    }

    /// Every workspace, Default first, then in the order they were made.
    pub fn list(&self) -> Result<Vec<WorkspaceInfo>> {
        let f = self.load()?;
        Ok(f.workspaces.iter().map(|w| self.info(&f, w)).collect())
    }

    /// The current workspace (Default when the registry names none).
    pub fn current(&self) -> Result<WorkspaceInfo> {
        let f = self.load()?;
        let id = f
            .current
            .clone()
            .unwrap_or_else(|| DEFAULT_WORKSPACE_ID.into());
        let w = f
            .workspaces
            .iter()
            .find(|w| w.id == id)
            .expect("load keeps current");
        Ok(self.info(&f, w))
    }

    /// The workspace with this id.
    pub fn get(&self, id: &str) -> Result<WorkspaceInfo> {
        let f = self.load()?;
        f.workspaces
            .iter()
            .find(|w| w.id == id)
            .map(|w| self.info(&f, w))
            .ok_or_else(|| Error::NotFound(format!("workspace {id:?}")))
    }

    /// The workspace with this name (any case) or id.
    pub fn find(&self, name_or_id: &str) -> Result<WorkspaceInfo> {
        let f = self.load()?;
        let want = name_or_id.trim();
        f.workspaces
            .iter()
            .find(|w| w.name.to_lowercase() == want.to_lowercase())
            .or_else(|| f.workspaces.iter().find(|w| w.id == want))
            .map(|w| self.info(&f, w))
            .ok_or_else(|| {
                let names: Vec<&str> = f.workspaces.iter().map(|w| w.name.as_str()).collect();
                Error::Invalid(format!(
                    "There is no workspace called {want:?}. Workspaces: {}.",
                    names.join(", ")
                ))
            })
    }

    fn check_unique(f: &RegistryFile, name: &str, except: Option<&str>) -> Result<()> {
        if f.workspaces
            .iter()
            .any(|w| Some(w.id.as_str()) != except && w.name.to_lowercase() == name.to_lowercase())
        {
            return Err(Error::Invalid(format!(
                "There is already a workspace called {name:?}. Pick another name."
            )));
        }
        Ok(())
    }

    /// Makes a new, empty workspace (folder, database, media folder). It
    /// does not become current.
    pub fn create(&self, input: WorkspaceInput) -> Result<WorkspaceInfo> {
        let input = clean_input(&input)?;
        let _g = REGISTRY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut f = self.load()?;
        Self::check_unique(&f, &input.name, None)?;
        let id = loop {
            let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
            if !f.workspaces.iter().any(|w| w.id == id) && !self.dir(&id).exists() {
                break id;
            }
        };
        let dir = self.dir(&id);
        std::fs::create_dir_all(&dir)?;
        // The marker first: whatever opens the folder from now on uses the
        // workspace's own keychain service.
        std::fs::write(
            dir.join(MARKER_FILE),
            serde_json::to_vec_pretty(&Marker { id: id.clone() })?,
        )?;
        // Make the database now, so two programs opening the new workspace
        // at once never both set it up.
        drop(Posta::open_with(
            &dir,
            PostaOptions {
                secrets: Box::new(crate::secrets::MemorySecretStore::default()),
                ..PostaOptions::from_env(&dir)
            },
        )?);
        let w = Workspace {
            id,
            name: input.name,
            color: input.color,
            emoji: input.emoji,
            created_at: Some(Utc::now()),
        };
        f.workspaces.push(w.clone());
        self.save(&f)?;
        Ok(self.info(&f, &w))
    }

    /// Changes a workspace's name, colour and emoji.
    pub fn update(&self, id: &str, input: WorkspaceInput) -> Result<WorkspaceInfo> {
        let input = clean_input(&input)?;
        let _g = REGISTRY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut f = self.load()?;
        Self::check_unique(&f, &input.name, Some(id))?;
        let w = f
            .workspaces
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or_else(|| Error::NotFound(format!("workspace {id:?}")))?;
        w.name = input.name;
        w.color = input.color;
        w.emoji = input.emoji;
        let w = w.clone();
        self.save(&f)?;
        Ok(self.info(&f, &w))
    }

    /// Renames a workspace, keeping its colour and emoji.
    pub fn rename(&self, id: &str, name: &str) -> Result<WorkspaceInfo> {
        let w = self.get(id)?.workspace;
        self.update(
            id,
            WorkspaceInput {
                name: name.into(),
                color: w.color,
                emoji: w.emoji,
            },
        )
    }

    /// Makes `id` the current workspace.
    pub fn set_current(&self, id: &str) -> Result<WorkspaceInfo> {
        let _g = REGISTRY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut f = self.load()?;
        if !f.workspaces.iter().any(|w| w.id == id) {
            return Err(Error::NotFound(format!("workspace {id:?}")));
        }
        if f.current.as_deref() == Some(id) && self.root.join(REGISTRY_FILE).exists() {
            return self.get(id);
        }
        f.current = Some(id.into());
        self.save(&f)?;
        self.get(id)
    }

    /// Opens workspace `id`'s data.
    pub fn open(&self, id: &str) -> Result<Posta> {
        Posta::open(self.get(id)?.path)
    }

    /// Writes workspace `id`'s marker file again (making its folder if it
    /// is missing), for a folder [`check_workspace_folder`] refuses: one
    /// restored from a backup without `workspace.json`, or listed in a
    /// hand-edited registry. Only on request (`posta workspaces repair`):
    /// the folder's name decides its keychain entries either way.
    pub fn repair(&self, id: &str) -> Result<WorkspaceInfo> {
        if id == DEFAULT_WORKSPACE_ID {
            return Err(Error::Invalid(
                "The Default workspace has no marker file to repair.".into(),
            ));
        }
        let info = self.get(id)?;
        let dir = info.path.clone();
        if folder_workspace_name(&dir).as_deref() != Some(id) {
            return Err(Error::Invalid(format!(
                "{} is not the workspace folder of {id:?}.",
                dir.display()
            )));
        }
        let _g = REGISTRY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join(MARKER_FILE),
            serde_json::to_vec_pretty(&Marker { id: id.into() })?,
        )?;
        Ok(info)
    }

    /// Deletes workspace `id`: its keychain entries, its folder (database,
    /// media) and its registry entry. Refuses the Default workspace, a
    /// workspace whose scheduler runs (the app or `posta daemon`) and one
    /// with posts being sent. Secrets come from the store `POSTA_SECRETS`
    /// picks.
    pub async fn delete(&self, id: &str) -> Result<WorkspaceInfo> {
        self.delete_with(id, |dir| crate::secrets::from_env(dir))
            .await
    }

    /// [`Workspaces::delete`] with the secret store `secrets` makes for the
    /// workspace's folder (tests use a fake keychain).
    pub async fn delete_with(
        &self,
        id: &str,
        secrets: impl Fn(&Path) -> Box<dyn SecretStore>,
    ) -> Result<WorkspaceInfo> {
        if id == DEFAULT_WORKSPACE_ID {
            return Err(Error::Invalid(
                "The Default workspace can't be deleted.".into(),
            ));
        }
        let info = self.get(id)?;
        let dir = info.path.clone();
        let workspaces_dir = self.root.join(WORKSPACES_DIR);
        if dir == self.root || !dir.starts_with(&workspaces_dir) {
            return Err(Error::Invalid(
                "This folder is not a workspace folder.".into(),
            ));
        }
        // Never the Default workspace's keychain entries, however the
        // folder came to be.
        if keychain_service(&dir) == DEFAULT_KEYCHAIN_SERVICE {
            return Err(Error::Invalid(format!(
                "Posta won't delete {}: its saved keys would be the Default workspace's.",
                dir.display()
            )));
        }
        let lock = if dir.exists() {
            check_workspace_folder(&dir)?;
            let Some(lock) = SchedulerLock::try_acquire(&dir)? else {
                return Err(Error::Invalid(format!(
                    "Posta is running for the {} workspace (the app or `posta daemon`). Quit it or delete the workspace from the app.",
                    info.name()
                )));
            };
            let store = secrets(&dir);
            let names = {
                let posta = Posta::open_with(
                    &dir,
                    PostaOptions {
                        secrets: Box::new(crate::secrets::MemorySecretStore::default()),
                        ..PostaOptions::from_env(&dir)
                    },
                )?;
                let sending = posta.sending_count()?;
                if sending > 0 {
                    return Err(Error::Invalid(format!(
                        "{} being sent in the {} workspace right now. Try again when {} done.",
                        if sending == 1 {
                            "A post is".to_string()
                        } else {
                            format!("{sending} posts are")
                        },
                        info.name(),
                        if sending == 1 { "it is" } else { "they are" }
                    )));
                }
                secret_names(&posta, &dir).await?
            };
            for name in &names {
                store.delete(name)?;
            }
            Some(lock)
        } else {
            None
        };
        {
            let _g = REGISTRY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut f = self.load()?;
            f.workspaces.retain(|w| w.id != id);
            if f.current.as_deref() == Some(id) {
                f.current = Some(DEFAULT_WORKSPACE_ID.into());
            }
            self.save(&f)?;
        }
        drop(lock);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        Ok(info)
    }
}

/// Every keychain name workspace folder `dir` may have used: the ones
/// recorded by [`IndexedSecretStore`], the fixed ones, its channels,
/// webhooks and platform apps.
async fn secret_names(posta: &Posta, dir: &Path) -> Result<BTreeSet<String>> {
    let mut names: BTreeSet<String> = read_names(&dir.join(SECRET_NAMES_FILE));
    names.extend(FIXED_SECRET_NAMES.iter().map(|s| s.to_string()));
    for c in posta.channels().await? {
        names.insert(c.id);
    }
    for w in posta.webhooks().await? {
        names.insert(format!("webhook-secret-{}", w.id));
    }
    for p in crate::providers::ProviderRegistry::with_defaults(
        crate::providers::http::HttpClient::default(),
    )
    .all()
    {
        names.insert(format!("oauth-app:{}", p.info().id));
    }
    Ok(names)
}

fn read_names(path: &Path) -> BTreeSet<String> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// A secret store that also records the names it saves in a file (never
/// the values), so a workspace's keychain entries can all be found when it
/// is deleted. Used for workspaces other than Default.
pub struct IndexedSecretStore {
    inner: Box<dyn SecretStore>,
    names: PathBuf,
    lock: Mutex<()>,
}

impl IndexedSecretStore {
    pub fn new(inner: Box<dyn SecretStore>, names: PathBuf) -> Self {
        Self {
            inner,
            names,
            lock: Mutex::new(()),
        }
    }

    fn record(&self, name: &str, keep: bool) {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut names = read_names(&self.names);
        let changed = if keep {
            names.insert(name.to_string())
        } else {
            names.remove(name)
        };
        if changed && let Ok(bytes) = serde_json::to_vec_pretty(&names) {
            let tmp = self.names.with_extension("json.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &self.names);
            }
        }
    }
}

impl SecretStore for IndexedSecretStore {
    fn get(&self, name: &str) -> Result<Option<Secrets>> {
        self.inner.get(name)
    }
    fn set(&self, name: &str, s: &Secrets) -> Result<()> {
        // Recorded before saving: a name may be listed without an entry,
        // never an entry without its name.
        self.record(name, true);
        self.inner.set(name, s)
    }
    fn delete(&self, name: &str) -> Result<()> {
        self.inner.delete(name)?;
        self.record(name, false);
        Ok(())
    }
}

/// Held while a scheduler runs for a workspace folder: an OS lock on its
/// `scheduler.lock`, released when dropped or when the process ends.
#[derive(Debug)]
pub struct SchedulerLock {
    file: File,
    path: PathBuf,
}

impl SchedulerLock {
    /// Locks `dir`'s scheduler, or `None` if another scheduler (another
    /// process, or another lock in this one) holds it.
    pub fn try_acquire(dir: &Path) -> Result<Option<SchedulerLock>> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(SCHEDULER_LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(SchedulerLock { file, path })),
            Err(TryLockError::WouldBlock) => Ok(None),
            // A folder whose file system has no locks (some network
            // drives): without the lock two schedulers could send the same
            // post, so none runs, and the reason is shown.
            Err(TryLockError::Error(e)) => Err(Error::Invalid(format!(
                "Could not lock {} ({e}); the folder may be on a drive that does not support file locks",
                path.display()
            ))),
        }
    }

    /// Whether the lock still guards the workspace: its file is the one
    /// this lock holds. A deleted (or replaced) `scheduler.lock` lets another
    /// scheduler lock a new file and send the same posts.
    pub fn still_held(&self) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            match (self.file.metadata(), std::fs::metadata(&self.path)) {
                (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                _ => false,
            }
        }
        #[cfg(not(unix))]
        {
            // Rust opens files on Windows with FILE_SHARE_DELETE, so the
            // lock file can be deleted while held. It then stays "delete
            // pending" (no new file can be made at its path) until closed,
            // and reading its metadata fails: a missing or unreadable path
            // counts as lost.
            let _ = &self.file;
            std::fs::metadata(&self.path).is_ok()
        }
    }
}

/// How often a running scheduler checks that its lock file is still there.
pub const LOCK_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Why a scheduler stopped when its lock file was removed.
pub const SCHEDULER_LOCK_LOST: &str = "The scheduler stopped because its lock file (scheduler.lock) was removed, which would let a second scheduler send the same posts. Restart Posta (or `posta daemon`) to send again.";

/// What `posta daemon` says when the scheduler is already running.
pub const SCHEDULER_BUSY: &str = "Posta's scheduler is already running for this workspace (in the Posta app or another `posta daemon`). Only one may send its posts.";

impl Posta {
    /// The data folder this `Posta` opened.
    pub fn data_dir(&self) -> PathBuf {
        self.inner
            .media_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.inner.media_dir.clone())
    }

    /// Locks this data folder's scheduler (see [`SchedulerLock`]); `None`
    /// when another scheduler holds it.
    pub fn scheduler_lock(&self) -> Result<Option<SchedulerLock>> {
        SchedulerLock::try_acquire(&self.data_dir())
    }

    /// Posts being sent right now (status `publishing`).
    pub fn sending_count(&self) -> Result<usize> {
        self.db(|c| {
            let n: i64 = c.query_row(
                "SELECT COUNT(*) FROM posts WHERE status = 'publishing'",
                params![],
                |r| r.get(0),
            )?;
            Ok(n as usize)
        })
    }

    /// Runs the scheduler under `lock` until `shutdown` resolves, checking
    /// every `check_every` that the lock file is still the one locked. If it
    /// was removed, stops and answers [`SCHEDULER_LOCK_LOST`].
    pub async fn run_scheduler_locked<F>(
        &self,
        lock: SchedulerLock,
        shutdown: F,
        check_every: Duration,
    ) -> Result<()>
    where
        F: Future<Output = ()> + Send,
    {
        let dir = self.data_dir();
        crate::scheduler_state::clear_scheduler_problem(&dir);
        let lost = std::sync::atomic::AtomicBool::new(false);
        let result = {
            let watch = async {
                loop {
                    tokio::time::sleep(check_every).await;
                    if !lock.still_held() {
                        return;
                    }
                }
            };
            let stop = async {
                tokio::select! {
                    _ = shutdown => {}
                    _ = watch => lost.store(true, std::sync::atomic::Ordering::SeqCst),
                }
            };
            self.run_scheduler(stop).await
        };
        drop(lock);
        if lost.load(std::sync::atomic::Ordering::SeqCst) {
            tracing::error!("{SCHEDULER_LOCK_LOST}");
            crate::scheduler_state::record_scheduler_problem(&dir, SCHEDULER_LOCK_LOST);
            return Err(Error::Invalid(SCHEDULER_LOCK_LOST.into()));
        }
        if let Err(e) = &result {
            crate::scheduler_state::record_scheduler_problem(&dir, &e.to_string());
        }
        result
    }

    /// Runs the scheduler while holding this folder's lock, until
    /// `shutdown` resolves. While another scheduler holds the lock, tries
    /// again every `retry_every` (so the app takes over when a
    /// `posta daemon` stops).
    pub async fn run_scheduler_exclusive<F>(&self, shutdown: F, retry_every: Duration) -> Result<()>
    where
        F: Future<Output = ()> + Send,
    {
        tokio::pin!(shutdown);
        loop {
            let lock = self.scheduler_lock().inspect_err(|e| {
                crate::scheduler_state::record_scheduler_problem(&self.data_dir(), &e.to_string())
            })?;
            if let Some(lock) = lock {
                return self
                    .run_scheduler_locked(lock, &mut shutdown, LOCK_CHECK_EVERY)
                    .await;
            }
            tokio::select! {
                _ = &mut shutdown => return Ok(()),
                _ = tokio::time::sleep(retry_every) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecretStore;
    use serde_json::json;

    fn input(name: &str) -> WorkspaceInput {
        WorkspaceInput {
            name: name.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn delete_refuses_while_a_post_is_being_sent() {
        let root = tempfile::tempdir().unwrap();
        let ws = Workspaces::at(root.path());
        let a = ws.create(input("Client A")).unwrap();
        let posta = Posta::open_with(
            &a.path,
            PostaOptions {
                secrets: Box::new(MemorySecretStore::default()),
                ..PostaOptions::from_env(&a.path)
            },
        )
        .unwrap();
        // A post as the scheduler leaves it while it is being sent.
        posta
            .db(|c| {
                c.execute(
                    "INSERT INTO channels (id, provider, external_id, name, created_at) VALUES ('c1', 'mock', 'e1', 'M', '2026-01-01T00:00:00Z')",
                    [],
                )?;
                c.execute(
                    "INSERT INTO posts (id, group_id, channel_id, content, status, created_at, updated_at) \
                     VALUES ('p1', 'g1', 'c1', 'hi', 'publishing', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(posta.sending_count().unwrap(), 1);
        let mem = |_: &Path| -> Box<dyn SecretStore> { Box::new(MemorySecretStore::default()) };
        let err = ws.delete_with(&a.workspace.id, mem).await.unwrap_err();
        assert!(err.to_string().contains("being sent"), "{err}");
        assert!(a.path.join("posta.db").exists());
        assert_eq!(ws.list().unwrap().len(), 2);

        // Once it is sent, the workspace can go.
        posta
            .db(|c| {
                c.execute("UPDATE posts SET status = 'published'", [])?;
                Ok(())
            })
            .unwrap();
        drop(posta);
        ws.delete_with(&a.workspace.id, mem).await.unwrap();
        assert!(!a.path.exists());
        assert_eq!(ws.list().unwrap().len(), 1);
    }

    #[test]
    fn indexed_store_records_names_only() {
        let dir = tempfile::tempdir().unwrap();
        let names = dir.path().join(SECRET_NAMES_FILE);
        let s = IndexedSecretStore::new(Box::new(MemorySecretStore::default()), names.clone());
        let mut v = Secrets::new();
        v.insert("token".into(), json!("very-secret"));
        s.set("ai-keys", &v).unwrap();
        s.set("c1", &v).unwrap();
        assert_eq!(s.get("c1").unwrap(), Some(v));
        let text = std::fs::read_to_string(&names).unwrap();
        assert!(text.contains("ai-keys") && text.contains("c1"));
        assert!(!text.contains("very-secret"));
        s.delete("c1").unwrap();
        assert_eq!(read_names(&names), BTreeSet::from(["ai-keys".to_string()]));
    }

    #[test]
    fn hand_edited_ids_cannot_leave_the_workspaces_folder() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join(REGISTRY_FILE),
            r#"{"current":"../x","workspaces":[{"id":"../x","name":"Bad"},{"id":"ok-1","name":"Fine"}]}"#,
        )
        .unwrap();
        let ws = Workspaces::at(root.path());
        let list = ws.list().unwrap();
        let ids: Vec<&str> = list.iter().map(|w| w.id()).collect();
        assert_eq!(ids, ["default", "ok-1"]);
        assert!(ws.current().unwrap().is_default);
    }
}
