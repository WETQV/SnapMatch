//! Сверка Markdown → HTML с Python 1.0.5.0 (`fixtures/gen_format_golden.py`).
//! Входы со спецсимволами HTML пропускаются: в 1.0.x они экранировались с ошибками
//! (это исправлено и проверяется в `format.rs`).

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use serde_json::Value;
use snapmatch_bot::format::{clean_hidden, html_to_plain, markdown_to_html, render};

fn golden(section: &str) -> Vec<Value> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/format_golden.json"
    );
    let data: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    data[section].as_array().unwrap().clone()
}

fn comparable(s: &str) -> bool {
    // `_курсив_` вплотную к блоку кода: в 1.0.x заглушка блока была словом
    // (PROTECTEDBLOCK0PLACEHOLDER) и ломала курсив рядом с кодом; здесь курсив работает.
    !s.contains(['<', '>', '&', '"', '\'']) && !(s.contains("```") && s.contains('_'))
}

#[test]
fn html_matches_python() {
    let cases = golden("html");
    let mut checked = 0;
    let mut failures = Vec::new();
    for c in &cases {
        let input = c["in"].as_str().unwrap();
        if !comparable(input) {
            continue;
        }
        checked += 1;
        let got = markdown_to_html(&clean_hidden(input));
        if got != c["out"].as_str().unwrap() {
            failures.push(format!("{input:?}\n  py {:?}\n  rs {got:?}", c["out"]));
        }
    }
    assert!(checked > 300, "проверено {checked}");
    assert!(
        failures.is_empty(),
        "{} из {checked}:\n{}",
        failures.len(),
        failures
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn html_detection_matches_python() {
    for c in golden("has_md")
        .iter()
        .filter(|c| comparable(c["in"].as_str().unwrap()))
    {
        let input = c["in"].as_str().unwrap();
        assert_eq!(render(input).1, c["out"].as_bool().unwrap(), "{input:?}");
    }
}

#[test]
fn plain_matches_python() {
    for c in golden("plain") {
        assert_eq!(
            html_to_plain(c["in"].as_str().unwrap()),
            c["out"].as_str().unwrap()
        );
    }
}
