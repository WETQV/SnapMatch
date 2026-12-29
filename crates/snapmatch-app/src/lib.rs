//! SnapMatch: окно приложения. Бот запускается и останавливается отсюда; окно получает
//! состояние событием `status` (раз в секунду, пока что-то меняется) и командами.
//!
//! Без заставки: оболочка открывается сразу, данные подгружаются на месте (DESIGN.md).

#[cfg(target_os = "android")]
mod android;
mod chats;
#[cfg(desktop)]
mod desktop;
mod mcp;
mod models;
mod prompt;
mod secretary;
mod settings_ui;
mod statistics;
mod voice;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use snapmatch_bot::runtime::Runtime;
use snapmatch_core::paths::DataDir;
use snapmatch_core::settings::{Settings, SettingsStore};
use snapmatch_core::store::messages::{self as msgs, Exchange};
use tauri::{AppHandle, Emitter as _, Manager as _, State};
use tokio_util::sync::CancellationToken;

/// Состояние бота для окна.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum BotState {
    Stopped,
    Starting,
    Running,
    Stopping,
}

enum Bot {
    Stopped { error: Option<String> },
    Starting(CancellationToken),
    Running(Arc<Runtime>),
    Stopping,
}

struct App {
    dir: DataDir,
    bot: Mutex<Bot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Status {
    state: BotState,
    /// Почему бот не запустился или упал (человеческим языком).
    error: Option<String>,
    uptime_secs: u64,
    requests: u64,
    errors: u64,
    tokens: u64,
    queue_pending: usize,
    queue_running: usize,
    models_active: usize,
    models_total: usize,
    bot_username: Option<String>,
    /// Токен задан: без него запускать нечего.
    token_set: bool,
}

fn lock(app: &App) -> std::sync::MutexGuard<'_, Bot> {
    app.bot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn read_settings(dir: &DataDir) -> Option<Settings> {
    let store = SettingsStore::open_existing(dir.clone()).ok()?;
    store.read().ok().map(|(s, _)| s)
}

fn status_of(app: &App) -> Status {
    let running = match &*lock(app) {
        Bot::Running(rt) => Some(rt.settings()),
        _ => None,
    };
    let settings = running.or_else(|| read_settings(&app.dir).map(Arc::new));
    let models_total = settings.as_ref().map_or(0, |s| s.models.len());
    let models_active_cfg = settings
        .as_ref()
        .map_or(0, |s| s.models.iter().filter(|m| m.active).count());
    let token_set = settings
        .as_ref()
        .is_some_and(|s| !s.telegram_token.is_empty());
    let mut st = Status {
        state: BotState::Stopped,
        error: None,
        uptime_secs: 0,
        requests: 0,
        errors: 0,
        tokens: 0,
        queue_pending: 0,
        queue_running: 0,
        models_active: models_active_cfg,
        models_total,
        bot_username: None,
        token_set,
    };
    match &*lock(app) {
        Bot::Stopped { error } => st.error.clone_from(error),
        Bot::Starting(..) => st.state = BotState::Starting,
        Bot::Stopping => st.state = BotState::Stopping,
        Bot::Running(rt) => {
            use std::sync::atomic::Ordering::Relaxed;
            st.state = BotState::Running;
            st.uptime_secs = rt.started_at.elapsed().as_secs();
            st.requests = rt.stats.requests.load(Relaxed);
            st.errors = rt.stats.errors.load(Relaxed);
            st.tokens = rt.stats.input_tokens.load(Relaxed) + rt.stats.output_tokens.load(Relaxed);
            (st.queue_pending, st.queue_running) = rt.scheduler.counts();
            st.models_active = rt.pool().model_ids().len();
            st.bot_username = Some(rt.identity.username.clone()).filter(|u| !u.is_empty());
        }
    }
    st
}

fn emit_status(handle: &AppHandle) {
    #[cfg(target_os = "android")]
    if !android::window_visible() {
        return;
    }
    let app = handle.state::<App>();
    let _ = handle.emit("status", status_of(&app));
}

/// Ошибка запуска простыми словами (без токена в тексте: его вырезает клиент Telegram).
fn human_error(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    if text.contains("401") || text.contains("Unauthorized") || text.contains("отверг токен")
    {
        "Telegram не принял токен бота. Проверь токен в настройках.".into()
    } else if text.contains("токен") && text.contains("пуст") {
        "Токен бота не задан.".into()
    } else {
        text
    }
}

#[tauri::command]
fn status(app: State<'_, App>) -> Status {
    status_of(&app)
}

#[tauri::command]
fn start_bot(handle: AppHandle, app: State<'_, App>) -> Result<(), String> {
    let cancel = CancellationToken::new();
    {
        let mut bot = lock(&app);
        if !matches!(*bot, Bot::Stopped { .. }) {
            return Ok(());
        }
        *bot = Bot::Starting(cancel.clone());
    }
    emit_status(&handle);
    let dir = app.dir.clone();
    tauri::async_runtime::spawn(async move {
        let startup = handle.clone();
        let finish = handle.clone();
        let work_cancel = cancel.clone();
        // Публикуем результат и освобождаем Android-сервис даже при панике задачи бота.
        #[cfg(target_os = "android")]
        let mut background = android::Background::new(cancel.clone());
        #[cfg(target_os = "android")]
        let foreground = tokio::select! {
            biased;
            () = cancel.cancelled() => Ok(()),
            result = background.start() => result,
        };
        let result = tokio::spawn(async move {
            #[cfg(target_os = "android")]
            foreground?;
            tracing::info!("запуск бота из окна");
            let rt = tokio::select! {
                biased;
                () = work_cancel.cancelled() => return Ok(()),
                result = tokio::time::timeout(Duration::from_secs(25), async move {
                    mcp::release_idle(&startup.state::<mcp::IdleHost>()).await;
                    Runtime::start(dir).await
                }) => result.map_err(|_| anyhow::anyhow!("Запуск занял слишком много времени. Проверь соединение с Telegram и попробуй снова."))??,
            };
            {
                let app = handle.state::<App>();
                let mut bot = lock(&app);
                if matches!(*bot, Bot::Starting(..)) && !work_cancel.is_cancelled() {
                    *bot = Bot::Running(Arc::clone(&rt));
                }
            }
            emit_status(&handle);
            let run = Arc::clone(&rt).run();
            tokio::pin!(run);
            tokio::select! {
                biased;
                () = work_cancel.cancelled() => {
                    *lock(&handle.state::<App>()) = Bot::Stopping;
                    emit_status(&handle);
                    rt.shutdown.cancel();
                    run.await
                }
                result = &mut run => result,
            }
        })
        .await
        .unwrap_or_else(|e| {
            tracing::error!(panic = e.is_panic(), "аварийно завершилась задача бота");
            Err(anyhow::anyhow!("Задача бота завершилась аварийно. Подробности в журнале."))
        });
        let app = finish.state::<App>();
        let error = result.err().map(|e| human_error(&e));
        if let Some(e) = &error {
            tracing::error!(error = %e, "бот остановился с ошибкой");
        }
        #[cfg(target_os = "android")]
        drop(background);
        *lock(&app) = Bot::Stopped { error };
        emit_status(&finish);
    });
    Ok(())
}

#[tauri::command]
fn stop_bot(handle: AppHandle, app: State<'_, App>) {
    let cancel = {
        let mut bot = lock(&app);
        match std::mem::replace(&mut *bot, Bot::Stopping) {
            Bot::Starting(cancel) => cancel,
            Bot::Running(rt) => rt.shutdown.clone(),
            other => {
                *bot = other;
                return;
            }
        }
    };
    cancel.cancel();
    emit_status(&handle);
}

#[tauri::command]
async fn recent_answers(
    app: State<'_, App>,
    limit: Option<usize>,
) -> Result<Vec<Exchange>, String> {
    let limit = limit.unwrap_or(20).min(100);
    let Some(settings) = read_settings(&app.dir) else {
        return Ok(Vec::new());
    };
    let path = app.dir.resolve_relative(&settings.database_path);
    if !path.exists() {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let conn = snapmatch_core::db::open_read_only(&path).map_err(|e| e.to_string())?;
        msgs::recent_exchanges(&conn, limit).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Оформление (те же ключи, что в 1.0.x: `ui_theme`, `ui_accent`, `ui_animations`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Appearance {
    theme: String,
    accent: String,
    animations: bool,
    /// Своя рамка окна (`ui_frameless` из 1.0.x): заголовок и кнопки рисует приложение.
    frameless: bool,
}

#[tauri::command]
fn appearance(app: State<'_, App>) -> Appearance {
    let s = read_settings(&app.dir).unwrap_or_default();
    let theme = serde_json::to_value(s.ui_theme)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "system".into());
    Appearance {
        theme,
        accent: s.ui_accent.clone(),
        animations: s.ui_animations,
        frameless: s.ui_frameless,
    }
}

#[tauri::command]
fn set_appearance(handle: AppHandle, app: State<'_, App>, value: Appearance) -> Result<(), String> {
    // Рамка окна есть только на компьютере.
    #[cfg(desktop)]
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.set_decorations(!value.frameless);
    }
    #[cfg(mobile)]
    let _ = &handle;
    let store = SettingsStore::open(app.dir.clone()).map_err(|e| e.to_string())?;
    let (mut s, _) = store.load().map_err(|e| e.to_string())?;
    s.ui_theme = serde_json::from_value(serde_json::Value::String(value.theme))
        .map_err(|e| e.to_string())?;
    s.ui_accent = value.accent;
    s.ui_animations = value.animations;
    s.ui_frameless = value.frameless;
    store.save(&s).map_err(|e| e.to_string())
}

/// Ключ API для показа: `sk-…abcd`, короткий — `••••`.
pub(crate) fn mask_secret(key: &str) -> Option<String> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let n = key.chars().count();
    if n <= 8 {
        return Some("••••".into());
    }
    let head: String = key.chars().take(3).collect();
    let tail: String = key.chars().skip(n - 4).collect();
    Some(format!("{head}…{tail}"))
}

// ── настройки бота: токен и администраторы ──────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct BotSettings {
    /// `123456789:…wxyz` или `None`, если токена нет.
    token_masked: Option<String>,
    admins: Vec<i64>,
    /// Бот работает: новый токен заработает после перезапуска.
    running: bool,
}

