//! Секретарь (Telegram Business): профили владельцев, настройки чатов, сессии,
//! события, черновики и «замки» от двойного ответа. Порт `secretary_db.py`.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::text_col;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Режим ответа.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Не отвечать, только сохранять историю.
    Off,
    /// Ответ сохраняется черновиком (видно в истории и в приложении).
    Draft,
    /// Ответ приходит владельцу с кнопками «Отправить / Отмена».
    Confirm,
    /// Ответ уходит собеседнику сразу.
    Auto,
}

impl Mode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "off" => Self::Off,
            "confirm" => Self::Confirm,
            "auto" => Self::Auto,
            _ => Self::Draft,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Draft => "draft",
            Self::Confirm => "confirm",
            Self::Auto => "auto",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Draft,
            Self::Draft => Self::Confirm,
            Self::Confirm => Self::Auto,
            Self::Auto => Self::Off,
        }
    }
}

/// Что делать, когда владелец сам пишет в чат.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerBehavior {
    /// Владелец перехватывает разговор: сессия закрывается.
    Takeover,
    CloseSession,
    /// Сообщение владельца идёт в контекст.
    AddToContext,
    Ignore,
}

impl OwnerBehavior {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "ignore" => Self::Ignore,
            "add_to_context" => Self::AddToContext,
            "close_session" => Self::CloseSession,
            _ => Self::Takeover,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Takeover => "takeover",
            Self::CloseSession => "close_session",
            Self::AddToContext => "add_to_context",
            Self::Ignore => "ignore",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Takeover => Self::AddToContext,
            Self::AddToContext => Self::Ignore,
            Self::Ignore => Self::CloseSession,
            Self::CloseSession => Self::Takeover,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub owner_telegram_id: i64,
    pub business_connection_id: Option<String>,
    pub owner_display_name: Option<String>,
    pub enabled: bool,
    pub response_mode: String,
    pub system_prompt: String,
    pub save_history: bool,
    pub ignore_bot_messages: bool,
    pub media_stt_enabled: bool,
    pub media_images_enabled: bool,
    pub allowed_chats: String,
    pub blocked_chats: String,
    pub default_delay_seconds: f64,
    pub burst_window_seconds: f64,
    pub max_batch_messages: i64,
    pub default_session_ttl_seconds: i64,
    pub close_after_reply: bool,
    pub owner_message_behavior: String,
    pub turn_based_replies: bool,
    pub last_activity: Option<String>,
}

impl Profile {
    pub fn new(owner: i64) -> Self {
        Self {
            owner_telegram_id: owner,
            business_connection_id: None,
            owner_display_name: None,
            enabled: false,
            response_mode: "draft".into(),
            system_prompt: String::new(),
            save_history: true,
            ignore_bot_messages: true,
            media_stt_enabled: false,
            media_images_enabled: false,
            allowed_chats: String::new(),
            blocked_chats: String::new(),
            default_delay_seconds: 2.0,
            burst_window_seconds: 2.0,
            max_batch_messages: 10,
            default_session_ttl_seconds: 3600,
            close_after_reply: false,
            owner_message_behavior: "takeover".into(),
            turn_based_replies: true,
            last_activity: None,
        }
    }

    /// Можно ли работать в этом чате: чёрный список, затем белый (если задан).
    pub fn chat_allowed(&self, chat_id: i64) -> Result<(), &'static str> {
        if parse_ids(&self.blocked_chats).contains(&chat_id) {
            return Err("Chat is blocked by secretary profile");
        }
        let allowed = parse_ids(&self.allowed_chats);
        if !allowed.is_empty() && !allowed.contains(&chat_id) {
            return Err("Chat is not in secretary allowed_chats");
        }
        Ok(())
    }
}

/// `"1, 2;3\n4"` → {1, 2, 3, 4}; мусор пропускается.
pub fn parse_ids(raw: &str) -> HashSet<i64> {
    raw.split([',', ';', '\n'])
        .filter_map(|x| x.trim().parse().ok())
        .collect()
}

fn b(r: &Row<'_>, name: &str, default: bool) -> rusqlite::Result<bool> {
    Ok(r.get::<_, Option<i64>>(name)?.map_or(default, |v| v != 0))
}

