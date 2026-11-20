//! Пользователи бота. Порт `user_db.py`.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Map, Value};

use super::{int_col, local_now, parse_time, text_col};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Внутренний id (`users.id`), на него ссылаются сообщения.
    pub id: i64,
    pub telegram_id: i64,
    pub username: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub priority: i64,
    pub is_banned: bool,
    /// JSON-объект личных настроек (`stream_mode`, `format_markdown`, `format_html`).
    pub preferences: Option<String>,
    pub last_activity: Option<String>,
}

impl User {
    fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            telegram_id: r.get("telegram_id")?,
            username: text_col(r, "username")?,
            first_name: text_col(r, "first_name")?,
            last_name: text_col(r, "last_name")?,
            priority: int_col(r, "priority")?,
            is_banned: int_col(r, "is_banned")? != 0,
            preferences: text_col(r, "preferences")?,
            last_activity: text_col(r, "last_activity")?,
        })
    }

    /// Имя для показа: «Имя Фамилия», иначе @username, иначе id.
    pub fn display_name(&self) -> String {
        let full = [self.first_name.as_deref(), self.last_name.as_deref()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !full.is_empty() {
            full
        } else if let Some(u) = self.username.as_deref().filter(|u| !u.is_empty()) {
            format!("@{u}")
        } else {
            self.telegram_id.to_string()
        }
    }

    /// Личные настройки; битый JSON = пусто, как в 1.0.x.
    pub fn preferences_map(&self) -> Map<String, Value> {
        match self
            .preferences
            .as_deref()
            .map(serde_json::from_str::<Value>)
        {
            Some(Ok(Value::Object(m))) => m,
            _ => Map::new(),
        }
    }
}

const SELECT: &str = "SELECT id, telegram_id, username, first_name, last_name, priority, is_banned, preferences, last_activity FROM users";

/// Ключи личных настроек, которые можно менять.
pub const PREFERENCE_KEYS: [&str; 3] = ["stream_mode", "format_markdown", "format_html"];

pub fn by_telegram_id(c: &Connection, telegram_id: i64) -> rusqlite::Result<Option<User>> {
    c.query_row(
        &format!("{SELECT} WHERE telegram_id = ?1"),
        [telegram_id],
        User::from_row,
    )
    .optional()
}

pub fn all(c: &Connection) -> rusqlite::Result<Vec<User>> {
    let mut stmt = c.prepare(SELECT)?;
    stmt.query_map([], User::from_row)?.collect()
}

pub fn count(c: &Connection) -> rusqlite::Result<i64> {
    c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
}

/// Создаёт пользователя или обновляет имя, если оно изменилось (`ensure_user`).
pub fn ensure(
    c: &Connection,
    telegram_id: i64,
    username: Option<&str>,
    first_name: Option<&str>,
    last_name: Option<&str>,
) -> rusqlite::Result<User> {
    c.execute(
        "INSERT OR IGNORE INTO users (telegram_id, username, first_name, last_name, last_activity) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![telegram_id, username, first_name, last_name, local_now()],
    )?;
    c.execute(
        "UPDATE users SET
            username = COALESCE(?2, username),
            first_name = COALESCE(?3, first_name),
            last_name = COALESCE(?4, last_name)
         WHERE telegram_id = ?1
           AND (username IS NOT ?2 AND ?2 IS NOT NULL
             OR first_name IS NOT ?3 AND ?3 IS NOT NULL
             OR last_name IS NOT ?4 AND ?4 IS NOT NULL)",
        params![telegram_id, username, first_name, last_name],
    )?;
    by_telegram_id(c, telegram_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

pub fn set_banned(c: &Connection, user_id: i64, banned: bool) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE users SET is_banned = ?2 WHERE id = ?1",
        params![user_id, i64::from(banned)],
    )? > 0)
}

pub fn set_priority(c: &Connection, user_id: i64, priority: i64) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE users SET priority = ?2 WHERE id = ?1",
        params![user_id, priority],
    )? > 0)
}

