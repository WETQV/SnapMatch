//! Токены из ответа API. Порт `_extract_usage_totals`, но без потери кэш-токенов Anthropic.

use serde_json::Value;

use crate::provider::Provider;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub total: Option<u64>,
}

impl Usage {
    /// `usage` из ответа OpenAI / Anthropic / Ollama. У Anthropic вход = input + кэш (чтение и запись).
    pub fn from_json(usage: &Value, provider: Option<Provider>) -> Self {
        let get = |k: &str| usage.get(k).and_then(Value::as_u64);
        let mut input = get("prompt_tokens").or_else(|| get("input_tokens"));
        let mut output = get("completion_tokens").or_else(|| get("output_tokens"));
        let mut total = get("total_tokens");
        if provider == Some(Provider::Anthropic)
            && let Some(i) = input
        {
            input = Some(
                i + get("cache_read_input_tokens").unwrap_or(0)
                    + get("cache_creation_input_tokens").unwrap_or(0),
            );
        }
        input = input.or_else(|| get("prompt_eval_count"));
        output = output.or_else(|| get("eval_count"));
        if total.is_none() && (input.is_some() || output.is_some()) {
            total = Some(input.unwrap_or(0) + output.unwrap_or(0));
        }
        Self {
            input,
            output,
            total,
        }
    }

    /// API действительно сообщил расход (как `usage_recorded` в 1.0.x).
    pub fn is_reported(&self) -> bool {
        self.input.is_some_and(|n| n > 0) || self.output.is_some_and(|n| n > 0)
    }
}
