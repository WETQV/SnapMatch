//! Запросы к базе для бота и интерфейса. Порт `utils/database/*_db.py`.
//!
//! Функции синхронные и принимают `&Connection`: так их просто тестировать, а асинхронный
//! код вызывает их в пуле блокирующих задач. Ошибки не глотаются, как в 1.0.x, а
//! возвращаются вызывающему.

pub mod mcp;
pub mod messages;
pub mod secretary;
pub mod users;
pub mod voice;

use rusqlite::Row;

/// Локальное время в формате Python `str(datetime.now())`: `YYYY-MM-DD HH:MM:SS.ffffff`.
/// Так 1.0.x пишет `users.last_activity`.
pub fn local_now() -> String {
    chrono::Local::now()
        .naive_local()
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string()
}

/// Разбор времени из базы: с долями секунды или без (`CURRENT_TIMESTAMP`).
pub fn parse_time(s: &str) -> Option<chrono::NaiveDateTime> {
    let s = s.trim().replace('T', " ");
    chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S"))
        .ok()
}

/// Целое из колонки, где 1.0.x мог записать и число, и текст, и NULL.
pub(crate) fn int_col(row: &Row<'_>, name: &str) -> rusqlite::Result<i64> {
    use rusqlite::types::ValueRef;
    Ok(match row.get_ref(name)? {
        ValueRef::Integer(i) => i,
        ValueRef::Real(f) => f as i64,
        ValueRef::Text(t) => std::str::from_utf8(t)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        _ => 0,
    })
}

/// Текст из колонки; числа и время приводятся к строке, NULL — `None`.
pub(crate) fn text_col(row: &Row<'_>, name: &str) -> rusqlite::Result<Option<String>> {
    use rusqlite::types::ValueRef;
    Ok(match row.get_ref(name)? {
        ValueRef::Null => None,
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
    })
}

#[cfg(test)]
pub(crate) fn test_db() -> rusqlite::Connection {
    let mut c = rusqlite::Connection::open_in_memory().unwrap();
    crate::db::migrate(&mut c).unwrap();
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_formats_like_python() {
        let now = local_now();
        assert_eq!(now.len(), "2026-03-15 03:26:37.946858".len());
        assert!(parse_time(&now).is_some());
        assert!(parse_time("2026-03-15 00:26:41").is_some());
        assert!(parse_time("2026-03-15T00:26:41.5").is_some());
        assert!(parse_time("вчера").is_none());
    }
}
