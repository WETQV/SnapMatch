//! История сообщений и групповые чаты. Порт `message_db.py` (часть для обычного режима бота;
//! функции секретаря — на этапе 6).

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use super::{int_col, text_col};

/// Строка `messages`. Поля секретаря читаются, пишутся через [`NewMessage`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    pub id: i64,
    pub user_id: i64,
    pub chat_id: Option<i64>,
    pub chat_type: Option<String>,
    pub chat_title: Option<String>,
    pub role: String,
    pub content: String,
    pub content_type: Option<String>,
    pub image_path: Option<String>,
    pub image_mime: Option<String>,
    pub telegram_file_id: Option<String>,
    pub author_telegram_id: Option<i64>,
    pub author_username: Option<String>,
    pub author_full_name: Option<String>,
    pub telegram_message_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
    pub is_deleted: bool,
    pub is_archived: bool,
    pub is_summary: bool,
    pub summary_source_ids: Option<String>,
    pub is_addressed: bool,
    pub author_is_bot: bool,
    pub source_mode: Option<String>,
    pub secretary_owner_telegram_id: Option<i64>,
    pub secretary_source_chat_id: Option<i64>,
    pub secretary_counterparty_id: Option<i64>,
    pub secretary_session_id: Option<i64>,
    pub secretary_reply_status: Option<String>,
    pub timestamp: Option<String>,
    pub edited_at: Option<String>,
}

fn opt_int(r: &Row<'_>, name: &str) -> rusqlite::Result<Option<i64>> {
    Ok(match r.get_ref(name)? {
        rusqlite::types::ValueRef::Null => None,
        _ => Some(int_col(r, name)?),
    })
}

impl Message {
    fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            user_id: int_col(r, "user_id")?,
            chat_id: opt_int(r, "chat_id")?,
            chat_type: text_col(r, "chat_type")?,
            chat_title: text_col(r, "chat_title")?,
            role: text_col(r, "role")?.unwrap_or_default(),
            content: text_col(r, "content")?.unwrap_or_default(),
            content_type: text_col(r, "content_type")?,
            image_path: text_col(r, "image_path")?,
            image_mime: text_col(r, "image_mime")?,
            telegram_file_id: text_col(r, "telegram_file_id")?,
            author_telegram_id: opt_int(r, "author_telegram_id")?,
            author_username: text_col(r, "author_username")?,
            author_full_name: text_col(r, "author_full_name")?,
            telegram_message_id: opt_int(r, "telegram_message_id")?,
            reply_to_message_id: opt_int(r, "reply_to_message_id")?,
            is_deleted: int_col(r, "is_deleted")? != 0,
            is_archived: int_col(r, "is_archived")? != 0,
            is_summary: int_col(r, "is_summary")? != 0,
            summary_source_ids: text_col(r, "summary_source_ids")?,
            is_addressed: int_col(r, "is_addressed")? != 0,
            author_is_bot: int_col(r, "author_is_bot")? != 0,
            source_mode: text_col(r, "source_mode")?,
            secretary_owner_telegram_id: opt_int(r, "secretary_owner_telegram_id")?,
            secretary_source_chat_id: opt_int(r, "secretary_source_chat_id")?,
            secretary_counterparty_id: opt_int(r, "secretary_counterparty_id")?,
            secretary_session_id: opt_int(r, "secretary_session_id")?,
            secretary_reply_status: text_col(r, "secretary_reply_status")?,
            timestamp: text_col(r, "timestamp")?,
            edited_at: text_col(r, "edited_at")?,
        })
    }
}

/// Новое сообщение. `timestamp` ставит база (`CURRENT_TIMESTAMP`, UTC), как в 1.0.x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessage {
    pub user_id: i64,
    pub role: String,
    pub content: String,
    pub content_type: String,
    pub chat_id: Option<i64>,
    pub chat_type: Option<String>,
    pub chat_title: Option<String>,
    pub image_path: Option<String>,
    pub image_mime: Option<String>,
    pub telegram_file_id: Option<String>,
    pub author_telegram_id: Option<i64>,
    pub author_username: Option<String>,
    pub author_full_name: Option<String>,
    pub telegram_message_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
    pub is_summary: bool,
    pub summary_source_ids: Option<String>,
    pub is_addressed: bool,
    pub author_is_bot: bool,
    pub source_mode: String,
    pub secretary_owner_telegram_id: Option<i64>,
    pub secretary_source_chat_id: Option<i64>,
    pub secretary_counterparty_id: Option<i64>,
    pub secretary_session_id: Option<i64>,
    pub secretary_reply_status: Option<String>,
}

