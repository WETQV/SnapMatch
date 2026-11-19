//! Сборка сообщений для модели из истории. Порт частей `request_processor.process_request`,
//! `context_manager.py`, `role_manager.py`, `message_processor.py`.
//!
//! Шаги конвейера работают с JSON-объектами (как словари в 1.0.x): на выходе — сообщения
//! в формате OpenAI, которые уходят в `snapmatch_llm`.

use serde_json::{Map, Value, json};
use snapmatch_llm::tokens::{TokenCounter, count_message_tokens};

pub const IMAGE_PLACEHOLDER: &str = "[изображение пользователя]";
pub const ROLE_PLACEHOLDER: &str = "[нет ответа — служебный плейсхолдер]";
pub const ROLE_PLACEHOLDER_HINT: &str = "Если в истории встречаются строки в квадратных скобках (например, '[нет ответа — служебный плейсхолдер]'), воспринимай их как системные метки, а не как готовый ответ. Сформулируй собственный осмысленный ответ.";
pub const RICH_MARKDOWN_HINT: &str = "Форматируй ответы в Telegram Rich Markdown. Для формул используй $inline$ и $$block$$ или ```math, не используй LaTeX-разделители \\[...\\] и \\(...\\). Таблицы пиши в GitHub-flavored Markdown с корректной строкой разделителей для всех колонок.";

/// Сколько токенов истории помещается в окно модели: половина окна (или `max_tokens`)
/// под ответ и 10% запаса на ошибку подсчёта. Формула 1.0.x.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "int(x * k) как в Python"
)]
pub fn available_context(window: u32, max_tokens: i64) -> usize {
    let window = i64::from(window);
    let half = (window as f64 * 0.5) as i64;
    let reserved = if max_tokens > 0 {
        max_tokens.min(half)
    } else {
        half.max(512)
    };
    let safety = ((window as f64 * 0.1) as i64).max(256);
    (window - reserved - safety).max(256) as usize
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Bool(true)) => true,
    }
}

fn get_or_null<'a>(m: &'a Map<String, Value>, key: &str) -> &'a Value {
    m.get(key).unwrap_or(&Value::Null)
}

fn to_parts(content: &Value) -> Vec<Value> {
    match content {
        Value::Array(parts) => parts.clone(),
        Value::Null => Vec::new(),
        Value::String(s) if s.is_empty() => Vec::new(),
        other => vec![json!({"type": "text", "text": other})],
    }
}

/// Склейка двух подряд идущих сообщений одной роли (`_merge_message_entries`).
fn merge_entries(target: &Map<String, Value>, source: &Map<String, Value>) -> Map<String, Value> {
    let mut merged = target.clone();
    let a = get_or_null(target, "content");
    let b = get_or_null(source, "content");
    let content = if a.is_array() || b.is_array() {
        Value::Array(to_parts(a).into_iter().chain(to_parts(b)).collect())
    } else if truthy(Some(a)) && truthy(Some(b)) {
        Value::String(format!(
            "{}\n\n{}",
            a.as_str().unwrap_or_default(),
            b.as_str().unwrap_or_default()
        ))
    } else if truthy(Some(a)) {
        a.clone()
    } else {
        b.clone()
    };
    merged.insert("content".into(), content);

    if !truthy(merged.get("image_path")) && truthy(source.get("image_path")) {
        merged.insert("image_path".into(), source["image_path"].clone());
        merged.insert(
            "image_mime".into(),
            get_or_null(source, "image_mime").clone(),
        );
    }
    let ct_a = get_or_null(&merged, "content_type").clone();
    let ct_b = get_or_null(source, "content_type");
    if &ct_a != ct_b {
        merged.insert(
            "content_type".into(),
            if truthy(Some(&ct_a)) {
                ct_a
            } else {
                ct_b.clone()
            },
        );
    }
    for flag in ["is_deleted", "is_placeholder"] {
        if truthy(source.get(flag)) {
            merged.insert(flag.into(), source[flag].clone());
        }
    }
    merged
}

/// Чередование user/assistant: подряд идущие сообщения одной роли склеиваются,
/// прочие роли отбрасываются, системное сообщение — первым (`ensure_alternating_roles`).
pub fn merge_roles(messages: &[Value], system: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<Value> = system.cloned().into_iter().collect();
    for msg in messages {
        let Some(m) = msg.as_object().filter(|m| !m.is_empty()) else {
            continue;
        };
        let role = m.get("role").and_then(Value::as_str);
        if !matches!(role, Some("user" | "assistant")) {
            continue;
        }
        match out.last_mut() {
            Some(Value::Object(last)) if last.get("role").and_then(Value::as_str) == role => {
                *last = merge_entries(last, m);
            }
            _ => out.push(Value::Object(m.clone())),
        }
    }
    out
}

/// Загрузчик картинки в data URL (по пути из истории). `None` — файла нет.
pub type ImageLoader<'a> = &'a dyn Fn(&str, Option<&str>) -> Option<String>;