fn profile_row(r: &Row<'_>) -> rusqlite::Result<Profile> {
    let d = Profile::new(r.get("owner_telegram_id")?);
    Ok(Profile {
        business_connection_id: text_col(r, "business_connection_id")?.filter(|s| !s.is_empty()),
        owner_display_name: text_col(r, "owner_display_name")?,
        enabled: b(r, "enabled", false)?,
        response_mode: text_col(r, "response_mode")?.unwrap_or(d.response_mode),
        system_prompt: text_col(r, "system_prompt")?.unwrap_or_default(),
        save_history: b(r, "save_history", true)?,
        ignore_bot_messages: b(r, "ignore_bot_messages", true)?,
        media_stt_enabled: b(r, "media_stt_enabled", false)?,
        media_images_enabled: b(r, "media_images_enabled", false)?,
        allowed_chats: text_col(r, "allowed_chats")?.unwrap_or_default(),
        blocked_chats: text_col(r, "blocked_chats")?.unwrap_or_default(),
        default_delay_seconds: r
            .get::<_, Option<f64>>("default_delay_seconds")?
            .unwrap_or(2.0),
        burst_window_seconds: r
            .get::<_, Option<f64>>("burst_window_seconds")?
            .unwrap_or(2.0),
        max_batch_messages: r.get::<_, Option<i64>>("max_batch_messages")?.unwrap_or(10),
        default_session_ttl_seconds: r
            .get::<_, Option<i64>>("default_session_ttl_seconds")?
            .unwrap_or(3600),
        close_after_reply: b(r, "close_after_reply", false)?,
        owner_message_behavior: text_col(r, "owner_message_behavior")?
            .unwrap_or(d.owner_message_behavior),
        turn_based_replies: b(r, "turn_based_replies", true)?,
        last_activity: text_col(r, "last_activity")?,
        ..d
    })
}

pub fn profiles(c: &Connection) -> rusqlite::Result<Vec<Profile>> {
    let mut stmt = c.prepare("SELECT * FROM secretary_profiles ORDER BY owner_telegram_id")?;
    stmt.query_map([], profile_row)?.collect()
}

pub fn profile(c: &Connection, owner: i64) -> rusqlite::Result<Option<Profile>> {
    c.query_row(
        "SELECT * FROM secretary_profiles WHERE owner_telegram_id = ?1",
        [owner],
        profile_row,
    )
    .optional()
}

pub fn profile_by_connection(
    c: &Connection,
    connection_id: &str,
) -> rusqlite::Result<Option<Profile>> {
    c.query_row(
        "SELECT * FROM secretary_profiles WHERE business_connection_id = ?1",
        [connection_id],
        profile_row,
    )
    .optional()
}

pub fn save_profile(c: &Connection, p: &Profile) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO secretary_profiles (owner_telegram_id, business_connection_id, owner_display_name, enabled, response_mode,
            system_prompt, save_history, ignore_bot_messages, media_stt_enabled, media_images_enabled, allowed_chats, blocked_chats,
            default_delay_seconds, burst_window_seconds, max_batch_messages, default_session_ttl_seconds, close_after_reply,
            owner_message_behavior, turn_based_replies, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, CURRENT_TIMESTAMP)
         ON CONFLICT(owner_telegram_id) DO UPDATE SET business_connection_id = excluded.business_connection_id,
            owner_display_name = excluded.owner_display_name, enabled = excluded.enabled, response_mode = excluded.response_mode,
            system_prompt = excluded.system_prompt, save_history = excluded.save_history, ignore_bot_messages = excluded.ignore_bot_messages,
            media_stt_enabled = excluded.media_stt_enabled, media_images_enabled = excluded.media_images_enabled,
            allowed_chats = excluded.allowed_chats, blocked_chats = excluded.blocked_chats,
            default_delay_seconds = excluded.default_delay_seconds, burst_window_seconds = excluded.burst_window_seconds,
            max_batch_messages = excluded.max_batch_messages, default_session_ttl_seconds = excluded.default_session_ttl_seconds,
            close_after_reply = excluded.close_after_reply, owner_message_behavior = excluded.owner_message_behavior,
            turn_based_replies = excluded.turn_based_replies, updated_at = CURRENT_TIMESTAMP",
        params![
            p.owner_telegram_id,
            p.business_connection_id,
            p.owner_display_name,
            p.enabled,
            p.response_mode,
            p.system_prompt,
            p.save_history,
            p.ignore_bot_messages,
            p.media_stt_enabled,
            p.media_images_enabled,
            p.allowed_chats,
            p.blocked_chats,
            p.default_delay_seconds,
            p.burst_window_seconds,
            p.max_batch_messages,
            p.default_session_ttl_seconds,
            p.close_after_reply,
            p.owner_message_behavior,
            p.turn_based_replies
        ],
    )?;
    Ok(())
}

pub fn touch_profile(c: &Connection, owner: i64) -> rusqlite::Result<()> {
    c.execute("UPDATE secretary_profiles SET last_activity = CURRENT_TIMESTAMP WHERE owner_telegram_id = ?1", [owner])?;
    Ok(())
}

