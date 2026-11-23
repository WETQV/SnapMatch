//! Раздел «Секретари». Админ видит всех владельцев и может добавить нового;
//! владелец (не админ) — только свою карточку. Старые кнопки `menu:admin_secretaries:*`
//! ведут сюда же.

use snapmatch_core::store::secretary::{self as store, Event, Mode, OwnerBehavior, Profile};
use snapmatch_telegram::types::InlineKeyboardButton;

use super::theme::{Kind, Theme, ago};
use super::{Ctx, Screen, nav, on_off, show};
use crate::format::escape;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Prompt(i64),
    AddOwner,
}

fn mode_label(m: Mode) -> &'static str {
    match m {
        Mode::Off => "выключен",
        Mode::Draft => "черновики",
        Mode::Confirm => "с подтверждением",
        Mode::Auto => "автоответ",
    }
}

fn mode_note(m: Mode) -> &'static str {
    match m {
        Mode::Off => "Бот только сохраняет переписку, не отвечает.",
        Mode::Draft => "Ответ сохраняется черновиком в истории, собеседник его не видит.",
        Mode::Confirm => "Черновик приходит владельцу в личку с кнопками «Отправить / Отмена».",
        Mode::Auto => "Ответ уходит собеседнику сразу.",
    }
}

fn owner_label(b: OwnerBehavior) -> &'static str {
    match b {
        OwnerBehavior::Takeover => "перехват (сессия закрывается)",
        OwnerBehavior::CloseSession => "закрыть сессию",
        OwnerBehavior::AddToContext => "добавить в контекст",
        OwnerBehavior::Ignore => "игнорировать",
    }
}

const TOGGLES: &[(&str, &str)] = &[
    ("save_history", "История"),
    ("ignore_bots", "Игнорировать ботов"),
    ("turn_based", "По очереди"),
    ("close_after_reply", "Закрывать после ответа"),
    ("stt", "Голосовые"),
    ("images", "Картинки"),
];

fn flag(p: &Profile, key: &str) -> bool {
    match key {
        "save_history" => p.save_history,
        "ignore_bots" => p.ignore_bot_messages,
        "turn_based" => p.turn_based_replies,
        "close_after_reply" => p.close_after_reply,
        "stt" => p.media_stt_enabled,
        "images" => p.media_images_enabled,
        _ => false,
    }
}

fn flip(p: &mut Profile, key: &str) -> bool {
    let slot = match key {
        "save_history" => &mut p.save_history,
        "ignore_bots" => &mut p.ignore_bot_messages,
        "turn_based" => &mut p.turn_based_replies,
        "close_after_reply" => &mut p.close_after_reply,
        "stt" => &mut p.media_stt_enabled,
        "images" => &mut p.media_images_enabled,
        _ => return false,
    };
    *slot = !*slot;
    true
}

/// Изменение профиля кнопкой. `false` — неизвестное действие.
fn edit_profile(p: &mut Profile, action: &str, key: &str) -> bool {
    match action {
        "enable" => p.enabled = !p.enabled,
        "mode" => p.response_mode = Mode::parse(&p.response_mode).next().as_str().into(),
        "owner" => {
            p.owner_message_behavior = OwnerBehavior::parse(&p.owner_message_behavior)
                .next()
                .as_str()
                .into()
        }
        "toggle" => return flip(p, key),
        _ => return false,
    }
    true
}

fn name(p: &Profile) -> String {
    p.owner_display_name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| p.owner_telegram_id.to_string())
}

