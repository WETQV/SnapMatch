//! Раздел «Группы»: список групп, карточка, блокировка, сброс. Старые кнопки
//! `menu:group:*` (меню внутри группы в 1.0.x) ведут в карточку текущей группы.

use snapmatch_core::store::messages::{self as msgs, GroupChat};
use snapmatch_telegram::types::InlineKeyboardButton;

use super::theme::{Kind, Theme, ago};
use super::{Ctx, Screen, confirm_screen, nav, on_off, show};
use crate::format::escape;

const PER_PAGE: usize = 6;

/// Общие правила для групп (ключи — как в настройках 1.0.x).
const GROUP_TOGGLES: &[(&str, &str)] = &[
    ("respond_only_on_mention", "Отвечать только по @"),
    ("reject_empty_mentions", "Просить текст к пустому @"),
    ("group_parallel_mode", "Несколько ответов сразу"),
];

fn title(g: &GroupChat) -> String {
    g.chat_title
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("Группа {}", g.chat_id))
}

fn list_screen(c: &Ctx<'_>, t: &Theme, groups: &[GroupChat], page: usize) -> Screen {
    let pages = groups.len().div_ceil(PER_PAGE).max(1);
    let page = page.min(pages - 1);
    let mut lines = vec![format!(
        "{} <b>Группы</b> · {}",
        t.icon("users"),
        groups.len()
    )];
    if groups.is_empty() {
        lines.push("Бота пока не добавили ни в одну группу.".into());
    }
    let mut rows: Vec<Vec<InlineKeyboardButton>> = groups
        .iter()
        .skip(page * PER_PAGE)
        .take(PER_PAGE)
        .map(|g| {
            let mark = if g.is_banned { "🚫 " } else { "" };
            let name: String = title(g).chars().take(26).collect();
            vec![t.button(
                "",
                &format!("{mark}{name} · {}", g.messages_count),
                format!("menu:groups:view:{}", g.chat_id),
                Kind::Plain,
            )]
        })
        .collect();
    if pages > 1 {
        lines.push(format!("Страница {} из {pages}", page + 1));
        let mut row = Vec::new();
        if page > 0 {
            row.push(t.button(
                "back",
                "Назад",
                format!("menu:groups:page:{}", page - 1),
                Kind::Plain,
            ));
        }
        if page + 1 < pages {
            row.push(t.button(
                "next",
                "Дальше",
                format!("menu:groups:page:{}", page + 1),
                Kind::Plain,
            ));
        }
        rows.push(row);
    }
    lines.push(String::new());
    lines.push("<b>Правила для всех групп</b>".into());
    for (key, label) in GROUP_TOGGLES {
        let v = super::toggle_value(&c.settings, key).unwrap_or(false);
        lines.push(format!("{} {label}", on_off(t, v)));
        rows.push(vec![t.button(
            if v { "on" } else { "off" },
            label,
            format!("menu:groups:toggle:{key}"),
            if v { Kind::Positive } else { Kind::Plain },
        )]);
    }
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn card_screen(t: &Theme, g: &GroupChat, back: &str) -> Screen {
    let id = g.chat_id;
    let mut lines = vec![
        format!("{} <b>{}</b>", t.icon("users"), escape(&title(g))),
        format!(
            "Сообщений в истории: {} · последняя активность {}",
            g.messages_count,
            ago(g.last_activity.as_deref(), false)
        ),
        format!(
            "ID: <code>{id}</code> · {}",
            if g.chat_type == "supergroup" {
                "супергруппа"
            } else {
                "группа"
            }
        ),
    ];
    if g.is_banned {
        lines.push(format!(
            "{} Заблокирована: бот здесь молчит.",
            t.icon("ban")
        ));
    }
    let ban = if g.is_banned {
        t.button(
            "on",
            "Разблокировать",
            format!("menu:groups:ban:{id}"),
            Kind::Positive,
        )
    } else {
        t.button(
            "ban",
            "Заблокировать",
            format!("menu:groups:ban_confirm:{id}"),
            Kind::Danger,
        )
    };
    Screen {
        text: lines.join("\n"),
        rows: vec![
            vec![ban],
            vec![t.button(
                "trash",
                "Забыть разговор с ботом",
                format!("menu:groups:reset_confirm:{id}"),
                Kind::Plain,
            )],
            vec![t.button(
                "trash",
                "Забыть всю историю",
                format!("menu:groups:wipe_confirm:{id}"),
                Kind::Danger,
            )],
            nav(t, back),
        ],
    }
}

async fn load_group(c: &Ctx<'_>, id: i64) -> anyhow::Result<Option<GroupChat>> {
    let list = c.rt.db.run(|db| msgs::groups(db, 500)).await?;
    if let Some(g) = list.into_iter().find(|g| g.chat_id == id) {
        return Ok(Some(g));
    }
    // Группа без сообщений не попадает в список с подсчётом — берём саму запись.
    c.rt.db.run(move |db| msgs::group(db, id)).await
}

/// Кнопки раздела. Возвращает текст всплывашки.
pub(super) async fn route(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    section: &str,
    action: &str,
    arg: &str,
) -> anyhow::Result<Option<String>> {
    // Кнопки меню внутри группы из 1.0.x (`menu:group:*`) относятся к текущему чату.
    let (action, arg) = match (section, action) {
        ("group", "toggle") => ("toggle", arg.to_owned()),
        ("group", "open") => ("view", chat_id.to_string()),
        ("group", "ban_toggle") => ("ban", chat_id.to_string()),
        ("group", other) => (other, chat_id.to_string()),
        (_, other) => (other, arg.to_owned()),
    };
    let back = if section == "group" {
        "menu:root:open"
    } else {
        "menu:groups:open"
    };
    let mut toast = None;

    match action {
        "toggle" if GROUP_TOGGLES.iter().any(|(k, _)| *k == arg) => {
            let key = arg.clone();
            c.rt.update_settings(move |s| super::flip(s, &key))?;
            toast = Some("Готово".to_owned());
            let c = c.fresh();
            let groups = c.rt.db.run(|db| msgs::groups(db, 500)).await?;
            show(&c, chat_id, edit, None, |c, t| {
                list_screen(c, t, &groups, 0)
            })
            .await?;
            return Ok(toast);
        }
        "open" | "page" | "toggle" => {
            let page = arg.parse().unwrap_or(0);
            let groups = c.rt.db.run(|db| msgs::groups(db, 500)).await?;
            show(c, chat_id, edit, None, |c, t| {
                list_screen(c, t, &groups, page)
            })
            .await?;
            return Ok(None);
        }
        _ => {}
    }

    let Ok(id) = arg.parse::<i64>() else {
        return Ok(Some("Некорректный ID группы.".into()));
    };
    let Some(group) = load_group(c, id).await? else {
        return Ok(Some("Группа не найдена.".into()));
    };
    match action {
        "ban_confirm" | "reset_confirm" | "wipe_confirm" => {
            let name = title(&group);
            let (question, yes, label) = match action {
                "ban_confirm" => (
                    format!("Заблокировать «{name}»?"),
                    format!("menu:groups:ban:{id}"),
                    "Да, заблокировать",
                ),
                "reset_confirm" => (
                    format!("Забыть разговор с ботом в «{name}»?"),
                    format!("menu:groups:reset:{id}"),
                    "Да, забыть",
                ),
                _ => (
                    format!("Забыть всю историю «{name}»?"),
                    format!("menu:groups:wipe:{id}"),
                    "Да, забыть всё",
                ),
            };
            let note = match action {
                "ban_confirm" => "Бот перестанет здесь отвечать, сообщения сохранять не будет.",
                "reset_confirm" => {
                    "Удалю обращения к боту и его ответы. Остальная переписка останется контекстом."
                }
                _ => "Удалю всё, что бот знает об этой группе. Отменить нельзя.",
            };
            let card = format!("menu:groups:view:{id}");
            show(c, chat_id, edit, None, |_, t| {
                let mut s = confirm_screen(t, &question, &yes, &card);
                s.text = format!("{} <b>{}</b>\n{note}", t.icon("warning"), escape(&question));
                s.rows = vec![vec![
                    t.button("", label, yes.clone(), Kind::Danger),
                    t.button("", "Отмена", card.clone(), Kind::Plain),
                ]];
                s
            })
            .await?;
            return Ok(None);
        }
        "ban" => {
            let banned = !group.is_banned;
            c.rt.db
                .run(move |db| msgs::set_group_banned(db, id, banned))
                .await?;
            tracing::info!(
                group = id,
                banned,
                by = c.user.telegram_id,
                "блокировка группы из меню"
            );
            toast = Some(
                if banned {
                    "Группа заблокирована"
                } else {
                    "Группа разблокирована"
                }
                .into(),
            );
        }
        "reset" | "wipe" => {
            let deleted = if action == "reset" {
                c.rt.clear_history(id, true, 0).await?
            } else {
                c.rt.wipe_chat(id).await?
            };
            toast = Some(format!("Удалено сообщений: {deleted}"));
        }
        _ => {}
    }
    let group = load_group(c, id).await?.unwrap_or(group);
    show(c, chat_id, edit, None, |_, t| card_screen(t, &group, back)).await?;
    Ok(toast)
}
