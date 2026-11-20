//! Разделы «Промпт» и «Генерация» админки. Шаблоны и история промпта — в тех же файлах,
//! что у десктопа (`system_prompt_templates.json`, `system_prompt_history.json`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use snapmatch_core::settings::{Settings, SettingsStore};

use super::theme::{Kind, Theme};
use super::{Screen, nav};
use crate::format::escape;

/// Сколько версий промпта хранить (как `HISTORY_LIMIT` десктопа).
pub const HISTORY_LIMIT: usize = 15;

/// Доступные плейсхолдеры с описанием (как `get_available_placeholders`).
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    (
        "model_name",
        "название модели (или «Имя модели» из настроек)",
    ),
    ("bot_name", "имя бота, как его видят пользователи"),
    ("user_name", "имя собеседника из Telegram"),
    ("user_id", "Telegram ID собеседника"),
    ("chat_id", "ID чата"),
    ("chat_type", "тип чата: private / group / supergroup"),
    ("chat_title", "название группы"),
    ("char", "персонаж ассистента (Assistant)"),
    ("user", "персонаж пользователя (User)"),
    ("date", "дата, ГГГГ-ММ-ДД"),
    ("time", "время, ЧЧ:ММ:СС"),
    ("datetime", "дата и время"),
    ("pending_requests", "сколько запросов ждёт в очереди"),
];

/// Плейсхолдеры секретаря тоже допустимы в общем промпте (их просто нечем заменить).
const SECRETARY_PLACEHOLDERS: [&str; 5] = [
    "owner_name",
    "owner_id",
    "counterparty_name",
    "counterparty_id",
    "secretary_chat_id",
];

#[expect(clippy::expect_used, reason = "константный шаблон")]
static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{\s*(\w+)\s*\}\}").expect("шаблон"));

/// Неизвестные плейсхолдеры в тексте (опечатки вроде `{{usr_name}}`).
pub fn unknown_placeholders(text: &str) -> Vec<String> {
    let mut out: Vec<String> = PLACEHOLDER
        .captures_iter(text)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
        .filter(|k| {
            !PLACEHOLDERS.iter().any(|(p, _)| p == k)
                && !SECRETARY_PLACEHOLDERS.contains(&k.as_str())
        })
        .collect();
    out.dedup();
    out
}

pub fn now_stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Новый промпт: старый уходит в историю, время сохранения обновляется.
pub fn save_prompt(store: &SettingsStore, text: &str) -> anyhow::Result<Settings> {
    let (mut settings, _) = store.load()?;
    let text = text.trim().to_owned();
    if settings.system_prompt != text {
        let mut history = store.load_prompt_history();
        let previous = settings.system_prompt.trim_end().to_owned();
        if !previous.is_empty()
            && history
                .last()
                .and_then(|h| h.get("text"))
                .and_then(Value::as_str)
                != Some(previous.as_str())
        {
            history.push(json!({"text": previous, "saved_at": now_stamp()}));
            let skip = history.len().saturating_sub(HISTORY_LIMIT);
            store.save_prompt_history(&history[skip..])?;
        }
        settings.system_prompt = text;
        settings
            .extra
            .insert("system_prompt_updated_at".into(), json!(now_stamp()));
        store.save(&settings)?;
    }
    Ok(settings)
}

fn short(text: &str, n: usize) -> String {
    let one_line = text.replace('\n', " ");
    if one_line.chars().count() <= n {
        one_line
    } else {
        format!("{}…", one_line.chars().take(n).collect::<String>())
    }
}

