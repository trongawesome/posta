//! Separate workspaces (Additions 0.17): the registry, isolation between
//! workspaces, the Default workspace left as it was, the scheduler lock and
//! deleting. Secrets go to a fake keychain (a map keyed by service and
//! name) or a file; the real keychain is never touched.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use posta_core::providers::Secrets;
use posta_core::providers::mock::MockProvider;
use posta_core::workspace::{
    IndexedSecretStore, REGISTRY_FILE, SECRET_NAMES_FILE, keychain_service,
};
use posta_core::*;
use serde_json::json;

/// A stand-in for the OS keychain: entries by (service, name).
#[derive(Clone, Default)]
struct FakeKeychain(Arc<Mutex<HashMap<(String, String), Secrets>>>);

struct FakeEntry {
    chain: FakeKeychain,
    service: String,
}

impl SecretStore for FakeEntry {
    fn get(&self, name: &str) -> Result<Option<Secrets>> {
        let m = self.chain.0.lock().unwrap();
        Ok(m.get(&(self.service.clone(), name.to_string())).cloned())
    }
    fn set(&self, name: &str, s: &Secrets) -> Result<()> {
        let mut m = self.chain.0.lock().unwrap();
        m.insert((self.service.clone(), name.to_string()), s.clone());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<()> {
        let mut m = self.chain.0.lock().unwrap();
        m.remove(&(self.service.clone(), name.to_string()));
        Ok(())
    }
}

impl FakeKeychain {
    /// What `secrets::from_env` builds for `dir`, on this fake keychain.
    fn store_for(&self, dir: &Path) -> Box<dyn SecretStore> {
        let service = keychain_service(dir);
        let entry = Box::new(FakeEntry {
            chain: self.clone(),
            service: service.clone(),
        });
        if service == "posta" {
            entry
        } else {
            Box::new(IndexedSecretStore::new(entry, dir.join(SECRET_NAMES_FILE)))
        }
    }

    fn names(&self, service: &str) -> BTreeSet<String> {
        self.0
            .lock()
            .unwrap()
            .keys()
            .filter(|(s, _)| s == service)
            .map(|(_, n)| n.clone())
            .collect()
    }
}

fn open(dir: &Path, chain: &FakeKeychain) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(MockProvider::new()));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(SystemClock),
            secrets: chain.store_for(dir),
            registry,
            config: SchedulerConfig {
                poll_interval: Duration::from_millis(50),
                ..SchedulerConfig::default()
            },
        },
    )
    .unwrap()
}

async fn add_channel(p: &Posta, name: &str) -> Channel {
    let mut f = Fields::new();
    f.insert("name".into(), json!(name));
    p.add_channel("mock", f).await.unwrap()
}

async fn add_draft(p: &Posta, channel: &str, text: &str) -> Post {
    p.create_post(NewPost {
        channel_ids: vec![channel.into()],
        content: text.into(),
        mode: PostMode::Draft,
        ..Default::default()
    })
    .await
    .unwrap()
    .remove(0)
}

fn input(name: &str) -> WorkspaceInput {
    WorkspaceInput {
        name: name.into(),
        ..Default::default()
    }
}

