//! Приведение «сырого» `config.json` к виду, который понимают типы.
//!
//! Шаг 1 ([`python_fixups`]) повторяет правки из `SettingsManager.__init__` один в один.
//! Шаг 2 ([`overlay`]) накладывает значения на типизированные умолчания по одному полю:
//! поле с неподходящим типом остаётся по умолчанию и попадает в отчёт, остальные не страдают.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::model::{ModelConfig, Settings};

/// День отключения старых STT-моделей OpenAI (2027-02-26) в днях от 1970-01-01.
pub const LEGACY_STT_REMOVAL_DAY: u64 = 20875;
const LEGACY_STT_MODELS: [&str; 4] = [
    "whisper-1",
    "gpt-4o-transcribe",
    "gpt-4o-mini-transcribe",
    "gpt-4o-transcribe-diarize",
];
const DEFAULT_STT_MODEL: &str = "gpt-transcribe";
const RETENTION_KEYS: [&str; 6] = [
    "secretary_events_days",
    "secretary_events_max_per_owner",
    "mcp_tool_calls_days",
    "mcp_tool_calls_max",
    "mcp_access_audit_days",
    "mcp_access_audit_max",
];

/// Правки из Python-версии. `today` — номер дня от эпохи (для теста миграции STT).
pub fn python_fixups(root: &mut Map<String, Value>, today: u64) {
    if let Some(ids) = root.get("admin_telegram_ids") {
        let ids = normalize_telegram_ids(ids);
        root.insert("admin_telegram_ids".into(), ids);
    }

    if let Some(Value::Object(policy)) = root.get_mut("bot_access_policy") {
        let mode = policy
            .get("mode")
            .map_or_else(|| "all".to_owned(), py_str)
            .trim()
            .to_lowercase();
        let mode = if ["all", "off", "allowlist", "denylist"].contains(&mode.as_str()) {
            mode
        } else {
            "all".into()
        };
        policy.insert("mode".into(), Value::String(mode));
        for key in ["allow_bot_ids", "deny_bot_ids"] {
            let ids = policy
                .get(key)
                .map_or_else(|| json!([]), normalize_telegram_ids);
            policy.insert(key.into(), ids);
        }
        for (key, default) in [
            ("apply_in_private", true),
            ("apply_in_groups", true),
            ("apply_in_secretary", false),
        ] {
            let v = policy.get(key).map_or(default, py_truthy);
            policy.insert(key.into(), Value::Bool(v));
        }
    }

    if let Some(Value::Object(retention)) = root.get_mut("audit_retention") {
        for key in RETENTION_KEYS {
            if let Some(v) = retention.get_mut(key)
                && let Some(n) = py_int(v)
            {
                *v = json!(n.max(0));
            }
        }
    }

    if !root.contains_key("ui_theme") {
        let oled = root.get("oled_mode").is_some_and(py_truthy);
        root.insert("ui_theme".into(), json!(if oled { "oled" } else { "dark" }));
    }

    if today >= LEGACY_STT_REMOVAL_DAY
        && let Some(Value::String(model)) = root.get("stt_openai_model")
        && LEGACY_STT_MODELS.contains(&model.trim())
    {
        root.insert("stt_openai_model".into(), json!(DEFAULT_STT_MODEL));
    }

    let default_ctx = root
        .get("default_context_length")
        .cloned()
        .unwrap_or(json!(4096));
    if let Some(Value::Array(models)) = root.get_mut("models") {
        for model in models.iter_mut().filter_map(Value::as_object_mut) {
            if !model.contains_key("reasoning_mode") {
                let mode = if model.get("reasoning_enabled").is_some_and(py_truthy) {
                    let effort = model
                        .get("reasoning_effort")
                        .filter(|v| py_truthy(v))
                        .map_or_else(|| "medium".to_owned(), py_str)
                        .trim()
                        .to_lowercase();
                    if effort == "none" {
                        "off".to_owned()
                    } else {
                        effort
                    }
                } else {
                    "default".to_owned()
                };
                model.insert("reasoning_mode".into(), Value::String(mode));
            }
            if !model.contains_key("context_window_size") {
                model.insert("context_window_size".into(), default_ctx.clone());
            }
        }
    }
}