impl NewMessage {
    pub fn new(user_id: i64, role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            user_id,
            role: role.into(),
            content: content.into(),
            content_type: "text".into(),
            chat_id: None,
            chat_type: None,
            chat_title: None,
            image_path: None,
            image_mime: None,
            telegram_file_id: None,
            author_telegram_id: None,
            author_username: None,
            author_full_name: None,
            telegram_message_id: None,
            reply_to_message_id: None,
            is_summary: false,
            summary_source_ids: None,
            is_addressed: false,
            author_is_bot: false,
            source_mode: "normal".into(),
            secretary_owner_telegram_id: None,
            secretary_source_chat_id: None,
            secretary_counterparty_id: None,
            secretary_session_id: None,
            secretary_reply_status: None,
        }
    }
}

const INSERT: &str = "INSERT INTO messages (
    user_id, role, content, content_type, image_path, image_mime, telegram_file_id,
    chat_id, chat_type, chat_title, author_telegram_id, author_username, author_full_name,
    telegram_message_id, reply_to_message_id, is_deleted, is_archived, is_summary, summary_source_ids,
    is_addressed, author_is_bot, source_mode, secretary_owner_telegram_id, secretary_source_chat_id,
    secretary_counterparty_id, secretary_session_id, secretary_reply_status
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, 0, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)";

fn insert(c: &Connection, m: &NewMessage) -> rusqlite::Result<i64> {
    c.execute(
        INSERT,
        params![
            m.user_id,
            m.role,
            m.content,
            m.content_type,
            m.image_path,
            m.image_mime,
            m.telegram_file_id,
            m.chat_id,
            m.chat_type,
            m.chat_title,
            m.author_telegram_id,
            m.author_username,
            m.author_full_name,
            m.telegram_message_id,
            m.reply_to_message_id,
            i64::from(m.is_summary),
            m.summary_source_ids,
            i64::from(m.is_addressed),
            i64::from(m.author_is_bot),
            m.source_mode,
            m.secretary_owner_telegram_id,
            m.secretary_source_chat_id,
            m.secretary_counterparty_id,
            m.secretary_session_id,
            m.secretary_reply_status,
        ],
    )?;
    Ok(c.last_insert_rowid())
}

/// Добавляет сообщение и возвращает его `id`.
pub fn add(c: &Connection, m: &NewMessage) -> rusqlite::Result<i64> {
    insert(c, m)
}

/// Пачка сообщений одной транзакцией (накопившиеся, пока бот был выключен).
pub fn add_batch(c: &mut Connection, batch: &[NewMessage]) -> rusqlite::Result<usize> {
    let tx = c.transaction()?;
    for m in batch {
        insert(&tx, m)?;
    }
    tx.commit()?;
    Ok(batch.len())
}

pub fn by_telegram_id(
    c: &Connection,
    telegram_message_id: i64,
    chat_id: i64,
) -> rusqlite::Result<Option<Message>> {
    c.query_row(
        "SELECT * FROM messages WHERE telegram_message_id = ?1 AND chat_id = ?2 LIMIT 1",
        params![telegram_message_id, chat_id],
        Message::from_row,
    )
    .optional()
}

/// Новый текст отредактированного сообщения.
pub fn update_content(
    c: &Connection,
    telegram_message_id: i64,
    chat_id: i64,
    content: &str,
) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE messages SET content = ?3, edited_at = CURRENT_TIMESTAMP WHERE telegram_message_id = ?1 AND chat_id = ?2",
        params![telegram_message_id, chat_id, content],
    )? > 0)
}

pub fn mark_deleted(
    c: &Connection,
    telegram_message_id: i64,
    chat_id: i64,
) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE messages SET is_deleted = 1, edited_at = CURRENT_TIMESTAMP WHERE telegram_message_id = ?1 AND chat_id = ?2",
        params![telegram_message_id, chat_id],
    )? > 0)
}

pub fn update_image(
    c: &Connection,
    telegram_message_id: i64,
    chat_id: i64,
    image_path: &str,
    image_mime: Option<&str>,
    telegram_file_id: Option<&str>,
) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE messages SET image_path = ?3, image_mime = ?4, telegram_file_id = COALESCE(?5, telegram_file_id),
            content_type = COALESCE(content_type, 'image')
         WHERE telegram_message_id = ?1 AND chat_id = ?2",
        params![telegram_message_id, chat_id, image_path, image_mime, telegram_file_id],
    )? > 0)
}

