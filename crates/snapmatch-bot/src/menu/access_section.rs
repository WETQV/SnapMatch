//! Раздел «Доступ»: администраторы и политика для сообщений от других ботов.

use snapmatch_core::settings::{AccessMode, Settings};
use snapmatch_core::store::users;
use snapmatch_telegram::types::InlineKeyboardButton;

use super::theme::{Kind, Theme};
use super::{Ctx, Screen, nav, on_off, show};
use crate::format::escape;

/// Что ждём текстом: ID админа или бота для списка.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Admin,
    Allow,
    Deny,
}

fn mode_name(m: AccessMode) -> &'static str {
    match m {
        AccessMode::All => "всем ботам",
        AccessMode::Off => "никаким ботам",
        AccessMode::Allowlist => "только ботам из списка",
        AccessMode::Denylist => "всем, кроме списка",
    }
}

fn next_mode(m: AccessMode) -> AccessMode {
    match m {
        AccessMode::All => AccessMode::Allowlist,
        AccessMode::Allowlist => AccessMode::Denylist,
        AccessMode::Denylist => AccessMode::Off,
        AccessMode::Off => AccessMode::All,
    }
}

pub(super) fn screen(c: &Ctx<'_>, t: &Theme, names: &[(i64, String)]) -> Screen {
    let s = &c.settings;
    let p = &s.bot_access_policy;
    let name = |id: i64| {
        names
            .iter()
            .find(|(i, _)| *i == id)
            .map_or_else(|| id.to_string(), |(_, n)| format!("{n} ({id})"))
    };
    let mut lines = vec![
        format!("{} <b>Доступ</b>", t.icon("settings")),
        String::new(),
        "<b>Администраторы</b>".into(),
    ];
    if s.admin_telegram_ids.is_empty() {
        lines
            .push("Список пуст: админами считаются только пользователи с приоритетом 100+.".into());
    }
    let mut rows: Vec<Vec<InlineKeyboardButton>> = Vec::new();
    for id in &s.admin_telegram_ids {
        lines.push(format!("• {}", escape(&name(*id))));
        let mut rm = t.button(
            "",
            &format!("Убрать {}", name(*id).chars().take(24).collect::<String>()),
            format!("menu:access:rm_admin:{id}"),
            Kind::Plain,
        );
        if *id == c.user.telegram_id {
            rm = rm.disabled(); // себя не убрать — иначе потеряешь доступ к админке
        }
        rows.push(vec![rm]);
    }
    rows.push(vec![t.button(
        "",
        "Добавить админа",
        "menu:access:add_admin",
        Kind::Primary,
    )]);

    lines.push(String::new());
    lines.push("<b>Сообщения от других ботов</b>".into());
    lines.push(format!(
        "{} Принимать вообще",
        on_off(t, s.accept_bot_messages)
    ));
    lines.push(format!("Отвечать: {}", mode_name(p.mode)));
    let list = |ids: &[i64]| {
        if ids.is_empty() {
            "пусто".to_owned()
        } else {
            ids.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    match p.mode {
        AccessMode::Allowlist => lines.push(format!("Разрешены: {}", list(&p.allow_bot_ids))),
        AccessMode::Denylist => lines.push(format!("Запрещены: {}", list(&p.deny_bot_ids))),
        _ => {}
    }
    lines.push(format!(
        "Правило действует: {} в личке · {} в группах · {} у секретаря",
        on_off(t, p.apply_in_private),
        on_off(t, p.apply_in_groups),
        on_off(t, p.apply_in_secretary)
    ));
    rows.push(vec![t.button(
        if s.accept_bot_messages { "on" } else { "off" },
        "Принимать сообщения ботов",
        "menu:access:toggle:accept_bot_messages",
        Kind::Plain,
    )]);
    rows.push(vec![t.button(
        "",
        &format!("Отвечать {}", mode_name(p.mode)),
        "menu:access:mode",
        Kind::Plain,
    )]);
    match p.mode {
        AccessMode::Allowlist => rows.push(vec![
            t.button(
                "",
                "Добавить бота в разрешённые",
                "menu:access:add_allow",
                Kind::Plain,
            ),
            t.button("trash", "Очистить", "menu:access:clear_allow", Kind::Plain),
        ]),
        AccessMode::Denylist => rows.push(vec![
            t.button(
                "",
                "Добавить бота в запрещённые",
                "menu:access:add_deny",
                Kind::Plain,
            ),
            t.button("trash", "Очистить", "menu:access:clear_deny", Kind::Plain),
        ]),
        _ => {}
    }
    rows.push(vec![
        t.button(
            "",
            "Личка",
            "menu:access:toggle:apply_in_private",
            if p.apply_in_private {
                Kind::Positive
            } else {
                Kind::Plain
            },
        ),
        t.button(
            "",
            "Группы",
            "menu:access:toggle:apply_in_groups",
            if p.apply_in_groups {
                Kind::Positive
            } else {
                Kind::Plain
            },
        ),
        t.button(
            "",
            "Секретарь",
            "menu:access:toggle:apply_in_secretary",
            if p.apply_in_secretary {
                Kind::Positive
            } else {
                Kind::Plain
            },
        ),
    ]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn input_screen(t: &Theme, what: Input) -> Screen {
    let text = match what {
        Input::Admin => {
            "Пришли Telegram ID нового администратора (число). Узнать ID можно в разделе «Пользователи»."
        }
        Input::Allow => "Пришли Telegram ID бота, которому можно отвечать.",
        Input::Deny => "Пришли Telegram ID бота, которому нельзя отвечать.",
    };
    Screen {
        text: format!("{} <b>Доступ</b>\n{text}", t.icon("settings")),
        rows: vec![vec![t.button(
            "",
            "Отмена",
            "menu:access:open",
            Kind::Plain,
        )]],
    }
}

/// Имена админов для показа (кого знаем по базе).
pub(super) async fn names(c: &Ctx<'_>) -> Vec<(i64, String)> {
    let ids = c.settings.admin_telegram_ids.clone();
    c.rt.db
        .run(move |db| {
            Ok(ids
                .iter()
                .filter_map(|id| {
                    users::by_telegram_id(db, *id)
                        .ok()
                        .flatten()
                        .map(|u| (*id, u.display_name()))
                })
                .collect::<Vec<_>>())
        })
        .await
        .unwrap_or_default()
}

fn flip(s: &mut Settings, key: &str) {
    let p = &mut s.bot_access_policy;
    match key {
        "accept_bot_messages" => s.accept_bot_messages ^= true,
        "apply_in_private" => p.apply_in_private ^= true,
        "apply_in_groups" => p.apply_in_groups ^= true,
        "apply_in_secretary" => p.apply_in_secretary ^= true,
        _ => {}
    }
}

/// Кнопки раздела. `Some(input)` во втором значении — ждём ID текстом.
pub(super) async fn route(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    action: &str,
    arg: &str,
) -> anyhow::Result<(Option<String>, Option<Input>)> {
    let mut toast = None;
    match action {
        "add_admin" | "add_allow" | "add_deny" => {
            let what = match action {
                "add_admin" => Input::Admin,
                "add_allow" => Input::Allow,
                _ => Input::Deny,
            };
            show(c, chat_id, edit, None, |_, t| input_screen(t, what)).await?;
            return Ok((None, Some(what)));
        }
        "rm_admin" => {
            let id: i64 = arg.parse().unwrap_or(0);
            if id == c.user.telegram_id {
                return Ok((
                    Some("Себя убрать нельзя — потеряешь доступ к админке.".into()),
                    None,
                ));
            }
            c.rt.update_settings(move |s| s.admin_telegram_ids.retain(|x| *x != id))?;
            toast = Some("Админ убран".into());
        }
        "mode" => {
            c.rt.update_settings(|s| {
                s.bot_access_policy.mode = next_mode(s.bot_access_policy.mode)
            })?;
        }
        "clear_allow" => {
            c.rt.update_settings(|s| s.bot_access_policy.allow_bot_ids.clear())?;
        }
        "clear_deny" => {
            c.rt.update_settings(|s| s.bot_access_policy.deny_bot_ids.clear())?;
        }
        "toggle" => {
            let key = arg.to_owned();
            c.rt.update_settings(move |s| flip(s, &key))?;
        }
        _ => {}
    }
    let c = c.fresh();
    let names = names(&c).await;
    show(&c, chat_id, edit, None, |c, t| screen(c, t, &names)).await?;
    Ok((toast, None))
}

/// ID, присланный текстом. `Err` — текст ошибки для пользователя.
pub(super) fn apply_input(c: &Ctx<'_>, what: Input, text: &str) -> Result<(), String> {
    let id: i64 = text
        .trim()
        .parse()
        .map_err(|_| "Нужен числовой Telegram ID.".to_owned())?;
    c.rt.update_settings(move |s| {
        let list = match what {
            Input::Admin => &mut s.admin_telegram_ids,
            Input::Allow => &mut s.bot_access_policy.allow_bot_ids,
            Input::Deny => &mut s.bot_access_policy.deny_bot_ids,
        };
        if !list.contains(&id) {
            list.push(id);
        }
    })
    .map_err(|e| format!("Не получилось сохранить: {e}"))?;
    tracing::info!(by = c.user.telegram_id, id, ?what, "доступ изменён из меню");
    Ok(())
}
