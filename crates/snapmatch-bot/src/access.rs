//! Роли и доступ. Порт `access_control.py`.

use snapmatch_core::settings::{AccessMode, Settings};
use snapmatch_core::store::users::User;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admin,
    SecretaryOwner,
    Regular,
}

/// Админ: id в `admin_telegram_ids` или приоритет пользователя ≥ 100 (так в 1.0.x).
pub fn is_admin(settings: &Settings, user: Option<&User>, telegram_id: i64) -> bool {
    settings.admin_telegram_ids.contains(&telegram_id) || user.is_some_and(|u| u.priority >= 100)
}

pub fn role(
    settings: &Settings,
    user: Option<&User>,
    telegram_id: i64,
    secretary_owner: Option<i64>,
) -> Role {
    if is_admin(settings, user, telegram_id) {
        Role::Admin
    } else if secretary_owner == Some(telegram_id) {
        Role::SecretaryOwner
    } else {
        Role::Regular
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Private,
    Group,
    Secretary,
}

/// Можно ли обрабатывать сообщение от другого бота (`is_bot_message_allowed`).
/// Возвращает решение и причину для журнала.
pub fn bot_message_allowed(
    settings: &Settings,
    bot_id: i64,
    source: Source,
) -> (bool, &'static str) {
    if !settings.accept_bot_messages {
        return (false, "accept_bot_messages=false");
    }
    let p = &settings.bot_access_policy;
    let applies = match source {
        Source::Secretary => p.apply_in_secretary,
        Source::Private => p.apply_in_private,
        Source::Group => p.apply_in_groups,
    };
    if !applies {
        return (true, "policy_not_applied");
    }
    match p.mode {
        AccessMode::All => (true, "mode=all"),
        AccessMode::Off => (false, "mode=off"),
        AccessMode::Allowlist if p.allow_bot_ids.contains(&bot_id) => (true, "allowlist_match"),
        AccessMode::Allowlist => (false, "allowlist_miss"),
        AccessMode::Denylist if p.deny_bot_ids.contains(&bot_id) => (false, "denylist_match"),
        AccessMode::Denylist => (true, "denylist_miss"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_and_bot_policy() {
        let mut s = Settings {
            admin_telegram_ids: vec![1],
            ..Settings::default()
        };
        assert_eq!(role(&s, None, 1, None), Role::Admin);
        assert_eq!(role(&s, None, 2, Some(2)), Role::SecretaryOwner);
        assert_eq!(role(&s, None, 3, None), Role::Regular);
        s.bot_access_policy.mode = AccessMode::Allowlist;
        s.bot_access_policy.allow_bot_ids = vec![50];
        assert!(bot_message_allowed(&s, 50, Source::Group).0);
        assert!(!bot_message_allowed(&s, 51, Source::Group).0);
        assert!(
            bot_message_allowed(&s, 51, Source::Secretary).0,
            "в секретаре политика по умолчанию не применяется"
        );
        s.accept_bot_messages = false;
        assert!(!bot_message_allowed(&s, 50, Source::Group).0);
    }
}