fn list_screen(t: &Theme, list: &[Profile]) -> Screen {
    let mut lines = vec![
        format!(
            "{} <b>Секретари</b> · {}",
            t.icon("secretaries"),
            list.len()
        ),
        "Бот отвечает в личных чатах владельца через Telegram для бизнеса.".into(),
    ];
    if list.is_empty() {
        lines.push("Пока никого. Добавь владельца по Telegram ID.".into());
    }
    let mut rows: Vec<Vec<InlineKeyboardButton>> = list
        .iter()
        .map(|p| {
            let state = if !p.enabled {
                "⚫"
            } else if p.business_connection_id.is_some() {
                "🟢"
            } else {
                "🟡"
            };
            let label: String = format!(
                "{state} {} · {}",
                name(p),
                mode_label(Mode::parse(&p.response_mode))
            )
            .chars()
            .take(40)
            .collect();
            vec![t.button(
                "",
                &label,
                format!("menu:secretary:view:{}", p.owner_telegram_id),
                Kind::Plain,
            )]
        })
        .collect();
    if !list.is_empty() {
        lines.push("🟢 работает · 🟡 включён, но Business не подключён · ⚫ выключен".into());
    }
    rows.push(vec![t.button(
        "user",
        "Добавить владельца",
        "menu:secretary:add",
        Kind::Primary,
    )]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn card_screen(t: &Theme, p: &Profile, sessions: usize, admin: bool, bot_username: &str) -> Screen {
    let o = p.owner_telegram_id;
    let mode = Mode::parse(&p.response_mode);
    let behavior = OwnerBehavior::parse(&p.owner_message_behavior);
    let mut lines = vec![
        format!(
            "{} <b>Секретарь · {}</b> {}",
            t.icon("secretaries"),
            escape(&name(p)),
            on_off(t, p.enabled)
        ),
        format!("ID владельца: <code>{o}</code>"),
    ];
    match &p.business_connection_id {
        Some(_) => lines.push("Business подключён.".into()),
        None => lines.push(format!(
            "{} Business не подключён: Telegram → Настройки → Telegram для бизнеса → Чат-боты → @{}",
            t.icon("warning"),
            escape(bot_username)
        )),
    }
    lines.push(String::new());
    lines.push(format!(
        "Режим: <b>{}</b>. {}",
        mode_label(mode),
        mode_note(mode)
    ));
    lines.push(format!(
        "Когда владелец пишет сам: {}",
        owner_label(behavior)
    ));
    let on: Vec<&str> = TOGGLES
        .iter()
        .filter(|(k, _)| flag(p, k))
        .map(|(_, l)| *l)
        .collect();
    lines.push(format!(
        "Включено: {}",
        if on.is_empty() {
            "ничего".to_owned()
        } else {
            on.join(", ").to_lowercase()
        }
    ));
    lines.push(format!(
        "Промпт: {}",
        if p.system_prompt.trim().is_empty() {
            "общий промпт бота".to_owned()
        } else {
            format!("свой, {} симв.", p.system_prompt.chars().count())
        }
    ));
    lines.push(format!(
        "Активных разговоров: {sessions} · последняя активность {}",
        ago(p.last_activity.as_deref(), false)
    ));

    let a = |action: &str| format!("menu:secretary:{action}:{o}");
    let mut rows = vec![
        vec![t.button(
            if p.enabled { "on" } else { "off" },
            if p.enabled {
                "Секретарь включён"
            } else {
                "Секретарь выключен"
            },
            a("enable"),
            if p.enabled {
                Kind::Positive
            } else {
                Kind::Plain
            },
        )],
        vec![
            t.button(
                "",
                &format!("Режим: {}", mode_label(mode)),
                a("mode"),
                Kind::Primary,
            ),
            t.button("user", "Владелец пишет", a("owner"), Kind::Plain),
        ],
    ];
    for pair in TOGGLES.chunks(2) {
        rows.push(
            pair.iter()
                .map(|(k, l)| {
                    let v = flag(p, k);
                    t.button(
                        if v { "on" } else { "off" },
                        l,
                        format!("menu:secretary:toggle:{o}.{k}"),
                        if v { Kind::Positive } else { Kind::Plain },
                    )
                })
                .collect(),
        );
    }
    rows.push(vec![
        t.button("", "Промпт", a("prompt"), Kind::Plain),
        t.button("logs", "События", a("events"), Kind::Plain),
    ]);
    rows.push(vec![
        t.button("pause", "Закрыть разговоры", a("close"), Kind::Plain),
        t.button(
            "trash",
            "Очистить историю",
            a("clear_confirm"),
            Kind::Danger,
        ),
    ]);
    if admin {
        rows.push(vec![t.button(
            "trash",
            "Удалить профиль",
            a("delete_confirm"),
            Kind::Danger,
        )]);
    }
    rows.push(nav(
        t,
        if admin {
            "menu:secretary:open"
        } else {
            "menu:root:open"
        },
    ));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn events_screen(t: &Theme, owner: i64, list: &[Event]) -> Screen {
    let mut lines = vec![
        format!("{} <b>События секретаря</b>", t.icon("logs")),
        String::new(),
    ];
    if list.is_empty() {
        lines.push("Событий пока нет.".into());
    }
    for e in list {
        let icon = match e.status.as_str() {
            "sent" => "✅",
            "error" | "read_failed" => "❌",
            "skipped" => "⏭",
            "pending_confirmation" | "draft" => "📝",
            "received" | "queued" | "read" => "📨",
            _ => "•",
        };
        let chat = e.chat_id.map(|c| format!(" · чат {c}")).unwrap_or_default();
        let details: String = e.details.chars().take(110).collect();
        lines.push(format!(
            "{icon} <code>{}</code>{chat} · {}\n   {}",
            escape(&e.status),
            ago(e.created_at.as_deref(), false),
            escape(&details)
        ));
    }
    Screen {
        text: lines.join("\n"),
        rows: vec![
            vec![t.button(
                "reload",
                "Обновить",
                format!("menu:secretary:events:{owner}"),
                Kind::Plain,
            )],
            nav(t, &format!("menu:secretary:view:{owner}")),
        ],
    }
}

fn confirm(t: &Theme, question: &str, note: &str, yes: String, back: String) -> Screen {
    Screen {
        text: format!("{} <b>{}</b>\n{note}", t.icon("warning"), escape(question)),
        rows: vec![vec![
            t.button("", "Да", yes, Kind::Danger),
            t.button("", "Отмена", back, Kind::Plain),
        ]],
    }
}

pub(super) fn input_screen(t: &Theme, what: Input, current_prompt: &str) -> Screen {
    let (text, back) = match what {
        Input::Prompt(o) => (
            format!(
                "{} <b>Промпт секретаря</b>\nПришли новый текст ответным сообщением. «-» вернёт общий промпт бота.\nПлейсхолдеры: <code>{{{{owner_name}}}}</code>, <code>{{{{counterparty_name}}}}</code>, <code>{{{{counterparty_id}}}}</code>.{}",
                t.icon("settings"),
                if current_prompt.trim().is_empty() {
                    String::new()
                } else {
                    format!(
                        "\n\nСейчас:\n<blockquote expandable>{}</blockquote>",
                        escape(&current_prompt.chars().take(1500).collect::<String>())
                    )
                }
            ),
            format!("menu:secretary:view:{o}"),
        ),
        Input::AddOwner => (
            format!(
                "{} <b>Новый владелец</b>\nПришли Telegram ID человека, для которого бот будет секретарём. Профиль создастся выключенным.",
                t.icon("user")
            ),
            "menu:secretary:open".to_owned(),
        ),
    };
    Screen {
        text,
        rows: vec![vec![t.button("back", "Отмена", back, Kind::Plain)]],
    }
}

async fn load(c: &Ctx<'_>, owner: i64) -> anyhow::Result<Option<Profile>> {
    c.rt.db.run(move |db| store::profile(db, owner)).await
}

pub(super) async fn show_card(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    reply_to: Option<i64>,
    owner: i64,
) -> anyhow::Result<Option<i64>> {
    let Some(p) = load(c, owner).await? else {
        return Ok(None);
    };
    let sessions =
        c.rt.db
            .run(move |db| store::active_sessions(db, owner))
            .await?
            .len();
    let username = c.rt.identity.username.clone();
    Ok(show(c, chat_id, edit, reply_to, |c, t| {
        card_screen(t, &p, sessions, c.admin(), &username)
    })
    .await?)
}

async fn show_list(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    reply_to: Option<i64>,
) -> anyhow::Result<Option<i64>> {
    let list = c.rt.db.run(|db| store::profiles(db)).await?;
    Ok(show(c, chat_id, edit, reply_to, |_, t| list_screen(t, &list)).await?)
}

async fn log(c: &Ctx<'_>, owner: i64, details: String) {
    crate::secretary::event(c.rt, owner, "updated", details, None).await;
}

/// Кнопки раздела: (всплывашка, ждём ли ввод).
pub(super) async fn route(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    action: &str,
    arg: &str,
) -> anyhow::Result<(Option<String>, Option<Input>)> {
    // Владелец без прав админа работает только со своим профилем.
    let (owner_arg, sub) = match arg.split_once('.') {
        Some((a, b)) => (a, b),
        None => (arg, ""),
    };
    let owner = owner_arg
        .parse::<i64>()
        .ok()
        .filter(|_| c.admin())
        .unwrap_or(c.user.telegram_id);
    match action {
        "add" if c.admin() => {
            show(c, chat_id, edit, None, |_, t| {
                input_screen(t, Input::AddOwner, "")
            })
            .await?;
            return Ok((None, Some(Input::AddOwner)));
        }
        "open" | "list" | "" if c.admin() => {
            show_list(c, chat_id, edit, None).await?;
            return Ok((None, None));
        }
        _ => {}
    }
    let Some(p) = load(c, owner).await? else {
        if c.admin() {
            show_list(c, chat_id, edit, None).await?;
        }
        return Ok((Some("Профиль секретаря не найден.".into()), None));
    };
    let back = format!("menu:secretary:view:{owner}");
    let toast = match action {
        "enable" | "mode" | "owner" | "toggle" => {
            // Прочитать → изменить → записать одной операцией: админ и владелец
            // могут править профиль одновременно.
            let (act, key) = (action.to_owned(), sub.to_owned());
            let updated =
                c.rt.db
                    .run(move |db| {
                        let Some(mut p) = store::profile(db, owner)? else {
                            return Ok(None);
                        };
                        if !edit_profile(&mut p, &act, &key) {
                            return Ok(None);
                        }
                        store::save_profile(db, &p)?;
                        Ok(Some(p))
                    })
                    .await?;
            let Some(p) = updated else {
                show_card(c, chat_id, edit, None, owner).await?;
                return Ok((None, None));
            };
            log(c, owner, format!("{action} changed from Telegram menu")).await;
            show_card(c, chat_id, edit, None, owner).await?;
            let toast = match action {
                "enable" => (if p.enabled {
                    "Секретарь включён"
                } else {
                    "Секретарь выключен"
                })
                .to_owned(),
                "mode" => format!("Режим: {}", mode_label(Mode::parse(&p.response_mode))),
                "owner" => format!(
                    "Владелец пишет: {}",
                    owner_label(OwnerBehavior::parse(&p.owner_message_behavior))
                ),
                _ => "Готово".to_owned(),
            };
            return Ok((Some(toast), None));
        }
        "prompt" => {
            let current = p.system_prompt.clone();
            show(c, chat_id, edit, None, |_, t| {
                input_screen(t, Input::Prompt(owner), &current)
            })
            .await?;
            return Ok((None, Some(Input::Prompt(owner))));
        }
        "events" => {
            let list =
                c.rt.db
                    .run(move |db| store::events(db, Some(owner), 10))
                    .await?;
            show(c, chat_id, edit, None, |_, t| {
                events_screen(t, owner, &list)
            })
            .await?;
            return Ok((None, None));
        }
        "close" => {
            let sessions =
                c.rt.db
                    .run(move |db| store::active_sessions(db, owner))
                    .await?;
            let n = sessions.len();
            for s in sessions {
                c.rt.db
                    .run(move |db| store::close_session(db, s.id, "manual_close"))
                    .await?;
            }
            log(c, owner, format!("{n} sessions closed from Telegram menu")).await;
            show_card(c, chat_id, edit, None, owner).await?;
            return Ok((
                Some(if n == 0 {
                    "Активных разговоров нет".into()
                } else {
                    format!("Закрыто: {n}. Новые начнутся со следующего сообщения.")
                }),
                None,
            ));
        }
        "clear_confirm" | "delete_confirm" => {
            let (q, note, yes) = if action == "clear_confirm" {
                (
                    "Очистить историю секретаря?",
                    "Бот забудет все разговоры этого владельца; активные разговоры закроются.",
                    "clear",
                )
            } else {
                (
                    "Удалить профиль секретаря?",
                    "Бот перестанет отвечать за этого владельца. История останется.",
                    "delete",
                )
            };
            if yes == "delete" && !c.admin() {
                return Ok((None, None));
            }
            show(c, chat_id, edit, None, |_, t| {
                confirm(
                    t,
                    q,
                    note,
                    format!("menu:secretary:{yes}:{owner}"),
                    back.clone(),
                )
            })
            .await?;
            return Ok((None, None));
        }
        "clear" => {
            let deleted =
                c.rt.db
                    .run(move |db| store::delete_context(db, owner, None))
                    .await?;
            let sessions =
                c.rt.db
                    .run(move |db| store::active_sessions(db, owner))
                    .await?;
            for s in sessions {
                c.rt.db
                    .run(move |db| store::close_session(db, s.id, "history_clear"))
                    .await?;
            }
            crate::secretary::event(
                c.rt,
                owner,
                "context_reset",
                format!("deleted={deleted} from Telegram menu"),
                None,
            )
            .await;
            show_card(c, chat_id, edit, None, owner).await?;
            return Ok((Some(format!("Удалено сообщений: {deleted}")), None));
        }
        "delete" if c.admin() => {
            c.rt.db
                .run(move |db| store::delete_profile(db, owner))
                .await?;
            tracing::info!(
                owner,
                by = c.user.telegram_id,
                "профиль секретаря удалён из меню"
            );
            show_list(c, chat_id, edit, None).await?;
            return Ok((Some("Профиль удалён".into()), None));
        }
        _ => None,
    };
    show_card(c, chat_id, edit, None, owner).await?;
    Ok((toast, None))
}

/// Текст, присланный в ответ на «Промпт» или «Добавить владельца».
pub(super) async fn apply_input(
    c: &Ctx<'_>,
    what: Input,
    text: &str,
) -> Result<(i64, String), String> {
    match what {
        Input::Prompt(owner) => {
            let owner = if c.admin() { owner } else { c.user.telegram_id };
            let text = text.trim();
            let prompt = if text == "-" {
                String::new()
            } else {
                text.to_owned()
            };
            let note = if prompt.is_empty() {
                "Секретарь использует общий промпт"
            } else {
                "Промпт секретаря сохранён"
            };
            let found =
                c.rt.db
                    .run(move |db| {
                        let tx =
                            db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                        let Some(mut p) = store::profile(&tx, owner)? else {
                            return Ok(false);
                        };
                        p.system_prompt = prompt;
                        store::save_profile_with_prompt_history(&tx, &p)?;
                        tx.commit()?;
                        Ok(true)
                    })
                    .await
                    .map_err(|e| e.to_string())?;
            if !found {
                return Err("Профиль не найден.".into());
            }
            log(c, owner, "system prompt updated from Telegram menu".into()).await;
            Ok((owner, note.into()))
        }
        Input::AddOwner => {
            if !c.admin() {
                return Err("Только для администраторов.".into());
            }
            let id: i64 = text
                .trim()
                .parse()
                .map_err(|_| "Нужен числовой Telegram ID.".to_owned())?;
            if load(c, id).await.map_err(|e| e.to_string())?.is_some() {
                return Ok((id, "Такой профиль уже есть".into()));
            }
            c.rt.db
                .run(move |db| store::save_profile(db, &Profile::new(id)))
                .await
                .map_err(|e| e.to_string())?;
            tracing::info!(
                owner = id,
                by = c.user.telegram_id,
                "профиль секретаря создан из меню"
            );
            Ok((
                id,
                "Профиль создан. Включи его, когда владелец подключит бота в Telegram для бизнеса"
                    .into(),
            ))
        }
    }
}