pub fn delete_profile(c: &Connection, owner: i64) -> rusqlite::Result<usize> {
    c.execute(
        "DELETE FROM secretary_profiles WHERE owner_telegram_id = ?1",
        [owner],
    )
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PromptVersion {
    pub id: i64,
    pub text: String,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PromptTemplate {
    pub id: i64,
    pub name: String,
    pub text: String,
}

pub fn prompt_history(c: &Connection, owner: i64) -> rusqlite::Result<Vec<PromptVersion>> {
    c.prepare("SELECT id, text, created_at FROM secretary_prompt_history WHERE owner_telegram_id = ?1 ORDER BY id DESC LIMIT 15")?
        .query_map([owner], |r| Ok(PromptVersion { id: r.get(0)?, text: r.get(1)?, updated_at: r.get(2)? }))?
        .collect()
}

/// Записывает прошлый промпт в той же транзакции, что и профиль.
/// Вызывающий код передаёт транзакцию, открытую до чтения профиля.
pub fn save_profile_with_prompt_history(
    tx: &rusqlite::Transaction<'_>,
    p: &Profile,
) -> rusqlite::Result<()> {
    let owner = p.owner_telegram_id;
    if let Some(old) = profile(tx, owner)?
        && old.system_prompt != p.system_prompt
        && !old.system_prompt.trim().is_empty()
    {
        tx.execute(
            "INSERT INTO secretary_prompt_history (owner_telegram_id, text) VALUES (?1, ?2)",
            params![owner, old.system_prompt],
        )?;
        tx.execute(
            "DELETE FROM secretary_prompt_history WHERE owner_telegram_id = ?1 AND id NOT IN (
                SELECT id FROM secretary_prompt_history WHERE owner_telegram_id = ?1 ORDER BY id DESC LIMIT 15)",
            [owner],
        )?;
    }
    save_profile(tx, p)
}

pub fn prompt_templates(c: &Connection, owner: i64) -> rusqlite::Result<Vec<PromptTemplate>> {
    c.prepare("SELECT id, name, text FROM secretary_prompt_templates WHERE owner_telegram_id = ?1 ORDER BY name COLLATE NOCASE, id")?
        .query_map([owner], |r| Ok(PromptTemplate { id: r.get(0)?, name: r.get(1)?, text: r.get(2)? }))?
        .collect()
}

pub fn save_prompt_template(
    c: &Connection,
    owner: i64,
    name: &str,
    text: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO secretary_prompt_templates (owner_telegram_id, name, text) VALUES (?1, ?2, ?3)
         ON CONFLICT(owner_telegram_id, name) DO UPDATE SET text = excluded.text, updated_at = CURRENT_TIMESTAMP",
        params![owner, name, text],
    )?;
    Ok(())
}

pub fn delete_prompt_template(c: &Connection, owner: i64, id: i64) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM secretary_prompt_templates WHERE owner_telegram_id = ?1 AND id = ?2",
        params![owner, id],
    )?;
    Ok(())
}

// ── подключения Business ────────────────────────────────────────────────

pub fn upsert_connection(
    c: &Connection,
    id: &str,
    owner: i64,
    user_chat_id: Option<i64>,
    enabled: bool,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO secretary_business_connections (business_connection_id, owner_telegram_id, user_chat_id, is_enabled, updated_at)
         VALUES (?1, ?2, ?3, ?4, CURRENT_TIMESTAMP)
         ON CONFLICT(business_connection_id) DO UPDATE SET owner_telegram_id = excluded.owner_telegram_id,
            user_chat_id = excluded.user_chat_id, is_enabled = excluded.is_enabled, updated_at = CURRENT_TIMESTAMP",
        params![id, owner, user_chat_id, enabled],
    )?;
    Ok(())
}

pub fn connection_owner(c: &Connection, id: &str) -> rusqlite::Result<Option<i64>> {
    c.query_row("SELECT owner_telegram_id FROM secretary_business_connections WHERE business_connection_id = ?1", [id], |r| r.get(0))
        .optional()
}

// ── настройки чата поверх профиля ───────────────────────────────────────

