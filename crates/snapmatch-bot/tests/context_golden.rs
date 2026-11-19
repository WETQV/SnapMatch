//! Сверка шагов сборки контекста с Python 1.0.5.0 (`fixtures/gen_context_golden.py`).

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use serde_json::{Value, json};
use snapmatch_bot::context::{available_context, merge_roles, prepare, trim_final};
use snapmatch_bot::prompt::{PromptUser, PromptVars, render};
use snapmatch_llm::tokens::Heuristic;

fn golden(section: &str) -> Vec<Value> {
    static DATA: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/context_golden.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    });
    DATA[section].as_array().unwrap().clone()
}

fn check(section: &str, mut f: impl FnMut(&Value) -> Option<String>) {
    let cases = golden(section);
    let failures: Vec<String> = cases.iter().filter_map(&mut f).collect();
    assert!(
        failures.is_empty(),
        "{section}: {} из {}:\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn alternate_matches() {
    check("alternate", |c| {
        let got = Value::Array(merge_roles(
            c["in"].as_array().unwrap(),
            c["system"].as_object().map(|_| &c["system"]),
        ));
        (got != c["out"]).then(|| format!("in {}\n py {}\n rs {got}", c["in"], c["out"]))
    });
}

#[test]
fn prepare_matches() {
    let no_images = |_: &str, _: Option<&str>| None;
    check("prepare", |c| {
        let got = Value::Array(prepare(c["in"].as_array().unwrap(), false, &no_images));
        (got != c["out"]).then(|| format!("in {}\n py {}\n rs {got}", c["in"], c["out"]))
    });
}

#[test]
fn trim_final_matches() {
    check("trim", |c| {
        let avail = available_context(
            c["window"].as_u64().unwrap() as u32,
            c["max_tokens"].as_i64().unwrap(),
        );
        let (got, trimmed) = trim_final(c["in"].as_array().unwrap().clone(), avail, &Heuristic);
        let got = Value::Array(got);
        (got != c["out"] || trimmed != c["trimmed"].as_bool().unwrap()).then(|| {
            format!(
                "window {} mt {}\n py {} {}\n rs {got} {trimmed}",
                c["window"], c["max_tokens"], c["out"], c["trimmed"]
            )
        })
    });
}

#[test]
fn budget_matches() {
    check("budget", |c| {
        let got = available_context(
            c["window"].as_u64().unwrap() as u32,
            c["max_tokens"].as_i64().unwrap(),
        );
        (got as u64 != c["out"].as_u64().unwrap()).then(|| {
            format!(
                "{} {}: py {} rs {got}",
                c["window"], c["max_tokens"], c["out"]
            )
        })
    });
}

#[test]
fn prompt_matches() {
    check("prompt", |c| {
        let mut v = PromptVars::new("qwen");
        v.user = c["user"].as_object().map(|u| PromptUser {
            first_name: u["first_name"].as_str().map(str::to_owned),
            username: None,
            telegram_id: u["telegram_id"].as_i64().unwrap(),
        });
        v.chat_id = Some(-100);
        v.chat_title = c["chat_title"].as_str().map(str::to_owned);
        v.chat_type = Some(
            if v.chat_title.is_some() {
                "group"
            } else {
                "private"
            }
            .into(),
        );
        v.extra = vec![("owner_name".into(), "Вет".into())];
        let got = json!(render(c["prompt"].as_str().unwrap(), &v));
        (got != c["out"]).then(|| format!("{}\n py {}\n rs {got}", c["prompt"], c["out"]))
    });
}
