//! SQLite (`database.db`). Схема совместима с 1.0.x: миграция №1 повторяет
//! `BaseDB.create_tables()` из `utils/database/base_db.py` и ничего не удаляет.
//! Дальше версия схемы хранится в `PRAGMA user_version` (Python-версия его не трогает).

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, Transaction};

/// Версия схемы, которую понимает эта сборка.
pub const SCHEMA_VERSION: i32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "база создана более новой версией SnapMatch (схема {found}, эта сборка знает до {SCHEMA_VERSION})"
    )]
    TooNew { found: i32 },
}

/// Открывает базу на запись, включает WAL и доводит схему до [`SCHEMA_VERSION`].
pub fn open(path: &Path) -> Result<(Connection, MigrationReport), DbError> {
    let mut conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "busy_timeout", 30_000)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", false)?;
    let report = migrate(&mut conn)?;
    Ok((conn, report))
}

/// Только чтение: для `check` и отчётов, схема не меняется.
pub fn open_read_only(path: &Path) -> Result<Connection, DbError> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from_version: i32,
    pub to_version: i32,
    /// Колонки, добавленные к существующим таблицам: `table.column`.
    pub added_columns: Vec<String>,
}

pub fn migrate(conn: &mut Connection) -> Result<MigrationReport, DbError> {
    let from = user_version(conn)?;
    if from > SCHEMA_VERSION {
        return Err(DbError::TooNew { found: from });
    }
    let mut report = MigrationReport {
        from_version: from,
        to_version: from,
        added_columns: Vec::new(),
    };
    if from == SCHEMA_VERSION {
        return Ok(report);
    }
    let tx = conn.transaction()?;
    if from < 1 {
        report.added_columns = v1_python_schema(&tx)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    report.to_version = SCHEMA_VERSION;
    Ok(report)
}

fn user_version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

pub fn table_columns(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    stmt.query_map([table], |r| r.get(0))?.collect()
}

/// Таблицы схемы 1.0.5.0. SQL перенесён без изменений.
const V1_TABLES: &str = "
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    telegram_id INTEGER UNIQUE NOT NULL,
    username TEXT,
    first_name TEXT,
    last_name TEXT,
    priority INTEGER DEFAULT 0,
    is_banned INTEGER DEFAULT 0,
    preferences TEXT,
    last_activity DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL,
    chat_id INTEGER,
    chat_type TEXT,
    chat_title TEXT,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    content_type TEXT,
    image_path TEXT,
    image_mime TEXT,
    telegram_file_id TEXT,
    author_telegram_id INTEGER,
    author_username TEXT,
    author_full_name TEXT,
    telegram_message_id INTEGER,
    is_deleted INTEGER DEFAULT 0,
    edited_at DATETIME,
    is_archived INTEGER DEFAULT 0,
    is_summary INTEGER DEFAULT 0,
    summary_source_ids TEXT,
    is_addressed INTEGER DEFAULT 0,
    author_is_bot INTEGER DEFAULT 0,
    source_mode TEXT DEFAULT 'normal',
    secretary_owner_telegram_id INTEGER,
    secretary_source_chat_id INTEGER,
    secretary_counterparty_id INTEGER,
    secretary_reply_status TEXT,
    reply_to_message_id INTEGER,
    timestamp DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY(user_id) REFERENCES users(id)
);
CREATE TABLE IF NOT EXISTS group_chats (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER UNIQUE NOT NULL,
    chat_type TEXT NOT NULL,
    chat_title TEXT,
    is_banned INTEGER DEFAULT 0,
    last_activity DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS secretary_profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER UNIQUE NOT NULL,
    business_connection_id TEXT,
    owner_display_name TEXT,
    enabled INTEGER DEFAULT 0,
    response_mode TEXT DEFAULT 'draft',
    system_prompt TEXT DEFAULT '',
    save_history INTEGER DEFAULT 1,
    ignore_bot_messages INTEGER DEFAULT 1,
    media_stt_enabled INTEGER DEFAULT 0,
    media_images_enabled INTEGER DEFAULT 0,
    allowed_chats TEXT,
    blocked_chats TEXT,
    default_delay_seconds REAL DEFAULT 2.0,
    burst_window_seconds REAL DEFAULT 2.0,
    max_batch_messages INTEGER DEFAULT 10,
    default_session_ttl_seconds INTEGER DEFAULT 3600,
    close_after_reply INTEGER DEFAULT 0,
    owner_message_behavior TEXT DEFAULT 'takeover',
    turn_based_replies INTEGER DEFAULT 1,
    last_activity DATETIME,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS secretary_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER,
    chat_id INTEGER,
    status TEXT NOT NULL,
    details TEXT,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS secretary_prompt_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER NOT NULL,
    text TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS secretary_prompt_templates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(owner_telegram_id, name)
);
CREATE TABLE IF NOT EXISTS secretary_chat_settings (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER NOT NULL,
    chat_id INTEGER NOT NULL,
    response_mode TEXT,
    system_prompt TEXT,
    history_enabled INTEGER,
    delay_seconds REAL,
    burst_window_seconds REAL,
    max_batch_messages INTEGER,
    session_ttl_seconds INTEGER,
    close_after_reply INTEGER,
    owner_message_behavior TEXT,
    turn_based_replies INTEGER,
    allowed_mcp TEXT,
    media_stt_enabled INTEGER,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(owner_telegram_id, chat_id)
);
CREATE TABLE IF NOT EXISTS secretary_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER NOT NULL,
    chat_id INTEGER NOT NULL,
    counterparty_id INTEGER,
    status TEXT DEFAULT 'active',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER,
    closed_at INTEGER,
    close_reason TEXT
);
CREATE TABLE IF NOT EXISTS secretary_pending_responses (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER NOT NULL,
    business_connection_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    session_id INTEGER,
    reply_to_message_id INTEGER,
    response_text TEXT NOT NULL,
    status TEXT DEFAULT 'pending',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS secretary_response_locks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_telegram_id INTEGER NOT NULL,
    chat_id INTEGER NOT NULL,
    reply_to_message_id INTEGER NOT NULL,
    status TEXT DEFAULT 'claimed',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(owner_telegram_id, chat_id, reply_to_message_id)
);
CREATE TABLE IF NOT EXISTS secretary_business_connections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    business_connection_id TEXT UNIQUE NOT NULL,
    owner_telegram_id INTEGER NOT NULL,
    user_chat_id INTEGER,
    is_enabled INTEGER DEFAULT 1,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS mcp_tool_calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_name TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    actor_telegram_id INTEGER,
    chat_id INTEGER,
    source_mode TEXT,
    status TEXT NOT NULL,
    arguments_summary TEXT,
    result_preview TEXT,
    error TEXT,
    duration_ms INTEGER,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS voice_transcriptions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER,
    chat_type TEXT,
    telegram_message_id INTEGER,
    author_telegram_id INTEGER,
    author_username TEXT,
    media_type TEXT,
    engine TEXT,
    duration_sec REAL,
    status TEXT NOT NULL,
    text TEXT,
    error TEXT,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_voice_transcriptions_created ON voice_transcriptions(created_at);