/// Действующие настройки для конкретного чата (настройки чата перекрывают профиль).
#[derive(Debug, Clone, PartialEq)]
pub struct ChatRuntime {
    pub mode: Mode,
    pub system_prompt: String,
    pub save_history: bool,
    pub delay_seconds: f64,
    pub burst_window_seconds: f64,
    pub max_batch_messages: usize,
    /// 0 — бессрочная сессия.
    pub session_ttl_seconds: i64,
    pub close_after_reply: bool,
    pub owner_behavior: OwnerBehavior,
    pub turn_based_replies: bool,
    pub allowed_mcp: Vec<String>,
    pub media_stt_enabled: bool,
    pub media_images_enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChatOverride {
    pub response_mode: Option<String>,
    pub system_prompt: Option<String>,
    pub history_enabled: Option<bool>,
    pub delay_seconds: Option<f64>,
    pub burst_window_seconds: Option<f64>,
    pub max_batch_messages: Option<i64>,
    pub session_ttl_seconds: Option<i64>,
    pub close_after_reply: Option<bool>,
    pub owner_message_behavior: Option<String>,
    pub turn_based_replies: Option<bool>,
    pub allowed_mcp: Option<String>,
    pub media_stt_enabled: Option<bool>,
    pub media_images_enabled: Option<bool>,
}

pub fn chat_override(
    c: &Connection,
    owner: i64,
    chat: i64,
) -> rusqlite::Result<Option<ChatOverride>> {
    c.query_row(
        "SELECT response_mode, system_prompt, history_enabled, delay_seconds, burst_window_seconds,
            max_batch_messages, session_ttl_seconds, close_after_reply, owner_message_behavior,
            turn_based_replies, allowed_mcp, media_stt_enabled, media_images_enabled
         FROM secretary_chat_settings WHERE owner_telegram_id = ?1 AND chat_id = ?2",
        params![owner, chat],
        |r| {
            Ok(ChatOverride {
                response_mode: r.get(0)?,
                system_prompt: r.get(1)?,
                history_enabled: r.get(2)?,
                delay_seconds: r.get(3)?,
                burst_window_seconds: r.get(4)?,
                max_batch_messages: r.get(5)?,
                session_ttl_seconds: r.get(6)?,
                close_after_reply: r.get(7)?,
                owner_message_behavior: r.get(8)?,
                turn_based_replies: r.get(9)?,
                allowed_mcp: r.get(10)?,
                media_stt_enabled: r.get(11)?,
                media_images_enabled: r.get(12)?,
            })
        },
    )
    .optional()
}

pub fn save_chat_override(
    c: &Connection,
    owner: i64,
    chat: i64,
    o: &ChatOverride,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO secretary_chat_settings (
            owner_telegram_id, chat_id, response_mode, system_prompt, history_enabled, delay_seconds,
            burst_window_seconds, max_batch_messages, session_ttl_seconds, close_after_reply,
            owner_message_behavior, turn_based_replies, allowed_mcp, media_stt_enabled, media_images_enabled
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (owner_telegram_id, chat_id) DO UPDATE SET
            response_mode = excluded.response_mode, system_prompt = excluded.system_prompt,
            history_enabled = excluded.history_enabled, delay_seconds = excluded.delay_seconds,
            burst_window_seconds = excluded.burst_window_seconds, max_batch_messages = excluded.max_batch_messages,
            session_ttl_seconds = excluded.session_ttl_seconds, close_after_reply = excluded.close_after_reply,
            owner_message_behavior = excluded.owner_message_behavior, turn_based_replies = excluded.turn_based_replies,
            allowed_mcp = excluded.allowed_mcp, media_stt_enabled = excluded.media_stt_enabled,
            media_images_enabled = excluded.media_images_enabled, updated_at = CURRENT_TIMESTAMP",
        params![owner, chat, o.response_mode, o.system_prompt, o.history_enabled, o.delay_seconds,
            o.burst_window_seconds, o.max_batch_messages, o.session_ttl_seconds, o.close_after_reply,
            o.owner_message_behavior, o.turn_based_replies, o.allowed_mcp, o.media_stt_enabled, o.media_images_enabled],
    )?;
    Ok(())
}

pub fn reset_chat_override(c: &Connection, owner: i64, chat: i64) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM secretary_chat_settings WHERE owner_telegram_id = ?1 AND chat_id = ?2",
        params![owner, chat],
    )?;
    Ok(())
}

/// Недавние разговоры и чаты, для которых уже сохранены настройки.
pub fn recent_chats(c: &Connection, owner: i64) -> rusqlite::Result<Vec<i64>> {
    c.prepare(
        "SELECT chat FROM (
             SELECT COALESCE(NULLIF(secretary_source_chat_id, 0), chat_id) AS chat, timestamp AS seen
                 FROM messages WHERE source_mode = 'secretary' AND secretary_owner_telegram_id = ?1
             UNION ALL
             SELECT chat_id, updated_at FROM secretary_chat_settings WHERE owner_telegram_id = ?1
             UNION ALL
             SELECT chat_id, datetime(updated_at, 'unixepoch') FROM secretary_sessions WHERE owner_telegram_id = ?1
         ) WHERE chat IS NOT NULL AND chat <> 0 GROUP BY chat ORDER BY MAX(seen) DESC, chat LIMIT 50",
    )?.query_map([owner], |r| r.get(0))?.collect()
}

