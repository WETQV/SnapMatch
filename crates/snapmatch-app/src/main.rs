//! SnapMatch: окно приложения. Бот запускается и останавливается отсюда; окно получает
//! состояние событием `status` (раз в секунду, пока что-то меняется) и командами.
//!
//! Без заставки: оболочка открывается сразу, данные подгружаются на месте (DESIGN.md).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use snapmatch_bot::runtime::Runtime;
use snapmatch_core::paths::DataDir;
use snapmatch_core::settings::{Settings, SettingsStore};
use snapmatch_core::store::messages::{self as msgs, Exchange};
use tauri::{AppHandle, Emitter as _, Manager as _, State};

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
    Starting,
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
    let settings = read_settings(&app.dir);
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
        Bot::Starting => st.state = BotState::Starting,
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
    {
        let mut bot = lock(&app);
        if !matches!(*bot, Bot::Stopped { .. }) {
            return Ok(());
        }
        *bot = Bot::Starting;
    }
    emit_status(&handle);
    let dir = app.dir.clone();
    tauri::async_runtime::spawn(async move {
        let result = Runtime::start(dir).await;
        let app = handle.state::<App>();
        match result {
            Ok(rt) => {
                *lock(&app) = Bot::Running(Arc::clone(&rt));
                emit_status(&handle);
                tracing::info!("бот запущен из окна");
                let outcome = Arc::clone(&rt).run().await;
                let error = outcome.err().map(|e| human_error(&e));
                if let Some(e) = &error {
                    tracing::error!(error = %e, "бот остановился с ошибкой");
                }
                *lock(&app) = Bot::Stopped { error };
            }
            Err(e) => {
                tracing::error!(error = %e, "бот не запустился");
                *lock(&app) = Bot::Stopped {
                    error: Some(human_error(&e)),
                };
            }
        }
        emit_status(&handle);
    });
    Ok(())
}

#[tauri::command]
fn stop_bot(handle: AppHandle, app: State<'_, App>) {
    let rt = {
        let mut bot = lock(&app);
        match std::mem::replace(&mut *bot, Bot::Stopping) {
            Bot::Running(rt) => rt,
            other => {
                *bot = other;
                return;
            }
        }
    };
    emit_status(&handle);
    // Цикл бота сам переведёт состояние в «остановлен», когда завершится.
    rt.shutdown.cancel();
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
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.set_decorations(!value.frameless);
    }
    let store = SettingsStore::open(app.dir.clone()).map_err(|e| e.to_string())?;
    let (mut s, _) = store.load().map_err(|e| e.to_string())?;
    s.ui_theme = serde_json::from_value(serde_json::Value::String(value.theme))
        .map_err(|e| e.to_string())?;
    s.ui_accent = value.accent;
    s.ui_animations = value.animations;
    s.ui_frameless = value.frameless;
    store.save(&s).map_err(|e| e.to_string())
}

fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
    let dir = match DataDir::resolve() {
        Ok(d) => d,
        Err(e) => {
            tracing::error!(error = %e, "не удалось определить каталог данных");
            std::process::exit(1);
        }
    };
    let result = tauri::Builder::default()
        .manage(App {
            dir,
            bot: Mutex::new(Bot::Stopped { error: None }),
        })
        .invoke_handler(tauri::generate_handler![
            status,
            start_bot,
            stop_bot,
            recent_answers,
            appearance,
            set_appearance
        ])
        .setup(|app| {
            // Своя рамка: системный заголовок убираем, его рисует окно (DESIGN.md).
            let frameless = read_settings(&app.state::<App>().dir)
                .map_or(cfg!(target_os = "linux"), |s| s.ui_frameless);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_decorations(!frameless);
            }
            let handle = app.handle().clone();
            // Раз в секунду, только пока бот работает: счётчики и время работы живые.
            tauri::async_runtime::spawn(async move {
                let mut last = None;
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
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
            // Закрытие окна останавливает бота корректно (не обрывая ответы на середине).
            if let tauri::WindowEvent::CloseRequested { .. } = event
                && let Bot::Running(rt) = &*lock(&window.state::<App>())
            {
                rt.shutdown.cancel();
            }
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        tracing::error!(error = %e, "окно не запустилось");
        std::process::exit(1);
    }
}