/// Список Telegram ID: строка через `,`/`;`/перевод строки, список или одно значение.
/// Нечисловое отбрасывается, повторы убираются, порядок сохраняется.
fn normalize_telegram_ids(value: &Value) -> Value {
    let items: Vec<String> = match value {
        Value::Null => Vec::new(),
        Value::String(s) => s
            .replace(['\n', ';'], ",")
            .split(',')
            .map(str::to_owned)
            .collect(),
        Value::Array(a) => a.iter().map(py_str).collect(),
        other => vec![py_str(other)],
    };
    let mut seen = Vec::new();
    for item in items {
        if let Ok(id) = item.trim().parse::<i64>()
            && !seen.contains(&id)
        {
            seen.push(id);
        }
    }
    json!(seen)
}

/// `str(x)` из Python для JSON-значений, которые реально встречаются в конфиге.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// `bool(x)` из Python.
fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `int(x)` из Python: целые, дробные (с отбрасыванием дробной части) и строки с целым.
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// Накладывает `raw` на умолчания типа `T`. Возвращает значение и пути (JSON Pointer)
/// полей, которые пришлось сбросить к умолчанию.
pub fn overlay<T>(raw: &Map<String, Value>) -> (T, Vec<String>)
where
    T: Default + Serialize + DeserializeOwned,
{
    let mut root = serde_json::to_value(T::default()).unwrap_or(Value::Null);
    let mut rejected = Vec::new();
    let valid = |v: &Value| serde_json::from_value::<T>(v.clone()).is_ok();
    overlay_into(&mut root, "", raw, &valid, &mut rejected);
    let value = serde_json::from_value(root).unwrap_or_default();
    (value, rejected)
}

fn overlay_into(
    root: &mut Value,
    ptr: &str,
    raw: &Map<String, Value>,
    valid: &dyn Fn(&Value) -> bool,
    rejected: &mut Vec<String>,
) {
    for (key, new) in raw {
        let child = format!("{ptr}/{}", key.replace('~', "~0").replace('/', "~1"));
        if let Value::Object(new_obj) = new
            && root.pointer(&child).is_some_and(Value::is_object)
        {
            overlay_into(root, &child, new_obj, valid, rejected);
            continue;
        }
        let Some(Value::Object(parent)) = root.pointer_mut(ptr) else {
            continue;
        };
        let old = parent.insert(key.clone(), new.clone());
        if valid(root) {
            continue;
        }
        if let Some(Value::Object(parent)) = root.pointer_mut(ptr) {
            match old {
                Some(old) => parent.insert(key.clone(), old),
                None => parent.remove(key),
            };
        }
        rejected.push(child);
    }
}