/// Фильтры активной истории (не в архиве и не удалённые).
#[derive(Debug, Clone, Default)]
pub struct HistoryFilter {
    pub user_id: Option<i64>,
    pub chat_id: Option<i64>,
    pub chat_type: Option<String>,
    /// `source_mode = X OR source_mode IS NULL`.
    pub source_mode: Option<String>,
    pub secretary_owner_telegram_id: Option<i64>,
    pub secretary_source_chat_id: Option<i64>,
}

/// Последние `limit` активных сообщений по фильтру, по возрастанию времени
/// (`get_user_messages_active` / `get_chat_messages_active`).
pub fn active(c: &Connection, f: &HistoryFilter, limit: usize) -> rusqlite::Result<Vec<Message>> {
    let mut sql = String::from(
        "SELECT * FROM (SELECT * FROM messages WHERE is_archived = 0 AND COALESCE(is_deleted, 0) = 0",
    );
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    let mut push = |cond: &str, v: rusqlite::types::Value| {
        sql.push_str(" AND ");
        sql.push_str(cond);
        args.push(v);
    };
    if let Some(v) = f.user_id {
        push("user_id = ?", v.into());
    }
    if let Some(v) = &f.chat_type {
        push("chat_type = ?", v.clone().into());
    }
    if let Some(v) = f.chat_id {
        push("chat_id = ?", v.into());
    }
    if let Some(v) = &f.source_mode {
        push("(source_mode = ? OR source_mode IS NULL)", v.clone().into());
    }
    if let Some(v) = f.secretary_owner_telegram_id {
        push("secretary_owner_telegram_id = ?", v.into());
    }
    if let Some(v) = f.secretary_source_chat_id {
        push("secretary_source_chat_id = ?", v.into());
    }
    sql.push_str(" ORDER BY timestamp DESC, id DESC LIMIT ?) ORDER BY timestamp ASC, id ASC");
    args.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
    let mut stmt = c.prepare(&sql)?;
    stmt.query_map(params_from_iter(args), Message::from_row)?
        .collect()
}

/// Переносит сообщения в архив (после сводки истории).
pub fn archive(c: &Connection, ids: &[i64]) -> rusqlite::Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    c.execute(
        &format!("UPDATE messages SET is_archived = 1 WHERE id IN ({placeholders})"),
        params_from_iter(ids),
    )
}

pub fn archived_count(c: &Connection, chat_id: i64) -> rusqlite::Result<i64> {
    c.query_row(
        "SELECT COUNT(*) FROM messages WHERE chat_id = ?1 AND is_archived = 1",
        [chat_id],
        |r| r.get(0),
    )
}

/// Удаляет сообщения по условию и возвращает пути картинок, которые теперь можно удалить
/// с диска (относительно каталога данных).
fn delete_where(
    c: &Connection,
    cond: &str,
    args: &[i64],
) -> rusqlite::Result<(usize, Vec<String>)> {
    let mut stmt = c.prepare(&format!("SELECT image_path FROM messages WHERE {cond} AND image_path IS NOT NULL AND image_path <> ''"))?;
    let images: Vec<String> = stmt
        .query_map(params_from_iter(args), |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let deleted = c.execute(
        &format!("DELETE FROM messages WHERE {cond}"),
        params_from_iter(args),
    )?;
    Ok((deleted, images))
}

pub fn delete_chat(c: &Connection, chat_id: i64) -> rusqlite::Result<(usize, Vec<String>)> {
    delete_where(c, "chat_id = ?", &[chat_id])
}

pub fn delete_chat_user(
    c: &Connection,
    chat_id: i64,
    user_id: i64,
) -> rusqlite::Result<(usize, Vec<String>)> {
    delete_where(c, "chat_id = ? AND user_id = ?", &[chat_id, user_id])
}

/// Сбрасывает «разговор с ботом» в группе: ответы бота и обращённые к нему сообщения.
/// Остальная переписка группы (контекст) остаётся.
pub fn delete_group_conversation(
    c: &Connection,
    chat_id: i64,
) -> rusqlite::Result<(usize, Vec<String>)> {
    delete_where(
        c,
        "chat_id = ? AND (role = 'assistant' OR is_addressed = 1)",
        &[chat_id],
    )
}

// ── группы ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupChat {
    pub chat_id: i64,
    pub chat_type: String,
    pub chat_title: Option<String>,
    pub is_banned: bool,
    pub last_activity: Option<String>,
    pub messages_count: i64,
}