CREATE TABLE IF NOT EXISTS mcp_server_status (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_name TEXT UNIQUE NOT NULL,
    status TEXT NOT NULL,
    details TEXT,
    tools_count INTEGER DEFAULT 0,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS mcp_access_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server_name TEXT,
    tool_name TEXT,
    actor_telegram_id INTEGER,
    chat_id INTEGER,
    source_mode TEXT,
    reason TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS token_usage (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    model_id TEXT,
    input_tokens INTEGER DEFAULT 0,
    output_tokens INTEGER DEFAULT 0,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
";

/// Колонки, которые 1.0.x добавляет к старым таблицам. Порядок как в `create_tables()`.
const V1_ADDED_COLUMNS: &[(&str, &[(&str, &str)])] = &[
    ("token_usage", &[("model_id", "TEXT")]),
    ("users", &[("preferences", "TEXT")]),
    (
        "secretary_profiles",
        &[
            ("business_connection_id", "TEXT"),
            ("default_delay_seconds", "REAL DEFAULT 2.0"),
            ("burst_window_seconds", "REAL DEFAULT 2.0"),
            ("max_batch_messages", "INTEGER DEFAULT 10"),
            ("default_session_ttl_seconds", "INTEGER DEFAULT 3600"),
            ("close_after_reply", "INTEGER DEFAULT 0"),
            ("owner_message_behavior", "TEXT DEFAULT 'takeover'"),
            ("turn_based_replies", "INTEGER DEFAULT 1"),
            ("media_stt_enabled", "INTEGER DEFAULT 0"),
            ("media_images_enabled", "INTEGER DEFAULT 0"),
        ],
    ),
    ("secretary_pending_responses", &[("session_id", "INTEGER")]),
    (
        "secretary_chat_settings",
        &[
            ("delay_seconds", "REAL"),
            ("burst_window_seconds", "REAL"),
            ("max_batch_messages", "INTEGER"),
            ("turn_based_replies", "INTEGER"),
            ("media_images_enabled", "INTEGER"),
        ],
    ),
    (
        "messages",
        &[
            ("chat_id", "INTEGER"),
            ("chat_type", "TEXT"),
            ("chat_title", "TEXT"),
            ("telegram_message_id", "INTEGER"),
            ("author_telegram_id", "INTEGER"),
            ("author_username", "TEXT"),
            ("author_full_name", "TEXT"),
            ("is_deleted", "INTEGER DEFAULT 0"),
            ("edited_at", "DATETIME"),
            ("is_archived", "INTEGER DEFAULT 0"),
            ("is_summary", "INTEGER DEFAULT 0"),
            ("summary_source_ids", "TEXT"),
            ("content_type", "TEXT"),
            ("image_path", "TEXT"),
            ("image_mime", "TEXT"),
            ("telegram_file_id", "TEXT"),
            ("is_addressed", "INTEGER DEFAULT 0"),
            ("author_is_bot", "INTEGER DEFAULT 0"),
            ("source_mode", "TEXT DEFAULT 'normal'"),
            ("secretary_owner_telegram_id", "INTEGER"),
            ("secretary_source_chat_id", "INTEGER"),
            ("secretary_counterparty_id", "INTEGER"),
            ("secretary_session_id", "INTEGER"),
            ("secretary_reply_status", "TEXT"),
            ("reply_to_message_id", "INTEGER"),
        ],
    ),
];

const V1_INDEXES: &str = "
CREATE INDEX IF NOT EXISTS idx_token_usage_model ON token_usage(model_id);
CREATE INDEX IF NOT EXISTS idx_messages_chat_ts ON messages(chat_id, timestamp, id);
CREATE INDEX IF NOT EXISTS idx_messages_user_chat_ts ON messages(user_id, chat_id, timestamp);
CREATE INDEX IF NOT EXISTS idx_messages_secretary_source_chat ON messages(secretary_source_chat_id);
CREATE INDEX IF NOT EXISTS idx_messages_chat_tgid ON messages(chat_id, telegram_message_id);
CREATE INDEX IF NOT EXISTS idx_messages_secretary_context ON messages(source_mode, secretary_owner_telegram_id, secretary_source_chat_id);
CREATE INDEX IF NOT EXISTS idx_secretary_sessions_active ON secretary_sessions(owner_telegram_id, chat_id, status, expires_at);
CREATE INDEX IF NOT EXISTS idx_secretary_events_owner ON secretary_events(owner_telegram_id, created_at);
CREATE INDEX IF NOT EXISTS idx_secretary_business_connections_owner ON secretary_business_connections(owner_telegram_id);
CREATE INDEX IF NOT EXISTS idx_secretary_response_locks_key ON secretary_response_locks(owner_telegram_id, chat_id, reply_to_message_id);
";

fn v1_python_schema(tx: &Transaction<'_>) -> rusqlite::Result<Vec<String>> {
    tx.execute_batch(V1_TABLES)?;
    let mut added = Vec::new();
    for (table, columns) in V1_ADDED_COLUMNS {
        let existing = table_columns(tx, table)?;
        for (column, decl) in *columns {
            if !existing.iter().any(|c| c == column) {
                tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
                added.push(format!("{table}.{column}"));
            }
        }
    }
    tx.execute_batch(V1_INDEXES)?;
    Ok(added)
}

/// Сколько последних строк `token_usage` хранить (как `MAX_ROWS` в 1.0.x).
pub const TOKEN_USAGE_MAX_ROWS: i64 = 50_000;

/// Расход токенов одного запроса (`UsageDB.add_usage` в 1.0.x). Каждые 500 вставок
/// старые строки сверх [`TOKEN_USAGE_MAX_ROWS`] удаляются.
pub fn add_token_usage(
    conn: &Connection,
    model_id: &str,
    input: u64,
    output: u64,
) -> rusqlite::Result<()> {
    let clamp = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    conn.execute(
        "INSERT INTO token_usage (model_id, input_tokens, output_tokens) VALUES (?1, ?2, ?3)",
        rusqlite::params![model_id, clamp(input), clamp(output)],
    )?;
    if conn.last_insert_rowid() % 500 == 0 {
        conn.execute(
            "DELETE FROM token_usage WHERE id <= (SELECT MAX(id) FROM token_usage) - ?1",
            [TOKEN_USAGE_MAX_ROWS],
        )?;
    }
    Ok(())
}

/// Итоги расхода токенов по модели (за последние [`TOKEN_USAGE_MAX_ROWS`] запросов).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct TokenTotals {
    pub model_id: String,
    pub requests: i64,
    pub input: i64,
    pub output: i64,
    /// Первый учтённый запрос, UTC.
    pub since: Option<String>,
}

pub fn token_totals(conn: &Connection) -> rusqlite::Result<Vec<TokenTotals>> {
    let mut stmt = conn.prepare(
        "SELECT COALESCE(model_id, ''), COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), MIN(created_at)
         FROM token_usage GROUP BY 1 ORDER BY SUM(input_tokens) + SUM(output_tokens) DESC",
    )?;
    stmt.query_map([], |r| {
        Ok(TokenTotals {
            model_id: r.get(0)?,
            requests: r.get(1)?,
            input: r.get(2)?,
            output: r.get(3)?,
            since: r.get(4)?,
        })
    })?
    .collect()
}

/// Чем база отличается от схемы этой сборки. Ничего не меняет.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SchemaStatus {
    pub user_version: i32,
    pub missing_tables: Vec<String>,
    /// `table.column`
    pub missing_columns: Vec<String>,
    pub row_counts: BTreeMap<String, i64>,
}

