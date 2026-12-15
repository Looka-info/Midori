use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessageRecord {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub model: Option<String>,
    pub image_url: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingAction {
    pub id: String,
    pub tool_name: String,
    pub args_json: String,
    pub summary: String,
    pub status: String, // "pending" | "approved" | "denied" | "executed" | "failed"
    pub result: Option<String>,
    pub created_at: String,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, rusqlite::Error> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                model TEXT,
                image_url TEXT,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS actions (
                id TEXT PRIMARY KEY,
                tool_name TEXT NOT NULL,
                args_json TEXT NOT NULL,
                summary TEXT NOT NULL,
                status TEXT NOT NULL,
                result TEXT,
                created_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn add_message(
        &self,
        role: &str,
        content: &str,
        model: Option<&str>,
        image_url: Option<&str>,
    ) -> Result<i64, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO messages (role, content, model, image_url, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![role, content, model, image_url, now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn recent_messages(&self, limit: usize) -> Result<Vec<ChatMessageRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, role, content, model, image_url, created_at
             FROM (SELECT * FROM messages ORDER BY id DESC LIMIT ?1)
             ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(ChatMessageRecord {
                    id: row.get(0)?,
                    role: row.get(1)?,
                    content: row.get(2)?,
                    model: row.get(3)?,
                    image_url: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn clear_messages(&self) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages", [])?;
        Ok(())
    }

    pub fn create_action(
        &self,
        id: &str,
        tool_name: &str,
        args_json: &str,
        summary: &str,
    ) -> Result<PendingAction, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO actions (id, tool_name, args_json, summary, status, result, created_at)
             VALUES (?1, ?2, ?3, ?4, 'pending', NULL, ?5)",
            params![id, tool_name, args_json, summary, now],
        )?;
        Ok(PendingAction {
            id: id.to_string(),
            tool_name: tool_name.to_string(),
            args_json: args_json.to_string(),
            summary: summary.to_string(),
            status: "pending".to_string(),
            result: None,
            created_at: now,
        })
    }

    pub fn get_action(&self, id: &str) -> Result<Option<PendingAction>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, tool_name, args_json, summary, status, result, created_at FROM actions WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(PendingAction {
                id: row.get(0)?,
                tool_name: row.get(1)?,
                args_json: row.get(2)?,
                summary: row.get(3)?,
                status: row.get(4)?,
                result: row.get(5)?,
                created_at: row.get(6)?,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn update_action_status(
        &self,
        id: &str,
        status: &str,
        result: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE actions SET status = ?1, result = ?2 WHERE id = ?3",
            params![status, result, id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_messages_and_actions_roundtrip() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        db.add_message("user", "hello midori", None, None).unwrap();
        db.add_message("assistant", "hello!", Some("qwen3-abliterated:4b"), None)
            .unwrap();
        let msgs = db.recent_messages(10).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].content, "hello midori");

        let act = db
            .create_action("act-1", "delete_file", r#"{"path":"x.txt"}"#, "Delete x.txt")
            .unwrap();
        assert_eq!(act.status, "pending");
        db.update_action_status("act-1", "executed", Some("Deleted"))
            .unwrap();
        let loaded = db.get_action("act-1").unwrap().unwrap();
        assert_eq!(loaded.status, "executed");
    }
}