fn entries(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[tokio::test]
async fn registry_create_rename_current_delete() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());

    // Without a registry: the root is the only, current workspace.
    let list = ws.list().unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].is_default && list[0].current);
    assert_eq!(list[0].name(), "Default");
    assert_eq!(list[0].path, root.path());
    assert!(!root.path().join(REGISTRY_FILE).exists());

    // Create.
    let a = ws
        .create(WorkspaceInput {
            name: "  Client   A ".into(),
            color: Some("Blue".into()),
            emoji: Some("🌿".into()),
        })
        .unwrap();
    assert_eq!(a.name(), "Client A");
    assert_eq!(a.workspace.color.as_deref(), Some("blue"));
    assert_eq!(a.workspace.emoji.as_deref(), Some("🌿"));
    assert!(!a.current && !a.is_default);
    assert!(a.path.starts_with(root.path().join("workspaces")));
    assert!(a.path.join("workspace.json").exists());
    assert!(root.path().join(REGISTRY_FILE).exists());
    let b = ws.create(input("Personal")).unwrap();
    assert_eq!(ws.list().unwrap().len(), 3);

    // Names are unique (any case) and checked.
    for bad in ["client a", "", "   "] {
        assert!(ws.create(input(bad)).is_err(), "{bad:?}");
    }
    assert!(ws.create(input(&"x".repeat(61))).is_err());
    let bad_colour = WorkspaceInput {
        name: "Z".into(),
        color: Some("#ff0000".into()),
        emoji: None,
    };
    assert!(ws.create(bad_colour).is_err());
    let bad_emoji = WorkspaceInput {
        name: "Z".into(),
        color: None,
        emoji: Some("ab".into()),
    };
    assert!(ws.create(bad_emoji).is_err());

    // Find by name (any case) or id.
    assert_eq!(ws.find("CLIENT a").unwrap().id(), a.id());
    assert_eq!(ws.find(a.id()).unwrap().id(), a.id());
    assert!(
        ws.find("Nobody")
            .unwrap_err()
            .to_string()
            .contains("Personal")
    );

    // Rename keeps the look; the name stays unique.
    let a2 = ws.rename(a.id(), "Client Alpha").unwrap();
    assert_eq!(a2.name(), "Client Alpha");
    assert_eq!(a2.workspace.emoji.as_deref(), Some("🌿"));
    assert!(ws.rename(a.id(), "personal").is_err());
    // The Default workspace can be renamed too.
    assert_eq!(ws.rename("default", "Me").unwrap().name(), "Me");

    // Current.
    ws.set_current(b.id()).unwrap();
    assert_eq!(ws.current().unwrap().id(), b.id());
    assert!(ws.set_current("nope").is_err());

    // Delete: never Default; the current one falls back to Default.
    assert!(
        ws.delete_with("default", |d| FakeKeychain::default().store_for(d))
            .await
            .is_err()
    );
    ws.delete_with(b.id(), |d| FakeKeychain::default().store_for(d))
        .await
        .unwrap();
    assert!(!b.path.exists());
    assert!(ws.current().unwrap().is_default);
    let ids: Vec<String> = ws
        .list()
        .unwrap()
        .iter()
        .map(|w| w.id().to_string())
        .collect();
    assert_eq!(ids, ["default".to_string(), a.id().to_string()]);
    assert!(ws.get(b.id()).is_err());
}

#[tokio::test]
async fn workspaces_are_isolated() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());
    let a = ws.create(input("Client A")).unwrap();
    let chain = FakeKeychain::default();

    let def = open(root.path(), &chain);
    let pa = open(&a.path, &chain);

    // A channel (with its secret), a post, a setting and an app secret in A.
    let ch = add_channel(&pa, "Shop").await;
    let post = add_draft(&pa, &ch.id, "Only for A").await;
    pa.set_time_zone(Some("Asia/Tokyo")).unwrap();
    let a_service = keychain_service(&a.path);
    assert_eq!(a_service, format!("posta.workspace.{}", a.id()));
    assert!(chain.names(&a_service).contains(&ch.id));

    // None of it is in the Default workspace.
    assert!(def.channels().await.unwrap().is_empty());
    assert!(def.get_post(&post.id).await.is_err());
    assert!(def.list_posts(None, None, None).await.unwrap().is_empty());
    assert_eq!(def.time_zone().unwrap().zone, None);
    assert!(chain.names("posta").is_empty());

    // And the other way round.
    let dch = add_channel(&def, "Me").await;
    add_draft(&def, &dch.id, "Only for Default").await;
    def.set_time_zone(Some("Europe/Paris")).unwrap();
    assert_eq!(pa.channels().await.unwrap().len(), 1);
    assert_eq!(pa.list_posts(None, None, None).await.unwrap().len(), 1);
    assert_eq!(pa.time_zone().unwrap().zone.as_deref(), Some("Asia/Tokyo"));
    assert_eq!(chain.names("posta"), BTreeSet::from([dch.id.clone()]));
    assert!(!chain.names(&a_service).contains(&dch.id));

    // Media lives in each workspace's own folder.
    assert_eq!(pa.data_dir(), a.path);
    assert_eq!(def.data_dir(), root.path());
}