/// Номер бота виден целиком (он публичный), от секрета — только последние 4 символа.
fn mask_token(token: &str) -> Option<String> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let n = token.chars().count();
    let tail: String = token.chars().skip(n.saturating_sub(4)).collect();
    Some(match token.split_once(':') {
        Some((id, _)) => format!("{id}:…{tail}"),
        None => format!("…{tail}"),
    })
}

/// Формат токена BotFather: `<число>:<секрет из A-Z a-z 0-9 _ ->`.
fn check_format(token: &str) -> Result<(), String> {
    let Some((id, secret)) = token.split_once(':') else {
        return Err("Токен выглядит как 123456789:AAE…, в нём должно быть двоеточие.".into());
    };
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err("До двоеточия в токене должен быть номер бота (только цифры).".into());
    }
    if secret.len() < 30
        || !secret
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("После двоеточия не хватает символов или есть лишние. Скопируй токен из @BotFather целиком.".into());
    }
    Ok(())
}

fn bot_settings_of(app: &App) -> BotSettings {
    let s = read_settings(&app.dir).unwrap_or_default();
    BotSettings {
        token_masked: mask_token(s.telegram_token.expose()),
        admins: s.admin_telegram_ids.clone(),
        running: matches!(&*lock(app), Bot::Running(_)),
    }
}

