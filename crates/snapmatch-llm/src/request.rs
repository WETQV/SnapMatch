//! Параметры запроса к модели. Порт `model_request_builder.py`.

use serde_json::{Map, Value, json};
use snapmatch_core::settings::{ModelConfig, ReasoningMode, ReasoningProvider, Settings};

/// Ключи, которые относятся к reasoning: их убирают, если сервер их не принял.
pub const REASONING_KEYS: [&str; 4] =
    ["reasoning", "reasoning_effort", "thinking", "output_config"];

pub fn build_request_params(
    model_id: &str,
    messages: Vec<Value>,
    settings: &Settings,
    model: &ModelConfig,
    is_anthropic: bool,
) -> Map<String, Value> {
    let max_tokens = settings.max_tokens.max(0);
    let mut p = Map::new();
    p.insert("model".into(), json!(model_id));
    p.insert("messages".into(), Value::Array(messages));
    p.insert("temperature".into(), json!(settings.temperature));
    p.insert("top_p".into(), json!(settings.top_p));
    if is_anthropic {
        p.insert(
            "max_tokens".into(),
            json!(if max_tokens > 0 { max_tokens } else { 4096 }),
        );
    } else {
        p.insert("presence_penalty".into(), json!(settings.presence_penalty));
        p.insert(
            "frequency_penalty".into(),
            json!(settings.frequency_penalty),
        );
        if max_tokens > 0 {
            p.insert("max_tokens".into(), json!(max_tokens));
        }
    }

    let effective_max = p.get("max_tokens").and_then(Value::as_i64).unwrap_or(0);
    let reasoning = build_reasoning_params(model, is_anthropic, model_id, effective_max);
    if !reasoning.is_empty() {
        p.extend(reasoning);
        if model.disable_sampling_for_reasoning {
            p.remove("temperature");
            p.remove("top_p");
        }
    }
    p
}

pub fn has_reasoning_params(params: &Map<String, Value>) -> bool {
    REASONING_KEYS.iter().any(|k| params.contains_key(*k))
}

pub fn strip_reasoning_params(params: &Map<String, Value>) -> Map<String, Value> {
    let mut cleaned = params.clone();
    for k in REASONING_KEYS {
        cleaned.remove(k);
    }
    cleaned
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resolved {
    OpenRouter,
    OpenAiCompatible,
    AnthropicAdaptive,
    AnthropicBudget,
    None,
}

pub fn build_reasoning_params(
    model: &ModelConfig,
    is_anthropic: bool,
    model_id: &str,
    max_tokens: i64,
) -> Map<String, Value> {
    let mode = model.reasoning_mode;
    if mode == ReasoningMode::Default {
        return Map::new();
    }
    let provider = match model.reasoning_provider {
        ReasoningProvider::Openrouter => Resolved::OpenRouter,
        ReasoningProvider::OpenaiCompatible => Resolved::OpenAiCompatible,
        ReasoningProvider::AnthropicAdaptive => Resolved::AnthropicAdaptive,
        ReasoningProvider::AnthropicBudget => Resolved::AnthropicBudget,
        ReasoningProvider::Auto if is_anthropic && model.reasoning_budget_tokens > 0 => {
            Resolved::AnthropicBudget
        }
        ReasoningProvider::Auto if is_anthropic => Resolved::AnthropicAdaptive,
        ReasoningProvider::Auto => {
            let base = model.base_url.to_lowercase();
            if base.contains("openrouter.ai") {
                Resolved::OpenRouter
            } else if base.contains("api.openai.com") {
                Resolved::OpenAiCompatible
            } else {
                Resolved::None
            }
        }
    };
    let value = match provider {
        Resolved::OpenRouter => openrouter(mode, model.reasoning_budget_tokens),
        Resolved::OpenAiCompatible => openai_compatible(mode),
        Resolved::AnthropicAdaptive => anthropic_adaptive(mode),
        Resolved::AnthropicBudget => {
            anthropic_budget(mode, model.reasoning_budget_tokens, model_id, max_tokens)
        }
        Resolved::None => None,
    };
    match value {
        Some(Value::Object(m)) => {
            tracing::info!(model_id, ?provider, ?mode, "reasoning включён явно");
            m
        }
        _ => Map::new(),
    }
}

fn effort_name(mode: ReasoningMode) -> &'static str {
    match mode {
        ReasoningMode::Minimal => "minimal",
        ReasoningMode::Low => "low",
        ReasoningMode::High | ReasoningMode::Xhigh => "high",
        ReasoningMode::Medium
        | ReasoningMode::Default
        | ReasoningMode::Auto
        | ReasoningMode::Off => "medium",
    }
}

fn openrouter(mode: ReasoningMode, budget: u32) -> Option<Value> {
    Some(match mode {
        ReasoningMode::Auto => json!({"reasoning": {"enabled": true, "exclude": true}}),
        ReasoningMode::Off => json!({"reasoning": {"enabled": false, "exclude": true}}),
        _ if budget > 0 => json!({"reasoning": {"max_tokens": budget, "exclude": true}}),
        m => json!({"reasoning": {"effort": effort_name(m), "exclude": true}}),
    })
}

fn openai_compatible(mode: ReasoningMode) -> Option<Value> {
    match mode {
        ReasoningMode::Auto => None,
        ReasoningMode::Off => Some(json!({"reasoning_effort": "none"})),
        m => Some(json!({"reasoning_effort": effort_name(m)})),
    }
}

fn anthropic_adaptive(mode: ReasoningMode) -> Option<Value> {
    let thinking = json!({"type": "adaptive", "display": "omitted"});
    match mode {
        ReasoningMode::Off => None,
        ReasoningMode::Auto => Some(json!({"thinking": thinking})),
        m => Some(json!({"thinking": thinking, "output_config": {"effort": effort_name(m)}})),
    }
}

fn anthropic_budget(
    mode: ReasoningMode,
    budget: u32,
    model_id: &str,
    max_tokens: i64,
) -> Option<Value> {
    if mode == ReasoningMode::Off {
        return None;
    }
    if budget < 1024 {
        tracing::warn!(
            model_id,
            "thinking budget пропущен: budget_tokens меньше 1024"
        );
        return None;
    }
    if max_tokens > 0 && i64::from(budget) >= max_tokens {
        tracing::warn!(model_id, "thinking budget пропущен: max_tokens слишком мал");
        return None;
    }
    Some(json!({"thinking": {"type": "enabled", "budget_tokens": budget, "display": "omitted"}}))
}
