//! Очистка ответа модели и разбор «сырых» tool_call-блоков, которые некоторые модели
//! печатают текстом. Порт `text_cleaner.py` и хелперов из `model_client_manager.py`;
//! поведение сверено с Python (`tests/fixtures/python_golden.json`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::pyjson::{dumps, py_str, py_strip};

pub const EMPTY_ANSWER: &str =
    "Извините, не могу сформулировать ответ. Попробуйте перефразировать вопрос.";

#[expect(
    clippy::expect_used,
    reason = "шаблоны константные, ошибка видна в первом же тесте"
)]
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("корректный шаблон")
}

static THINK_BLOCK: LazyLock<Regex> = LazyLock::new(|| re(r"<think>[\s\S]*?</think>"));
static THINK_TAG: LazyLock<Regex> = LazyLock::new(|| re(r"</?think>"));
static SPECIAL_TOKEN: LazyLock<Regex> = LazyLock::new(|| re(r"<\|.*?\|>"));
pub(crate) static RAW_TOOL_CALL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)<tool_call\b[^>]*>[\s\S]*?</tool_call>"));
static RAW_TOOL_FUNCTION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<function=([^>\s]+)>"));
static RAW_TOOL_PARAMETER: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)<parameter=([^>\s]+)>([\s\S]*?)</parameter>"));

/// Невидимые и управляющие символы, которые заменяются пробелом.
const HIDDEN_RANGES: [(u32, u32); 11] = [
    (0x0000, 0x0008),
    (0x000B, 0x000C),
    (0x000E, 0x001F),
    (0x007F, 0x009F),
    (0x00AD, 0x00AD),
    (0x061C, 0x061C),
    (0x200B, 0x200F),
    (0x2028, 0x202E),
    (0x2060, 0x2064),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFC),
];

pub fn clean_hidden_characters(text: &str) -> String {
    text.chars()
        .map(|c| {
            let code = u32::from(c);
            if HIDDEN_RANGES
                .iter()
                .any(|&(lo, hi)| (lo..=hi).contains(&code))
            {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// Убирает мысли модели, служебные токены и техническую JSON-обёртку `{"response": …}`.
pub fn clean_response(text: &str) -> String {
    if py_strip(text).is_empty() {
        return EMPTY_ANSWER.to_owned();
    }
    let text = clean_hidden_characters(text);
    let text = THINK_BLOCK.replace_all(&text, "");
    let text = THINK_TAG.replace_all(&text, "");
    let text = RAW_TOOL_CALL.replace_all(&text, "");
    let text = SPECIAL_TOKEN.replace_all(&text, "");
    let mut cleaned = py_strip(&text).to_owned();

    if cleaned.starts_with('{')
        && cleaned.ends_with('}')
        && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&cleaned)
        && map.len() == 1
        && let Some(inner) = map.get("response")
    {
        cleaned = py_str(inner);
    }

    let cleaned = py_strip(&cleaned);
    if cleaned.is_empty() {
        EMPTY_ANSWER.to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Вызов инструмента, распознанный в тексте ответа.
#[derive(Debug, Clone, PartialEq)]
pub struct RawToolCall {
    pub id: String,
    pub name: String,
    /// JSON-строка аргументов, как её сформировал бы `json.dumps` в Python.
    pub arguments: String,
}

pub fn contains_raw_tool_call(text: &str) -> bool {
    RAW_TOOL_CALL.is_match(text)
}

/// Блоки `<tool_call>…<function=srv__tool>…<parameter=k>v</parameter>…</tool_call>`.
/// Учитываются только имена вида `сервер__инструмент`.
pub fn extract_raw_tool_calls(text: &str) -> Vec<RawToolCall> {
    RAW_TOOL_CALL
        .find_iter(text)
        .enumerate()
        .filter_map(|(index, block)| {
            let block = block.as_str();
            let name = py_strip(RAW_TOOL_FUNCTION.captures(block)?.get(1)?.as_str()).to_owned();
            if !name.contains("__") {
                return None;
            }
            let mut args = Map::new();
            for cap in RAW_TOOL_PARAMETER.captures_iter(block) {
                let key = cap.get(1).map_or("", |m| m.as_str());
                let value = cap.get(2).map_or("", |m| m.as_str());
                args.insert(py_strip(key).to_owned(), coerce_raw_argument(value));
            }
            Some(RawToolCall {
                id: format!("raw_tool_call_{}", index + 1),
                name,
                arguments: dumps(&Value::Object(args)),
            })
        })
        .collect()
}

pub fn strip_raw_tool_calls(text: &str) -> String {
    py_strip(&RAW_TOOL_CALL.replace_all(text, "")).to_owned()
}

/// Значение параметра: `true`/`false`/`null`/`none`, затем JSON, иначе строка как есть.
pub fn coerce_raw_argument(value: &str) -> Value {
    let value = py_strip(value);
    match value.to_lowercase().as_str() {
        "" => Value::String(String::new()),
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "null" | "none" => Value::Null,
        _ => serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_owned())),
    }
}