#[tauri::command]
fn bot_settings(app: State<'_, App>) -> BotSettings {
    bot_settings_of(&app)
}

/// Спросить у Telegram, чей это токен. Ответ: `@имя` бота.
#[tauri::command]
async fn check_token(token: String) -> Result<String, String> {
    let token = token.trim().to_owned();
    check_format(&token)?;
    let http = snapmatch_llm::client::http_client().map_err(|e| e.to_string())?;
    let bot = snapmatch_telegram::Bot::new(http, snapmatch_core::secret::Secret::new(token));
    match bot.get_me().await {
        Ok(me) => Ok(me
            .username
            .clone()
            .map_or_else(|| me.full_name(), |u| format!("@{u}"))),
        Err(e) => {
            let text = e.to_string();
            Err(if text.contains("401") || text.contains("Unauthorized") {
                "Telegram не узнал этот токен. Проверь, что он скопирован целиком и бот не удалён."
                    .into()
            } else {
                format!("Не удалось связаться с Telegram: {text}")
            })
        }
    }
}

fn edit_settings(app: &App, f: impl FnOnce(&mut Settings)) -> Result<(), String> {
    let store = SettingsStore::open(app.dir.clone()).map_err(|e| e.to_string())?;
    let (mut s, _) = store.load().map_err(|e| e.to_string())?;
    f(&mut s);
    store.save(&s).map_err(|e| e.to_string())?;
    // Работающий бот перечитывает настройки (кроме токена: он нужен при запуске).
    if let Bot::Running(rt) = &*lock(app)
        && let Err(e) = rt.refresh_settings()
    {
        tracing::warn!(error = %e, "бот не перечитал настройки");
    }
    Ok(())
}

