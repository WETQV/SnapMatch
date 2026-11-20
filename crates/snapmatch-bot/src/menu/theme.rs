//! Оформление меню: иконки-слоты (обычный эмодзи или кастомный, в том числе анимированный,
//! если у владельца бота Telegram Premium), цвет кнопок по смыслу. См. `docs/rust/TG_ADMIN_PANEL.md`.

use std::collections::HashMap;

use snapmatch_core::settings::TelegramMenu;
use snapmatch_telegram::types::{ButtonStyle, InlineKeyboardButton};

use crate::format::escape;

/// Слоты иконок: ключ (совместим с `telegram_menu.custom_emoji_ids` 1.0.x) и обычный эмодзи.
pub const SLOTS: &[(&str, &str, &str)] = &[
    ("greet", "✨", "Приветствие"),
    ("home", "🏠", "Главное меню"),
    ("back", "◀️", "Назад"),
    ("status", "📊", "Сводка"),
    ("history", "🧾", "История"),
    ("models", "🧠", "Модели"),
    ("users", "👥", "Пользователи"),
    ("mcp", "🧩", "MCP"),
    ("voice", "🎙️", "Голос"),
    ("secretaries", "🪪", "Секретари"),
    ("logs", "📜", "Журнал"),
    ("settings", "⚙️", "Настройки"),
    ("appearance", "🎨", "Оформление"),
    ("pause", "⏸", "Пауза"),
    ("resume", "▶️", "Продолжить"),
    ("reload", "🔄", "Перезагрузка"),
    ("on", "✅", "Включено"),
    ("off", "⭕", "Выключено"),
    ("warning", "⚠️", "Предупреждение"),
    ("trash", "🧹", "Очистка"),
    ("user", "👤", "Пользователь"),
    ("search", "🔎", "Поиск"),
    ("next", "▶️", "Дальше"),
    ("up", "⬆️", "Выше"),
    ("down", "⬇️", "Ниже"),
    ("ban", "🚫", "Блокировка"),
];

/// Смысл кнопки → цвет.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Главное действие экрана — синий.
    Primary,
    /// Включить, подтвердить — зелёный.
    Positive,
    /// Опасное — красный.
    Danger,
    Plain,
}

#[derive(Debug, Clone, Default)]
pub struct Theme {
    pub colored: bool,
    /// slot → custom_emoji_id
    pub custom: HashMap<String, String>,
}

impl Theme {
    pub fn from_settings(menu: &TelegramMenu, custom_allowed: bool) -> Self {
        let custom = if custom_allowed && menu.colored_buttons_enabled {
            menu.custom_emoji_ids
                .iter()
                .filter_map(|(k, v)| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| (k.clone(), s.to_owned()))
                })
                .collect()
        } else {
            HashMap::new()
        };
        Self {
            colored: menu.colored_buttons_enabled,
            custom,
        }
    }

    /// Тема без кастомных эмодзи (если Telegram их отверг).
    #[must_use]
    pub fn plain(&self) -> Self {
        Self {
            colored: self.colored,
            custom: HashMap::new(),
        }
    }

    pub fn has_custom(&self) -> bool {
        !self.custom.is_empty()
    }

    pub fn fallback(slot: &str) -> &'static str {
        SLOTS
            .iter()
            .find(|(k, ..)| *k == slot)
            .map_or("•", |(_, e, _)| e)
    }

    /// Иконка в тексте (HTML): `<tg-emoji>` с обычным эмодзи внутри или просто эмодзи.
    pub fn icon(&self, slot: &str) -> String {
        let plain = Self::fallback(slot);
        match self.custom.get(slot) {
            Some(id) => format!("<tg-emoji emoji-id=\"{}\">{plain}</tg-emoji>", escape(id)),
            None => plain.to_owned(),
        }
    }

    /// Кнопка: кастомная иконка ставится через `icon_custom_emoji_id`, и тогда обычный
    /// эмодзи из текста убирается (в 1.0.x на кнопке было два эмодзи подряд).
    pub fn button(
        &self,
        slot: &str,
        text: &str,
        data: impl Into<String>,
        kind: Kind,
    ) -> InlineKeyboardButton {
        let custom = self.custom.get(slot).cloned();
        let label = if custom.is_some() || slot.is_empty() {
            text.to_owned()
        } else {
            format!("{} {text}", Self::fallback(slot))
        };
        let style = match (self.colored, kind) {
            (false, _) | (_, Kind::Plain) => None,
            (true, Kind::Primary) => Some(ButtonStyle::Primary),
            (true, Kind::Positive) => Some(ButtonStyle::Success),
            (true, Kind::Danger) => Some(ButtonStyle::Danger),
        };
        let mut b = InlineKeyboardButton::callback(label, data).styled(style);
        b.icon_custom_emoji_id = custom;
        b
    }
}

