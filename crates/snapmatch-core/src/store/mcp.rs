//! Аудит MCP: вызовы инструментов, отказы в доступе, статусы серверов. Порт `mcp_db.py`.

use rusqlite::{Connection, params};

use super::text_col;

/// Кто и где вызывал (для аудита).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Actor {
    pub telegram_id: Option<i64>,
    pub chat_id: Option<i64>,
    pub source_mode: Option<String>,
}

fn truncate(s: &str, limit: usize) -> String {
    if s.chars().count() <= limit {
        s.to_owned()
    } else {
        format!(
            "{}...[truncated]",
            s.chars().take(limit).collect::<String>()
        )
    }
}

/// Сводка аргументов без значений (значения могут быть личными): `{"keys": [...], "count": N}`.
pub fn summarize_arguments(args: &serde_json::Map<String, serde_json::Value>) -> String {
    let mut keys: Vec<&String> = args.keys().collect();
    keys.sort();
    serde_json::json!({"keys": keys, "count": args.len()}).to_string()
}

/// Сроки хранения аудита (`audit_retention`).
#[derive(Debug, Clone, Copy)]
pub struct Retention {
    pub days: u32,
    pub max_rows: u32,
}

fn prune(c: &Connection, table: &str, r: Retention) -> rusqlite::Result<usize> {
    debug_assert!(matches!(table, "mcp_tool_calls" | "mcp_access_audit"));
    let mut deleted = 0;
    if r.days > 0 {
        deleted += c.execute(
            &format!("DELETE FROM {table} WHERE created_at < datetime('now', ?1)"),
            [format!("-{} days", r.days)],
        )?;
    }
    if r.max_rows > 0 {
        deleted += c.execute(
            &format!("DELETE FROM {table} WHERE id NOT IN (SELECT id FROM {table} ORDER BY created_at DESC, id DESC LIMIT ?1)"),
            [r.max_rows],
        )?;
    }
    Ok(deleted)
}

/// Чистка раз в 50 записей, а не на каждую (в 1.0.x — на каждую вставку).
fn maybe_prune(c: &Connection, table: &str, r: Retention) -> rusqlite::Result<()> {
    if c.last_insert_rowid() % 50 == 0 {
        prune(c, table, r)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct ToolCallRecord<'a> {
    pub server: &'a str,
    pub tool: &'a str,
    pub actor: &'a Actor,
    /// `completed` / `failed` / `denied` / `rejected`
    pub status: &'a str,
    pub arguments_summary: String,
    pub result_preview: &'a str,
    pub error: &'a str,
    pub duration_ms: Option<i64>,
}

pub fn add_tool_call(
    c: &Connection,
    r: &ToolCallRecord<'_>,
    retention: Retention,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO mcp_tool_calls (server_name, tool_name, actor_telegram_id, chat_id, source_mode, status,
            arguments_summary, result_preview, error, duration_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            r.server,
            r.tool,
            r.actor.telegram_id,
            r.actor.chat_id,
            r.actor.source_mode,
            r.status,
            r.arguments_summary,
            truncate(r.result_preview, 1200),
            truncate(r.error, 1200),
            r.duration_ms
        ],
    )?;
    maybe_prune(c, "mcp_tool_calls", retention)
}

pub fn add_access_denied(
    c: &Connection,
    server: &str,
    tool: &str,
    actor: &Actor,
    reason: &str,
    retention: Retention,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO mcp_access_audit (server_name, tool_name, actor_telegram_id, chat_id, source_mode, reason) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![server, tool, actor.telegram_id, actor.chat_id, actor.source_mode, reason],
    )?;
    maybe_prune(c, "mcp_access_audit", retention)
}

