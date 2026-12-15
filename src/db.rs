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
pub struct ChatRecord {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub pinned: bool,
    pub message_count: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessageRecord {
    pub id: i64,
    pub chat_id: String,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub id: i64,
    pub content: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkydiveSessionRecord {
    pub id: String,
    pub task: String,
    pub speed: String,
    pub status: String, // "running" | "done" | "failed" | "stopped"
    pub result: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkydiveStepRecord {
    pub id: i64,
    pub session_id: String,
    pub step_index: i64,
    pub action: String,
    pub reason: String,
    pub screenshot_url: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecOperationRecord {
    pub id: String,
    pub host: String,
    pub objective: String,
    pub mode: String,
    pub status: String,
    pub score: i64,
    pub plan: String,
    pub summary: String,
    pub report: String,
    pub verdict: Option<String>,
    pub agent_log_json: String,
    pub diff_json: String,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReminderRecord {
    pub id: i64,
    pub text: String,
    pub due_at: String,
    pub fired: bool,
    pub created_at: String,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, rusqlite::Error> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS chats (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat_id TEXT NOT NULL DEFAULT 'default',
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
            CREATE TABLE IF NOT EXISTS memories (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS skydive_sessions (
                id TEXT PRIMARY KEY,
                task TEXT NOT NULL,
                speed TEXT NOT NULL,
                status TEXT NOT NULL,
                result TEXT,
                created_at TEXT NOT NULL,
                finished_at TEXT
            );
            CREATE TABLE IF NOT EXISTS skydive_steps (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                step_index INTEGER NOT NULL,
                action TEXT NOT NULL,
                reason TEXT NOT NULL,
                screenshot_url TEXT,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sec_operations (
                id TEXT PRIMARY KEY,
                host TEXT NOT NULL,
                objective TEXT NOT NULL,
                mode TEXT NOT NULL,
                status TEXT NOT NULL,
                score INTEGER NOT NULL DEFAULT 0,
                plan TEXT NOT NULL DEFAULT '',
                summary TEXT NOT NULL DEFAULT '',
                report TEXT NOT NULL DEFAULT '',
                verdict TEXT,
                agent_log_json TEXT NOT NULL DEFAULT '[]',
                diff_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL,
                finished_at TEXT
            );
            CREATE TABLE IF NOT EXISTS sec_findings (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                operation_id TEXT NOT NULL,
                finding_key TEXT NOT NULL,
                agent TEXT NOT NULL,
                severity TEXT NOT NULL,
                title TEXT NOT NULL,
                evidence TEXT NOT NULL,
                remediation TEXT NOT NULL,
                UNIQUE(operation_id, finding_key)
            );
            CREATE TABLE IF NOT EXISTS sec_entities (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                operation_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                value TEXT NOT NULL,
                detail TEXT NOT NULL,
                UNIQUE(operation_id, kind, value)
            );
            CREATE TABLE IF NOT EXISTS sec_relations (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                operation_id TEXT NOT NULL,
                from_kind TEXT NOT NULL,
                from_value TEXT NOT NULL,
                relation TEXT NOT NULL,
                to_kind TEXT NOT NULL,
                to_value TEXT NOT NULL,
                UNIQUE(operation_id, from_kind, from_value, relation, to_kind, to_value)
            );
            CREATE TABLE IF NOT EXISTS reminders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                text TEXT NOT NULL,
                due_at TEXT NOT NULL,
                fired INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );
            ",
        )?;

        // Migrate older databases that created `messages` without `chat_id`.
        let has_chat_id: bool = conn
            .prepare("PRAGMA table_info(messages)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .any(|col| col == "chat_id");
        if !has_chat_id {
            conn.execute(
                "ALTER TABLE messages ADD COLUMN chat_id TEXT NOT NULL DEFAULT 'default'",
                [],
            )?;
        }

        let has_pinned: bool = conn
            .prepare("PRAGMA table_info(chats)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .any(|col| col == "pinned");
        if !has_pinned {
            conn.execute("ALTER TABLE chats ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0", [])?;
        }

        // Ensure at least one default chat exists.
        let chat_count: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0))?;
        if chat_count == 0 {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO chats (id, title, created_at, updated_at) VALUES ('default', 'New chat', ?1, ?1)",
                params![now],
            )?;
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn ensure_chat(&self, chat_id: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM chats WHERE id = ?1",
            params![chat_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO chats (id, title, created_at, updated_at) VALUES (?1, 'New chat', ?2, ?2)",
                params![chat_id, now],
            )?;
        }
        Ok(())
    }

    pub fn list_chats(&self) -> Result<Vec<ChatRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT c.id, c.title, c.created_at, c.updated_at, COALESCE(c.pinned,0), (SELECT COUNT(*) FROM messages m WHERE m.chat_id = c.id) FROM chats c ORDER BY COALESCE(c.pinned,0) DESC, c.updated_at DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ChatRecord {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    created_at: row.get(2)?,
                    updated_at: row.get(3)?,
                    pinned: row.get::<_, i64>(4)? != 0,
                    message_count: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_chat(&self, id: &str, title: &str) -> Result<ChatRecord, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        let clean = if title.trim().is_empty() {
            "New chat"
        } else {
            title.trim()
        };
        conn.execute(
            "INSERT INTO chats (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![id, clean, now],
        )?;
        Ok(ChatRecord {
            id: id.to_string(),
            title: clean.to_string(),
            created_at: now.clone(),
            updated_at: now,
            pinned: false,
            message_count: 0,
        })
    }

    pub fn set_chat_pinned(&self, id: &str, pinned: bool) -> Result<bool, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE chats SET pinned = ?1 WHERE id = ?2",
            params![if pinned { 1 } else { 0 }, id],
        )?;
        Ok(changed > 0)
    }

    pub fn rename_chat(&self, id: &str, title: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let clean = title.trim();
        if clean.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE chats SET title = ?1, updated_at = ?2 WHERE id = ?3",
            params![clean, now, id],
        )?;
        Ok(())
    }

    pub fn delete_chat(&self, id: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages WHERE chat_id = ?1", params![id])?;
        conn.execute("DELETE FROM chats WHERE id = ?1", params![id])?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0))?;
        if count == 0 {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO chats (id, title, created_at, updated_at) VALUES ('default', 'New chat', ?1, ?1)",
                params![now],
            )?;
        }
        Ok(())
    }

    pub fn maybe_auto_title_chat(&self, chat_id: &str, first_msg: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let title: Option<String> = conn
            .query_row(
                "SELECT title FROM chats WHERE id = ?1",
                params![chat_id],
                |r| r.get(0),
            )
            .ok();
        if title.as_deref() == Some("New chat") {
            let snippet: String = first_msg
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(42)
                .collect();
            if !snippet.is_empty() {
                conn.execute(
                    "UPDATE chats SET title = ?1 WHERE id = ?2",
                    params![snippet, chat_id],
                )?;
            }
        }
        Ok(())
    }

    pub fn add_message_in_chat(
        &self,
        chat_id: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
        image_url: Option<&str>,
    ) -> Result<i64, rusqlite::Error> {
        self.ensure_chat(chat_id)?;
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO messages (chat_id, role, content, model, image_url, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![chat_id, role, content, model, image_url, now],
        )?;
        let id = conn.last_insert_rowid();
        conn.execute(
            "UPDATE chats SET updated_at = ?1 WHERE id = ?2",
            params![now, chat_id],
        )?;
        Ok(id)
    }

    #[allow(dead_code)]
    pub fn add_message(
        &self,
        role: &str,
        content: &str,
        model: Option<&str>,
        image_url: Option<&str>,
    ) -> Result<i64, rusqlite::Error> {
        self.add_message_in_chat("default", role, content, model, image_url)
    }

    pub fn recent_messages_for_chat(
        &self,
        chat_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, chat_id, role, content, model, image_url, created_at
             FROM (SELECT * FROM messages WHERE chat_id = ?1 ORDER BY id DESC LIMIT ?2)
             ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![chat_id, limit as i64], |row| {
                Ok(ChatMessageRecord {
                    id: row.get(0)?,
                    chat_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    model: row.get(4)?,
                    image_url: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    #[allow(dead_code)]
    pub fn recent_messages(&self, limit: usize) -> Result<Vec<ChatMessageRecord>, rusqlite::Error> {
        self.recent_messages_for_chat("default", limit)
    }

    pub fn clear_messages_for_chat(&self, chat_id: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages WHERE chat_id = ?1", params![chat_id])?;
        Ok(())
    }

    pub fn prepare_regenerate(&self, chat_id: &str) -> Result<Option<ChatMessageRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let last: Option<(i64, String)> = conn
            .query_row(
                "SELECT id, role FROM messages WHERE chat_id = ?1 ORDER BY id DESC LIMIT 1",
                params![chat_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        if let Some((id, role)) = last {
            if role == "assistant" {
                conn.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
            }
        }
        let mut stmt = conn.prepare(
            "SELECT id, chat_id, role, content, model, image_url, created_at
             FROM messages WHERE chat_id = ?1 AND role = 'user'
             ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = stmt.query(params![chat_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(ChatMessageRecord {
                id: row.get(0)?,
                chat_id: row.get(1)?,
                role: row.get(2)?,
                content: row.get(3)?,
                model: row.get(4)?,
                image_url: row.get(5)?,
                created_at: row.get(6)?,
            }))
        } else {
            Ok(None)
        }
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

    /* ---------- Long-term memories across chats ---------- */

    pub fn add_memory(&self, content: &str) -> Result<MemoryRecord, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let clean = content.trim();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO memories (content, created_at) VALUES (?1, ?2)",
            params![clean, now],
        )?;
        Ok(MemoryRecord {
            id: conn.last_insert_rowid(),
            content: clean.to_string(),
            created_at: now,
        })
    }

    pub fn list_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, content, created_at FROM memories ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(MemoryRecord {
                    id: row.get(0)?,
                    content: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_memory_matching(&self, query: &str) -> Result<usize, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        if let Ok(id) = query.trim().parse::<i64>() {
            return conn.execute("DELETE FROM memories WHERE id = ?1", params![id]);
        }
        let pattern = format!("%{}%", query.trim());
        conn.execute(
            "DELETE FROM memories WHERE LOWER(content) LIKE LOWER(?1)",
            params![pattern],
        )
    }

    /* ---------- Reminders & timers ---------- */

    pub fn add_reminder(&self, text: &str, due_at: &str) -> Result<ReminderRecord, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO reminders (text, due_at, fired, created_at) VALUES (?1, ?2, 0, ?3)",
            params![text.trim(), due_at, now],
        )?;
        Ok(ReminderRecord {
            id: conn.last_insert_rowid(),
            text: text.trim().to_string(),
            due_at: due_at.to_string(),
            fired: false,
            created_at: now,
        })
    }

    pub fn list_reminders(&self) -> Result<Vec<ReminderRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, text, due_at, fired, created_at FROM reminders WHERE fired = 0 ORDER BY due_at ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ReminderRecord {
                    id: row.get(0)?,
                    text: row.get(1)?,
                    due_at: row.get(2)?,
                    fired: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn due_reminders(&self, now_rfc3339: &str) -> Result<Vec<ReminderRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, text, due_at, fired, created_at FROM reminders WHERE fired = 0 AND due_at <= ?1 ORDER BY due_at ASC",
        )?;
        let rows = stmt
            .query_map(params![now_rfc3339], |row| {
                Ok(ReminderRecord {
                    id: row.get(0)?,
                    text: row.get(1)?,
                    due_at: row.get(2)?,
                    fired: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn mark_reminder_fired(&self, id: i64) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE reminders SET fired = 1 WHERE id = ?1", params![id])?;
        Ok(())
    }

    /* ---------- Settings (trusted full-access mode) ---------- */

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let value: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .ok();
        Ok(value)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = ?2, updated_at = ?3",
            params![key, value, now],
        )?;
        Ok(())
    }

    /// Trusted full-access mode. `None` means the owner has never toggled
    /// it, so the caller falls back to the .env default.
    pub fn trusted_full_access(&self) -> Option<bool> {
        match self.get_setting("trusted_full_access") {
            Ok(Some(v)) => Some(v == "true"),
            _ => None,
        }
    }

    pub fn set_trusted_full_access(&self, enabled: bool) -> Result<(), rusqlite::Error> {
        self.set_setting(
            "trusted_full_access",
            if enabled { "true" } else { "false" },
        )
    }

    /* ---------- Skydive session replay ---------- */

    pub fn create_skydive_session(
        &self,
        id: &str,
        task: &str,
        speed: &str,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO skydive_sessions (id, task, speed, status, result, created_at, finished_at)
             VALUES (?1, ?2, ?3, 'running', NULL, ?4, NULL)",
            params![id, task, speed, now],
        )?;
        Ok(())
    }

    pub fn finish_skydive_session(
        &self,
        id: &str,
        status: &str,
        result: &str,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE skydive_sessions SET status = ?1, result = ?2, finished_at = ?3 WHERE id = ?4",
            params![status, result, now, id],
        )?;
        Ok(())
    }

    pub fn add_skydive_step(
        &self,
        session_id: &str,
        step_index: i64,
        action: &str,
        reason: &str,
        screenshot_url: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO skydive_steps (session_id, step_index, action, reason, screenshot_url, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, step_index, action, reason, screenshot_url, now],
        )?;
        Ok(())
    }

    pub fn list_skydive_sessions(
        &self,
        limit: usize,
    ) -> Result<Vec<SkydiveSessionRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, task, speed, status, result, created_at, finished_at
             FROM skydive_sessions ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(SkydiveSessionRecord {
                    id: row.get(0)?,
                    task: row.get(1)?,
                    speed: row.get(2)?,
                    status: row.get(3)?,
                    result: row.get(4)?,
                    created_at: row.get(5)?,
                    finished_at: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_skydive_steps(
        &self,
        session_id: &str,
    ) -> Result<Vec<SkydiveStepRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, session_id, step_index, action, reason, screenshot_url, created_at
             FROM skydive_steps WHERE session_id = ?1 ORDER BY step_index ASC, id ASC",
        )?;
        let rows = stmt
            .query_map(params![session_id], |row| {
                Ok(SkydiveStepRecord {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    step_index: row.get(2)?,
                    action: row.get(3)?,
                    reason: row.get(4)?,
                    screenshot_url: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }


    /* ---------- Security operations, findings, knowledge graph ---------- */

    pub fn save_sec_operation(
        &self,
        id: &str,
        result: &crate::security::OperationResult,
        verdict: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT OR REPLACE INTO sec_operations
             (id, host, objective, mode, status, score, plan, summary, report, verdict, agent_log_json, diff_json, created_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, 'done', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
            params![
                id,
                result.host,
                result.objective,
                result.mode,
                result.score,
                result.plan,
                result.summary,
                result.report,
                verdict,
                serde_json::to_string(&result.agent_log).unwrap_or_else(|_| "[]".into()),
                serde_json::to_string(&result.diff).unwrap_or_else(|_| "{}".into()),
                now
            ],
        )?;
        conn.execute("DELETE FROM sec_findings WHERE operation_id = ?1", params![id])?;
        conn.execute("DELETE FROM sec_entities WHERE operation_id = ?1", params![id])?;
        conn.execute("DELETE FROM sec_relations WHERE operation_id = ?1", params![id])?;
        for f in &result.findings {
            conn.execute(
                "INSERT OR IGNORE INTO sec_findings
                 (operation_id, finding_key, agent, severity, title, evidence, remediation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, f.key, f.agent, f.severity, f.title, f.evidence, f.remediation],
            )?;
        }
        for e in &result.entities {
            conn.execute(
                "INSERT OR IGNORE INTO sec_entities (operation_id, kind, value, detail)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, e.kind, e.value, e.detail],
            )?;
        }
        for r in &result.relations {
            conn.execute(
                "INSERT OR IGNORE INTO sec_relations
                 (operation_id, from_kind, from_value, relation, to_kind, to_value)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, r.from_kind, r.from_value, r.relation, r.to_kind, r.to_value],
            )?;
        }
        Ok(())
    }

    pub fn update_sec_operation_verdict(
        &self,
        id: &str,
        verdict: &str,
        report: &str,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sec_operations SET verdict = ?1, report = ?2 WHERE id = ?3",
            params![verdict, report, id],
        )?;
        Ok(())
    }

    fn sec_operation_from_row(row: &rusqlite::Row<'_>) -> Result<SecOperationRecord, rusqlite::Error> {
        Ok(SecOperationRecord {
            id: row.get(0)?,
            host: row.get(1)?,
            objective: row.get(2)?,
            mode: row.get(3)?,
            status: row.get(4)?,
            score: row.get(5)?,
            plan: row.get(6)?,
            summary: row.get(7)?,
            report: row.get(8)?,
            verdict: row.get(9)?,
            agent_log_json: row.get(10)?,
            diff_json: row.get(11)?,
            created_at: row.get(12)?,
            finished_at: row.get(13)?,
        })
    }

    pub fn list_sec_operations(&self, limit: usize) -> Result<Vec<SecOperationRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, host, objective, mode, status, score, plan, summary, report, verdict, agent_log_json, diff_json, created_at, finished_at
             FROM sec_operations ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], Self::sec_operation_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_sec_operation(&self, id: &str) -> Result<Option<SecOperationRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, host, objective, mode, status, score, plan, summary, report, verdict, agent_log_json, diff_json, created_at, finished_at
             FROM sec_operations WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(params![id], Self::sec_operation_from_row)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    pub fn list_sec_findings(
        &self,
        operation_id: &str,
    ) -> Result<Vec<crate::security::Finding>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT finding_key, agent, severity, title, evidence, remediation
             FROM sec_findings WHERE operation_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![operation_id], |row| {
                Ok(crate::security::Finding {
                    key: row.get(0)?,
                    agent: row.get(1)?,
                    severity: row.get(2)?,
                    title: row.get(3)?,
                    evidence: row.get(4)?,
                    remediation: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn sec_graph(
        &self,
        operation_id: &str,
    ) -> Result<(Vec<crate::security::Entity>, Vec<crate::security::Relation>), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let entities = {
            let mut stmt = conn.prepare(
                "SELECT kind, value, detail FROM sec_entities WHERE operation_id = ?1 ORDER BY kind, value",
            )?;
            let rows = stmt
                .query_map(params![operation_id], |row| {
                    Ok(crate::security::Entity {
                        kind: row.get(0)?,
                        value: row.get(1)?,
                        detail: row.get(2)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let relations = {
            let mut stmt = conn.prepare(
                "SELECT from_kind, from_value, relation, to_kind, to_value
                 FROM sec_relations WHERE operation_id = ?1 ORDER BY from_value, relation, to_value",
            )?;
            let rows = stmt
                .query_map(params![operation_id], |row| {
                    Ok(crate::security::Relation {
                        from_kind: row.get(0)?,
                        from_value: row.get(1)?,
                        relation: row.get(2)?,
                        to_kind: row.get(3)?,
                        to_value: row.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        Ok((entities, relations))
    }

    /// Finding keys from the most recent finished operation on this
    /// host, for the retest diff. Empty when there is no previous run.
    pub fn previous_sec_finding_keys(
        &self,
        host: &str,
        exclude_operation_id: Option<&str>,
    ) -> Result<Vec<String>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let previous_id: Option<String> = conn
            .query_row(
                "SELECT id FROM sec_operations
                 WHERE host = ?1 AND status = 'done' AND (?2 IS NULL OR id != ?2)
                 ORDER BY created_at DESC LIMIT 1",
                params![host, exclude_operation_id],
                |row| row.get(0),
            )
            .ok();
        let Some(previous_id) = previous_id else {
            return Ok(Vec::new());
        };
        let mut stmt = conn.prepare(
            "SELECT finding_key FROM sec_findings WHERE operation_id = ?1 ORDER BY finding_key",
        )?;
        let rows = stmt
            .query_map(params![previous_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn append_sec_evidence(
        &self,
        operation_id: &str,
        title: &str,
        evidence: &str,
    ) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO sec_entities (operation_id, kind, value, detail)
             VALUES (?1, 'sandbox_evidence', ?2, ?3)",
            params![operation_id, title, evidence],
        )?;
        Ok(())
    }

    pub fn delete_reminder(&self, id: i64) -> Result<usize, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM reminders WHERE id = ?1", params![id])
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

    #[test]
    fn test_chats_memories_and_reminders() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        let chat = db.create_chat("c-2", "Work").unwrap();
        assert_eq!(chat.title, "Work");
        db.add_message_in_chat("c-2", "user", "hi", None, None).unwrap();
        db.add_message_in_chat("c-2", "assistant", "hey", None, None).unwrap();
        let last = db.prepare_regenerate("c-2").unwrap().unwrap();
        assert_eq!(last.content, "hi");
        assert_eq!(db.recent_messages_for_chat("c-2", 10).unwrap().len(), 1);

        let mem = db.add_memory("User prefers dark mode").unwrap();
        assert_eq!(db.list_memories(10).unwrap().len(), 1);
        db.delete_memory_matching(&mem.id.to_string()).unwrap();
        assert!(db.list_memories(10).unwrap().is_empty());

        let rem = db.add_reminder("Stretch", "2026-01-01T00:00:00Z").unwrap();
        assert_eq!(db.due_reminders("2026-01-02T00:00:00Z").unwrap().len(), 1);
        db.mark_reminder_fired(rem.id).unwrap();
        assert!(db.list_reminders().unwrap().is_empty());
    }

    #[test]
    fn test_trusted_full_access_setting_roundtrip() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        assert_eq!(db.trusted_full_access(), None);
        db.set_trusted_full_access(true).unwrap();
        assert_eq!(db.trusted_full_access(), Some(true));
        db.set_trusted_full_access(false).unwrap();
        assert_eq!(db.trusted_full_access(), Some(false));
    }

    #[test]
    fn test_security_operation_graph_roundtrip() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        let result = crate::security::OperationResult {
            host: "example.com".into(),
            objective: "Check".into(),
            mode: "red".into(),
            plan: "plan".into(),
            score: 82,
            findings: vec![crate::security::Finding {
                key: "header:missing:csp".into(),
                agent: "Headers".into(),
                severity: "Medium".into(),
                title: "CSP missing".into(),
                evidence: "absent".into(),
                remediation: "Add CSP".into(),
            }],
            entities: vec![
                crate::security::Entity { kind: "host".into(), value: "example.com".into(), detail: String::new() },
                crate::security::Entity { kind: "host".into(), value: "example.com".into(), detail: "dupe".into() },
            ],
            relations: vec![crate::security::Relation {
                from_kind: "host".into(),
                from_value: "example.com".into(),
                relation: "has_finding".into(),
                to_kind: "finding".into(),
                to_value: "header:missing:csp".into(),
            }],
            agents: Vec::new(),
            agent_log: vec!["[Analyst] done".into()],
            diff: Default::default(),
            summary: "summary".into(),
            report: "report".into(),
        };
        db.save_sec_operation("op-1", &result, Some("verdict")).unwrap();
        let ops = db.list_sec_operations(10).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].score, 82);
        assert_eq!(db.list_sec_findings("op-1").unwrap().len(), 1);
        let (entities, relations) = db.sec_graph("op-1").unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(relations.len(), 1);
        assert_eq!(
            db.previous_sec_finding_keys("example.com", None).unwrap(),
            vec!["header:missing:csp".to_string()]
        );
        assert!(db
            .previous_sec_finding_keys("example.com", Some("op-1"))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn test_skydive_session_replay_roundtrip() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        db.create_skydive_session("sky-1", "Open the browser", "fastest")
            .unwrap();
        db.add_skydive_step("sky-1", 1, "click", "Open Chrome", Some("/screenshots/a.png"))
            .unwrap();
        db.add_skydive_step("sky-1", 2, "done", "Browser open", None)
            .unwrap();
        db.finish_skydive_session("sky-1", "done", "Done in 2 steps")
            .unwrap();
        let sessions = db.list_skydive_sessions(10).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].status, "done");
        assert_eq!(sessions[0].speed, "fastest");
        assert!(sessions[0].finished_at.is_some());
        let steps = db.list_skydive_steps("sky-1").unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].action, "click");
        assert_eq!(steps[1].screenshot_url, None);
    }
}
