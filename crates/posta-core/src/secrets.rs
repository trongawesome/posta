//! Channel credentials. Default: the OS keychain (`keyring`); on macOS all of
//! a workspace's keys are kept in one keychain item (see [`VaultSecretStore`]),
//! so macOS asks for access once instead of once per channel. With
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
            let store = keychain_store(&service);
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

/// The keychain store for `service`. On macOS: one item for every key, with
/// the older one-item-per-key entries moved into it as they are read. Elsewhere
/// one item per key, as before (Windows' Credential Manager holds at most
/// 2,560 bytes per item, too little for every channel's tokens together).
fn keychain_store(service: &str) -> Box<dyn SecretStore> {
    if cfg!(target_os = "macos") {
        Box::new(VaultSecretStore::new(
            KeyringBlob::new(service, VAULT_ACCOUNT),
            Box::new(KeyringSecretStore::new(service)),
        ))
    } else {
        Box::new(KeyringSecretStore::new(service))
    }
}

/// The account name of the one keychain item that holds every key.
pub const VAULT_ACCOUNT: &str = "posta-vault";

/// One stored text: a keychain item, or memory in tests.
pub trait Blob: Send + Sync {
    fn read(&self) -> Result<Option<String>>;
    fn write(&self, text: &str) -> Result<()>;
    fn remove(&self) -> Result<()>;
}

/// A keychain item as a [`Blob`].
pub struct KeyringBlob {
    service: String,
    account: String,
}

impl KeyringBlob {
    pub fn new(service: &str, account: &str) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }
    fn entry(&self) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, &self.account).map_err(|e| Error::Secret(e.to_string()))
    }
}

impl Blob for KeyringBlob {
    fn read(&self) -> Result<Option<String>> {
        match self.entry()?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(Error::Secret(e.to_string())),
        }
    }
    fn write(&self, text: &str) -> Result<()> {
        self.entry()?
            .set_password(text)
            .map_err(|e| Error::Secret(e.to_string()))
    }
    fn remove(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(Error::Secret(e.to_string())),
        }
    }
}

/// Every key in one stored map (`{name: secrets}`), so the system asks for
/// access to one item, not one per channel.
///
/// Keys saved by older versions, one item each, are still found in `legacy`:
/// the first read of one copies it into the map and removes the old item.
/// The map is read again for every call, never cached, because the app, the
/// `posta` command and the MCP server share it and each may refresh a token.
pub struct VaultSecretStore<B: Blob> {
    blob: B,
    legacy: Box<dyn SecretStore>,
    lock: Mutex<()>,
}

impl<B: Blob> VaultSecretStore<B> {
    pub fn new(blob: B, legacy: Box<dyn SecretStore>) -> Self {
        Self {
            blob,
            legacy,
            lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<HashMap<String, Secrets>> {
        match self.blob.read()? {
            Some(text) => Ok(serde_json::from_str(&text)?),
            None => Ok(HashMap::new()),
        }
    }

    fn save(&self, map: &HashMap<String, Secrets>) -> Result<()> {
        if map.is_empty() {
            self.blob.remove()
        } else {
            self.blob.write(&serde_json::to_string(map)?)
        }
    }
}

impl<B: Blob> SecretStore for VaultSecretStore<B> {
    fn get(&self, id: &str) -> Result<Option<Secrets>> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.load()?;
        if let Some(s) = map.get(id) {
            return Ok(Some(s.clone()));
        }
        // Not moved yet: take it from its own item, then keep it in the map.
        let Some(s) = self.legacy.get(id)? else {
            return Ok(None);
        };
        map.insert(id.into(), s.clone());
        self.save(&map)?;
        // The copy is safe in the map; a failure to remove the old item only leaves a duplicate.
        let _ = self.legacy.delete(id);
        Ok(Some(s))
    }
    fn set(&self, id: &str, s: &Secrets) -> Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.load()?;
        map.insert(id.into(), s.clone());
        self.save(&map)?;
        // An older item of the same name would otherwise outlive this one.
        let _ = self.legacy.delete(id);
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.load()?;
        if map.remove(id).is_some() {
            self.save(&map)?;
        }
        self.legacy.delete(id)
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

    #[derive(Default)]
    struct MemoryBlob(Mutex<Option<String>>);
    impl Blob for &MemoryBlob {
        fn read(&self) -> Result<Option<String>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn write(&self, text: &str) -> Result<()> {
            *self.0.lock().unwrap() = Some(text.into());
            Ok(())
        }
        fn remove(&self) -> Result<()> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    /// A shared legacy store, so the test can look at it after the vault used it.
    struct Shared(std::sync::Arc<MemorySecretStore>);
    impl SecretStore for Shared {
        fn get(&self, id: &str) -> Result<Option<Secrets>> {
            self.0.get(id)
        }
        fn set(&self, id: &str, s: &Secrets) -> Result<()> {
            self.0.set(id, s)
        }
        fn delete(&self, id: &str) -> Result<()> {
            self.0.delete(id)
        }
    }

    #[test]
    fn vault_store() {
        let blob = MemoryBlob::default();
        roundtrip(&VaultSecretStore::new(
            &blob,
            Box::new(MemorySecretStore::default()),
        ));
        // Empty again: the one item is removed, not left holding "{}".
        assert_eq!(blob.0.lock().unwrap().as_deref(), None);
    }

    #[test]
    fn vault_moves_old_items_in_once() {
        let blob = MemoryBlob::default();
        let legacy = std::sync::Arc::new(MemorySecretStore::default());
        let mut old = Secrets::new();
        old.insert("token".into(), json!("from-before"));
        legacy.set("c1", &old).unwrap();
        let vault = VaultSecretStore::new(&blob, Box::new(Shared(legacy.clone())));

        assert_eq!(vault.get("c1").unwrap(), Some(old.clone()));
        // Moved: in the one item, gone from its own.
        assert_eq!(legacy.get("c1").unwrap(), None);
        assert!(
            blob.0
                .lock()
                .unwrap()
                .as_deref()
                .unwrap()
                .contains("from-before")
        );
        assert_eq!(vault.get("c1").unwrap(), Some(old));
        assert_eq!(vault.get("missing").unwrap(), None);
    }

    #[test]
    fn vault_set_replaces_an_old_item_of_the_same_name() {
        let blob = MemoryBlob::default();
        let legacy = std::sync::Arc::new(MemorySecretStore::default());
        let mut old = Secrets::new();
        old.insert("token".into(), json!("old"));
        legacy.set("c1", &old).unwrap();
        let vault = VaultSecretStore::new(&blob, Box::new(Shared(legacy.clone())));
        let mut new = Secrets::new();
        new.insert("token".into(), json!("new"));
        vault.set("c1", &new).unwrap();
        assert_eq!(legacy.get("c1").unwrap(), None);
        vault.delete("c1").unwrap();
        assert_eq!(vault.get("c1").unwrap(), None);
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
