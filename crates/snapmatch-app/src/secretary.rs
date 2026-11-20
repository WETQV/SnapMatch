//! Раздел «Секретари»: владельцы, режим и правила, промпт, разговоры, черновики, события.

use serde::Serialize;
use snapmatch_bot::reply::{self, Formatting, Target};
use snapmatch_core::store::secretary::{self as store, Event, Pending, Profile, Session};
use tauri::State;

use super::{App, Bot, lock, read_settings};
use crate::chats::with_db;

#[derive(Debug, Clone, Serialize)]
pub struct OwnerView {
    profile: Profile,
    sessions: Vec<Session>,
    pending: Vec<Pending>,
    events: Vec<Event>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SecretariesView {
    owners: Vec<Profile>,
    running: bool,
}

#[tauri::command]
pub async fn secretaries(app: State<'_, App>) -> Result<SecretariesView, String> {
    let owners = with_db(&app, |c| store::profiles(c)).await?;
    Ok(SecretariesView {
        owners,
        running: matches!(&*lock(&app), Bot::Running(_)),
    })
}

#[tauri::command]
pub async fn secretary(app: State<'_, App>, owner: i64) -> Result<OwnerView, String> {
    with_db(&app, move |c| {
        let profile = store::profile(c, owner)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(OwnerView {
            profile,
            sessions: store::active_sessions(c, owner)?,
            pending: store::pending_list(c, owner, 20)?,
            events: store::events(c, Some(owner), 30)?,
        })
    })
    .await
    .map_err(|e| {
        if e.contains("no rows") {
            "Профиль не найден.".into()
        } else {
            e
        }
    })
}

#[tauri::command]
pub async fn add_secretary(app: State<'_, App>, owner: i64) -> Result<SecretariesView, String> {
    if owner <= 0 {
        return Err("Нужен числовой Telegram ID владельца.".into());
    }
    let exists = with_db(&app, move |c| store::profile(c, owner))
        .await?
        .is_some();
    if exists {
        return Err("Такой владелец уже есть.".into());
    }
    with_db(&app, move |c| store::save_profile(c, &Profile::new(owner))).await?;
    tracing::info!(owner, "профиль секретаря создан в окне");
    secretaries(app).await
}

/// Сохранить профиль из формы. Подключение Business и активность — из базы, не из окна.
#[tauri::command]
pub async fn save_secretary(app: State<'_, App>, profile: Profile) -> Result<OwnerView, String> {
    let owner = profile.owner_telegram_id;
    if !matches!(
        profile.response_mode.as_str(),
        "off" | "draft" | "confirm" | "auto"
    ) {
        return Err("Неизвестный режим ответа.".into());
    }
    if !(0.0..=600.0).contains(&profile.default_delay_seconds)
        || !(0.0..=600.0).contains(&profile.burst_window_seconds)
    {
        return Err("Задержка и окно объединения от 0 до 600 секунд.".into());
    }
    with_db(&app, move |c| {
        let old = store::profile(c, owner)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let p = Profile {
            business_connection_id: old.business_connection_id,
            last_activity: old.last_activity,
            max_batch_messages: profile.max_batch_messages.clamp(1, 100),
            ..profile
        };
        store::save_profile(c, &p)
    })
    .await?;
    secretary(app, owner).await
}

#[tauri::command]
pub async fn delete_secretary(app: State<'_, App>, owner: i64) -> Result<SecretariesView, String> {
    with_db(&app, move |c| store::delete_profile(c, owner)).await?;
    tracing::info!(owner, "профиль секретаря удалён в окне");
    secretaries(app).await
}

#[tauri::command]
pub async fn close_secretary_sessions(
    app: State<'_, App>,
    owner: i64,
) -> Result<OwnerView, String> {
    with_db(&app, move |c| {
        for s in store::active_sessions(c, owner)? {
            store::close_session(c, s.id, "manual_close")?;
        }
        Ok(())
    })
    .await?;
    secretary(app, owner).await
}

#[tauri::command]
pub async fn clear_secretary_history(app: State<'_, App>, owner: i64) -> Result<OwnerView, String> {
    let keep = read_settings(&app.dir).unwrap_or_default().audit_retention;
    let retention = store::EventRetention {
        days: keep.secretary_events_days,
        max_per_owner: keep.secretary_events_max_per_owner,
    };
    with_db(&app, move |c| {
        let deleted = store::delete_context(c, owner, None)?;
        for s in store::active_sessions(c, owner)? {
            store::close_session(c, s.id, "history_clear")?;
        }
        store::add_event(
            c,
            owner,
            "context_reset",
            &format!("deleted={deleted} from app"),
            None,
            retention,
        )
    })
    .await?;
    secretary(app, owner).await
}

/// Черновик на подтверждение: отправить собеседнику (нужен работающий бот) или отменить.
#[tauri::command]
pub async fn resolve_pending(
    app: State<'_, App>,
    owner: i64,
    id: i64,
    send: bool,
) -> Result<OwnerView, String> {
    if !send {
        let ok = with_db(&app, move |c| {
            store::transition_pending(c, id, "pending", "cancelled")
        })
        .await?;
        if !ok {
            return Err("Черновик уже обработан.".into());
        }
        return secretary(app, owner).await;
    }
    let rt = match &*lock(&app) {
        Bot::Running(rt) => std::sync::Arc::clone(rt),
        _ => {
            return Err(
                "Отправить можно, только когда бот работает: ответ уходит через него.".into(),
            );
        }
    };
    let claimed = with_db(&app, move |c| {
        store::transition_pending(c, id, "pending", "sending")
    })
    .await?;
    if !claimed {
        return Err("Черновик уже обработан.".into());
    }
    let p = with_db(&app, move |c| store::pending(c, id))
        .await?
        .ok_or("Черновик не найден.")?;
    let settings = rt.settings();
    let target = Target {
        chat_id: p.chat_id,
        reply_to: p.reply_to_message_id,
        thread_id: None,
        business_connection_id: Some(p.business_connection_id.clone()),
        private: true,
    };
    let formatting = Formatting {
        enabled: settings.format_markdown || settings.format_html,
        rich: settings.rich_messages.clone(),
    };
    let next = if let Err(e) = reply::send_answer(&rt.bot, &target, &p.text, &formatting).await {
        with_db(&app, move |c| {
            store::transition_pending(c, id, "sending", "pending")
        })
        .await?;
        return Err(format!("Не отправилось: {e}"));
    } else {
        "sent"
    };
    with_db(&app, move |c| {
        store::transition_pending(c, id, "sending", next)
    })
    .await?;
    secretary(app, owner).await
}
