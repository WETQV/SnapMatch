//! Обращено ли сообщение к боту. Порт `_evaluate_addressing` с правильными смещениями UTF-16.

use snapmatch_telegram::types::Message;
use snapmatch_telegram::utf16;

/// Кто такой наш бот (из `getMe`).
#[derive(Debug, Clone, Default)]
pub struct BotIdentity {
    pub id: i64,
    /// Без `@`, в нижнем регистре.
    pub username: String,
    pub full_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addressing {
    /// Отвечать ли на сообщение.
    pub should_process: bool,
    pub has_explicit_mention: bool,
    /// Текст без упоминаний бота — его и видит модель.
    pub text_without_mentions: String,
}

/// `/cmd` без `@` — наша команда; `/cmd@имя` — наша, только если имя совпадает.
pub fn command_targets_bot(command: &str, bot_username: &str) -> bool {
    let command = command.trim().to_lowercase();
    let username = bot_username.trim().trim_start_matches('@').to_lowercase();
    if !command.starts_with('/') {
        return false;
    }
    match command.rsplit_once('@') {
        None => true,
        Some((_, target)) => !username.is_empty() && target == username,
    }
}

pub fn evaluate(message: &Message, bot: &BotIdentity, respond_only_on_mention: bool) -> Addressing {
    let (text, entities) = message.text_and_entities();
    let mention = format!("@{}", bot.username);
    let mut spans = Vec::new();
    let mut explicit = false;
    let mut foreign_command = false;

    for e in entities {
        let piece = utf16::slice(text, e.offset, e.length);
        let span = (e.offset, e.offset + e.length);
        match e.kind.as_str() {
            "mention" if !bot.username.is_empty() => {
                if piece.to_lowercase() == mention {
                    explicit = true;
                    spans.push(span);
                }
            }
            "text_mention" => {
                if e.user
                    .as_ref()
                    .is_some_and(|u| bot.id == 0 || u.id == bot.id)
                {
                    explicit = true;
                    spans.push(span);
                }
            }
            "bot_command" => {
                let lower = piece.to_lowercase();
                let ours = command_targets_bot(&lower, &bot.username);
                if lower.contains('@') && !ours {
                    foreign_command = true;
                    continue;
                }
                if ours
                    && (!respond_only_on_mention
                        || (!bot.username.is_empty() && lower.ends_with(&mention)))
                {
                    explicit = true;
                    spans.push(span);
                }
            }
            _ => {}
        }
    }
    if !bot.username.is_empty() && text.to_lowercase().contains(&mention) {
        explicit = true;
    }

    let reply_to_bot = message
        .reply_to_message
        .as_ref()
        .and_then(|r| r.from.as_ref())
        .is_some_and(|u| u.is_bot && (bot.id == 0 || u.id == bot.id));
    let text_without_mentions = utf16::strip_spans(text, &spans).trim().to_owned();

    let should_process = if foreign_command {
        false
    } else if message.chat.kind == snapmatch_telegram::types::ChatType::Private {
        true
    } else if respond_only_on_mention {
        explicit
    } else {
        explicit || reply_to_bot
    };
    Addressing {
        should_process,
        has_explicit_mention: explicit && !foreign_command,
        text_without_mentions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn msg(v: serde_json::Value) -> Message {
        serde_json::from_value(v).unwrap()
    }

    fn bot() -> BotIdentity {
        BotIdentity {
            id: 99,
            username: "snapbot".into(),
            full_name: "Snap".into(),
        }
    }

    fn group(text: &str, entities: serde_json::Value) -> Message {
        msg(
            json!({"message_id": 1, "date": 0, "chat": {"id": -1, "type": "supergroup"}, "text": text, "entities": entities}),
        )
    }

    #[test]
    fn mention_after_emoji_is_cut_correctly() {
        let m = group(
            "😀 @SnapBot расскажи",
            json!([{"type": "mention", "offset": 3, "length": 8}]),
        );
        let a = evaluate(&m, &bot(), false);
        assert!(a.should_process && a.has_explicit_mention);
        assert_eq!(a.text_without_mentions, "😀  расскажи");
    }

    #[test]
    fn group_rules() {
        let b = bot();
        assert!(!evaluate(&group("просто так", json!([])), &b, false).should_process);
        let reply = msg(
            json!({"message_id": 2, "date": 0, "chat": {"id": -1, "type": "group"}, "text": "а ты?",
            "reply_to_message": {"message_id": 1, "date": 0, "chat": {"id": -1, "type": "group"}, "from": {"id": 99, "is_bot": true, "first_name": "Snap"}}}),
        );
        assert!(evaluate(&reply, &b, false).should_process, "ответ боту");
        assert!(!evaluate(&reply, &b, true).should_process, "только по @");
        let cmd = group(
            "/start@otherbot",
            json!([{"type": "bot_command", "offset": 0, "length": 15}]),
        );
        assert!(
            !evaluate(&cmd, &b, false).should_process,
            "команда чужому боту"
        );
        let ours = group(
            "/menu",
            json!([{"type": "bot_command", "offset": 0, "length": 5}]),
        );
        assert!(evaluate(&ours, &b, false).should_process);
        assert!(
            !evaluate(&ours, &b, true).should_process,
            "в режиме «только @» нужна /menu@snapbot"
        );
        let ours_named = group(
            "/menu@SnapBot",
            json!([{"type": "bot_command", "offset": 0, "length": 13}]),
        );
        assert!(evaluate(&ours_named, &b, true).should_process);
    }

    #[test]
    fn private_always_processed() {
        let m = msg(
            json!({"message_id": 1, "date": 0, "chat": {"id": 5, "type": "private"}, "caption": "фото", "photo": []}),
        );
        let a = evaluate(&m, &bot(), true);
        assert!(a.should_process && !a.has_explicit_mention);
        assert_eq!(a.text_without_mentions, "фото");
    }
}
