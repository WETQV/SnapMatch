//! Раздел «Чаты»: люди и группы, переписка, приоритет, блокировка, очистка, правила групп.

use rusqlite::Connection;
use serde::Serialize;
use snapmatch_core::store::messages::{self as msgs, HistoryFilter};
use snapmatch_core::store::users;
use tauri::State;

use super::{App, Bot, edit_settings, lock, read_settings};

/// Выполнить работу с базой: через соединение работающего бота или своё.
pub(crate) async fn with_db<R: Send + 'static>(
    app: &App,
    f: impl FnOnce(&mut Connection) -> rusqlite::Result<R> + Send + 'static,
) -> Result<R, String> {
    let rt = match &*lock(app) {
        Bot::Running(rt) => Some(std::sync::Arc::clone(rt)),
        _ => None,
    };
    if let Some(rt) = rt {
        return rt.db.run(f).await.map_err(|e| e.to_string());
    }
    let s = read_settings(&app.dir).ok_or("Настройки не прочитаны.")?;
    let path = app.dir.resolve_relative(&s.database_path);
    tauri::async_runtime::spawn_blocking(move || {
        let (mut c, _) = snapmatch_core::db::open(&path).map_err(|e| e.to_string())?;
        f(&mut c).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn remove_images(app: &App, images: Vec<String>) {
    for rel in images {
        let path = app.dir.resolve_relative(&rel);
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %e, "не удалось удалить картинку");
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Person {
    telegram_id: i64,
    name: String,
    username: Option<String>,
    priority: i64,
    is_banned: bool,
    is_admin: bool,
    last_activity: Option<String>,
    messages: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Group {
    chat_id: i64,
    title: String,
    supergroup: bool,
    is_banned: bool,
    last_activity: Option<String>,
    messages: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupRules {
    respond_only_on_mention: bool,
    reject_empty_mentions: bool,
    group_parallel_mode: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatsView {
    people: Vec<Person>,
    groups: Vec<Group>,
    rules: GroupRules,
}

#[tauri::command]
pub async fn chats(app: State<'_, App>) -> Result<ChatsView, String> {
    let s = read_settings(&app.dir).unwrap_or_default();
    let admins = s.admin_telegram_ids.clone();
    let (people, groups) = with_db(&app, move |c| {
        let mut people = Vec::new();
        for u in users::list(c, users::Sort::Activity, "")? {
            let (messages, _) = users::message_stats(c, u.id)?;
            people.push(Person {
                telegram_id: u.telegram_id,
                name: u.display_name(),
                username: u.username.clone().filter(|x| !x.is_empty()),
                priority: u.priority,
                is_banned: u.is_banned,
                is_admin: admins.contains(&u.telegram_id) || u.priority >= 100,
                last_activity: u.last_activity.clone(),
                messages,
            });
        }
        let groups = msgs::groups(c, 500)?
            .into_iter()
            .map(|g| Group {
                chat_id: g.chat_id,
                title: g
                    .chat_title
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| format!("Группа {}", g.chat_id)),
                supergroup: g.chat_type == "supergroup",
                is_banned: g.is_banned,
                last_activity: g.last_activity.clone(),
                messages: g.messages_count,
            })
            .collect();
        Ok((people, groups))
    })
    .await?;
    let rules = GroupRules {
        respond_only_on_mention: s.respond_only_on_mention,
        reject_empty_mentions: s.reject_empty_mentions,
        group_parallel_mode: s.group_parallel_mode,
    };
    Ok(ChatsView {
        people,
        groups,
        rules,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    id: i64,
    /// `user` или `assistant`.
    role: String,
    author: Option<String>,
    content: String,
    content_type: Option<String>,
    is_summary: bool,
    secretary: bool,
    at: Option<String>,
}

/// Переписка чата: последние 200 сообщений, старые первыми.
#[tauri::command]
pub async fn chat_messages(app: State<'_, App>, chat_id: i64) -> Result<Vec<ChatMessage>, String> {
    with_db(&app, move |c| {
        let rows = msgs::active(
            c,
            &HistoryFilter {
                chat_id: Some(chat_id),
                ..Default::default()
            },
            200,
        )?;
        Ok(rows
            .into_iter()
            .map(|m| ChatMessage {
                id: m.id,
                role: m.role,
                author: m.author_full_name.or(m.author_username),
                content: m.content,
                content_type: m.content_type,
                is_summary: m.is_summary,
                secretary: m.source_mode.as_deref() == Some("secretary"),
                at: m.timestamp,
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn set_priority(
    app: State<'_, App>,
    telegram_id: i64,
    priority: i64,
) -> Result<(), String> {
    // 100 и выше делает человека админом: так назначать нельзя, только явно в «Настройки → Бот».
    if !(0..=99).contains(&priority) {
        return Err("Приоритет от 0 до 99. Администраторов назначают в «Настройки → Бот».".into());
    }
    with_db(&app, move |c| {
        let u =
            users::by_telegram_id(c, telegram_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        users::set_priority(c, u.id, priority).map(|_| ())
    })
    .await
}

#[tauri::command]
pub async fn set_user_banned(
    app: State<'_, App>,
    telegram_id: i64,
    banned: bool,
) -> Result<(), String> {
    let s = read_settings(&app.dir).unwrap_or_default();
    if banned && s.admin_telegram_ids.contains(&telegram_id) {
        return Err(
            "Администратора заблокировать нельзя. Сначала убери его из администраторов.".into(),
        );
    }
    with_db(&app, move |c| {
        let u =
            users::by_telegram_id(c, telegram_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        users::set_banned(c, u.id, banned).map(|_| ())
    })
    .await?;
    tracing::info!(
        user = telegram_id,
        banned,
        "блокировка пользователя из окна"
    );
    Ok(())
}

#[tauri::command]
pub async fn set_group_banned(
    app: State<'_, App>,
    chat_id: i64,
    banned: bool,
) -> Result<(), String> {
    with_db(&app, move |c| {
        msgs::set_group_banned(c, chat_id, banned).map(|_| ())
    })
    .await?;
    tracing::info!(group = chat_id, banned, "блокировка группы из окна");
    Ok(())
}

/// Очистка: `person` — переписка человека с ботом в личке, `conversation` — в группе
/// только обращения к боту и его ответы, `wipe` — вся история чата.
#[tauri::command]
pub async fn clear_chat(app: State<'_, App>, chat_id: i64, mode: String) -> Result<usize, String> {
    let (deleted, images) = with_db(&app, move |c| match mode.as_str() {
        "person" => {
            let u = users::by_telegram_id(c, chat_id)?;
            match u {
                Some(u) => msgs::delete_chat_user(c, chat_id, u.id),
                None => Ok((0, Vec::new())),
            }
        }
        "conversation" => msgs::delete_group_conversation(c, chat_id),
        _ => msgs::delete_chat(c, chat_id),
    })
    .await?;
    remove_images(&app, images);
    tracing::info!(chat = chat_id, deleted, "история чата очищена из окна");
    Ok(deleted)
}

#[tauri::command]
pub fn set_group_rule(app: State<'_, App>, key: String, value: bool) -> Result<(), String> {
    if !matches!(
        key.as_str(),
        "respond_only_on_mention" | "reject_empty_mentions" | "group_parallel_mode"
    ) {
        return Err(format!("Неизвестное правило «{key}»."));
    }
    edit_settings(&app, |s| match key.as_str() {
        "respond_only_on_mention" => s.respond_only_on_mention = value,
        "reject_empty_mentions" => s.reject_empty_mentions = value,
        "group_parallel_mode" => s.group_parallel_mode = value,
        _ => {}
    })
}
