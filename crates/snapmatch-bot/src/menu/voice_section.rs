//! Раздел «Голос»: распознавание голосовых и кружочков.
//!
//! Ключи API вводятся только в личке с ботом; сообщение с ключом бот сразу удаляет,
//! а в меню показывает только маску.

use snapmatch_core::settings::Settings;
use snapmatch_core::store::voice::{self as store, Stats, Transcription};
use snapmatch_telegram::types::InlineKeyboardButton;
use snapmatch_voice::Engine;

use super::theme::{Kind, Theme, ago};
use super::{Ctx, Screen, nav, on_off, show};
use crate::format::escape;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Key,
    Url,
    Model,
}

impl Input {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "key" => Self::Key,
            "url" => Self::Url,
            "model" => Self::Model,
            _ => return None,
        })
    }
}

fn engine(s: &Settings) -> Option<Engine> {
    Engine::parse(&s.stt_engine)
}

/// `sk-…abcd` — достаточно, чтобы узнать ключ, и бесполезно для кражи.
pub(super) fn mask(key: &str) -> String {
    let key = key.trim();
    let n = key.chars().count();
    if n == 0 {
        "не задан".into()
    } else if n <= 8 {
        "••••".into()
    } else {
        let head: String = key.chars().take(3).collect();
        let tail: String = key.chars().skip(n - 4).collect();
        format!("{head}…{tail}")
    }
}

fn current_key(s: &Settings, e: Engine) -> &str {
    match e {
        Engine::OpenAi => s.stt_openai_key.expose(),
        Engine::Groq => s.stt_groq_key.expose(),
        Engine::Custom => s.stt_custom_key.expose(),
    }
}

fn current_model(s: &Settings, e: Engine) -> &str {
    match e {
        Engine::OpenAi => &s.stt_openai_model,
        Engine::Groq => &s.stt_groq_model,
        Engine::Custom => &s.stt_custom_model,
    }
}

