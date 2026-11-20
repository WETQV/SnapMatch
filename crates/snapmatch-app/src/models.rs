//! Раздел «Модели»: список, нагрузка, расход токенов, добавление и правка.

use serde::{Deserialize, Serialize};
use snapmatch_core::secret::Secret;
use snapmatch_core::settings::{
    ApiType, ModelConfig, ReasoningMode, ReasoningProvider, SettingsStore,
};
use tauri::State;

use super::{App, Bot, lock, read_settings};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Live {
    /// Отвечает прямо сейчас.
    active: u32,
    requests: u64,
    errors: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    requests: i64,
    input: i64,
    output: i64,
    since: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelView {
    id: String,
    base_url: String,
    api_type: ApiType,
    /// Только последние символы ключа.
    key_masked: Option<String>,
    active: bool,
    weight: u32,
    supports_vision: bool,
    max_concurrent_requests: u32,
    context_window_size: u32,
    reasoning_mode: ReasoningMode,
    reasoning_provider: ReasoningProvider,
    reasoning_budget_tokens: u32,
    reasoning_hide_internal: bool,
    disable_sampling_for_reasoning: bool,
    /// Нагрузка в этом сеансе (только пока бот работает).
    live: Option<Live>,
    usage: Usage,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelsView {
    strategy: String,
    running: bool,
    models: Vec<ModelView>,
    /// Расход токенов моделями, которых уже нет в настройках.
    removed_usage: Vec<(String, Usage)>,
}

/// То, что приходит из формы. `api_key: None` — оставить прежний ключ.
#[derive(Debug, Clone, Deserialize)]
pub struct ModelInput {
    id: String,
    base_url: String,
    api_type: ApiType,
    api_key: Option<String>,
    active: bool,
    weight: u32,
    supports_vision: bool,
    max_concurrent_requests: u32,
    context_window_size: u32,
    reasoning_mode: ReasoningMode,
    reasoning_provider: ReasoningProvider,
    reasoning_budget_tokens: u32,
    reasoning_hide_internal: bool,
    disable_sampling_for_reasoning: bool,
}

fn mask_key(key: &str) -> Option<String> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let n = key.chars().count();
    if n <= 8 {
        return Some("••••".into());
    }
    let head: String = key.chars().take(3).collect();
    let tail: String = key.chars().skip(n - 4).collect();
    Some(format!("{head}…{tail}"))
}

fn usage_map(app: &App) -> Vec<snapmatch_core::db::TokenTotals> {
    let Some(s) = read_settings(&app.dir) else {
        return Vec::new();
    };
    let path = app.dir.resolve_relative(&s.database_path);
    if !path.exists() {
        return Vec::new();
    }
    snapmatch_core::db::open_read_only(&path)
        .and_then(|c| snapmatch_core::db::token_totals(&c).map_err(Into::into))
        .unwrap_or_default()
}

fn view(app: &App) -> ModelsView {
    let s = read_settings(&app.dir).unwrap_or_default();
    let live: Vec<(String, snapmatch_llm::pool::ModelStats)> = match &*lock(app) {
        Bot::Running(rt) => rt.pool().stats(),
        _ => Vec::new(),
    };
    let running = matches!(&*lock(app), Bot::Running(_));
    let totals = usage_map(app);
    let usage_of = |id: &str| {
        totals
            .iter()
            .find(|t| t.model_id == id)
            .map(|t| Usage {
                requests: t.requests,
                input: t.input,
                output: t.output,
                since: t.since.clone(),
            })
            .unwrap_or_default()
    };
    let models = s
        .models
        .iter()
        .map(|m| ModelView {
            id: m.id.clone(),
            base_url: m.base_url.clone(),
            api_type: m.api_type,
            key_masked: mask_key(m.api_key.expose()),
            active: m.active,
            weight: m.weight,
            supports_vision: m.supports_vision,
            max_concurrent_requests: m.max_concurrent_requests,
            context_window_size: m.context_window_size,
            reasoning_mode: m.reasoning_mode,
            reasoning_provider: m.reasoning_provider,
            reasoning_budget_tokens: m.reasoning_budget_tokens,
            reasoning_hide_internal: m.reasoning_hide_internal,
            disable_sampling_for_reasoning: m.disable_sampling_for_reasoning,
            live: live.iter().find(|(id, _)| id == &m.id).map(|(_, st)| Live {
                active: st.active,
                requests: st.requests,
                errors: st.errors,
            }),
            usage: usage_of(&m.id),
        })
        .collect();
    let removed_usage = totals
        .iter()
        .filter(|t| !t.model_id.is_empty() && !s.models.iter().any(|m| m.id == t.model_id))
        .map(|t| {
            (
                t.model_id.clone(),
                Usage {
                    requests: t.requests,
                    input: t.input,
                    output: t.output,
                    since: t.since.clone(),
                },
            )
        })
        .collect();
    ModelsView {
        strategy: s.load_balancing_strategy.clone(),
        running,
        models,
        removed_usage,
    }
}

/// Изменить список моделей; работающий бот сразу пересоздаёт подключения к моделям.
fn edit(
    app: &App,
    f: impl FnOnce(&mut Vec<ModelConfig>, &mut String) -> Result<(), String>,
) -> Result<ModelsView, String> {
    let store = SettingsStore::open(app.dir.clone()).map_err(|e| e.to_string())?;
    let (mut s, _) = store.load().map_err(|e| e.to_string())?;
    f(&mut s.models, &mut s.load_balancing_strategy)?;
    store.save(&s).map_err(|e| e.to_string())?;
    if let Bot::Running(rt) = &*lock(app)
        && let Err(e) = rt.reload()
    {
        tracing::warn!(error = %e, "бот не пересоздал подключения к моделям");
    }
    Ok(view(app))
}

#[tauri::command]
pub fn models(app: State<'_, App>) -> ModelsView {
    view(&app)
}

#[tauri::command]
pub fn set_model_active(
    app: State<'_, App>,
    id: String,
    active: bool,
) -> Result<ModelsView, String> {
    edit(&app, |models, _| {
        if !active
            && models.iter().filter(|m| m.active).count() == 1
            && models.iter().any(|m| m.id == id && m.active)
        {
            return Err("Это последняя включённая модель: без неё боту некем отвечать.".into());
        }
        let m = models
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or("Модель не найдена.")?;
        m.active = active;
        Ok(())
    })
}

#[tauri::command]
pub fn set_strategy(app: State<'_, App>, strategy: String) -> Result<ModelsView, String> {
    if !matches!(
        strategy.as_str(),
        "round_robin" | "random_weighted" | "least_used"
    ) {
        return Err("Неизвестная стратегия.".into());
    }
    edit(&app, |_, s| {
        *s = strategy;
        Ok(())
    })
}

#[tauri::command]
pub fn save_model(
    app: State<'_, App>,
    original: Option<String>,
    model: ModelInput,
) -> Result<ModelsView, String> {
    let id = model.id.trim().to_owned();
    let base_url = model.base_url.trim().trim_end_matches('/').to_owned();
    if id.is_empty() {
        return Err("Укажи название модели, как его ждёт сервис (например, gpt-5.6-terra).".into());
    }
    if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
        return Err("Адрес должен начинаться с http:// или https://.".into());
    }
    if model.context_window_size < 1024 {
        return Err("Окно контекста меньше 1024 токенов: модель не уместит даже промпт.".into());
    }
    edit(&app, |models, _| {
        if models
            .iter()
            .any(|m| m.id == id && Some(&m.id) != original.as_ref())
        {
            return Err(format!("Модель «{id}» уже есть."));
        }
        let slot = match &original {
            Some(o) => models
                .iter_mut()
                .find(|m| &m.id == o)
                .ok_or("Модель не найдена.")?,
            None => {
                models.push(ModelConfig::default());
                models.last_mut().ok_or("Модель не добавилась.")?
            }
        };
        slot.id = id;
        slot.base_url = base_url;
        slot.api_type = model.api_type;
        if let Some(key) = model.api_key.map(|k| k.trim().to_owned()) {
            slot.api_key = Secret::new(key);
        }
        slot.active = model.active;
        slot.weight = model.weight.max(1);
        slot.supports_vision = model.supports_vision;
        slot.max_concurrent_requests = model.max_concurrent_requests.max(1);
        slot.context_window_size = model.context_window_size;
        slot.reasoning_mode = model.reasoning_mode;
        slot.reasoning_provider = model.reasoning_provider;
        slot.reasoning_budget_tokens = model.reasoning_budget_tokens;
        slot.reasoning_hide_internal = model.reasoning_hide_internal;
        slot.disable_sampling_for_reasoning = model.disable_sampling_for_reasoning;
        Ok(())
    })
}

#[tauri::command]
pub fn delete_model(app: State<'_, App>, id: String) -> Result<ModelsView, String> {
    edit(&app, |models, _| {
        let target_active = models.iter().any(|m| m.id == id && m.active);
        if target_active && models.iter().filter(|m| m.active).count() == 1 {
            return Err("Это последняя включённая модель. Сначала включи другую.".into());
        }
        let before = models.len();
        models.retain(|m| m.id != id);
        if models.len() == before {
            return Err("Модель не найдена.".into());
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keys() {
        assert_eq!(mask_key(""), None);
        assert_eq!(mask_key("short").as_deref(), Some("••••"));
        assert_eq!(
            mask_key("sk-proj-1234567890abcd").as_deref(),
            Some("sk-…abcd")
        );
    }
}