/// Финальная подготовка (`prepare_model_messages`): допустимые роли, плейсхолдеры
/// для пустых сообщений и картинок, части `image_url` для vision-моделей.
pub fn prepare(
    messages: &[Value],
    supports_vision: bool,
    load_image: ImageLoader<'_>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for msg in messages {
        let Some(m) = msg.as_object() else { continue };
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        if !matches!(role, "system" | "user" | "assistant") {
            continue;
        }
        let mut text = match m.get("content") {
            Some(v) if truthy(Some(v)) => v.clone(),
            _ => Value::String(String::new()),
        };
        let image_path = m
            .get("image_path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty());
        let content_type = m.get("content_type").and_then(Value::as_str);
        if !truthy(Some(&text))
            && image_path.is_none()
            && matches!(content_type, Some("image" | "image_ref"))
        {
            text = json!(IMAGE_PLACEHOLDER);
        }
        let is_placeholder = truthy(m.get("is_placeholder"));
        if !truthy(Some(&text)) && image_path.is_none() && role != "system" && !is_placeholder {
            continue;
        }
        // Как в 1.0.x: пустой системный остаётся пустым, иначе плейсхолдер заменяет текст.
        if is_placeholder && !(role == "system" && !truthy(Some(&text))) {
            text = json!(ROLE_PLACEHOLDER);
        }
        if supports_vision && let Some(path) = image_path {
            let mut parts = Vec::new();
            let text_str = text.as_str().unwrap_or_default();
            if content_type == Some("image") {
                parts.push(json!({"type": "text", "text": if text_str.is_empty() { IMAGE_PLACEHOLDER.to_owned() } else { format!("[Изображение пользователя]: {text_str}") }}));
            } else if !text_str.is_empty() {
                parts.push(json!({"type": "text", "text": text_str}));
            }
            if let Some(url) = load_image(path, m.get("image_mime").and_then(Value::as_str)) {
                parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
            }
            if !parts.is_empty() {
                out.push(json!({"role": role, "content": parts}));
            }
        } else {
            out.push(json!({"role": role, "content": text}));
        }
    }
    out
}

/// Токены одного сообщения без «праймера» ответа (3 токена на весь запрос).
fn message_cost(m: &Value, counter: &dyn TokenCounter) -> usize {
    count_message_tokens(std::slice::from_ref(m), Some("m"), counter).saturating_sub(3)
}

/// Финальная обрезка после склейки ролей: самые старые сообщения (кроме системного)
/// удаляются, пока не влезет (`trim_messages_to_context_limit`).
pub fn trim_final(
    messages: Vec<Value>,
    available: usize,
    counter: &dyn TokenCounter,
) -> (Vec<Value>, bool) {
    let mut messages = messages.into_iter();
    let mut first = messages.next();
    let system = first.take_if(|m| m.get("role").and_then(Value::as_str) == Some("system"));
    let mut body: std::collections::VecDeque<Value> = first.into_iter().chain(messages).collect();
    let mut costs: std::collections::VecDeque<usize> =
        body.iter().map(|m| message_cost(m, counter)).collect();
    let mut total =
        3 + system.as_ref().map_or(0, |s| message_cost(s, counter)) + costs.iter().sum::<usize>();
    let mut trimmed = false;
    while total > available && body.pop_front().is_some() {
        total -= costs.pop_front().unwrap_or(0);
        trimmed = true;
    }
    (system.into_iter().chain(body).collect(), trimmed)
}

/// Обрезка истории под бюджет: самые свежие сообщения целиком, пока помещаются, самое
/// новое — всегда. В 1.0.x здесь требовалось строгое чередование ролей, и в группах
/// при обрезке выпадало каждое второе сообщение подряд идущих пользователей; теперь
/// одинаковые роли склеивает [`merge_roles`].
pub fn trim_history(
    messages: Vec<Value>,
    budget: usize,
    counter: &dyn TokenCounter,
) -> (Vec<Value>, usize) {
    let total = count_message_tokens(&messages, Some("m"), counter);
    if total <= budget {
        return (messages, 0);
    }
    let available = budget.saturating_sub(3);
    let mut used = 0;
    let mut kept = Vec::new();
    let mut removed = 0;
    for m in messages.into_iter().rev() {
        let cost = message_cost(&m, counter);
        if kept.is_empty() || used + cost <= available {
            used += cost;
            kept.push(m);
        } else {
            removed += 1;
        }
    }
    kept.reverse();
    (kept, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapmatch_llm::tokens::Heuristic;

    #[test]
    fn trim_history_keeps_consecutive_users() {
        let msgs: Vec<Value> = (0..40).map(|i| json!({"role": if i % 3 == 0 { "assistant" } else { "user" }, "content": format!("Аня: сообщение номер {i} с текстом")})).collect();
        let (kept, removed) = trim_history(msgs, 120, &Heuristic);
        assert!(removed > 0 && !kept.is_empty());
        assert_eq!(
            kept.last().unwrap()["content"],
            "Аня: сообщение номер 39 с текстом",
            "новое всегда остаётся"
        );
        let contents: Vec<&str> = kept
            .iter()
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert!(
            contents.windows(2).all(|w| {
                let n = |s: &str| s.split_whitespace().nth(3).unwrap().parse::<u32>().unwrap();
                n(w[1]) == n(w[0]) + 1
            }),
            "без дыр посередине: {contents:?}"
        );
    }

    #[test]
    fn huge_single_message_is_kept() {
        let (kept, _) = trim_history(
            vec![json!({"role": "user", "content": "слово ".repeat(5000)})],
            50,
            &Heuristic,
        );
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn vision_parts() {
        let load = |p: &str, mime: Option<&str>| {
            Some(format!("data:{};base64,{p}", mime.unwrap_or("image/jpeg")))
        };
        let msgs = vec![
            json!({"role": "user", "content": "что тут?", "content_type": "image", "image_path": "a.jpg", "image_mime": "image/png"}),
            json!({"role": "user", "content": "", "content_type": "image", "image_path": "b.jpg"}),
        ];
        let out = prepare(&msgs, true, &load);
        assert_eq!(
            out[0]["content"][0]["text"],
            "[Изображение пользователя]: что тут?"
        );
        assert_eq!(
            out[0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,a.jpg"
        );
        assert_eq!(out[1]["content"][0]["text"], IMAGE_PLACEHOLDER);
        let text_only = prepare(&msgs, false, &load);
        assert_eq!(text_only[0]["content"], "что тут?");
    }
}
