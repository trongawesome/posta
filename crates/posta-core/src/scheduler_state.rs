//! Why a workspace's posts are not being sent, kept in its data folder
//! (`scheduler-problem.json`) so every front shows it: the app as a banner,
//! `posta workspaces list` next to the workspace.
//!
//! Written when a scheduler can't start or stops on an error (the data
//! can't be opened, the folder's file system has no locks, the lock file
//! was removed) and removed when a scheduler starts. Waiting for another
//! scheduler's lock (a `posta daemon`) is not a problem: that one sends.

use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// In a workspace folder.
pub const SCHEDULER_PROBLEM_FILE: &str = "scheduler-problem.json";

/// Why the scheduler of a workspace is not running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerProblem {
    /// A sentence: what went wrong.
    pub reason: String,
    /// When it was recorded.
    pub at: DateTime<Utc>,
    /// `reason` as a coded message, for the app's translation
    /// ([`crate::messages`]); filled in when read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_coded: Option<crate::messages::Coded>,
}

/// Records `reason` for the workspace in `dir`. Failing to write is only
/// logged: the caller is already reporting a problem.
pub fn record_scheduler_problem(dir: &Path, reason: &str) {
    let p = SchedulerProblem {
        reason: reason.trim().to_string(),
        at: Utc::now(),
        reason_coded: None,
    };
    let write = || -> std::io::Result<()> {
        let tmp = dir.join(format!("{SCHEDULER_PROBLEM_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&p)?)?;
        std::fs::rename(&tmp, dir.join(SCHEDULER_PROBLEM_FILE))
    };
    if let Err(e) = write() {
        tracing::warn!(
            "could not record the scheduler problem in {}: {e}",
            dir.display()
        );
    }
}

/// Removes the record (a scheduler started).
pub fn clear_scheduler_problem(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(SCHEDULER_PROBLEM_FILE));
}

/// The recorded problem of the workspace in `dir`, if any.
pub fn scheduler_problem(dir: &Path) -> Option<SchedulerProblem> {
    let bytes = std::fs::read(dir.join(SCHEDULER_PROBLEM_FILE)).ok()?;
    let mut p: SchedulerProblem = serde_json::from_slice(&bytes).ok()?;
    p.reason_coded = crate::messages::recognise(&p.reason);
    Some(p)
}

/// The sentence shown for a problem: "Posts in <workspace> are not being
/// sent: <reason>".
pub fn problem_sentence(workspace: &str, reason: &str) -> String {
    crate::messages::Msg::NotSending {
        workspace: workspace.into(),
        reason: reason.into(),
    }
    .to_string()
}