impl SchemaStatus {
    pub fn up_to_date(&self) -> bool {
        self.user_version == SCHEMA_VERSION
            && self.missing_tables.is_empty()
            && self.missing_columns.is_empty()
    }
}

pub fn inspect(conn: &Connection) -> Result<SchemaStatus, DbError> {
    let mut reference = Connection::open_in_memory()?;
    migrate(&mut reference)?;

    let mut status = SchemaStatus {
        user_version: user_version(conn)?,
        ..SchemaStatus::default()
    };
    for table in user_tables(&reference)? {
        let have = table_columns(conn, &table)?;
        if have.is_empty() {
            status.missing_tables.push(table);
            continue;
        }
        for column in table_columns(&reference, &table)? {
            if !have.contains(&column) {
                status.missing_columns.push(format!("{table}.{column}"));
            }
        }
        let count = conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |r| {
            r.get(0)
        })?;
        status.row_counts.insert(table, count);
    }
    Ok(status)
}

pub fn user_tables(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    stmt.query_map([], |r| r.get(0))?.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_is_idempotent() {
        let mut c = Connection::open_in_memory().unwrap();
        let first = migrate(&mut c).unwrap();
        assert_eq!((first.from_version, first.to_version), (0, 1));
        assert_eq!(
            first.added_columns,
            vec![
                "secretary_chat_settings.media_images_enabled",
                "messages.secretary_session_id"
            ]
        );
        let second = migrate(&mut c).unwrap();
        assert_eq!((second.from_version, second.to_version), (1, 1));
        assert!(inspect(&c).unwrap().up_to_date());
    }

    #[test]
    fn token_totals_by_model() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        add_token_usage(&c, "a", 10, 2).unwrap();
        add_token_usage(&c, "a", 5, 1).unwrap();
        add_token_usage(&c, "b", 1, 1).unwrap();
        let t = token_totals(&c).unwrap();
        assert_eq!(
            (
                t[0].model_id.as_str(),
                t[0].requests,
                t[0].input,
                t[0].output
            ),
            ("a", 2, 15, 3)
        );
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn token_usage_insert() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        add_token_usage(&c, "m", 10, 2).unwrap();
        let row: (String, i64, i64) = c
            .query_row(
                "SELECT model_id, input_tokens, output_tokens FROM token_usage",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, ("m".into(), 10, 2));
    }

    #[test]
    fn rejects_newer_schema() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", 99).unwrap();
        assert!(matches!(
            migrate(&mut c),
            Err(DbError::TooNew { found: 99 })
        ));
    }

    #[test]
    fn inspect_reports_missing_parts() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users (id INTEGER PRIMARY KEY, telegram_id INTEGER);")
            .unwrap();
        let s = inspect(&c).unwrap();
        assert!(!s.up_to_date());
        assert!(s.missing_tables.contains(&"messages".to_owned()));
        assert!(s.missing_columns.contains(&"users.username".to_owned()));
    }
}