pub fn resolve(c: &Connection, p: &Profile, chat_id: i64) -> rusqlite::Result<ChatRuntime> {
    let o = chat_override(c, p.owner_telegram_id, chat_id)?.unwrap_or_default();
    let ttl = o
        .session_ttl_seconds
        .unwrap_or(p.default_session_ttl_seconds);
    let ttl = if ttl < 0 {
        3600
    } else if ttl > 0 && ttl < 60 {
        60
    } else {
        ttl
    };
    Ok(ChatRuntime {
        mode: Mode::parse(
            o.response_mode
                .as_deref()
                .filter(|m| !m.is_empty())
                .unwrap_or(&p.response_mode),
        ),
        system_prompt: o.system_prompt.unwrap_or_else(|| p.system_prompt.clone()),
        save_history: o.history_enabled.unwrap_or(p.save_history),
        delay_seconds: o.delay_seconds.unwrap_or(p.default_delay_seconds).max(0.0),
        burst_window_seconds: o
            .burst_window_seconds
            .unwrap_or(p.burst_window_seconds)
            .max(0.0),
        max_batch_messages: usize::try_from(
            o.max_batch_messages.unwrap_or(p.max_batch_messages).max(1),
        )
        .unwrap_or(1),
        session_ttl_seconds: ttl,
        close_after_reply: o.close_after_reply.unwrap_or(p.close_after_reply),
        owner_behavior: OwnerBehavior::parse(
            o.owner_message_behavior
                .as_deref()
                .filter(|m| !m.is_empty())
                .unwrap_or(&p.owner_message_behavior),
        ),
        turn_based_replies: o.turn_based_replies.unwrap_or(p.turn_based_replies),
        allowed_mcp: o
            .allowed_mcp
            .unwrap_or_default()
            .split([',', ';', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        media_stt_enabled: o.media_stt_enabled.unwrap_or(p.media_stt_enabled),
        media_images_enabled: o.media_images_enabled.unwrap_or(p.media_images_enabled),
    })
}

// ── сессии ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Session {
    pub id: i64,
    pub chat_id: i64,
    pub counterparty_id: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: Option<i64>,
}

fn session_row(r: &Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get("id")?,
        chat_id: r.get("chat_id")?,
        counterparty_id: r.get("counterparty_id")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        expires_at: r.get("expires_at")?,
    })
}

fn expires(ttl: i64, now: i64) -> Option<i64> {
    (ttl > 0).then(|| now + ttl.max(60))
}

pub fn active_session(
    c: &Connection,
    owner: i64,
    chat_id: i64,
) -> rusqlite::Result<Option<Session>> {
    c.query_row(
        "SELECT * FROM secretary_sessions WHERE owner_telegram_id = ?1 AND chat_id = ?2 AND status = 'active'
            AND (expires_at IS NULL OR expires_at > ?3) ORDER BY updated_at DESC LIMIT 1",
        params![owner, chat_id, now()],
        session_row,
    )
    .optional()
}

/// Активные сессии владельца (для меню).
pub fn active_sessions(c: &Connection, owner: i64) -> rusqlite::Result<Vec<Session>> {
    let mut stmt = c.prepare(
        "SELECT * FROM secretary_sessions WHERE owner_telegram_id = ?1 AND status = 'active'
            AND (expires_at IS NULL OR expires_at > ?2) ORDER BY updated_at DESC LIMIT 20",
    )?;
    stmt.query_map(params![owner, now()], session_row)?
        .collect()
}

/// Активная сессия (продлевается) или новая.
pub fn session_for(
    c: &Connection,
    owner: i64,
    chat_id: i64,
    counterparty: Option<i64>,
    ttl: i64,
) -> rusqlite::Result<Session> {
    let t = now();
    if let Some(mut s) = active_session(c, owner, chat_id)? {
        c.execute(
            "UPDATE secretary_sessions SET updated_at = ?1, expires_at = ?2 WHERE id = ?3 AND status = 'active'",
            params![t, expires(ttl, t), s.id],
        )?;
        s.updated_at = t;
        s.expires_at = expires(ttl, t);
        return Ok(s);
    }
    c.execute(
        "INSERT INTO secretary_sessions (owner_telegram_id, chat_id, counterparty_id, status, created_at, updated_at, expires_at)
         VALUES (?1, ?2, ?3, 'active', ?4, ?4, ?5)",
        params![owner, chat_id, counterparty, t, expires(ttl, t)],
    )?;
    Ok(Session {
        id: c.last_insert_rowid(),
        chat_id,
        counterparty_id: counterparty,
        created_at: t,
        updated_at: t,
        expires_at: expires(ttl, t),
    })
}

pub fn close_session(c: &Connection, id: i64, reason: &str) -> rusqlite::Result<bool> {
    let t = now();
    Ok(c.execute(
        "UPDATE secretary_sessions SET status = 'closed', closed_at = ?1, close_reason = ?2, updated_at = ?1 WHERE id = ?3 AND status = 'active'",
        params![t, reason, id],
    )? > 0)
}

