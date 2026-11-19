//! Сверка с поведением Python 1.0.5.0. Эталон снят скриптом `fixtures/gen_python_golden.py`
//! (вызывает функции из `SnapMatch-new-ui` на сгенерированных входах).

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use serde_json::{Map, Value, json};
use snapmatch_core::settings::{ApiType, parse_settings};
use snapmatch_llm::anthropic_format::to_anthropic;
use snapmatch_llm::provider::{Provider, is_local_url};
use snapmatch_llm::request::build_request_params;
use snapmatch_llm::text::{
    clean_hidden_characters, clean_response, coerce_raw_argument, extract_raw_tool_calls,
    strip_raw_tool_calls,
};
use snapmatch_llm::tokens::{Heuristic, count_message_tokens, heuristic_token_count};
use snapmatch_llm::usage::Usage;

fn golden(section: &str) -> Vec<Value> {
    static DATA: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/python_golden.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    });
    DATA[section].as_array().unwrap().clone()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// Собирает все расхождения, чтобы видеть их сразу, а не по одному.
fn check(section: &str, mut f: impl FnMut(&Value) -> Option<String>) {
    let cases = golden(section);
    let failures: Vec<String> = cases.iter().filter_map(&mut f).collect();
    assert!(
        failures.is_empty(),
        "{section}: {} из {} расходятся:\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn clean_response_matches() {
    check("clean_response", |c| {
        let got = clean_response(s(&c["in"]));
        (got != s(&c["out"])).then(|| format!("{:?}\n  py: {:?}\n  rs: {got:?}", c["in"], c["out"]))
    });
}

#[test]
fn hidden_characters_match() {
    check("clean_hidden_characters", |c| {
        let got = clean_hidden_characters(s(&c["in"]));
        (got != s(&c["out"])).then(|| format!("{:?}: py {:?} rs {got:?}", c["in"], c["out"]))
    });
}

#[test]
fn heuristic_tokens_match() {
    check("heuristic_tokens", |c| {
        let got = heuristic_token_count(s(&c["in"]));
        (got as u64 != c["out"].as_u64().unwrap())
            .then(|| format!("{:?}: py {} rs {got}", c["in"], c["out"]))
    });
}

#[test]
fn raw_tool_calls_match() {
    check("raw_tool_calls", |c| {
        let text = s(&c["in"]);
        let calls: Vec<Value> = extract_raw_tool_calls(text)
            .into_iter()
            .map(|t| json!({"id": t.id, "function": {"name": t.name, "arguments": t.arguments}}))
            .collect();
        let stripped = strip_raw_tool_calls(text);
        (Value::Array(calls.clone()) != c["calls"] || stripped != s(&c["stripped"])).then(|| {
            format!(
                "{text:?}\n  py: {} | {:?}\n  rs: {calls:?} | {stripped:?}",
                c["calls"], c["stripped"]
            )
        })
    });
}

#[test]
fn coerce_argument_matches() {
    check("coerce_arg", |c| {
        let got = coerce_raw_argument(s(&c["in"]));
        (got != c["out"]).then(|| format!("{:?}: py {} rs {got}", c["in"], c["out"]))
    });
}

#[test]
fn provider_detection_matches() {
    check("provider", |c| {
        let url = s(&c["url"]);
        let openai = Provider::detect(url, ApiType::Openai).as_str();
        let anthropic = Provider::detect(url, ApiType::Anthropic).as_str();
        let local = match is_local_url(url) {
            Ok(b) => json!(b),
            Err(_) => json!("error"),
        };
        (openai != s(&c["provider_openai"])
            || anthropic != s(&c["provider_anthropic"])
            || local != c["local"])
            .then(|| {
                format!(
                    "{url}: py {}/{}/{} rs {openai}/{anthropic}/{local}",
                    c["provider_openai"], c["provider_anthropic"], c["local"]
                )
            })
    });
}

#[test]
fn usage_matches() {
    check("usage", |c| {
        let provider = (s(&c["provider"]) == "anthropic").then_some(Provider::Anthropic);
        let u = Usage::from_json(&c["usage"], provider);
        let got = json!([u.input, u.output, u.total]);
        (got != c["out"])
            .then(|| format!("{} {}: py {} rs {got}", c["usage"], c["provider"], c["out"]))
    });
}

/// Python-сборщик получает «сырой» словарь модели, а приложение до него нормализует конфиг
/// (`SettingsManager.__init__`). Rust повторяет поведение приложения, поэтому пропускаем
/// входы, которые в работающей 1.0.x до сборщика не доходят:
/// - `reasoning_mode: "none"` — при загрузке конфига становится `default`;
/// - legacy `reasoning_enabled` с пустым `reasoning_effort` — при загрузке становится `medium`.
fn unreachable_in_app(model: &Value) -> bool {
    model.get("reasoning_mode") == Some(&json!("none"))
        || (model.get("reasoning_mode").is_none()
            && model.get("reasoning_enabled") == Some(&json!(true))
            && !model
                .get("reasoning_effort")
                .is_some_and(|e| e.as_str().is_some_and(|s| !s.is_empty())))
}

#[test]
fn request_params_match() {
    check("request_params", |c| {
        if unreachable_in_app(&c["model"]) {
            return None;
        }
        let mut raw = c["settings"].as_object().unwrap().clone();
        let mut model = c["model"].clone();
        model["id"] = json!("m");
        raw.insert("models".into(), json!([model]));
        let (settings, _) = parse_settings(raw, 0);
        let mut got = build_request_params(
            "m",
            vec![],
            &settings,
            &settings.models[0],
            c["anthropic"].as_bool().unwrap(),
        );
        got.remove("messages");
        let got = Value::Object(got);
        (got != c["out"]).then(|| {
            format!(
                "{} {} anth={}\n  py: {}\n  rs: {got}",
                c["model"], c["settings"], c["anthropic"], c["out"]
            )
        })
    });
}

#[test]
fn anthropic_conversion_matches() {
    check("anthropic_messages", |c| {
        let (system, msgs) = to_anthropic(c["in"].as_array().unwrap());
        let got = json!([system, msgs]);
        (got != c["out"]).then(|| format!("{}\n  py: {}\n  rs: {got}", c["in"], c["out"]))
    });
}

#[test]
fn message_tokens_match() {
    check("message_tokens", |c| {
        let got =
            count_message_tokens(c["in"].as_array().unwrap(), c["model"].as_str(), &Heuristic);
        (got as u64 != c["out"].as_u64().unwrap())
            .then(|| format!("{} {}: py {} rs {got}", c["in"], c["model"], c["out"]))
    });
}

#[test]
fn fixture_is_not_empty() {
    let total: usize = ["clean_response", "raw_tool_calls", "request_params"]
        .iter()
        .map(|k| golden(k).len())
        .sum();
    assert!(total > 1000);
    let _ = Map::<String, Value>::new();
}
