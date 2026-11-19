//! Оценка числа токенов. Порт `utils/tokenizer.py`.
//!
//! Точный счётчик (tiktoken) подключается через [`TokenCounter`]; без него используется
//! та же эвристика, что в 1.0.x. В собранной Python-версии tiktoken обычно не мог скачать
//! словари офлайн, и на деле работала именно эвристика.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::pyjson::py_str;

#[expect(
    clippy::expect_used,
    reason = "шаблоны константные, ошибка видна в первом же тесте"
)]
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("корректный шаблон")
}

/// `[\w\-]+` из Python: `\w` там — буквы, цифры и `_`, но не комбинирующие знаки.
static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[\p{L}\p{N}_\-]+"));
static PUNCT_OR_SYMBOL: LazyLock<Regex> = LazyLock::new(|| re(r"[\p{P}\p{S}]"));
static CODE_BLOCK: LazyLock<Regex> = LazyLock::new(|| re(r"```[\s\S]*?```"));
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`\n]+?`"));

/// Изображение в сообщении стоит фиксированные 85 токенов, как в 1.0.x.
pub const IMAGE_TOKENS: usize = 85;

pub trait TokenCounter: Send + Sync {
    fn count(&self, text: &str) -> usize;
}

/// Эвристика 1.0.x: слова × 0.75 + знаки × 0.5 + длина × 0.05 + бонус за код.
#[derive(Debug, Clone, Copy, Default)]
pub struct Heuristic;

impl TokenCounter for Heuristic {
    fn count(&self, text: &str) -> usize {
        heuristic_token_count(text)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "как int(x * k) в Python"
)]
pub fn heuristic_token_count(text: &str) -> usize {
    let words = WORD.find_iter(text).count();
    let punct = PUNCT_OR_SYMBOL.find_iter(text).count();
    let length = text.chars().count();
    let base = (words as f64 * 0.75) as usize;
    let bonus = (punct as f64 * 0.5) as usize;
    let length_bonus = (length as f64 * 0.05) as usize;
    let code = CODE_BLOCK.find_iter(text).count() * 50 + INLINE_CODE.find_iter(text).count() * 5;
    (base + bonus + length_bonus + code).max(1)
}

/// Токены содержимого сообщения: строка, список частей (`text` / `image_url`) или что угодно ещё.
pub fn count_content(content: &Value, counter: &dyn TokenCounter) -> usize {
    match content {
        Value::Null => 0,
        Value::String(s) if s.is_empty() => 0,
        Value::String(s) => counter.count(s),
        Value::Array(parts) if parts.is_empty() => 0,
        Value::Array(parts) => parts
            .iter()
            .map(|part| match part {
                Value::Object(p) => match p.get("type").and_then(Value::as_str) {
                    Some("text") => count_content(p.get("text").unwrap_or(&Value::Null), counter),
                    Some("image_url") => IMAGE_TOKENS,
                    _ => 0,
                },
                Value::String(_) => count_content(part, counter),
                _ => 0,
            })
            .sum(),
        Value::Bool(false) => 0,
        Value::Number(n) if n.as_f64() == Some(0.0) => 0,
        Value::Object(o) if o.is_empty() => 0,
        other => counter.count(&py_str(other)),
    }
}

/// Сообщения в формате OpenAI: накладные 3 токена на сообщение (4 у gpt-3.5), плюс роль и имя.
pub fn count_message_tokens(
    messages: &[Value],
    model_id: Option<&str>,
    counter: &dyn TokenCounter,
) -> usize {
    if messages.is_empty() {
        return 0;
    }
    let gpt35 = model_id.is_some_and(|m| m.to_lowercase().starts_with("gpt-3.5"));
    let (per_message, per_name): (usize, isize) = if gpt35 { (4, -1) } else { (3, 1) };
    let mut total: isize = 0;
    for msg in messages {
        total += per_message as isize;
        total += count_content(msg.get("content").unwrap_or(&Value::Null), counter) as isize;
        if let Some(role) = msg.get("role").filter(|r| truthy(r)) {
            total += count_content(role, counter) as isize;
        }
        if let Some(name) = msg.get("name").filter(|n| truthy(n)) {
            total += count_content(name, counter) as isize + per_name;
        }
    }
    (total + 3).max(0).unsigned_abs()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Bool(true) => true,
    }
}
