//! Раздел «Промпт»: системный промпт, шаблоны, прошлые версии, плейсхолдеры,
//! параметры генерации. Логика общая с меню Telegram (`snapmatch_bot::menu::prompt`).

use serde::Serialize;
use serde_json::{Value, json};
use snapmatch_bot::menu::prompt as p;
use snapmatch_core::settings::SettingsStore;
use tauri::State;

use super::{App, Bot, edit_settings, lock};

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    name: Option<String>,
    text: String,
    saved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Placeholder {
    key: &'static str,
    description: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Param {
    key: &'static str,
    label: &'static str,
    hint: &'static str,
    min: f64,
    max: f64,
    integer: bool,
    value: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PromptView {
    text: String,
    updated_at: Option<String>,
    unknown: Vec<String>,
    templates: Vec<Entry>,
    /// Новые первыми.
    history: Vec<Entry>,
    placeholders: Vec<Placeholder>,
    model_name: String,
    user_name: String,
    params: Vec<Param>,
}

fn entries(list: &[Value]) -> Vec<Entry> {
    list.iter()
        .filter_map(|x| {
            Some(Entry {
                name: x.get("name").and_then(Value::as_str).map(str::to_owned),
                text: x.get("text")?.as_str()?.to_owned(),
                saved_at: x.get("saved_at").and_then(Value::as_str).map(str::to_owned),
            })
        })
        .collect()
}

fn store(app: &App) -> Result<SettingsStore, String> {
    SettingsStore::open(app.dir.clone()).map_err(|e| e.to_string())
}

fn view(app: &App) -> Result<PromptView, String> {
    let st = store(app)?;
    let s = st.read().map(|(s, _)| s).unwrap_or_default();
    let mut history = entries(&st.load_prompt_history());
    history.reverse();
    Ok(PromptView {
        unknown: p::unknown_placeholders(&s.system_prompt),
        text: s.system_prompt.clone(),
        updated_at: s
            .extra
            .get("system_prompt_updated_at")
            .and_then(Value::as_str)
            .map(str::to_owned),
        templates: entries(&st.load_prompt_templates()),
        history,
        placeholders: p::PLACEHOLDERS
            .iter()
            .map(|(key, description)| Placeholder { key, description })
            .collect(),
        model_name: s.placeholder_defaults.model_name.clone(),
        user_name: s.placeholder_defaults.user_name.clone(),
        params: p::PARAMS
            .iter()
            .map(|x| Param {
                key: x.key,
                label: x.label,
                hint: x.hint,
                min: x.min,
                max: x.max,
                integer: x.integer,
                value: p::param_value(&s, x.key),
            })
            .collect(),
    })
}

/// Работающий бот перечитывает настройки сразу.
fn refresh(app: &App) {
    if let Bot::Running(rt) = &*lock(app)
        && let Err(e) = rt.refresh_settings()
    {
        tracing::warn!(error = %e, "бот не перечитал настройки");
    }
}

#[tauri::command]
pub fn prompt(app: State<'_, App>) -> Result<PromptView, String> {
    view(&app)
}

/// Архив из прежних версий приложения не пополняется. Очищаем только по запросу.
#[tauri::command]
pub fn clear_prompt_history(app: State<'_, App>) -> Result<PromptView, String> {
    store(&app)?
        .save_prompt_history(&[])
        .map_err(|e| e.to_string())?;
    view(&app)
}

/// Сохранить промпт или применить шаблон.
#[tauri::command]
pub fn save_prompt(app: State<'_, App>, text: String) -> Result<PromptView, String> {
    p::save_prompt(&store(&app)?, &text).map_err(|e| e.to_string())?;
    refresh(&app);
    tracing::info!(
        chars = text.chars().count(),
        "системный промпт изменён в окне"
    );
    view(&app)
}

#[tauri::command]
pub fn save_template(
    app: State<'_, App>,
    name: String,
    text: String,
) -> Result<PromptView, String> {
    let name: String = name.trim().chars().take(64).collect();
    if name.is_empty() {
        return Err("Дай шаблону название.".into());
    }
    if text.trim().is_empty() {
        return Err("Пустой промпт в шаблон не сохраняется.".into());
    }
    let st = store(&app)?;
    let mut list = st.load_prompt_templates();
    list.retain(|x| x.get("name").and_then(Value::as_str) != Some(name.as_str()));
    list.push(json!({"name": name, "text": text.trim()}));
    st.save_prompt_templates(&list).map_err(|e| e.to_string())?;
    view(&app)
}

#[tauri::command]
pub fn delete_template(app: State<'_, App>, name: String) -> Result<PromptView, String> {
    let st = store(&app)?;
    let mut list = st.load_prompt_templates();
    list.retain(|x| x.get("name").and_then(Value::as_str) != Some(name.as_str()));
    st.save_prompt_templates(&list).map_err(|e| e.to_string())?;
    view(&app)
}

#[tauri::command]
pub fn set_param(app: State<'_, App>, key: String, value: f64) -> Result<PromptView, String> {
    let param = p::param(&key).ok_or("Неизвестный параметр.")?;
    let v = p::parse_param(param, &value.to_string())?;
    edit_settings(&app, |s| p::set_param(s, param.key, v))?;
    view(&app)
}

#[tauri::command]
pub fn set_placeholder_default(
    app: State<'_, App>,
    key: String,
    value: String,
) -> Result<PromptView, String> {
    if !matches!(key.as_str(), "model_name" | "user_name") {
        return Err(format!("Неизвестный плейсхолдер «{key}»."));
    }
    let value = value.trim().to_owned();
    edit_settings(&app, |s| match key.as_str() {
        "model_name" => s.placeholder_defaults.model_name = value,
        "user_name" => s.placeholder_defaults.user_name = value,
        _ => {}
    })?;
    view(&app)
}