#[tauri::command]
fn save_token(app: State<'_, App>, token: String) -> Result<BotSettings, String> {
    let token = token.trim().to_owned();
    check_format(&token)?;
    edit_settings(&app, |s| {
        s.telegram_token = snapmatch_core::secret::Secret::new(token)
    })?;
    tracing::info!("токен бота изменён в окне");
    Ok(bot_settings_of(&app))
}

#[tauri::command]
fn set_admins(app: State<'_, App>, admins: Vec<i64>) -> Result<BotSettings, String> {
    let mut list: Vec<i64> = Vec::new();
    for id in admins.into_iter().filter(|id| *id > 0) {
        if !list.contains(&id) {
            list.push(id);
        }
    }
    edit_settings(&app, |s| s.admin_telegram_ids = list)?;
    Ok(bot_settings_of(&app))
}

#[derive(Debug, Clone, Serialize)]
struct JournalEntry {
    date: String,
    time: String,
    /// `error` / `warn` / `info`
    level: &'static str,
    text: String,
}

#[derive(Debug, Clone, Serialize)]
struct JournalView {
    entries: Vec<JournalEntry>,
    errors: usize,
    warnings: usize,
}

/// Папка с файлами логов.
#[tauri::command]
fn logs_dir(app: State<'_, App>) -> String {
    app.dir.root().join("logs").display().to_string()
}