#[tokio::test]
async fn an_existing_data_folder_is_the_default_workspace_untouched() {
    let root = tempfile::tempdir().unwrap();
    let chain = FakeKeychain::default();

    // A data folder made the old way, before workspaces.
    let (ch, post) = {
        let old = open(root.path(), &chain);
        let ch = add_channel(&old, "Old channel").await;
        let post = add_draft(&old, &ch.id, "Old post").await;
        old.set_time_zone(Some("America/New_York")).unwrap();
        (ch, post)
    };
    let before = entries(root.path());
    let db_before = std::fs::read(root.path().join("posta.db")).unwrap();
    assert_eq!(chain.names("posta"), BTreeSet::from([ch.id.clone()]));

    // The new code sees it as the current Default workspace, in place,
    // with the same keychain names, and writes nothing to list it.
    let ws = Workspaces::at(root.path());
    let cur = ws.current().unwrap();
    assert!(cur.is_default && cur.current);
    assert_eq!(cur.path, root.path());
    assert_eq!(keychain_service(&cur.path), "posta");
    assert_eq!(ws.list().unwrap().len(), 1);
    assert_eq!(entries(root.path()), before);
    assert_eq!(
        std::fs::read(root.path().join("posta.db")).unwrap(),
        db_before
    );

    // Making a second workspace adds the registry and its folder only.
    let w = ws.create(input("Work")).unwrap();
    let mut expected = before.clone();
    expected.insert(REGISTRY_FILE.into());
    expected.insert("workspaces".into());
    assert_eq!(entries(root.path()), expected);
    assert_eq!(
        std::fs::read(root.path().join("posta.db")).unwrap(),
        db_before
    );
    assert!(ws.current().unwrap().is_default);
    assert_eq!(keychain_service(root.path()), "posta");

    // Everything is still there, under the same keychain names.
    let reopened = open(&ws.find("Default").unwrap().path, &chain);
    let chans = reopened.channels().await.unwrap();
    assert_eq!(chans.len(), 1);
    assert_eq!(chans[0].id, ch.id);
    assert_eq!(
        reopened.get_post(&post.id).await.unwrap().content,
        "Old post"
    );
    assert_eq!(
        reopened.time_zone().unwrap().zone.as_deref(),
        Some("America/New_York")
    );
    assert_eq!(chain.names("posta"), BTreeSet::from([ch.id.clone()]));
    assert!(chain.names(&keychain_service(&w.path)).is_empty());

    // Switching away and back moves nothing.
    ws.set_current(w.id()).unwrap();
    ws.set_current("default").unwrap();
    assert!(root.path().join("posta.db").exists());
    assert!(root.path().join("media").is_dir());
}

#[tokio::test]
async fn one_scheduler_per_workspace() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());
    let a = ws.create(input("A")).unwrap();
    let chain = FakeKeychain::default();
    let def = open(root.path(), &chain);
    let pa = open(&a.path, &chain);

    // The lock is per folder.
    let held = def.scheduler_lock().unwrap().expect("free");
    assert!(def.scheduler_lock().unwrap().is_none());
    assert!(SchedulerLock::try_acquire(root.path()).unwrap().is_none());
    let a_lock = pa
        .scheduler_lock()
        .unwrap()
        .expect("another workspace is free");
    drop(a_lock);

    // A second scheduler waits while the first holds the lock...
    let (stop, rx) = tokio::sync::watch::channel(false);
    let waiting = {
        let def = def.clone();
        let mut rx = rx.clone();
        tokio::spawn(async move {
            def.run_scheduler_exclusive(
                async move {
                    let _ = rx.wait_for(|v| *v).await;
                },
                Duration::from_millis(30),
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!def.scheduler_status().await.unwrap().running);

    // ...and takes over once it is free.
    drop(held);
    let mut ran = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        if def.scheduler_status().await.unwrap().running {
            ran = true;
            break;
        }
    }
    assert!(ran, "the waiting scheduler started");
    assert!(def.scheduler_lock().unwrap().is_none());
    // Meanwhile workspace A's scheduler can run.
    assert!(pa.scheduler_lock().unwrap().is_some());

    stop.send(true).unwrap();
    waiting.await.unwrap().unwrap();
    assert!(def.scheduler_lock().unwrap().is_some(), "released on stop");
}

#[tokio::test]
async fn deleting_removes_folder_and_keychain_entries_only_of_that_workspace() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());
    let a = ws.create(input("Client A")).unwrap();
    let chain = FakeKeychain::default();
    let a_service = keychain_service(&a.path);

    let def = open(root.path(), &chain);
    let dch = add_channel(&def, "Mine").await;
    {
        let pa = open(&a.path, &chain);
        add_channel(&pa, "Theirs").await;
        add_channel(&pa, "Theirs too").await;
        // A name only the index knows about (a newer kind of secret).
        let store = chain.store_for(&a.path);
        let mut s = Secrets::new();
        s.insert("k".into(), json!("v"));
        store.set("something-new", &s).unwrap();
        assert_eq!(chain.names(&a_service).len(), 3);
    }

    // Refused while A's scheduler runs.
    let lock = SchedulerLock::try_acquire(&a.path).unwrap().unwrap();
    let err = ws
        .delete_with(a.id(), |d| chain.store_for(d))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("running"), "{err}");
    assert!(a.path.exists());
    assert_eq!(chain.names(&a_service).len(), 3);
    drop(lock);

    let gone = ws
        .delete_with(a.id(), |d| chain.store_for(d))
        .await
        .unwrap();
    assert_eq!(gone.name(), "Client A");
    assert!(!a.path.exists());
    assert!(chain.names(&a_service).is_empty());
    // The Default workspace keeps its channel and keychain entry.
    assert_eq!(chain.names("posta"), BTreeSet::from([dch.id.clone()]));
    assert_eq!(def.channels().await.unwrap().len(), 1);
    assert!(root.path().join("posta.db").exists());
}