fn screen(c: &Ctx<'_>, t: &Theme, stats: &Stats) -> Screen {
    let s = &c.settings;
    let mut lines = vec![
        format!(
            "{} <b>Голос</b> · {}",
            t.icon("voice"),
            on_off(t, s.stt_enabled)
        ),
        "Голосовые и кружочки превращаются в текст и идут модели как обычные сообщения.".into(),
        String::new(),
    ];
    let e = engine(s);
    match e {
        Some(e) => lines.push(format!("Движок: <b>{}</b>", e.label())),
        None => lines.push(format!("Движок: <code>{}</code>", escape(&s.stt_engine))),
    }
    match c.rt.voice.check(s) {
        Ok(where_to) => lines.push(format!(
            "{} Готов: <code>{}</code>",
            t.icon("on"),
            escape(&where_to)
        )),
        Err(problem) => lines.push(format!("{} {}", t.icon("warning"), escape(&problem))),
    }
    if let Some(e) = e {
        lines.push(format!(
            "Ключ: <code>{}</code>",
            escape(&mask(current_key(s, e)))
        ));
        if e == Engine::Custom {
            lines.push(
                "Подойдёт сервер с OpenAI-совместимым API, например whisper.cpp или faster-whisper на этом компьютере. Ключ не обязателен."
                    .into(),
            );
        }
    }
    lines.push(format!(
        "{} Помечать в истории как [Голосовое] / [Кружочек]",
        on_off(t, s.stt_annotate)
    ));
    lines.push(String::new());
    if stats.total == 0 {
        lines.push("Расшифровок пока не было.".into());
    } else {
        lines.push(format!(
            "Расшифровок: {} · удачных {} · без речи {} · ошибок {}",
            stats.total, stats.ok, stats.empty, stats.error
        ));
        lines.push(format!(
            "Голосовых {} · кружочков {} · {} мин речи",
            stats.voice,
            stats.video_note,
            (stats.duration_sec / 60.0).round()
        ));
    }

    let mut rows: Vec<Vec<InlineKeyboardButton>> = vec![vec![t.button(
        if s.stt_enabled { "on" } else { "off" },
        if s.stt_enabled {
            "Распознавание включено"
        } else {
            "Распознавание выключено"
        },
        "menu:voice:toggle",
        if s.stt_enabled {
            Kind::Positive
        } else {
            Kind::Plain
        },
    )]];
    rows.push(
        Engine::ALL
            .iter()
            .map(|x| {
                let active = e == Some(*x);
                let label = match x {
                    Engine::Custom => "Свой сервер",
                    other => other.label(),
                };
                t.button(
                    "",
                    label,
                    format!("menu:voice:engine:{}", x.key()),
                    if active { Kind::Primary } else { Kind::Plain },
                )
            })
            .collect(),
    );
    if let Some(e) = e {
        let mut row = vec![t.button("", "Ключ", "menu:voice:input:key", Kind::Plain)];
        if e == Engine::Custom {
            row.push(t.button("", "Адрес", "menu:voice:input:url", Kind::Plain));
        }
        row.push(t.button("", "Модель", "menu:voice:input:model", Kind::Plain));
        rows.push(row);
    }
    rows.push(vec![t.button(
        if s.stt_annotate { "on" } else { "off" },
        "Пометка в истории",
        "menu:voice:annotate",
        if s.stt_annotate {
            Kind::Positive
        } else {
            Kind::Plain
        },
    )]);
    rows.push(vec![t.button(
        "history",
        "Последние расшифровки",
        "menu:voice:history",
        Kind::Plain,
    )]);
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

fn history_screen(t: &Theme, list: &[Transcription]) -> Screen {
    let mut lines = vec![
        format!("{} <b>Последние расшифровки</b>", t.icon("voice")),
        String::new(),
    ];
    if list.is_empty() {
        lines.push("Пока пусто.".into());
    }
    for x in list {
        let icon = match x.status.as_str() {
            "ok" => "✅",
            "empty" => "🔇",
            _ => "❌",
        };
        let kind = if x.media_type == "video_note" {
            "кружочек"
        } else {
            "голосовое"
        };
        let who = x
            .author_username
            .as_ref()
            .map(|u| format!("@{u}"))
            .or_else(|| x.author_telegram_id.map(|i| i.to_string()))
            .unwrap_or_default();
        lines.push(format!(
            "{icon} {kind} · {} · {}",
            escape(&who),
            ago(x.created_at.as_deref(), false)
        ));
        let body = if x.status == "error" {
            &x.error
        } else {
            &x.text
        };
        let body: String = body.chars().take(160).collect();
        if !body.is_empty() {
            lines.push(format!("<blockquote>{}</blockquote>", escape(&body)));
        }
    }
    Screen {
        text: lines.join("\n"),
        rows: vec![
            vec![t.button(
                "trash",
                "Очистить историю",
                "menu:voice:clear_confirm",
                Kind::Danger,
            )],
            nav(t, "menu:voice:open"),
        ],
    }
}

fn input_screen(t: &Theme, what: Input, s: &Settings) -> Screen {
    let e = engine(s).unwrap_or(Engine::Custom);
    let text = match what {
        Input::Key => format!(
            "{} <b>Ключ для «{}»</b>\nПришли ключ ответным сообщением. Я сразу удалю его из чата и сохраню в зашифрованном виде.{}",
            t.icon("settings"),
            e.label(),
            if e == Engine::Custom {
                "\nСвоему серверу ключ обычно не нужен; Чтобы убрать ключ, пришли «-»."
            } else {
                ""
            }
        ),
        Input::Url => format!(
            "{} <b>Адрес своего сервера</b>\nСейчас: <code>{}</code>\nНапример: <code>http://localhost:8000/v1</code>",
            t.icon("settings"),
            escape(&s.stt_custom_base_url)
        ),
        Input::Model => format!(
            "{} <b>Модель распознавания</b>\nСейчас: <code>{}</code>\nНапример: <code>{}</code>",
            t.icon("settings"),
            escape(current_model(s, e)),
            match e {
                Engine::OpenAi => "gpt-transcribe",
                Engine::Groq => "whisper-large-v3-turbo",
                Engine::Custom => "whisper-1",
            }
        ),
    };
    Screen {
        text,
        rows: vec![vec![t.button(
            "back",
            "Отмена",
            "menu:voice:open",
            Kind::Plain,
        )]],
    }
}

/// Применить введённое значение. `Ok` — что сказать, `Err` — почему не подошло.
pub(super) fn apply_input(c: &Ctx<'_>, what: Input, text: &str) -> Result<String, String> {
    let value = text.trim().to_owned();
    let e = engine(&c.settings).unwrap_or(Engine::Custom);
    match what {
        Input::Key => {
            let clear = value == "-";
            if value.is_empty() || (clear && e != Engine::Custom) {
                return Err("Ключ пустой.".into());
            }
            if value.chars().any(char::is_whitespace) {
                return Err("В ключе не должно быть пробелов.".into());
            }
            let key = if clear { String::new() } else { value };
            let masked = mask(&key);
            c.rt.update_settings(move |s| {
                let slot = match e {
                    Engine::OpenAi => &mut s.stt_openai_key,
                    Engine::Groq => &mut s.stt_groq_key,
                    Engine::Custom => &mut s.stt_custom_key,
                };
                *slot = snapmatch_core::secret::Secret::new(key);
            })
            .map_err(|err| err.to_string())?;
            Ok(format!("Ключ сохранён: {masked}"))
        }
        Input::Url => {
            if !value.starts_with("http://") && !value.starts_with("https://") {
                return Err("Адрес должен начинаться с http:// или https://.".into());
            }
            c.rt.update_settings(move |s| {
                s.stt_custom_base_url = value.trim_end_matches('/').to_owned()
            })
            .map_err(|err| err.to_string())?;
            Ok("Адрес сохранён".into())
        }
        Input::Model => {
            if value.is_empty() || value.len() > 120 {
                return Err("Нужно имя модели.".into());
            }
            c.rt.update_settings(move |s| match e {
                Engine::OpenAi => s.stt_openai_model = value,
                Engine::Groq => s.stt_groq_model = value,
                Engine::Custom => s.stt_custom_model = value,
            })
            .map_err(|err| err.to_string())?;
            Ok("Модель сохранена".into())
        }
    }
}

pub(super) async fn show_main(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    reply_to: Option<i64>,
) -> anyhow::Result<Option<i64>> {
    let stats = c.rt.db.run(|db| store::stats(db)).await?;
    Ok(show(c, chat_id, edit, reply_to, |c, t| screen(c, t, &stats)).await?)
}

/// Кнопки раздела: (всплывашка, ждём ли ввод).
pub(super) async fn route(
    c: &Ctx<'_>,
    chat_id: i64,
    edit: Option<i64>,
    action: &str,
    arg: &str,
) -> anyhow::Result<(Option<String>, Option<Input>)> {
    let toast = match action {
        "toggle" => {
            let s = c.rt.update_settings(|s| s.stt_enabled = !s.stt_enabled)?;
            Some(
                if s.stt_enabled {
                    "Распознавание включено"
                } else {
                    "Распознавание выключено"
                }
                .to_owned(),
            )
        }
        "annotate" => {
            c.rt.update_settings(|s| s.stt_annotate = !s.stt_annotate)?;
            None
        }
        "engine" => {
            let Some(e) = Engine::parse(arg) else {
                return Ok((Some("Неизвестный движок".into()), None));
            };
            c.rt.update_settings(move |s| s.stt_engine = e.key().to_owned())?;
            Some(format!("Движок: {}", e.label()))
        }
        "input" => {
            let Some(what) = Input::parse(arg) else {
                return Ok((None, None));
            };
            if what == Input::Key && c.group {
                return Ok((Some("Ключи вводятся только в личке с ботом.".into()), None));
            }
            show(c, chat_id, edit, None, |c, t| {
                input_screen(t, what, &c.settings)
            })
            .await?;
            return Ok((None, Some(what)));
        }
        "history" => {
            let list = c.rt.db.run(|db| store::recent(db, 8, None)).await?;
            show(c, chat_id, edit, None, |_, t| history_screen(t, &list)).await?;
            return Ok((None, None));
        }
        "clear_confirm" => {
            show(c, chat_id, edit, None, |_, t| Screen {
                text: format!(
                    "{} <b>Очистить историю расшифровок?</b>\nТексты в истории сообщений останутся.",
                    t.icon("warning")
                ),
                rows: vec![vec![
                    t.button("", "Да, очистить", "menu:voice:clear", Kind::Danger),
                    t.button("", "Отмена", "menu:voice:history", Kind::Plain),
                ]],
            })
            .await?;
            return Ok((None, None));
        }
        "clear" => {
            let n = c.rt.db.run(|db| store::clear(db)).await?;
            tracing::info!(
                deleted = n,
                by = c.user.telegram_id,
                "история расшифровок очищена из меню"
            );
            Some(format!("Удалено: {n}"))
        }
        _ => None,
    };
    let c = c.fresh();
    show_main(&c, chat_id, edit, None).await?;
    Ok((toast, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keys() {
        assert_eq!(mask(""), "не задан");
        assert_eq!(mask("short"), "••••");
        assert_eq!(mask("sk-proj-1234567890abcd"), "sk-…abcd");
    }
}
