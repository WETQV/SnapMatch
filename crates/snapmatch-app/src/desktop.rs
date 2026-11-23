//! Жизненный цикл настольного окна и системный трей.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Builder, Manager as _, Wry};
use tauri_plugin_window_state::{Builder as WindowState, StateFlags};

use super::{App, Bot, lock, mcp, stop_bot};

#[derive(Default)]
struct Quitting(AtomicBool);

pub fn plugins(builder: Builder<Wry>) -> Builder<Wry> {
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_main(app);
        }))
        .plugin(
            WindowState::new()
                .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
                .with_filter(|label| {
                    label == "main" && std::env::var_os("SNAPMATCH_PREVIEW_PHONE").is_none()
                })
                .build(),
        )
        .manage(Quitting::default())
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Открыть SnapMatch", true, None::<&str>)?;
    let hide = MenuItem::with_id(app, "hide", "Скрыть окно", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "quit", "Выйти", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &hide, &exit])?;
    let mut tray = TrayIconBuilder::with_id("snapmatch")
        .menu(&menu)
        .tooltip("SnapMatch")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "hide" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

pub fn setup_tray(app: &tauri::App) {
    if let Err(e) = tray(app) {
        tracing::warn!(error = %e, "не удалось создать значок в трее");
    }
}

/// Сначала освобождаем Telegram polling и дочерние MCP-процессы, затем закрываем окно.
pub fn quit(app: &AppHandle) {
    if app.state::<Quitting>().0.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let cleanup = async {
            loop {
                let idle = matches!(*lock(&app.state::<App>()), Bot::Stopped { .. });
                if idle {
                    break;
                }
                stop_bot(app.clone(), app.state::<App>());
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            mcp::release_idle(&app.state::<mcp::IdleHost>()).await;
        };
        if tokio::time::timeout(Duration::from_secs(15), cleanup)
            .await
            .is_err()
        {
            tracing::warn!("превышено время ожидания остановки бота и MCP");
        }
        app.exit(0);
    });
}
