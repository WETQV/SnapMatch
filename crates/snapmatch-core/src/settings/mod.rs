//! Настройки приложения (`config.json`).

mod model;
mod normalize;
mod store;

pub use model::*;
pub use normalize::{LEGACY_STT_REMOVAL_DAY, parse_settings};
pub use store::{ENCRYPTED_FIELDS, LoadReport, SettingsError, SettingsStore};

impl Settings {
    /// Проверка перед запуском бота. Тексты ошибок как в `validate_settings` 1.0.x.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let token = self.telegram_token.expose().trim();
        if token.is_empty() {
            errors.push("Telegram токен не указан".to_owned());
        } else if token.split(':').count() != 2 {
            errors.push("Неверный формат Telegram токена (должен быть: BOT_ID:TOKEN)".to_owned());
        }

        if self.models.is_empty() {
            errors.push("Не добавлено ни одной модели".to_owned());
            return errors;
        }
        let active: Vec<_> = self.models.iter().filter(|m| m.active).collect();
        if active.is_empty() {
            errors.push("Нет активных моделей".to_owned());
        }
        for (i, m) in active.iter().enumerate() {
            let n = i + 1;
            let id = m.id.trim();
            let base_url = m.base_url.trim();
            if id.is_empty() {
                errors.push(format!("Модель #{n}: не указан ID модели"));
            }
            if m.api_key.is_empty() {
                errors.push(format!("Модель #{n} ({id}): не указан API ключ"));
            }
            if base_url.is_empty() {
                errors.push(format!("Модель #{n} ({id}): не указан Base URL"));
            } else if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
                errors.push(format!(
                    "Модель #{n} ({id}): Base URL должен начинаться с http:// или https://"
                ));
            }
            if !(1..=100).contains(&m.max_concurrent_requests) {
                errors.push(format!(
                    "Модель #{n} ({id}): max_concurrent_requests должен быть целым числом от 1 до 100"
                ));
            }
            if m.context_window_size < 256 {
                errors.push(format!(
                    "Модель #{n} ({id}): context_window_size должен быть целым числом минимум 256 токенов"
                ));
            }
        }
        errors
    }

    pub fn is_ready_for_bot(&self) -> bool {
        self.validate().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::Secret;

    #[test]
    fn validation_messages() {
        let mut s = Settings::default();
        assert_eq!(
            s.validate(),
            vec![
                "Telegram токен не указан",
                "Модель #1 (gpt-5.6-terra): не указан API ключ"
            ]
        );
        s.telegram_token = Secret::new("1:2:3");
        s.models[0].api_key = Secret::new("k");
        s.models[0].base_url = "ftp://x".into();
        s.models[0].max_concurrent_requests = 0;
        assert_eq!(s.validate().len(), 3);
        s.models[0].active = false;
        assert!(s.validate().contains(&"Нет активных моделей".to_owned()));
    }
}