pub fn upsert_server_status(
    c: &Connection,
    server: &str,
    status: &str,
    details: &str,
    tools: usize,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO mcp_server_status (server_name, status, details, tools_count) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(server_name) DO UPDATE SET status = excluded.status, details = excluded.details,
             tools_count = excluded.tools_count, updated_at = CURRENT_TIMESTAMP",
        params![server, status, truncate(details, 1200), i64::try_from(tools).unwrap_or(i64::MAX)],
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ServerStatus {
    pub server: String,
    pub status: String,
    pub details: String,
    pub tools: i64,
    pub updated_at: Option<String>,
}

pub fn server_statuses(c: &Connection) -> rusqlite::Result<Vec<ServerStatus>> {
    let mut stmt = c.prepare("SELECT server_name, status, details, tools_count, updated_at FROM mcp_server_status ORDER BY updated_at DESC")?;
    stmt.query_map([], |r| {
        Ok(ServerStatus {
            server: r.get(0)?,
            status: r.get(1)?,
            details: text_col(r, "details")?.unwrap_or_default(),
            tools: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            updated_at: text_col(r, "updated_at")?,
        })
    })?
    .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CallRow {
    pub server: String,
    pub tool: String,
    pub status: String,
    pub error: String,
    pub duration_ms: Option<i64>,
    pub created_at: Option<String>,
}

pub fn recent_calls(c: &Connection, limit: usize) -> rusqlite::Result<Vec<CallRow>> {
    let mut stmt = c.prepare("SELECT server_name, tool_name, status, error, duration_ms, created_at FROM mcp_tool_calls ORDER BY id DESC LIMIT ?1")?;
    stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
        Ok(CallRow {
            server: r.get(0)?,
            tool: r.get(1)?,
            status: r.get(2)?,
            error: text_col(r, "error")?.unwrap_or_default(),
            duration_ms: r.get(4)?,
            created_at: text_col(r, "created_at")?,
        })
    })?
    .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DenialRow {
    pub server: String,
    pub tool: String,
    pub actor: Option<i64>,
    pub reason: String,
    pub created_at: Option<String>,
}

pub fn recent_denials(c: &Connection, limit: usize) -> rusqlite::Result<Vec<DenialRow>> {
    let mut stmt = c.prepare("SELECT server_name, tool_name, actor_telegram_id, reason, created_at FROM mcp_access_audit ORDER BY id DESC LIMIT ?1")?;
    stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
        Ok(DenialRow {
            server: text_col(r, "server_name")?.unwrap_or_default(),
            tool: text_col(r, "tool_name")?.unwrap_or_default(),
            actor: r.get(2)?,
            reason: text_col(r, "reason")?.unwrap_or_default(),
            created_at: text_col(r, "created_at")?,
        })
    })?
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_db;

    #[test]
    fn audit_roundtrip_and_prune() {
        let c = test_db();
        let actor = Actor {
            telegram_id: Some(7),
            chat_id: Some(7),
            source_mode: Some("normal".into()),
        };
        let r = Retention {
            days: 90,
            max_rows: 3,
        };
        for i in 0..50 {
            add_tool_call(
                &c,
                &ToolCallRecord {
                    server: "w",
                    tool: "t",
                    actor: &actor,
                    status: if i % 2 == 0 { "completed" } else { "failed" },
                    arguments_summary: "{}".into(),
                    result_preview: "ok",
                    error: "",
                    duration_ms: Some(i),
                },
                r,
            )
            .unwrap();
        }
        let calls = recent_calls(&c, 100).unwrap();
        assert_eq!(calls.len(), 3, "на 50-й вставке почищено до 3");
        assert_eq!(calls[0].duration_ms, Some(49));
        add_access_denied(&c, "w", "t", &actor, "не разрешено", r).unwrap();
        assert_eq!(recent_denials(&c, 5).unwrap()[0].reason, "не разрешено");
        upsert_server_status(&c, "w", "connected", "tools=2", 2).unwrap();
        upsert_server_status(&c, "w", "failed", "boom", 2).unwrap();
        let st = server_statuses(&c).unwrap();
        assert_eq!((st.len(), st[0].status.as_str()), (1, "failed"));
        let args = serde_json::json!({"city": "Мск", "a": 1})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            summarize_arguments(&args),
            r#"{"keys":["a","city"],"count":2}"#
        );
    }
}
