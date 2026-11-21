//! Группы «Настроек»: Доступ, Сообщения, Меню в Telegram, Данные. Одна команда чтения
//! и одна записи по строгому списку ключей.

use serde::Serialize;
use serde_json::Value;
use snapmatch_core::settings::{AccessMode, Settings};
use tauri::State;

use super::{App, edit_settings, read_settings};

#[derive(Debug, Clone, Serialize)]
pub struct Access {
    accept_bot_messages: bool,
    /// `all` / `off` / `allowlist` / `denylist`
    mode: AccessMode,
    allow_bot_ids: Vec<i64>,
    deny_bot_ids: Vec<i64>,
    apply_in_private: bool,
    apply_in_groups: bool,
    apply_in_secretary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Messages {
    format_markdown: bool,
    format_html: bool,
    stream_mode: bool,
    chat_system_notifications: bool,
    rich_enabled: bool,
    rich_fallback: bool,
    history_summary_enabled: bool,
    max_summaries_in_prompt: u32,
    documents_enabled: bool,
    documents_max_kb: u32,
    documents_max_chars: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Menu {
    enabled: bool,
    allow_group_menu: bool,
    colored_buttons_enabled: bool,
    delete_menu_after_seconds: u32,
    require_confirm: bool,
    custom_emoji: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Data {
    data_dir: String,
    database: String,
    version: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppSettings {
    access: Access,
    messages: Messages,
    menu: Menu,
    data: Data,
}

fn view(app: &App) -> AppSettings {
    let s = read_settings(&app.dir).unwrap_or_default();
    let p = &s.bot_access_policy;
    AppSettings {
        access: Access {
            accept_bot_messages: s.accept_bot_messages,
            mode: p.mode,
            allow_bot_ids: p.allow_bot_ids.clone(),
            deny_bot_ids: p.deny_bot_ids.clone(),
            apply_in_private: p.apply_in_private,
            apply_in_groups: p.apply_in_groups,
            apply_in_secretary: p.apply_in_secretary,
        },
        messages: Messages {
            format_markdown: s.format_markdown,
            format_html: s.format_html,
            stream_mode: s.stream_mode,
            chat_system_notifications: s.chat_system_notifications,
            rich_enabled: s.rich_messages.enabled,
            rich_fallback: s.rich_messages.fallback_to_legacy,
            history_summary_enabled: s.history_summary_enabled,
            max_summaries_in_prompt: s.max_summaries_in_prompt,
            documents_enabled: s.documents.enabled,
            documents_max_kb: s.documents.max_file_kb,
            documents_max_chars: s.documents.max_chars,
        },
        menu: Menu {
            enabled: s.telegram_menu.enabled,
            allow_group_menu: s.telegram_menu.allow_group_menu,
            colored_buttons_enabled: s.telegram_menu.colored_buttons_enabled,
            delete_menu_after_seconds: s.telegram_menu.delete_menu_after_seconds,
            require_confirm: s.telegram_menu.require_confirm_for_dangerous_actions,
            custom_emoji: s.telegram_menu.custom_emoji_ids.len(),
        },
        data: Data {
            data_dir: app.dir.root().display().to_string(),
            database: app
                .dir
                .resolve_relative(&s.database_path)
                .display()
                .to_string(),
            version: snapmatch_core::APP_VERSION,
        },
    }
}

#[tauri::command]
pub fn app_settings(app: State<'_, App>) -> AppSettings {
    view(&app)
}

fn as_bool(v: &Value) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| "Ожидалось да/нет.".into())
}

fn as_u32(v: &Value, min: u32, max: u32) -> Result<u32, String> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("Нужно целое число от {min} до {max}."))
}

fn as_ids(v: &Value) -> Result<Vec<i64>, String> {
    let list = v.as_array().ok_or("Ожидался список ID.")?;
    let mut out = Vec::new();
    for x in list {
        let id = x
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or("ID — положительные числа.")?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// Изменение одной настройки по ключу из списка ниже; неизвестный ключ — ошибка.
#[tauri::command]
pub fn set_setting(app: State<'_, App>, key: String, value: Value) -> Result<AppSettings, String> {
    type Apply = Box<dyn FnOnce(&mut Settings)>;
    let apply: Apply = match key.as_str() {
        "accept_bot_messages" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.accept_bot_messages = v)
        }
        "access.mode" => {
            let m: AccessMode = serde_json::from_value(value).map_err(|_| "Неизвестный режим.")?;
            Box::new(move |s| s.bot_access_policy.mode = m)
        }
        "access.allow" => {
            let v = as_ids(&value)?;
            Box::new(move |s| s.bot_access_policy.allow_bot_ids = v)
        }
        "access.deny" => {
            let v = as_ids(&value)?;
            Box::new(move |s| s.bot_access_policy.deny_bot_ids = v)
        }
        "access.private" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.bot_access_policy.apply_in_private = v)
        }
        "access.groups" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.bot_access_policy.apply_in_groups = v)
        }
        "access.secretary" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.bot_access_policy.apply_in_secretary = v)
        }
        "format_markdown" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.format_markdown = v)
        }
        "format_html" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.format_html = v)
        }
        "stream_mode" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.stream_mode = v)
        }
        "chat_system_notifications" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.chat_system_notifications = v)
        }
        "rich.enabled" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.rich_messages.enabled = v)
        }
        "rich.fallback" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.rich_messages.fallback_to_legacy = v)
        }
        "history_summary_enabled" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.history_summary_enabled = v)
        }
        "max_summaries_in_prompt" => {
            let v = as_u32(&value, 1, 20)?;
            Box::new(move |s| s.max_summaries_in_prompt = v)
        }
        "documents.enabled" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.documents.enabled = v)
        }
        "documents.max_kb" => {
            // Telegram отдаёт ботам файлы до 20 МБ.
            let v = as_u32(&value, 16, 20_480)?;
            Box::new(move |s| s.documents.max_file_kb = v)
        }
        "documents.max_chars" => {
            let v = as_u32(&value, 1_000, 500_000)?;
            Box::new(move |s| s.documents.max_chars = v)
        }
        "menu.enabled" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.telegram_menu.enabled = v)
        }
        "menu.groups" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.telegram_menu.allow_group_menu = v)
        }
        "menu.colored" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.telegram_menu.colored_buttons_enabled = v)
        }
        "menu.ttl" => {
            let v = as_u32(&value, 30, 86_400)?;
            Box::new(move |s| s.telegram_menu.delete_menu_after_seconds = v)
        }
        "menu.confirm" => {
            let v = as_bool(&value)?;
            Box::new(move |s| s.telegram_menu.require_confirm_for_dangerous_actions = v)
        }
        "menu.reset_emoji" => Box::new(|s| s.telegram_menu.custom_emoji_ids.clear()),
        _ => return Err(format!("Неизвестная настройка «{key}».")),
    };
    edit_settings(&app, apply)?;
    Ok(view(&app))
}