// ── события ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct EventRetention {
    pub days: u32,
    pub max_per_owner: u32,
}

pub fn add_event(
    c: &Connection,
    owner: i64,
    status: &str,
    details: &str,
    chat_id: Option<i64>,
    keep: EventRetention,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO secretary_events (owner_telegram_id, chat_id, status, details) VALUES (?1, ?2, ?3, ?4)",
        params![owner, chat_id, status, details.chars().take(1000).collect::<String>()],
    )?;
    // Чистка раз в 50 событий (в 1.0.x — на каждую вставку).
    if c.last_insert_rowid() % 50 == 0 {
        if keep.days > 0 {
            c.execute(
                "DELETE FROM secretary_events WHERE owner_telegram_id = ?1 AND created_at < datetime('now', ?2)",
                params![owner, format!("-{} days", keep.days)],
            )?;
        }
        if keep.max_per_owner > 0 {
            c.execute(
                "DELETE FROM secretary_events WHERE owner_telegram_id = ?1 AND id NOT IN
                    (SELECT id FROM secretary_events WHERE owner_telegram_id = ?1 ORDER BY created_at DESC, id DESC LIMIT ?2)",
                params![owner, keep.max_per_owner],
            )?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Event {
    pub owner: Option<i64>,
    pub chat_id: Option<i64>,
    pub status: String,
    pub details: String,
    pub created_at: Option<String>,
}

pub fn events(c: &Connection, owner: Option<i64>, limit: usize) -> rusqlite::Result<Vec<Event>> {
    let mut stmt = c.prepare(
        "SELECT owner_telegram_id, chat_id, status, details, created_at FROM secretary_events
         WHERE (?1 IS NULL OR owner_telegram_id = ?1) ORDER BY id DESC LIMIT ?2",
    )?;
    stmt.query_map(
        params![owner, i64::try_from(limit).unwrap_or(i64::MAX)],
        |r| {
            Ok(Event {
                owner: r.get(0)?,
                chat_id: r.get(1)?,
                status: text_col(r, "status")?.unwrap_or_default(),
                details: text_col(r, "details")?.unwrap_or_default(),
                created_at: text_col(r, "created_at")?,
            })
        },
    )?
    .collect()
}

// ── черновики на подтверждение ──────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Pending {
    pub id: i64,
    pub owner: i64,
    pub business_connection_id: String,
    pub chat_id: i64,
    pub session_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
    pub text: String,
    pub status: String,
}

/// Новый черновик ответа.
#[derive(Debug, Clone)]
pub struct NewPending<'a> {
    pub owner: i64,
    pub business_connection_id: &'a str,
    pub chat_id: i64,
    pub session_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
    pub text: &'a str,
    /// `pending` (ждёт владельца) или `draft`.
    pub status: &'a str,
}

pub fn add_pending(c: &Connection, p: &NewPending<'_>) -> rusqlite::Result<i64> {
    c.execute(
        "INSERT INTO secretary_pending_responses (owner_telegram_id, business_connection_id, chat_id, session_id,
            reply_to_message_id, response_text, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![p.owner, p.business_connection_id, p.chat_id, p.session_id, p.reply_to_message_id, p.text, p.status],
    )?;
    Ok(c.last_insert_rowid())
}

pub fn pending(c: &Connection, id: i64) -> rusqlite::Result<Option<Pending>> {
    c.query_row(
        "SELECT id, owner_telegram_id, business_connection_id, chat_id, session_id, reply_to_message_id, response_text, status
         FROM secretary_pending_responses WHERE id = ?1",
        [id],
        |r| {
            Ok(Pending {
                id: r.get(0)?,
                owner: r.get(1)?,
                business_connection_id: r.get(2)?,
                chat_id: r.get(3)?,
                session_id: r.get(4)?,
                reply_to_message_id: r.get(5)?,
                text: r.get(6)?,
                status: text_col(r, "status")?.unwrap_or_default(),
            })
        },
    )
    .optional()
}

/// Черновики владельца, ждущие решения (новые первыми).
pub fn pending_list(c: &Connection, owner: i64, limit: usize) -> rusqlite::Result<Vec<Pending>> {
    let mut stmt = c.prepare(
        "SELECT id, owner_telegram_id, business_connection_id, chat_id, session_id, reply_to_message_id, response_text, status
         FROM secretary_pending_responses WHERE owner_telegram_id = ?1 AND status = 'pending' ORDER BY id DESC LIMIT ?2",
    )?;
    stmt.query_map(
        params![owner, i64::try_from(limit).unwrap_or(i64::MAX)],
        |r| {
            Ok(Pending {
                id: r.get(0)?,
                owner: r.get(1)?,
                business_connection_id: r.get(2)?,
                chat_id: r.get(3)?,
                session_id: r.get(4)?,
                reply_to_message_id: r.get(5)?,
                text: r.get(6)?,
                status: text_col(r, "status")?.unwrap_or_default(),
            })
        },
    )?
    .collect()
}