pub fn group(c: &Connection, chat_id: i64) -> rusqlite::Result<Option<GroupChat>> {
    c.query_row(
        "SELECT chat_id, chat_type, chat_title, is_banned, last_activity, 0 AS messages_count FROM group_chats WHERE chat_id = ?1",
        [chat_id],
        group_from_row,
    )
    .optional()
}

fn group_from_row(r: &Row<'_>) -> rusqlite::Result<GroupChat> {
    Ok(GroupChat {
        chat_id: r.get("chat_id")?,
        chat_type: text_col(r, "chat_type")?.unwrap_or_else(|| "group".into()),
        chat_title: text_col(r, "chat_title")?,
        is_banned: int_col(r, "is_banned")? != 0,
        last_activity: text_col(r, "last_activity")?,
        messages_count: int_col(r, "messages_count")?,
    })
}

/// Записывает группу или обновляет название и тип, если они изменились (`update_chat`).
pub fn upsert_group(
    c: &Connection,
    chat_id: i64,
    chat_type: &str,
    chat_title: Option<&str>,
) -> rusqlite::Result<bool> {
    let changed = c.execute(
        "INSERT INTO group_chats (chat_id, chat_type, chat_title, is_banned) VALUES (?1, ?2, ?3, 0)
         ON CONFLICT(chat_id) DO UPDATE SET chat_type = excluded.chat_type, chat_title = excluded.chat_title
         WHERE group_chats.chat_type IS NOT excluded.chat_type OR group_chats.chat_title IS NOT excluded.chat_title",
        params![chat_id, chat_type, chat_title],
    )?;
    Ok(changed > 0)
}

pub fn is_group_banned(c: &Connection, chat_id: i64) -> rusqlite::Result<bool> {
    Ok(c.query_row(
        "SELECT is_banned FROM group_chats WHERE chat_id = ?1",
        [chat_id],
        |r| int_col(r, "is_banned"),
    )
    .optional()?
    .unwrap_or(0)
        != 0)
}

pub fn set_group_banned(c: &Connection, chat_id: i64, banned: bool) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO group_chats (chat_id, chat_type, is_banned) VALUES (?1, 'group', ?2)
         ON CONFLICT(chat_id) DO UPDATE SET is_banned = excluded.is_banned",
        params![chat_id, i64::from(banned)],
    )?;
    Ok(())
}

/// Группы для админки: последние активные сначала. Обычные группы, превращённые в
/// супергруппы и оставшиеся без сообщений, скрываются (`get_group_chats`).
pub fn groups(c: &Connection, limit: usize) -> rusqlite::Result<Vec<GroupChat>> {
    let mut stmt = c.prepare(
        "SELECT g.chat_id, g.chat_type, COALESCE(g.chat_title, MAX(m.chat_title), '') AS chat_title, g.is_banned,
                MAX(m.timestamp) AS last_activity, COUNT(m.id) AS messages_count
         FROM group_chats g LEFT JOIN messages m ON g.chat_id = m.chat_id
         WHERE g.chat_type IN ('group', 'supergroup')
           AND NOT (g.chat_type = 'group'
                    AND NOT EXISTS (SELECT 1 FROM messages o WHERE o.chat_id = g.chat_id)
                    AND EXISTS (SELECT 1 FROM group_chats s WHERE s.chat_type = 'supergroup'
                                AND s.chat_title = g.chat_title AND COALESCE(g.chat_title, '') <> ''))
         GROUP BY g.chat_id ORDER BY last_activity DESC LIMIT ?1",
    )?;
    stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], group_from_row)?
        .collect()
}