/// Открыть папку логов в файловом менеджере системы.
#[tauri::command]
fn open_logs_dir(app: State<'_, App>) -> Result<(), String> {
    if cfg!(mobile) {
        return Err("На телефоне папку открыть нельзя: логи лежат внутри приложения.".into());
    }
    let dir = app.dir.root().join("logs");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(&dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Не удалось открыть папку: {e}"))
}

/// Последние события работы (новые первыми). `all: false` — только ошибки и предупреждения.
#[tauri::command]
fn journal(all: bool) -> JournalView {
    use snapmatch_bot::journal::JOURNAL;
    let (errors, warnings) = JOURNAL.counts();
    let entries = JOURNAL
        .recent(!all)
        .into_iter()
        .map(|e| JournalEntry {
            level: match e.level {
                tracing::Level::ERROR => "error",
                tracing::Level::WARN => "warn",
                _ => "info",
            },
            date: e.date,
            time: e.time,
            text: e.text,
        })
        .collect();
    JournalView {
        entries,
        errors,
        warnings,
    }
}

/// Держит фоновую запись логов в файл до выхода.
struct LogGuard(#[allow(dead_code)] Option<snapmatch_bot::journal::LogFlush>);

/// Каталог данных: на компьютере — как у 1.0.x (переменная, рядом с программой, профиль),
/// на телефоне — личная папка приложения, которую выдаёт система.
fn data_dir(app: &tauri::App) -> Result<DataDir, String> {
    #[cfg(mobile)]
    {
        app.path()
            .app_data_dir()
            .map(DataDir::at)
            .map_err(|e| e.to_string())
    }
    #[cfg(desktop)]
    {
        let _ = app;
        DataDir::resolve().map_err(|e| e.to_string())
    }
}

/// Точка входа: на компьютере её вызывает `main`, на телефоне — оболочка Android/iOS.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = desktop::plugins(builder);
    let result = builder
        .manage(mcp::IdleHost::default())
        .invoke_handler(tauri::generate_handler![
            status,
            start_bot,
            stop_bot,
            recent_answers,
            appearance,
            set_appearance,
            bot_settings,
            check_token,
            save_token,
            set_admins,
            models::models,
            models::set_model_active,
            models::set_strategy,
            models::save_model,
            models::delete_model,
            chats::chats,
            chats::chat_messages,
            chats::set_priority,
            chats::set_user_banned,
            chats::set_group_banned,
            chats::clear_chat,
            chats::set_group_rule,
            prompt::prompt,
            prompt::save_prompt,
            prompt::save_template,
            prompt::delete_template,
            prompt::clear_prompt_history,
            prompt::set_param,
            prompt::set_placeholder_default,
            voice::voice,
            voice::set_voice,
            voice::clear_transcriptions,
            mcp::mcp,
            mcp::set_mcp,
            mcp::save_server,
            mcp::add_calc_example,
            mcp::delete_server,
            mcp::connect_server,
            mcp::stop_server,
            mcp::set_tool_confirm,
            secretary::secretaries,
            secretary::secretary,
            secretary::add_secretary,
            secretary::save_secretary,
            secretary::save_secretary_template,
            secretary::delete_secretary_template,
            secretary::secretary_chat,
            secretary::set_secretary_chat,
            secretary::clear_secretary_chat,
            secretary::delete_secretary,
            secretary::close_secretary_sessions,
            secretary::clear_secretary_history,
            secretary::resolve_pending,
            journal,
            logs_dir,
            statistics::statistics,
            open_logs_dir,
            settings_ui::app_settings,
            settings_ui::set_setting
        ])
        .setup(|app| {
            let dir =
                data_dir(app).map_err(|e| format!("не удалось определить каталог данных: {e}"))?;
            // Логи: файлы в <данные>/logs (14 дней), консоль и журнал в памяти для раздела «Журнал».
            app.manage(LogGuard(snapmatch_bot::journal::init_logging(
                &dir.root().join("logs"),
            )));
            if !dir.settings_file().exists() && !dir.root().join("config.json.bak").exists() {
                SettingsStore::open(dir.clone())?.load()?;
            }
            // Своя рамка: системный заголовок убираем, его рисует окно (DESIGN.md).
            #[cfg(desktop)]
            {
                desktop::setup_tray(app);
                let frameless = read_settings(&dir).is_none_or(|s| s.ui_frameless);
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.set_decorations(!frameless);
                    // Превью телефонной раскладки на компьютере: SNAPMATCH_PREVIEW_PHONE=1.
                    if std::env::var_os("SNAPMATCH_PREVIEW_PHONE").is_some() {
                        let _ = w.set_size(tauri::LogicalSize::new(400.0, 860.0));
                    }
                }
            }
            app.manage(App {
                dir,
                bot: Mutex::new(Bot::Stopped { error: None }),
            });
            let handle = app.handle().clone();
            #[cfg(target_os = "android")]
            android::set_app(handle.clone());
            // Секундные обновления нужны окну, а не боту.
            tauri::async_runtime::spawn(async move {
                let mut last = None;
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    #[cfg(target_os = "android")]
                    if android::wait_for_window().await {
                        last = None;
                    }
                    let st = status_of(&handle.state::<App>());
                    if st.state == BotState::Running || last.as_ref() != Some(&st) {
                        let _ = handle.emit("status", &st);
                        last = Some(st);
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                #[cfg(desktop)]
                {
                    api.prevent_close();
                    desktop::quit(window.app_handle());
                }
                #[cfg(target_os = "android")]
                let _ = (window, api);
                #[cfg(all(mobile, not(target_os = "android")))]
                {
                    let _ = api;
                    if let Bot::Running(rt) = &*lock(&window.state::<App>()) {
                        rt.shutdown.cancel();
                    }
                    tauri::async_runtime::block_on(mcp::release_idle(
                        &window.state::<mcp::IdleHost>(),
                    ));
                }
            }
        })
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|_app, _event| {
            #[cfg(target_os = "android")]
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = _event
            {
                // Закрытие Activity не означает выход из процесса: в нём живёт сервис.
                api.prevent_exit();
            }
        }),
        Err(e) => {
            tracing::error!(error = %e, "окно не запустилось");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_mask_and_format() {
        let t = "123456789:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-4Y";
        assert_eq!(mask_token(t).as_deref(), Some("123456789:…K-4Y"));
        assert!(check_format(t).is_ok());
        assert!(check_format("123:short").is_err());
        assert!(check_format("abc:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-4Y").is_err());
        assert!(check_format("AAEhBOweik6ad9r").is_err());
        assert_eq!(mask_token("  "), None);
    }
}