/// Полный разбор: правки Python, затем модели по одной, затем остальное.
pub fn parse_settings(mut raw: Map<String, Value>, today: u64) -> (Settings, Vec<String>) {
    python_fixups(&mut raw, today);
    let mut rejected = Vec::new();

    let raw_models = raw.remove("models");
    let models = match raw_models {
        None => None,
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    let Value::Object(obj) = item else {
                        rejected.push(format!("/models/{i}"));
                        return None;
                    };
                    let (model, bad) = overlay::<ModelConfig>(obj);
                    rejected.extend(bad.into_iter().map(|p| format!("/models/{i}{p}")));
                    Some(model)
                })
                .collect(),
        ),
        Some(_) => {
            rejected.push("/models".into());
            None
        }
    };

    let (mut settings, bad) = overlay::<Settings>(&raw);
    rejected.extend(bad);
    if let Some(models) = models {
        settings.models = models;
    }
    (settings, rejected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::{AccessMode, ReasoningMode, UiTheme};

    fn parse(v: Value) -> (Settings, Vec<String>) {
        let Value::Object(m) = v else { panic!() };
        parse_settings(m, 0)
    }

    #[test]
    fn empty_config_gives_defaults() {
        let (s, bad) = parse(json!({}));
        assert!(bad.is_empty());
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn admin_ids_from_string_like_python() {
        let (s, _) = parse(json!({"admin_telegram_ids": "1, 2;x\n2\n 3 "}));
        assert_eq!(s.admin_telegram_ids, vec![1, 2, 3]);
        let (s, _) = parse(json!({"admin_telegram_ids": [5, "6", "y", 5]}));
        assert_eq!(s.admin_telegram_ids, vec![5, 6]);
    }

    #[test]
    fn bad_field_falls_back_without_hurting_neighbours() {
        let (s, bad) = parse(
            json!({"temperature": "hot", "top_k": 7, "telegram_menu": {"enabled": "yes", "delete_menu_after_seconds": 60}}),
        );
        assert_eq!(s.temperature, 0.7);
        assert_eq!(s.top_k, 7);
        assert!(s.telegram_menu.enabled);
        assert_eq!(s.telegram_menu.delete_menu_after_seconds, 60);
        assert_eq!(bad, vec!["/temperature", "/telegram_menu/enabled"]);
    }

    #[test]
    fn unknown_keys_survive_roundtrip() {
        let (s, bad) = parse(
            json!({"future_flag": {"x": 1}, "mcp": {"servers": [{"name": "fs"}], "new_mcp_key": true}}),
        );
        assert!(bad.is_empty());
        let out = serde_json::to_value(&s).unwrap();
        assert_eq!(out["future_flag"], json!({"x": 1}));
        assert_eq!(out["mcp"]["new_mcp_key"], json!(true));
        assert_eq!(out["mcp"]["servers"][0]["name"], json!("fs"));
    }

    #[test]
    fn policy_and_retention_normalized() {
        let (s, _) = parse(json!({
            "bot_access_policy": {"mode": " AllowList ", "allow_bot_ids": "10;11", "apply_in_groups": 0},
            "audit_retention": {"mcp_tool_calls_days": -5, "secretary_events_days": "30", "mcp_access_audit_max": 9.7}
        }));
        assert_eq!(s.bot_access_policy.mode, AccessMode::Allowlist);
        assert_eq!(s.bot_access_policy.allow_bot_ids, vec![10, 11]);
        assert!(!s.bot_access_policy.apply_in_groups);
        assert_eq!(s.audit_retention.mcp_tool_calls_days, 0);
        assert_eq!(s.audit_retention.secretary_events_days, 30);
        assert_eq!(s.audit_retention.mcp_access_audit_max, 9);
    }

    #[test]
    fn models_migrated_one_by_one() {
        let (s, bad) = parse(json!({
            "default_context_length": 8192,
            "models": [
                {"id": "a", "reasoning_enabled": true, "reasoning_effort": "high", "api_type": "weird"},
                {"id": "b", "reasoning_enabled": true, "reasoning_effort": "none", "weight": "x"},
                "garbage"
            ]
        }));
        assert_eq!(s.models.len(), 2);
        assert_eq!(s.models[0].reasoning_mode, ReasoningMode::High);
        assert_eq!(s.models[0].context_window_size, 8192);
        assert_eq!(s.models[1].reasoning_mode, ReasoningMode::Off);
        assert_eq!(s.models[1].weight, 1);
        assert_eq!(
            bad,
            vec!["/models/0/api_type", "/models/1/weight", "/models/2"]
        );
        assert_eq!(s.models[0].extra["reasoning_enabled"], json!(true));
    }

    #[test]
    fn ui_theme_and_stt_migrations() {
        let (s, _) = parse(json!({"oled_mode": true}));
        assert_eq!(s.ui_theme, UiTheme::Oled);
        let mut m = json!({"stt_openai_model": "whisper-1"})
            .as_object()
            .unwrap()
            .clone();
        let (s, _) = parse_settings(m.clone(), LEGACY_STT_REMOVAL_DAY - 1);
        assert_eq!(s.stt_openai_model, "whisper-1");
        let (s, _) = parse_settings(std::mem::take(&mut m), LEGACY_STT_REMOVAL_DAY);
        assert_eq!(s.stt_openai_model, "gpt-transcribe");
    }
}
