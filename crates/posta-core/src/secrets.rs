//! Channel credentials. Default: the OS keychain (`keyring`). With
//! `POSTA_SECRETS=file` they go in `<data_dir>/secrets.json` (mode 0600 on
//! Unix), for tests and headless Linux. `POSTA_SECRETS=memory` keeps them in
//! memory only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::{Error, Result};
use crate::providers::Secrets;

pub trait SecretStore: Send + Sync {
    fn get(&self, channel_id: &str) -> Result<Option<Secrets>>;
    fn set(&self, channel_id: &str, secrets: &Secrets) -> Result<()>;
    fn delete(&self, channel_id: &str) -> Result<()>;
}

/// Picks the store from `POSTA_SECRETS` (`file`, `memory`, else keychain).
/// The keychain service is `posta` for the Default workspace (as before
/// workspaces) and `posta.workspace.<id>` for the others, whose names are
/// also recorded in their folder (see [`crate::workspace`]).
pub fn from_env(data_dir: &Path) -> Box<dyn SecretStore> {
    match std::env::var("POSTA_SECRETS").as_deref() {
        Ok("file") => Box::new(FileSecretStore::new(data_dir.join("secrets.json"))),
        Ok("memory") => Box::new(MemorySecretStore::default()),
        _ => {
            let service = crate::workspace::keychain_service(data_dir);
            let store = Box::new(KeyringSecretStore::new(&service));
            if service == crate::workspace::DEFAULT_KEYCHAIN_SERVICE {
                store
            } else {
                Box::new(crate::workspace::IndexedSecretStore::new(
                    store,
                    data_dir.join(crate::workspace::SECRET_NAMES_FILE),
                ))
            }
        }
    }
}

#[derive(Default)]
pub struct MemorySecretStore(Mutex<HashMap<String, Secrets>>);

impl SecretStore for MemorySecretStore {
    fn get(&self, id: &str) -> Result<Option<Secrets>> {
        Ok(self.0.lock().unwrap().get(id).cloned())
    }
    fn set(&self, id: &str, s: &Secrets) -> Result<()> {
        self.0.lock().unwrap().insert(id.into(), s.clone());
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<()> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

pub struct FileSecretStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileSecretStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<HashMap<String, Secrets>> {
        match std::fs::read(&self.path) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes a fresh temporary file, readable by this user only from the
    /// moment it exists (mode 0600 on Unix), then moves it into place.
    fn save(&self, map: &HashMap<String, Secrets>) -> Result<()> {
        use std::io::Write;
        let tmp = self.path.with_extension("json.tmp");
        // A leftover file (another mode, or a link) is never written through.
        match std::fs::remove_file(&tmp) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(map)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

impl SecretStore for FileSecretStore {
    fn get(&self, id: &str) -> Result<Option<Secrets>> {
        let _g = self.lock.lock().unwrap();
        Ok(self.load()?.remove(id))
    }
    fn set(&self, id: &str, s: &Secrets) -> Result<()> {
        let _g = self.lock.lock().unwrap();
        let mut map = self.load()?;
        map.insert(id.into(), s.clone());
        self.save(&map)
    }
    fn delete(&self, id: &str) -> Result<()> {
        let _g = self.lock.lock().unwrap();
        let mut map = self.load()?;
        if map.remove(id).is_some() {
            self.save(&map)?;
        }
        Ok(())
    }
}

/// One keychain entry per channel: service `posta`, account = channel id.
pub struct KeyringSecretStore {
    service: String,
}

impl KeyringSecretStore {
    pub fn new(service: &str) -> Self {
        Self {
            service: service.into(),
        }
    }
    fn entry(&self, id: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, id).map_err(|e| Error::Secret(e.to_string()))
    }
}

impl SecretStore for KeyringSecretStore {
    fn get(&self, id: &str) -> Result<Option<Secrets>> {
        match self.entry(id)?.get_password() {
            Ok(s) => Ok(Some(serde_json::from_str(&s)?)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(Error::Secret(e.to_string())),
        }
    }
    fn set(&self, id: &str, s: &Secrets) -> Result<()> {
        self.entry(id)?
            .set_password(&serde_json::to_string(s)?)
            .map_err(|e| Error::Secret(e.to_string()))
    }
    fn delete(&self, id: &str) -> Result<()> {
        match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(Error::Secret(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn roundtrip(store: &dyn SecretStore) {
        let mut s = Secrets::new();
        s.insert("token".into(), json!("abc"));
        assert_eq!(store.get("c1").unwrap(), None);
        store.set("c1", &s).unwrap();
        assert_eq!(store.get("c1").unwrap(), Some(s));
        store.delete("c1").unwrap();
        assert_eq!(store.get("c1").unwrap(), None);
        store.delete("c1").unwrap();
    }

    /// Review finding: the temporary file was written first and made
    /// private after, and an existing one was written through (keeping its
    /// mode, or following a link).
    #[cfg(unix)]
    #[test]
    fn the_temporary_file_is_private_and_new() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        let victim = dir.path().join("elsewhere.txt");
        std::fs::write(&victim, "untouched").unwrap();
        std::os::unix::fs::symlink(&victim, path.with_extension("json.tmp")).unwrap();
        let store = FileSecretStore::new(path.clone());
        let mut s = Secrets::new();
        s.insert("token".into(), json!("abc"));
        store.set("c1", &s).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(store.get("c1").unwrap(), Some(s));
    }

    #[test]
    fn memory_store() {
        roundtrip(&MemorySecretStore::default());
    }

    #[test]
    fn file_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        roundtrip(&FileSecretStore::new(path.clone()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