/// Сменить статус, только если он сейчас `expected` (атомарно: двойное нажатие не отправит дважды).
pub fn transition_pending(
    c: &Connection,
    id: i64,
    expected: &str,
    status: &str,
) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE secretary_pending_responses SET status = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2 AND status = ?3",
        params![status, id, expected],
    )? > 0)
}

// ── замки от двойного автоответа ────────────────────────────────────────

pub fn claim_lock(
    c: &Connection,
    owner: i64,
    chat_id: i64,
    message_id: i64,
) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "INSERT OR IGNORE INTO secretary_response_locks (owner_telegram_id, chat_id, reply_to_message_id, status) VALUES (?1, ?2, ?3, 'claimed')",
        params![owner, chat_id, message_id],
    )? > 0)
}

pub fn finish_lock(
    c: &Connection,
    owner: i64,
    chat_id: i64,
    message_id: i64,
    sent: bool,
) -> rusqlite::Result<()> {
    if sent {
        c.execute(
            "UPDATE secretary_response_locks SET status = 'sent', updated_at = CURRENT_TIMESTAMP
             WHERE owner_telegram_id = ?1 AND chat_id = ?2 AND reply_to_message_id = ?3",
            params![owner, chat_id, message_id],
        )?;
    } else {
        // Не доставили — снимаем замок, чтобы можно было повторить.
        c.execute(
            "DELETE FROM secretary_response_locks WHERE owner_telegram_id = ?1 AND chat_id = ?2 AND reply_to_message_id = ?3 AND status = 'claimed'",
            params![owner, chat_id, message_id],
        )?;
    }
    Ok(())
}

/// Уже есть ответ секретаря на это сообщение (защита от дубля после перезапуска).
pub fn has_reply(
    c: &Connection,
    owner: i64,
    chat_id: i64,
    message_id: i64,
) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT 1 FROM messages WHERE source_mode = 'secretary' AND role = 'assistant' AND secretary_owner_telegram_id = ?1
            AND secretary_source_chat_id = ?2 AND reply_to_message_id = ?3 AND COALESCE(is_deleted, 0) = 0 LIMIT 1",
        params![owner, chat_id, message_id],
        |_| Ok(()),
    )
    .optional()
    .map(|x| x.is_some())
}

/// Забыть контекст секретаря (весь или одного чата). Возвращает число строк.
pub fn delete_context(c: &Connection, owner: i64, chat_id: Option<i64>) -> rusqlite::Result<usize> {
    c.execute(
        "DELETE FROM messages WHERE source_mode = 'secretary' AND secretary_owner_telegram_id = ?1
            AND (?2 IS NULL OR secretary_source_chat_id = ?2 OR chat_id = ?2)",
        params![owner, chat_id],
    )
}