/// Меняет только разрешённые ключи (`PREFERENCE_KEYS`), значения приводит к bool.
pub fn update_preferences(
    c: &Connection,
    user_id: i64,
    changes: &[(&str, bool)],
) -> rusqlite::Result<Map<String, Value>> {
    let raw: Option<String> = c
        .query_row(
            "SELECT preferences FROM users WHERE id = ?1",
            [user_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let mut prefs = match raw.as_deref().map(serde_json::from_str::<Value>) {
        Some(Ok(Value::Object(m))) => m,
        _ => Map::new(),
    };
    for (key, value) in changes {
        if PREFERENCE_KEYS.contains(key) {
            prefs.insert((*key).to_owned(), Value::Bool(*value));
        }
    }
    let encoded = Value::Object(prefs.clone()).to_string();
    c.execute(
        "UPDATE users SET preferences = ?2 WHERE id = ?1",
        params![user_id, encoded],
    )?;
    Ok(prefs)
}

/// Обновляет `last_activity`, но не чаще раза в `min_interval_secs` (меньше записей в базу).
pub fn touch_activity(
    c: &Connection,
    telegram_id: i64,
    min_interval_secs: i64,
) -> rusqlite::Result<bool> {
    if min_interval_secs > 0 {
        let last: Option<String> = c
            .query_row(
                "SELECT last_activity FROM users WHERE telegram_id = ?1",
                [telegram_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if let Some(last) = last.as_deref().and_then(parse_time) {
            let elapsed = chrono::Local::now().naive_local() - last;
            if elapsed.num_seconds() < min_interval_secs {
                return Ok(false);
            }
        }
    }
    Ok(c.execute(
        "UPDATE users SET last_activity = ?2 WHERE telegram_id = ?1",
        params![telegram_id, local_now()],
    )? > 0)
}

/// Активные за последние `minutes` минут (по локальному времени, как в 1.0.x).
pub fn online_count(c: &Connection, minutes: i64) -> rusqlite::Result<i64> {
    let threshold = (chrono::Local::now().naive_local() - chrono::Duration::minutes(minutes))
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string();
    c.query_row(
        "SELECT COUNT(*) FROM users WHERE last_activity >= ?1",
        [threshold],
        |r| r.get(0),
    )
}

/// Порядок списка пользователей в админке.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Недавно активные сверху.
    Activity,
    /// Высокий приоритет сверху.
    Priority,
    Name,
}

impl Sort {
    pub fn parse(s: &str) -> Self {
        match s {
            "priority" => Self::Priority,
            "name" => Self::Name,
            _ => Self::Activity,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Activity => "activity",
            Self::Priority => "priority",
            Self::Name => "name",
        }
    }
}

/// Пользователи с фильтром (подстрока в id, username, имени — без учёта регистра).
pub fn list(c: &Connection, sort: Sort, query: &str) -> rusqlite::Result<Vec<User>> {
    let needle = query.trim().to_lowercase();
    let mut all: Vec<User> = all(c)?
        .into_iter()
        .filter(|u| {
            needle.is_empty()
                || [
                    Some(u.telegram_id.to_string()),
                    u.username.clone(),
                    u.first_name.clone(),
                    u.last_name.clone(),
                ]
                .into_iter()
                .flatten()
                .any(|f| f.to_lowercase().contains(&needle))
        })
        .collect();
    match sort {
        Sort::Activity => all.sort_by(|a, b| b.last_activity.cmp(&a.last_activity)),
        Sort::Priority => all.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(b.last_activity.cmp(&a.last_activity))
        }),
        Sort::Name => all.sort_by_key(|u| u.display_name().to_lowercase()),
    }
    Ok(all)
}

/// Сколько сообщений написал пользователь и когда было первое (UTC из базы).
pub fn message_stats(c: &Connection, user_id: i64) -> rusqlite::Result<(i64, Option<String>)> {
    c.query_row(
        "SELECT COUNT(*), MIN(timestamp) FROM messages WHERE user_id = ?1 AND role = 'user'",
        [user_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_db;

    #[test]
    fn ensure_creates_then_updates_names() {
        let c = test_db();
        let u = ensure(&c, 7, Some("anya"), Some("Аня"), None).unwrap();
        assert_eq!((u.telegram_id, u.priority, u.is_banned), (7, 0, false));
        assert_eq!(u.display_name(), "Аня");
        let again = ensure(&c, 7, Some("anya_k"), None, Some("К")).unwrap();
        assert_eq!(again.id, u.id);
        assert_eq!(again.username.as_deref(), Some("anya_k"));
        assert_eq!(
            again.first_name.as_deref(),
            Some("Аня"),
            "None не затирает имя"
        );
        assert_eq!(again.display_name(), "Аня К");
        assert_eq!(count(&c).unwrap(), 1);
    }

    #[test]
    fn ban_priority_preferences() {
        let c = test_db();
        let u = ensure(&c, 1, None, None, None).unwrap();
        assert_eq!(u.display_name(), "1");
        set_banned(&c, u.id, true).unwrap();
        set_priority(&c, u.id, 3).unwrap();
        let prefs = update_preferences(&c, u.id, &[("stream_mode", true), ("evil", true)]).unwrap();
        assert_eq!(prefs.len(), 1);
        let u = by_telegram_id(&c, 1).unwrap().unwrap();
        assert!(u.is_banned);
        assert_eq!(u.priority, 3);
        assert_eq!(u.preferences_map()["stream_mode"], Value::Bool(true));
    }

    #[test]
    fn activity_throttled_and_online() {
        let c = test_db();
        ensure(&c, 1, None, None, None).unwrap();
        assert!(!touch_activity(&c, 1, 60).unwrap(), "только что создан");
        assert!(touch_activity(&c, 1, 0).unwrap());
        assert_eq!(online_count(&c, 2).unwrap(), 1);
        c.execute("UPDATE users SET last_activity = '2020-01-01 00:00:00'", [])
            .unwrap();
        assert_eq!(online_count(&c, 2).unwrap(), 0);
    }

    #[test]
    fn list_sort_and_filter() {
        let c = test_db();
        let a = ensure(&c, 1, Some("anya"), Some("Аня"), None).unwrap();
        let b = ensure(&c, 2, Some("bob"), Some("Боб"), None).unwrap();
        set_priority(&c, b.id, 5).unwrap();
        c.execute(
            "UPDATE users SET last_activity = '2026-01-01 00:00:00' WHERE id = ?1",
            [b.id],
        )
        .unwrap();
        let ids = |v: Vec<User>| v.iter().map(|u| u.telegram_id).collect::<Vec<_>>();
        assert_eq!(ids(list(&c, Sort::Activity, "").unwrap()), [1, 2]);
        assert_eq!(ids(list(&c, Sort::Priority, "").unwrap()), [2, 1]);
        assert_eq!(ids(list(&c, Sort::Name, "").unwrap()), [1, 2]);
        assert_eq!(ids(list(&c, Sort::Activity, "АН").unwrap()), [1]);
        assert_eq!(ids(list(&c, Sort::Activity, "2").unwrap()), [2]);
        let _ = a;
    }

    #[test]
    fn reads_python_written_rows() {
        let c = test_db();
        c.execute(
            "INSERT INTO users (telegram_id, priority, is_banned, last_activity) VALUES (5, '2', '1', '2026-03-15 03:26:37.946858')",
            [],
        )
        .unwrap();
        let u = by_telegram_id(&c, 5).unwrap().unwrap();
        assert_eq!((u.priority, u.is_banned), (2, true));
    }
}
