//! Системный промпт: плейсхолдеры `{{name}}`. Порт `prepare_system_prompt`.

use std::sync::LazyLock;

use regex::{Captures, Regex};

#[expect(clippy::expect_used, reason = "константный шаблон")]
static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{\s*(\w+)\s*\}\}").expect("шаблон"));

/// Кто спрашивает (для `{{user_name}}`, `{{user_id}}`).
#[derive(Debug, Clone, Default)]
pub struct PromptUser {
    pub first_name: Option<String>,
    pub username: Option<String>,
    pub telegram_id: i64,
}

#[derive(Debug, Clone)]
pub struct PromptVars {
    pub model_id: String,
    /// `placeholder_defaults.model_name`: если задано, подменяет `{{model_name}}`.
    pub model_name_override: Option<String>,
    pub user: Option<PromptUser>,
    pub chat_id: Option<i64>,
    pub chat_type: Option<String>,
    pub chat_title: Option<String>,
    pub bot_name: Option<String>,
    pub pending_requests: Option<u64>,
    /// Дополнительные (например, секретаря): ключ без скобок или со скобками.
    pub extra: Vec<(String, String)>,
    pub now: chrono::NaiveDateTime,
}

impl PromptVars {
    pub fn new(model_id: impl Into<String>) -> Self {
        Self {
            model_id: model_id.into(),
            model_name_override: None,
            user: None,
            chat_id: None,
            chat_type: None,
            chat_title: None,
            bot_name: None,
            pending_requests: None,
            extra: Vec::new(),
            now: chrono::Local::now().naive_local(),
        }
    }

    fn lookup(&self, key: &str) -> Option<String> {
        if let Some((_, v)) = self
            .extra
            .iter()
            .rev()
            .find(|(k, _)| k.trim_matches(['{', '}']) == key)
        {
            return Some(v.clone());
        }
        Some(match key {
            "model_name" => self
                .model_name_override
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.model_id.clone()),
            "char" => "Assistant".into(),
            "user" => "User".into(),
            "date" => self.now.format("%Y-%m-%d").to_string(),
            "time" => self.now.format("%H:%M:%S").to_string(),
            "datetime" => self.now.format("%Y-%m-%d %H:%M:%S").to_string(),
            "user_name" => {
                // 1.0.x подставлял «None», если имени в профиле нет; берём username или «User».
                let u = self.user.as_ref()?;
                u.first_name
                    .clone()
                    .filter(|s| !s.is_empty())
                    .or_else(|| u.username.clone().filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| "User".into())
            }
            "user_id" => self.user.as_ref()?.telegram_id.to_string(),
            "chat_id" => self.chat_id.filter(|id| *id != 0)?.to_string(),
            "chat_type" => self.chat_type.clone().filter(|s| !s.is_empty())?,
            "chat_title" => self.chat_title.clone().filter(|s| !s.is_empty())?,
            "bot_name" => self
                .bot_name
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Assistant".into()),
            "pending_requests" => self.pending_requests?.to_string(),
            _ => return None,
        })
    }
}

/// Подставляет значения за один проход: подставленный текст с `{{…}}` повторно не раскрывается.
/// Пустой промпт → `None`. Неизвестные плейсхолдеры остаются как есть.
pub fn render(template: &str, vars: &PromptVars) -> Option<String> {
    if template.trim().is_empty() {
        return None;
    }
    Some(
        PLACEHOLDER
            .replace_all(template, |c: &Captures<'_>| {
                vars.lookup(&c[1]).unwrap_or_else(|| c[0].to_owned())
            })
            .into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_without_first_name_is_not_none() {
        let mut v = PromptVars::new("m");
        v.user = Some(PromptUser {
            first_name: None,
            username: Some("anya".into()),
            telegram_id: 1,
        });
        assert_eq!(render("{{user_name}}", &v).as_deref(), Some("anya"));
        v.user = Some(PromptUser::default());
        assert_eq!(render("{{user_name}}", &v).as_deref(), Some("User"));
    }

    #[test]
    fn dates_and_overrides() {
        let mut v = PromptVars::new("qwen");
        v.now = chrono::NaiveDate::from_ymd_opt(2026, 11, 20)
            .unwrap()
            .and_hms_opt(9, 5, 0)
            .unwrap();
        v.model_name_override = Some("Снап".into());
        v.bot_name = None;
        v.pending_requests = Some(3);
        assert_eq!(
            render(
                "{{model_name}} {{date}} {{time}} {{bot_name}} {{pending_requests}}",
                &v
            )
            .as_deref(),
            Some("Снап 2026-11-20 09:05:00 Assistant 3")
        );
    }
}