/// Группа стала супергруппой (новый chat_id): переносим историю и настройки (`migrate_group_chat`).
pub fn migrate_group(
    c: &mut Connection,
    old_id: i64,
    new_id: i64,
    title: Option<&str>,
) -> rusqlite::Result<bool> {
    if old_id == new_id {
        return Ok(false);
    }
    let tx = c.transaction()?;
    let row = |id: i64| -> rusqlite::Result<Option<(Option<String>, i64)>> {
        tx.query_row(
            "SELECT chat_title, is_banned FROM group_chats WHERE chat_id = ?1",
            [id],
            |r| Ok((text_col(r, "chat_title")?, int_col(r, "is_banned")?)),
        )
        .optional()
    };
    let old = row(old_id)?;
    let new = row(new_id)?;
    let title = title
        .map(str::to_owned)
        .or_else(|| new.as_ref().and_then(|n| n.0.clone()))
        .or_else(|| old.as_ref().and_then(|o| o.0.clone()));
    let banned = old
        .as_ref()
        .map_or(0, |o| o.1)
        .max(new.as_ref().map_or(0, |n| n.1));
    tx.execute(
        "UPDATE messages SET chat_id = ?1, chat_type = 'supergroup', chat_title = COALESCE(?2, chat_title) WHERE chat_id = ?3",
        params![new_id, title, old_id],
    )?;
    tx.execute(
        "UPDATE messages SET secretary_source_chat_id = ?1 WHERE secretary_source_chat_id = ?2",
        params![new_id, old_id],
    )?;
    tx.execute(
        "INSERT INTO group_chats (chat_id, chat_type, chat_title, is_banned, last_activity) VALUES (?1, 'supergroup', ?2, ?3, CURRENT_TIMESTAMP)
         ON CONFLICT(chat_id) DO UPDATE SET chat_type = 'supergroup', chat_title = COALESCE(?2, chat_title),
             is_banned = ?3, last_activity = CURRENT_TIMESTAMP",
        params![new_id, title, banned],
    )?;
    tx.execute("DELETE FROM group_chats WHERE chat_id = ?1", [old_id])?;
    tx.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{test_db, users};

    fn msg(user_id: i64, chat_id: i64, role: &str, text: &str) -> NewMessage {
        NewMessage {
            chat_id: Some(chat_id),
            chat_type: Some("private".into()),
            ..NewMessage::new(user_id, role, text)
        }
    }

    #[test]
    fn history_order_limit_and_filters() {
        let mut c = test_db();
        let u = users::ensure(&c, 1, None, None, None).unwrap();
        let batch: Vec<_> = (0..5)
            .map(|i| {
                msg(
                    u.id,
                    10,
                    if i % 2 == 0 { "user" } else { "assistant" },
                    &format!("m{i}"),
                )
            })
            .collect();
        add_batch(&mut c, &batch).unwrap();
        add(&c, &msg(u.id, 20, "user", "другой чат")).unwrap();

        let last3 = active(
            &c,
            &HistoryFilter {
                user_id: Some(u.id),
                chat_id: Some(10),
                ..Default::default()
            },
            3,
        )
        .unwrap();
        assert_eq!(
            last3.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            ["m2", "m3", "m4"],
            "последние 3 по возрастанию"
        );

        archive(&c, &[last3[0].id]).unwrap();
        c.execute(
            "UPDATE messages SET is_deleted = 1 WHERE content = 'm3'",
            [],
        )
        .unwrap();
        let rest = active(
            &c,
            &HistoryFilter {
                chat_id: Some(10),
                ..Default::default()
            },
            100,
        )
        .unwrap();
        assert_eq!(
            rest.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            ["m0", "m1", "m4"]
        );
        assert_eq!(archived_count(&c, 10).unwrap(), 1);
    }

    #[test]
    fn edit_and_delete_by_telegram_id() {
        let c = test_db();
        let u = users::ensure(&c, 1, None, None, None).unwrap();
        add(
            &c,
            &NewMessage {
                telegram_message_id: Some(55),
                ..msg(u.id, 10, "user", "старый")
            },
        )
        .unwrap();
        assert!(update_content(&c, 55, 10, "новый").unwrap());
        let m = by_telegram_id(&c, 55, 10).unwrap().unwrap();
        assert_eq!(m.content, "новый");
        assert!(m.edited_at.is_some());
        assert!(!update_content(&c, 55, 99, "x").unwrap(), "другой чат");
        assert!(mark_deleted(&c, 55, 10).unwrap());
        assert!(
            active(&c, &HistoryFilter::default(), 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn group_conversation_reset_keeps_context() {
        let c = test_db();
        let u = users::ensure(&c, 1, None, None, None).unwrap();
        add(
            &c,
            &NewMessage {
                is_addressed: true,
                image_path: Some("uploads/a.jpg".into()),
                ..msg(u.id, -5, "user", "@bot привет")
            },
        )
        .unwrap();
        add(&c, &msg(u.id, -5, "assistant", "привет")).unwrap();
        add(&c, &msg(u.id, -5, "user", "просто болтовня")).unwrap();
        let (n, images) = delete_group_conversation(&c, -5).unwrap();
        assert_eq!((n, images), (2, vec!["uploads/a.jpg".to_owned()]));
        assert_eq!(
            active(
                &c,
                &HistoryFilter {
                    chat_id: Some(-5),
                    ..Default::default()
                },
                10
            )
            .unwrap()[0]
                .content,
            "просто болтовня"
        );
    }

    #[test]
    fn groups_upsert_ban_and_migration() {
        let mut c = test_db();
        let u = users::ensure(&c, 1, None, None, None).unwrap();
        assert!(upsert_group(&c, -1, "group", Some("Чат")).unwrap());
        assert!(
            !upsert_group(&c, -1, "group", Some("Чат")).unwrap(),
            "без изменений — без записи"
        );
        set_group_banned(&c, -1, true).unwrap();
        add(
            &c,
            &NewMessage {
                chat_type: Some("group".into()),
                ..msg(u.id, -1, "user", "hi")
            },
        )
        .unwrap();

        assert!(migrate_group(&mut c, -1, -100, None).unwrap());
        assert!(is_group_banned(&c, -100).unwrap(), "бан переехал");
        assert!(group(&c, -1).unwrap().is_none());
        let m = active(
            &c,
            &HistoryFilter {
                chat_id: Some(-100),
                ..Default::default()
            },
            10,
        )
        .unwrap();
        assert_eq!(m[0].chat_type.as_deref(), Some("supergroup"));
        let list = groups(&c, 10).unwrap();
        assert_eq!(
            (
                list.len(),
                list[0].chat_title.as_deref(),
                list[0].messages_count
            ),
            (1, Some("Чат"), 1)
        );
    }
}

/// Вопрос и ответ бота на него (лента на главном экране приложения).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Exchange {
    /// id ответа в базе.
    pub id: i64,
    pub chat_id: Option<i64>,
    pub chat_title: Option<String>,
    pub chat_type: Option<String>,
    /// Кто спросил.
    pub author: Option<String>,
    pub question: Option<String>,
    pub answer: String,
    /// UTC `YYYY-MM-DD HH:MM:SS`.
    pub at: Option<String>,
    pub secretary: bool,
}

/// Последние ответы бота с вопросами, на которые он отвечал (новые первыми).
pub fn recent_exchanges(c: &Connection, limit: usize) -> rusqlite::Result<Vec<Exchange>> {
    let mut stmt = c.prepare(
        "SELECT a.id, a.chat_id, a.chat_title, a.chat_type, q.author_full_name, q.content, a.content, a.timestamp,
                COALESCE(a.source_mode, 'normal') = 'secretary'
         FROM messages a
         LEFT JOIN messages q ON q.chat_id = a.chat_id AND q.telegram_message_id = a.reply_to_message_id AND q.role = 'user'
         WHERE a.role = 'assistant' AND COALESCE(a.is_deleted, 0) = 0
         ORDER BY a.id DESC LIMIT ?1",
    )?;
    stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
        Ok(Exchange {
            id: r.get(0)?,
            chat_id: r.get(1)?,
            chat_title: r.get(2)?,
            chat_type: r.get(3)?,
            author: r.get(4)?,
            question: r.get(5)?,
            answer: r.get(6)?,
            at: super::text_col(r, "timestamp")?,
            secretary: r.get(8)?,
        })
    })?
    .collect()
}

