//! The assistant's conversations (`posta-agent`, the desktop app's Assistant
//! page), kept with the workspace so they are backed up and moved with it.
//! The core stores each conversation's entries as JSON it doesn't read; the
//! assistant owns their shape.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Posta, Result};

pub(crate) const ASSISTANT_MIGRATION: &str = r#"
CREATE TABLE assistant_threads (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    items       TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX assistant_threads_updated ON assistant_threads(updated_at);
"#;

/// Conversations kept, newest first; older ones are removed past this.
pub const MAX_THREADS: usize = 200;
/// The largest conversation saved, in bytes of JSON.
pub const MAX_THREAD_BYTES: usize = 2_000_000;

/// A conversation in the list (no entries).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantThreadInfo {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A whole conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantThread {
    pub id: String,
    pub title: String,
    /// The entries, as the assistant wrote them.
    pub items: Vec<Value>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl Posta {
    /// Conversations, newest first.
    pub async fn assistant_threads(&self) -> Result<Vec<AssistantThreadInfo>> {
        self.db(|c| {
            let mut stmt = c.prepare(
                "SELECT id, title, created_at, updated_at FROM assistant_threads ORDER BY updated_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(AssistantThreadInfo {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    created_at: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
    }

    pub async fn assistant_thread(&self, id: &str) -> Result<AssistantThread> {
        self.db(|c| {
            let row: Option<(String, String, String, String, String)> = c
                .query_row(
                    "SELECT id, title, items, created_at, updated_at FROM assistant_threads WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let (id, title, items, created_at, updated_at) =
                row.ok_or_else(|| Error::NotFound("that conversation".into()))?;
            Ok(AssistantThread {
                id,
                title,
                items: serde_json::from_str(&items).unwrap_or_default(),
                created_at,
                updated_at,
            })
        })
    }

    /// Saves a conversation (new or changed) and returns it as stored. The
    /// oldest conversations past [`MAX_THREADS`] are removed.
    pub async fn save_assistant_thread(&self, t: AssistantThread) -> Result<AssistantThread> {
        let id = t.id.trim().to_string();
        if id.is_empty() || id.len() > 100 {
            return Err(Error::Invalid("a conversation needs an id".into()));
        }
        let title: String = t.title.trim().chars().take(200).collect();
        let items = serde_json::to_string(&t.items)?;
        if items.len() > MAX_THREAD_BYTES {
            return Err(Error::Invalid(
                "this conversation is too long to save; start a new one".into(),
            ));
        }
        let now = self.now().to_rfc3339();
        let created = if t.created_at.trim().is_empty() {
            now.clone()
        } else {
            t.created_at.clone()
        };
        self.db(|c| {
            c.execute(
                "INSERT INTO assistant_threads (id, title, items, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET title = ?2, items = ?3, updated_at = ?5",
                params![id, title, items, created, now],
            )?;
            c.execute(
                "DELETE FROM assistant_threads WHERE id NOT IN
                 (SELECT id FROM assistant_threads ORDER BY updated_at DESC LIMIT ?1)",
                params![MAX_THREADS as i64],
            )?;
            Ok(())
        })?;
        self.assistant_thread(&id).await
    }

    pub async fn delete_assistant_thread(&self, id: &str) -> Result<()> {
        self.db(|c| {
            c.execute("DELETE FROM assistant_threads WHERE id = ?1", params![id])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn conversations_are_kept_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let p = Posta::open(dir.path()).unwrap();
        assert!(p.assistant_threads().await.unwrap().is_empty());
        let a = p
            .save_assistant_thread(AssistantThread {
                id: "a".into(),
                title: "First".into(),
                items: vec![json!({"kind": "user", "text": "hi"})],
                created_at: String::new(),
                updated_at: String::new(),
            })
            .await
            .unwrap();
        assert!(!a.created_at.is_empty());
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        p.save_assistant_thread(AssistantThread {
            id: "b".into(),
            title: "Second".into(),
            items: vec![],
            created_at: String::new(),
            updated_at: String::new(),
        })
        .await
        .unwrap();
        let list = p.assistant_threads().await.unwrap();
        assert_eq!(
            list.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );

        // Saving again updates it in place and keeps its start.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let mut again = p.assistant_thread("a").await.unwrap();
        again
            .items
            .push(json!({"kind": "assistant", "text": "hello"}));
        let saved = p.save_assistant_thread(again).await.unwrap();
        assert_eq!(saved.items.len(), 2);
        assert_eq!(saved.created_at, a.created_at);
        assert_eq!(p.assistant_threads().await.unwrap()[0].id, "a");

        p.delete_assistant_thread("a").await.unwrap();
        assert!(matches!(
            p.assistant_thread("a").await,
            Err(Error::NotFound(_))
        ));
    }
}
