//! Перевод сообщений из формата OpenAI в формат Anthropic Messages API.
//! Порт `AiohttpAnthropicClient._convert_messages_to_anthropic`.

use serde_json::{Value, json};

use crate::pyjson::py_str;

/// Возвращает `(system, messages)`: системные сообщения склеиваются через пустую строку,
/// роли кроме `user`/`assistant` (например `tool`) отбрасываются.
pub fn to_anthropic(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system = Vec::new();
    let mut out = Vec::new();
    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
        let content = msg
            .get("content")
            .cloned()
            .unwrap_or(Value::String(String::new()));
        match role {
            "system" => {
                if let Value::String(s) = content {
                    system.push(s);
                }
            }
            "user" | "assistant" => {
                let content = match content {
                    Value::Array(parts) => {
                        Value::Array(parts.iter().filter_map(convert_part).collect())
                    }
                    other => Value::String(py_str(&other)),
                };
                out.push(json!({"role": role, "content": content}));
            }
            _ => {}
        }
    }
    (system.join("\n\n"), out)
}

fn convert_part(part: &Value) -> Option<Value> {
    match part.get("type").and_then(Value::as_str) {
        Some("text") => {
            Some(json!({"type": "text", "text": part.get("text").cloned().unwrap_or(json!(""))}))
        }
        // thinking-блоки с подписью Anthropic требует вернуть как есть при вызовах инструментов
        // (1.0.x их выбрасывал, и thinking + tools падал с ошибкой).
        Some("tool_use" | "tool_result" | "thinking" | "redacted_thinking") => Some(part.clone()),
        Some("image_url") => {
            let url = part
                .pointer("/image_url/url")
                .and_then(Value::as_str)
                .unwrap_or("");
            if url.starts_with("data:") {
                let (header, data) = url.split_once(',')?;
                let media_type = header.split(':').nth(1)?.split(';').next()?;
                Some(
                    json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}}),
                )
            } else {
                Some(json!({"type": "image", "source": {"type": "url", "url": url}}))
            }
        }
        _ => None,
    }
}