/// Полоска загрузки: `▰▰▱▱`.
pub fn bar(used: u32, total: u32, width: usize) -> String {
    let total = total.max(1);
    let filled = ((used.min(total) as usize * width) + total as usize / 2) / total as usize;
    format!("{}{}", "▰".repeat(filled), "▱".repeat(width - filled))
}

/// «3 ч 12 мин», «45 с».
pub fn duration(secs: u64) -> String {
    let (d, h, m, s) = (
        secs / 86_400,
        secs % 86_400 / 3600,
        secs % 3600 / 60,
        secs % 60,
    );
    match (d, h, m) {
        (0, 0, 0) => format!("{s} с"),
        (0, 0, m) => format!("{m} мин"),
        (0, h, m) => format!("{h} ч {m} мин"),
        (d, h, _) => format!("{d} дн {h} ч"),
    }
}

/// «5 мин назад», «вчера», «12 мар» для времени из базы (`local`: локальное или UTC).
pub fn ago(stamp: Option<&str>, local: bool) -> String {
    let Some(t) = stamp.and_then(snapmatch_core::store::parse_time) else {
        return "давно".into();
    };
    let now = if local {
        chrono::Local::now().naive_local()
    } else {
        chrono::Utc::now().naive_utc()
    };
    let mins = (now - t).num_minutes();
    match mins {
        i64::MIN..2 => "только что".into(),
        2..60 => format!("{mins} мин назад"),
        60..1440 => format!("{} ч назад", mins / 60),
        1440..2880 => "вчера".into(),
        _ => {
            const MONTHS: [&str; 12] = [
                "янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
            ];
            use chrono::Datelike as _;
            format!("{} {}", t.day(), MONTHS[t.month0() as usize])
        }
    }
}

/// «61 тыс.», «1,2 млн».
pub fn compact(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{} тыс.", n / 1000),
        _ => format!("{:.1} млн", n as f64 / 1e6).replace('.', ","),
    }
}

/// Сопоставление эмодзи пака со слотами по базовому эмодзи (`📊` → `status`).
/// Сравнение без вариационного селектора U+FE0F.
pub fn match_pack(stickers: &[(String, String)]) -> HashMap<String, String> {
    let norm = |s: &str| s.replace('\u{fe0f}', "");
    SLOTS
        .iter()
        .filter_map(|(slot, emoji, _)| {
            stickers
                .iter()
                .find(|(e, _)| norm(e) == norm(emoji))
                .map(|(_, id)| ((*slot).to_owned(), id.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_without_double_emoji() {
        let mut t = Theme {
            colored: true,
            custom: HashMap::new(),
        };
        let b = t.button("models", "Модели", "menu:models:open", Kind::Primary);
        assert_eq!(b.text, "🧠 Модели");
        assert_eq!(b.style, Some(ButtonStyle::Primary));
        t.custom.insert("models".into(), "123".into());
        let b = t.button("models", "Модели", "x", Kind::Plain);
        assert_eq!(
            (b.text.as_str(), b.icon_custom_emoji_id.as_deref(), b.style),
            ("Модели", Some("123"), None)
        );
        assert_eq!(t.icon("models"), "<tg-emoji emoji-id=\"123\">🧠</tg-emoji>");
        assert_eq!(t.plain().icon("models"), "🧠");
    }

    #[test]
    fn helpers() {
        assert_eq!(bar(2, 4, 4), "▰▰▱▱");
        assert_eq!(bar(0, 1, 4), "▱▱▱▱");
        assert_eq!(bar(9, 4, 4), "▰▰▰▰");
        assert_eq!(duration(11_520), "3 ч 12 мин");
        assert_eq!(duration(45), "45 с");
        assert_eq!(compact(61_234), "61 тыс.");
        assert_eq!(compact(1_250_000), "1,2 млн");
        let m = match_pack(&[
            ("📊".into(), "1".into()),
            ("⚙".into(), "2".into()),
            ("🐱".into(), "3".into()),
        ]);
        assert_eq!(
            (
                m.get("status").map(String::as_str),
                m.get("settings").map(String::as_str),
                m.len()
            ),
            (Some("1"), Some("2"), 2)
        );
    }
}