pub(super) fn prompt_screen(t: &Theme, settings: &Settings) -> Screen {
    let prompt = settings.system_prompt.trim();
    let mut lines = vec![format!("{} <b>Системный промпт</b>", t.icon("settings"))];
    if prompt.is_empty() {
        lines.push("Сейчас выключен: модель отвечает без инструкций.".into());
    } else {
        let saved = settings
            .extra
            .get("system_prompt_updated_at")
            .and_then(Value::as_str)
            .unwrap_or("неизвестно когда");
        lines.push(format!(
            "{} символов · сохранён {saved}",
            prompt.chars().count()
        ));
        let body: String = prompt.chars().take(3000).collect();
        let more = if prompt.chars().count() > 3000 {
            "\n…"
        } else {
            ""
        };
        lines.push(format!(
            "<blockquote expandable>{}{more}</blockquote>",
            escape(&body)
        ));
        let unknown = unknown_placeholders(prompt);
        if !unknown.is_empty() {
            lines.push(format!(
                "{} Эти плейсхолдеры бот не знает и оставит как есть: {}.",
                t.icon("warning"),
                unknown
                    .iter()
                    .map(|u| format!("<code>{{{{{}}}}}</code>", escape(u)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let mut rows = vec![
        vec![t.button("", "Изменить", "menu:prompt:edit", Kind::Primary)],
        vec![
            t.button("", "Шаблоны", "menu:prompt:templates", Kind::Plain),
            t.button(
                "history",
                "Прошлые версии",
                "menu:prompt:history",
                Kind::Plain,
            ),
        ],
        vec![t.button("", "Плейсхолдеры", "menu:prompt:placeholders", Kind::Plain)],
    ];
    if !prompt.is_empty() {
        rows.push(vec![t.button(
            "off",
            "Выключить промпт",
            "menu:prompt:clear_confirm",
            Kind::Danger,
        )]);
    }
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

pub(super) fn edit_screen(t: &Theme) -> Screen {
    Screen {
        text: format!(
            "{} <b>Новый промпт</b>\nПришли текст следующим сообщением (до 4096 символов, это лимит Telegram). Текущий уйдёт в «Прошлые версии».\nПлейсхолдеры вида <code>{{{{user_name}}}}</code> подставятся сами.",
            t.icon("settings")
        ),
        rows: vec![vec![t.button(
            "",
            "Отмена",
            "menu:prompt:open",
            Kind::Plain,
        )]],
    }
}

pub(super) fn templates_screen(t: &Theme, templates: &[Value], current: &str) -> Screen {
    let mut lines = vec![format!(
        "{} <b>Шаблоны промпта</b> · {}",
        t.icon("settings"),
        templates.len()
    )];
    if templates.is_empty() {
        lines.push(
            "Шаблонов пока нет. Сохрани текущий промпт как шаблон, чтобы вернуться к нему позже."
                .into(),
        );
    }
    let mut rows: Vec<Vec<_>> = templates
        .iter()
        .enumerate()
        .map(|(i, tpl)| {
            let name = tpl
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Без имени");
            let is_current =
                tpl.get("text").and_then(Value::as_str).map(str::trim) == Some(current.trim());
            vec![
                t.button(
                    if is_current { "on" } else { "" },
                    &short(name, 24),
                    format!("menu:prompt:tpl_apply:{i}"),
                    if is_current {
                        Kind::Positive
                    } else {
                        Kind::Plain
                    },
                ),
                t.button(
                    "",
                    "🗑",
                    format!("menu:prompt:tpl_del_confirm:{i}"),
                    Kind::Plain,
                ),
            ]
        })
        .collect();
    if !current.trim().is_empty() {
        rows.push(vec![t.button(
            "",
            "Сохранить текущий как шаблон",
            "menu:prompt:tpl_save",
            Kind::Primary,
        )]);
    }
    rows.push(nav(t, "menu:prompt:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

pub(super) fn template_name_screen(t: &Theme) -> Screen {
    Screen {
        text: format!(
            "{} <b>Новый шаблон</b>\nКак его назвать? Пришли название следующим сообщением.",
            t.icon("settings")
        ),
        rows: vec![vec![t.button(
            "",
            "Отмена",
            "menu:prompt:templates",
            Kind::Plain,
        )]],
    }
}

pub(super) fn history_screen(t: &Theme, history: &[Value]) -> Screen {
    let mut lines = vec![format!("{} <b>Прошлые версии</b>", t.icon("history"))];
    if history.is_empty() {
        lines.push("Прошлых версий нет. Они появятся после первой смены промпта.".into());
    }
    let rows: Vec<Vec<_>> = history
        .iter()
        .enumerate()
        .rev()
        .map(|(i, h)| {
            let when = h.get("saved_at").and_then(Value::as_str).unwrap_or("");
            let text = h.get("text").and_then(Value::as_str).unwrap_or("");
            vec![t.button(
                "",
                &format!("{} · {}", when.get(..16).unwrap_or(when), short(text, 22)),
                format!("menu:prompt:restore:{i}"),
                Kind::Plain,
            )]
        })
        .chain(std::iter::once(nav(t, "menu:prompt:open")))
        .collect();
    if !history.is_empty() {
        lines.push(
            "Нажми на версию, чтобы вернуть её. Текущий промпт тоже сохранится в истории.".into(),
        );
    }
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

pub(super) fn placeholders_screen(t: &Theme) -> Screen {
    let mut lines = vec![
        format!(
            "{} <b>Плейсхолдеры</b>\nВставь в промпт, и бот подставит значение при каждом ответе.",
            t.icon("settings")
        ),
        String::new(),
    ];
    lines.extend(
        PLACEHOLDERS
            .iter()
            .map(|(k, d)| format!("<code>{{{{{k}}}}}</code> — {d}")),
    );
    Screen {
        text: lines.join("\n"),
        rows: vec![nav(t, "menu:prompt:open")],
    }
}

// ── генерация ───────────────────────────────────────────────────────────

/// Числовой параметр генерации: ключ, название, подсказка, диапазон, целое ли.
#[derive(Debug)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub min: f64,
    pub max: f64,
    pub integer: bool,
}

pub const PARAMS: &[Param] = &[
    Param {
        key: "temperature",
        label: "Температура",
        hint: "0 — точно и предсказуемо, 1 — живее, 2 — очень свободно",
        min: 0.0,
        max: 2.0,
        integer: false,
    },
    Param {
        key: "top_p",
        label: "Top P",
        hint: "доля самых вероятных слов, из которых выбирает модель (обычно 0.9–1)",
        min: 0.0,
        max: 1.0,
        integer: false,
    },
    Param {
        key: "max_tokens",
        label: "Длина ответа",
        hint: "максимум токенов в ответе; 0 — сколько разрешит модель",
        min: 0.0,
        max: 1_000_000.0,
        integer: true,
    },
    Param {
        key: "presence_penalty",
        label: "Штраф за повтор тем",
        hint: "от -2 до 2; больше — чаще новые темы",
        min: -2.0,
        max: 2.0,
        integer: false,
    },
    Param {
        key: "frequency_penalty",
        label: "Штраф за повтор слов",
        hint: "от -2 до 2; больше — меньше повторяющихся слов",
        min: -2.0,
        max: 2.0,
        integer: false,
    },
    Param {
        key: "default_context_length",
        label: "Окно по умолчанию",
        hint: "размер контекста для моделей, где он не указан, в токенах",
        min: 256.0,
        max: 10_000_000.0,
        integer: true,
    },
];

pub fn param(key: &str) -> Option<&'static Param> {
    PARAMS.iter().find(|p| p.key == key)
}

#[expect(clippy::cast_precision_loss, reason = "значения настроек малы")]
pub fn param_value(s: &Settings, key: &str) -> f64 {
    match key {
        "temperature" => s.temperature,
        "top_p" => s.top_p,
        "max_tokens" => s.max_tokens as f64,
        "presence_penalty" => s.presence_penalty,
        "frequency_penalty" => s.frequency_penalty,
        "default_context_length" => f64::from(s.default_context_length),
        _ => 0.0,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "значение проверено по диапазону"
)]
pub fn set_param(s: &mut Settings, key: &str, v: f64) {
    match key {
        "temperature" => s.temperature = v,
        "top_p" => s.top_p = v,
        "max_tokens" => s.max_tokens = v as i64,
        "presence_penalty" => s.presence_penalty = v,
        "frequency_penalty" => s.frequency_penalty = v,
        "default_context_length" => s.default_context_length = v as u32,
        _ => {}
    }
}

/// Разбор числа от пользователя: запятая как точка, проверка диапазона и целости.
pub fn parse_param(p: &Param, text: &str) -> Result<f64, String> {
    let v: f64 = text.trim().replace(',', ".").parse().map_err(|_| {
        format!(
            "Это не число. Нужно от {} до {}.",
            fmt(p.min, p.integer),
            fmt(p.max, p.integer)
        )
    })?;
    if !(p.min..=p.max).contains(&v) {
        return Err(format!(
            "Нужно от {} до {}.",
            fmt(p.min, p.integer),
            fmt(p.max, p.integer)
        ));
    }
    if p.integer && v.fract() != 0.0 {
        return Err("Нужно целое число.".into());
    }
    Ok(v)
}

pub fn fmt(v: f64, integer: bool) -> String {
    if integer {
        format!("{v:.0}")
    } else {
        format!("{v}").replace('.', ",")
    }
}

pub(super) fn generation_screen(t: &Theme, s: &Settings) -> Screen {
    let mut lines = vec![
        format!(
            "{} <b>Генерация</b>\nНажми на параметр, чтобы поменять. Действует со следующего ответа.",
            t.icon("models")
        ),
        String::new(),
    ];
    let mut rows = Vec::new();
    for p in PARAMS {
        let v = param_value(s, p.key);
        let shown = if p.key == "max_tokens" && v == 0.0 {
            "авто".into()
        } else {
            fmt(v, p.integer)
        };
        lines.push(format!("{}: <b>{shown}</b>", p.label));
        rows.push(vec![t.button(
            "",
            &format!("{}: {shown}", p.label),
            format!("menu:gen:set:{}", p.key),
            Kind::Plain,
        )]);
    }
    rows.push(nav(t, "menu:root:open"));
    Screen {
        text: lines.join("\n"),
        rows,
    }
}

pub(super) fn param_input_screen(t: &Theme, p: &Param, current: f64) -> Screen {
    Screen {
        text: format!(
            "{} <b>{}</b>\n{}\nСейчас: <b>{}</b>. Пришли новое значение числом.",
            t.icon("models"),
            p.label,
            escape(p.hint),
            fmt(current, p.integer)
        ),
        rows: vec![vec![t.button("", "Отмена", "menu:gen:open", Kind::Plain)]],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapmatch_core::paths::DataDir;

    #[test]
    fn unknown_placeholders_found() {
        assert_eq!(
            unknown_placeholders(
                "{{user_name}} {{usr_name}} {{ date }} {{owner_name}} {{usr_name}}"
            ),
            vec!["usr_name"]
        );
    }

    #[test]
    fn param_parsing() {
        let temp = param("temperature").unwrap();
        assert_eq!(parse_param(temp, "0,7"), Ok(0.7));
        assert!(parse_param(temp, "3").is_err());
        assert!(parse_param(temp, "горячо").is_err());
        let mt = param("max_tokens").unwrap();
        assert_eq!(parse_param(mt, "2048"), Ok(2048.0));
        assert_eq!(parse_param(mt, "1.5"), Err("Нужно целое число.".into()));
    }

    #[test]
    fn prompt_history_keeps_previous_versions() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::open(DataDir::at(dir.path())).unwrap();
        store.load().unwrap();
        save_prompt(&store, "первый").unwrap();
        save_prompt(&store, "второй").unwrap();
        save_prompt(&store, "второй").unwrap();
        let s = save_prompt(&store, "третий").unwrap();
        assert_eq!(s.system_prompt, "третий");
        let history: Vec<String> = store
            .load_prompt_history()
            .iter()
            .map(|h| h["text"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(history, ["первый", "второй"]);
        assert!(s.extra.contains_key("system_prompt_updated_at"));
        for i in 0..20 {
            save_prompt(&store, &format!("v{i}")).unwrap();
        }
        assert_eq!(store.load_prompt_history().len(), HISTORY_LIMIT);
    }
}