#[cfg(test)]
mod exchange_tests {
    use super::*;
    use crate::store::test_db;

    #[test]
    fn exchange_pairs_answer_with_question() {
        let c = test_db();
        let u = crate::store::users::ensure(&c, 7, None, Some("Аня"), None).unwrap();
        add(
            &c,
            &NewMessage {
                chat_id: Some(7),
                telegram_message_id: Some(10),
                author_full_name: Some("Аня".into()),
                ..NewMessage::new(u.id, "user", "Какая погода?")
            },
        )
        .unwrap();
        add(
            &c,
            &NewMessage {
                chat_id: Some(7),
                reply_to_message_id: Some(10),
                ..NewMessage::new(u.id, "assistant", "Солнечно")
            },
        )
        .unwrap();
        add(
            &c,
            &NewMessage {
                chat_id: Some(8),
                ..NewMessage::new(u.id, "assistant", "Без вопроса")
            },
        )
        .unwrap();
        let x = recent_exchanges(&c, 5).unwrap();
        assert_eq!(x.len(), 2);
        assert_eq!(
            (
                x[1].question.as_deref(),
                x[1].answer.as_str(),
                x[1].author.as_deref()
            ),
            (Some("Какая погода?"), "Солнечно", Some("Аня"))
        );
        assert_eq!(x[0].question, None);
    }
}
