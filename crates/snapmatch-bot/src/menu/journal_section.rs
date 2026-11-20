//! Раздел «Журнал»: последние события бота (по умолчанию — только проблемы).

use snapmatch_telegram::types::InlineKeyboardButton;
use tracing::Level;

use super::theme::{Kind, Theme};
use super::{Screen, nav};
use crate::format::escape;
use crate::journal::{Entry, JOURNAL};

const PER_PAGE: usize = 8;

fn icon(e: &Entry) -> &'static str {
    match e.level {
        Level::ERROR => "🔴",
        Level::WARN => "🟡",
        _ => "⚪",
    }
}

pub(super) fn screen(t: &Theme, all: bool, page: usize) -> Screen {
    let entries = JOURNAL.recent(!all);
    let (errors, warnings) = JOURNAL.counts();
    let pages = entries.len().div_ceil(PER_PAGE).max(1);
    let page = page.min(pages - 1);
    let mut lines = vec![format!(
        "{} <b>Журнал</b> · {}",
        t.icon("logs"),
        if all {
            "все события"
        } else {
            "только проблемы"
        }
    )];
    lines.push(format!(
        "В памяти: ошибок {errors}, предупреждений {warnings}"
    ));
    lines.push(String::new());
    if entries.is_empty() {
        lines.push(
            if all {
                "Событий пока нет."
            } else {
                "Проблем нет — всё спокойно."
            }
            .into(),
        );
    }
    for e in entries.iter().skip(page * PER_PAGE).take(PER_PAGE) {
        let text: String = e.text.chars().take(220).collect();
        lines.push(format!(
            "{} <code>{} {}</code>\n{}",
            icon(e),
            e.date,
            e.time,
            escape(&text)
        ));
    }
    let mode = if all { "all" } else { "problems" };
    let mut rows: Vec<Vec<InlineKeyboardButton>> = Vec::new();
    if pages > 1 {
        lines.push(format!("\nСтраница {} из {pages} (новые сверху)", page + 1));
        let mut row = Vec::new();
        if page > 0 {
            row.push(t.button(
                "back",
                "Новее",
                format!("menu:logs:{mode}:{}", page - 1),
                Kind::Plain,
            ));
        }
        if page + 1 < pages {
            row.push(t.button(
                "next",
                "Старее",
                format!("menu:logs:{mode}:{}", page + 1),
                Kind::Plain,
            ));
        }
        rows.push(row);
    }
    rows.push(vec![
        t.button(
            "",
            "Только проблемы",
            "menu:logs:problems:0",
            if all { Kind::Plain } else { Kind::Primary },
        ),
        t.button(
            "",
            "Всё",
            "menu:logs:all:0",
            if all { Kind::Primary } else { Kind::Plain },
        ),
    ]);
    rows.push(vec![t.button(
        "reload",
        "Обновить",
        format!("menu:logs:{mode}:0"),
        Kind::Plain,
    )]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}