/// Review finding B: a workspace folder without its marker file (a
/// registry entry added by hand, or a folder restored from a backup without
/// `workspace.json`) was given the Default workspace's keychain service, and
/// deleting it deleted the Default workspace's AI key, bucket and app
/// sign-in secrets.
#[tokio::test]
async fn a_folder_without_its_marker_never_reaches_default_secrets() {
    let root = tempfile::tempdir().unwrap();
    let chain = FakeKeychain::default();
    let default_store = chain.store_for(root.path());
    let mut s = Secrets::new();
    s.insert("key".into(), json!("sk-default"));
    for name in ["ai-keys", "media-bucket", "oauth-app:x"] {
        default_store.set(name, &s).unwrap();
    }
    std::fs::write(
        root.path().join(REGISTRY_FILE),
        r#"{"version":1,"current":"default","workspaces":[{"id":"client-b","name":"Client B"}]}"#,
    )
    .unwrap();
    let ws = Workspaces::at(root.path());
    let info = ws.get("client-b").unwrap();
    std::fs::create_dir_all(&info.path).unwrap();

    // Its service comes from where the folder is.
    assert_eq!(keychain_service(&info.path), "posta.workspace.client-b");
    assert!(
        chain
            .store_for(&info.path)
            .get("ai-keys")
            .unwrap()
            .is_none()
    );

    // It is neither opened nor deleted.
    let err = Posta::open(&info.path).err().expect("refused");
    assert!(err.to_string().contains("workspace.json"), "{err}");
    let err = ws
        .delete_with("client-b", |d| chain.store_for(d))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("repair"), "{err}");
    assert!(info.path.exists());
    for name in ["ai-keys", "media-bucket", "oauth-app:x"] {
        assert!(default_store.get(name).unwrap().is_some(), "{name} kept");
    }

    // A marker naming another workspace is refused the same way.
    std::fs::write(info.path.join("workspace.json"), r#"{"id":"someone-else"}"#).unwrap();
    assert!(Posta::open(&info.path).is_err());
    assert!(
        ws.delete_with("client-b", |d| chain.store_for(d))
            .await
            .is_err()
    );
    for name in ["ai-keys", "media-bucket", "oauth-app:x"] {
        assert!(default_store.get(name).unwrap().is_some(), "{name} kept");
    }
}

/// `posta workspaces repair` writes the marker again; the workspace then
/// opens and deletes with its own keychain entries only.
#[tokio::test]
async fn repairing_the_marker_lets_the_workspace_open_and_go() {
    let root = tempfile::tempdir().unwrap();
    let chain = FakeKeychain::default();
    let default_store = chain.store_for(root.path());
    let mut s = Secrets::new();
    s.insert("key".into(), json!("sk-default"));
    default_store.set("ai-keys", &s).unwrap();
    let ws = Workspaces::at(root.path());
    let a = ws.create(input("Client A")).unwrap();
    std::fs::remove_file(a.path.join("workspace.json")).unwrap();
    assert!(Posta::open(&a.path).is_err());

    assert!(ws.repair("default").is_err());
    ws.repair(a.id()).unwrap();
    drop(open(&a.path, &chain));
    chain.store_for(&a.path).set("ai-keys", &s).unwrap();
    ws.delete_with(a.id(), |d| chain.store_for(d))
        .await
        .unwrap();
    assert!(chain.names(&keychain_service(&a.path)).is_empty());
    assert!(default_store.get("ai-keys").unwrap().is_some());
}

/// Standalone `--data-dir` folders and the data root keep the Default
/// service; a folder inside a `workspaces` folder never has it.
#[test]
fn the_keychain_service_follows_the_folder() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(keychain_service(root.path()), "posta");
    let standalone = root.path().join("elsewhere").join("my-posta");
    assert_eq!(keychain_service(&standalone), "posta");
    let inside = root.path().join("workspaces").join("abc123");
    assert_eq!(keychain_service(&inside), "posta.workspace.abc123");
    std::fs::create_dir_all(&inside).unwrap();
    assert_eq!(keychain_service(&inside), "posta.workspace.abc123");
    // A folder there that Posta did not make is not opened.
    let odd = root.path().join("workspaces").join("Not An Id");
    assert_ne!(keychain_service(&odd), "posta");
    assert!(Posta::open(&odd).is_err());
}