pub fn context_count(c: &Connection, owner: i64, chat_id: i64) -> rusqlite::Result<i64> {
    c.query_row(
        "SELECT COUNT(*) FROM messages WHERE source_mode = 'secretary' AND secretary_owner_telegram_id = ?1
            AND (secretary_source_chat_id = ?2 OR chat_id = ?2)",
        params![owner, chat_id],
        |r| r.get(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_db;

    const KEEP: EventRetention = EventRetention {
        days: 90,
        max_per_owner: 2000,
    };

    #[test]
    fn profile_roundtrip_and_chat_rules() {
        let c = test_db();
        assert!(profile(&c, 7).unwrap().is_none());
        let mut p = Profile::new(7);
        p.enabled = true;
        p.business_connection_id = Some("bc1".into());
        p.blocked_chats = "5; 6".into();
        save_profile(&c, &p).unwrap();
        let got = profile_by_connection(&c, "bc1").unwrap().unwrap();
        assert_eq!(
            got,
            Profile {
                last_activity: None,
                ..p.clone()
            }
        );
        assert!(got.chat_allowed(5).is_err());
        assert!(got.chat_allowed(9).is_ok());
        p.allowed_chats = "1,2".into();
        assert!(p.chat_allowed(9).is_err());
        assert_eq!(profiles(&c).unwrap().len(), 1);
        upsert_connection(&c, "bc2", 7, Some(7), true).unwrap();
        assert_eq!(connection_owner(&c, "bc2").unwrap(), Some(7));
    }

    #[test]
    fn chat_overrides_profile() {
        let c = test_db();
        let mut p = Profile::new(7);
        p.response_mode = "auto".into();
        p.default_session_ttl_seconds = 10;
        save_profile(&c, &p).unwrap();
        let r = resolve(&c, &p, 100).unwrap();
        assert_eq!(
            (r.mode, r.session_ttl_seconds, r.owner_behavior),
            (Mode::Auto, 60, OwnerBehavior::Takeover)
        );
        c.execute(
            "INSERT INTO secretary_chat_settings (owner_telegram_id, chat_id, response_mode, history_enabled, allowed_mcp, session_ttl_seconds)
             VALUES (7, 100, 'confirm', 0, 'web, calc', 0)",
            [],
        )
        .unwrap();
        let r = resolve(&c, &p, 100).unwrap();
        assert_eq!(
            (r.mode, r.save_history, r.session_ttl_seconds),
            (Mode::Confirm, false, 0)
        );
        assert_eq!(r.allowed_mcp, ["web", "calc"]);
        let mut overrides = chat_override(&c, 7, 100).unwrap().unwrap();
        overrides.media_stt_enabled = Some(true);
        overrides.delay_seconds = Some(0.5);
        save_chat_override(&c, 7, 100, &overrides).unwrap();
        assert_eq!(chat_override(&c, 7, 100).unwrap(), Some(overrides));
        let r = resolve(&c, &p, 100).unwrap();
        assert!(r.media_stt_enabled);
        assert_eq!(r.delay_seconds, 0.5);
        assert_eq!(recent_chats(&c, 7).unwrap(), [100]);
        reset_chat_override(&c, 7, 100).unwrap();
        assert_eq!(resolve(&c, &p, 100).unwrap().mode, Mode::Auto);
    }

    #[test]
    fn secretary_prompt_history_and_templates_use_existing_tables() {
        let mut c = test_db();
        let mut profile = Profile::new(7);
        profile.system_prompt = "Предыдущая версия".into();
        save_profile(&c, &profile).unwrap();
        profile.system_prompt = "Текущая версия".into();
        let tx = c.transaction().unwrap();
        save_profile_with_prompt_history(&tx, &profile).unwrap();
        tx.commit().unwrap();
        assert_eq!(prompt_history(&c, 7).unwrap()[0].text, "Предыдущая версия");
        assert_eq!(prompt_history(&c, 8).unwrap().len(), 0);
        save_prompt_template(&c, 7, "Первый", "Старый").unwrap();
        save_prompt_template(&c, 7, "Первый", "Новый").unwrap();
        let templates = prompt_templates(&c, 7).unwrap();
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].text, "Новый");
        delete_prompt_template(&c, 8, templates[0].id).unwrap();
        assert_eq!(prompt_templates(&c, 7).unwrap().len(), 1);
        delete_prompt_template(&c, 7, templates[0].id).unwrap();
        assert!(prompt_templates(&c, 7).unwrap().is_empty());
    }

    #[test]
    fn sessions_pending_locks_events() {
        let c = test_db();
        let s1 = session_for(&c, 7, 100, Some(5), 3600).unwrap();
        let s2 = session_for(&c, 7, 100, Some(5), 0).unwrap();
        assert_eq!(s1.id, s2.id);
        assert_eq!(s2.expires_at, None, "ttl 0 — бессрочно");
        assert!(close_session(&c, s1.id, "takeover").unwrap());
        assert!(active_session(&c, 7, 100).unwrap().is_none());
        assert_ne!(session_for(&c, 7, 100, None, 60).unwrap().id, s1.id);

        let id = add_pending(
            &c,
            &NewPending {
                owner: 7,
                business_connection_id: "bc",
                chat_id: 100,
                session_id: None,
                reply_to_message_id: Some(42),
                text: "Ответ",
                status: "pending",
            },
        )
        .unwrap();
        assert!(transition_pending(&c, id, "pending", "sending").unwrap());
        assert!(
            !transition_pending(&c, id, "pending", "sending").unwrap(),
            "второе нажатие не проходит"
        );
        assert_eq!(pending(&c, id).unwrap().unwrap().status, "sending");

        assert!(claim_lock(&c, 7, 100, 42).unwrap());
        assert!(!claim_lock(&c, 7, 100, 42).unwrap());
        finish_lock(&c, 7, 100, 42, false).unwrap();
        assert!(
            claim_lock(&c, 7, 100, 42).unwrap(),
            "после неудачи можно снова"
        );

        add_event(&c, 7, "received", "x", Some(100), KEEP).unwrap();
        assert_eq!(events(&c, Some(7), 10).unwrap()[0].status, "received");
        assert!(events(&c, Some(8), 10).unwrap().is_empty());
        assert_eq!(parse_ids("1, x;3\n"), HashSet::from([1, 3]));
    }
}
