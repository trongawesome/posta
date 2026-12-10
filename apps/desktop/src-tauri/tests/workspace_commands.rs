//! Workspace commands (Additions 0.17) on a temp data root with the file
//! secret store, and the notices of other workspaces: named, and a click
//! offers to switch. Nothing is shown on this computer.

use std::sync::{Arc, Mutex};

use posta_core::{Notice, NoticeKind, Workspaces};
use posta_desktop_lib::commands::IdArgs;
use posta_desktop_lib::notifier::{NoticeSink, OpenTarget};
use posta_desktop_lib::workspace_commands::{
    ops, CreateWorkspaceArgs, DeleteWorkspaceArgs, NamedSink, UpdateWorkspaceArgs,
};
use serde_json::json;

#[derive(Default)]
struct Shown(Mutex<Vec<(Notice, OpenTarget)>>);

#[test]
fn a_workspace_that_is_not_sending_is_reported_with_its_name() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());
    assert!(ops::scheduler_problems(&ws).unwrap().is_empty());
    posta_core::scheduler_state::record_scheduler_problem(
        root.path(),
        "its data could not be opened (disk full)",
    );
    let v = serde_json::to_value(ops::scheduler_problems(&ws).unwrap()).unwrap();
    assert_eq!(v[0]["workspaceId"], "default");
    assert_eq!(
        v[0]["message"],
        "Posts in Default are not being sent: its data could not be opened (disk full)"
    );
    posta_core::scheduler_state::clear_scheduler_problem(root.path());
    assert!(ops::scheduler_problems(&ws).unwrap().is_empty());
}

impl NoticeSink for Shown {
    fn show(&self, n: &Notice, t: OpenTarget) {
        self.0.lock().unwrap().push((n.clone(), t));
    }
}

fn notice() -> Notice {
    Notice {
        kind: NoticeKind::Published,
        title: "Post published".into(),
        body: "Posted to Shop.".into(),
        post_id: Some("p1".into()),
        channel_id: None,
        count: 1,
    }
}

#[tokio::test]
async fn workspace_commands_take_the_frontend_json() {
    std::env::set_var("POSTA_SECRETS", "file");
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());

    let list = ops::list(&ws, "default").unwrap();
    assert_eq!(list.len(), 1);
    let v = serde_json::to_value(&list[0]).unwrap();
    assert_eq!(v["id"], "default");
    assert_eq!(v["name"], "Default");
    assert_eq!(v["current"], true);
    assert_eq!(v["isDefault"], true);

    let a: CreateWorkspaceArgs = serde_json::from_value(json!({
        "workspace": { "name": "Client A", "color": "blue", "emoji": "🌿" }
    }))
    .unwrap();
    let a = ops::create(&ws, a).unwrap();
    assert!(!a.current);
    let b: CreateWorkspaceArgs =
        serde_json::from_value(json!({ "workspace": { "name": "Personal" } })).unwrap();
    let b = ops::create(&ws, b).unwrap();
    let dup: CreateWorkspaceArgs =
        serde_json::from_value(json!({ "workspace": { "name": "personal" } })).unwrap();
    assert_eq!(ops::create(&ws, dup).unwrap_err().code, "invalid");

    let u: UpdateWorkspaceArgs = serde_json::from_value(json!({
        "id": a.id(), "workspace": { "name": "Client Alpha", "color": null, "emoji": "🌿" }
    }))
    .unwrap();
    let a2 = ops::update(&ws, "default", u).unwrap();
    assert_eq!(a2.name(), "Client Alpha");
    assert_eq!(a2.workspace.color, None);

    // `current` is the workspace this window shows, even after `use`.
    let s = ops::switch(&ws, IdArgs { id: b.id().into() }).unwrap();
    assert!(s.current);
    let list = ops::list(&ws, "default").unwrap();
    assert!(list[0].current && !list[2].current);

    // Deleting: never Default, never the shown one, the name must be typed,
    // and not while posts are being sent.
    let del = |id: &str, name: &str| DeleteWorkspaceArgs {
        id: id.into(),
        confirm_name: name.into(),
    };
    let e = ops::check_delete(&ws, "default", &del("default", "Default"), 0).unwrap_err();
    assert!(e.message.contains("can’t be deleted"), "{}", e.message);
    let e = ops::check_delete(&ws, b.id(), &del(b.id(), "Personal"), 0).unwrap_err();
    assert!(e.message.contains("Switch to another"), "{}", e.message);
    let e = ops::check_delete(&ws, "default", &del(a.id(), "Client A"), 0).unwrap_err();
    assert!(e.message.contains("Client Alpha"), "{}", e.message);
    let e = ops::check_delete(&ws, "default", &del(a.id(), "Client Alpha"), 2).unwrap_err();
    assert!(
        e.message.contains("2 posts are being sent"),
        "{}",
        e.message
    );
    ops::check_delete(&ws, "default", &del(a.id(), " Client Alpha "), 0).unwrap();

    let gone = ops::delete(&ws, a.id()).await.unwrap();
    assert_eq!(gone.name(), "Client Alpha");
    assert!(!a.path.exists());
    assert_eq!(ops::list(&ws, "default").unwrap().len(), 2);
}

#[test]
fn other_workspaces_notices_are_named_and_offer_to_switch() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspaces::at(root.path());
    let shown = Arc::new(Shown::default());
    let sink = |id: &str| NamedSink {
        inner: shown.clone(),
        workspaces: ws.clone(),
        id: id.into(),
        shown_id: "default".into(),
    };

    // One workspace: notices as before.
    sink("default").show(&notice(), OpenTarget::Post { id: "p1".into() });
    let a = ws
        .create(posta_core::WorkspaceInput {
            name: "Client A".into(),
            ..Default::default()
        })
        .unwrap();
    sink("default").show(&notice(), OpenTarget::Post { id: "p1".into() });
    sink(a.id()).show(&notice(), OpenTarget::Post { id: "p1".into() });

    let got = shown.0.lock().unwrap().clone();
    assert_eq!(got[0].0.title, "Post published");
    assert_eq!(got[0].1, OpenTarget::Post { id: "p1".into() });
    assert_eq!(got[1].0.title, "Default · Post published");
    assert_eq!(got[1].1, OpenTarget::Post { id: "p1".into() });
    assert_eq!(got[2].0.title, "Client A · Post published");
    assert_eq!(got[2].1, OpenTarget::Workspace { id: a.id().into() });
    assert_eq!(
        serde_json::to_value(&got[2].1).unwrap(),
        json!({ "kind": "workspace", "id": a.id() })
    );
}
