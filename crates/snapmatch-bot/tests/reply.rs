//! Отправка ответа против mock-сервера Telegram.

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};
use snapmatch_bot::reply::{Formatting, Target, send_answer, stream_answer};
use snapmatch_core::secret::Secret;
use snapmatch_core::settings::RichMessages;
use snapmatch_llm::engine::TextStream;
use snapmatch_telegram::Bot;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{body_string_contains, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn ok(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": result}))
}

fn sent_message() -> Value {
    json!({"message_id": 9, "date": 0, "chat": {"id": 7, "type": "private"}})
}

fn bad(desc: &str) -> ResponseTemplate {
    ResponseTemplate::new(400)
        .set_body_json(json!({"ok": false, "error_code": 400, "description": desc}))
}

async fn bot(server: &MockServer) -> Bot {
    #[expect(
        deprecated,
        reason = "rustls 0.23: сохраняем ring для совместимости сборок Android и Windows"
    )]
    let _ = rustls::crypto::ring::default_provider().install_default();
    Bot::with_api_url(reqwest::Client::new(), Secret::new("1:T"), &server.uri())
}

fn target() -> Target {
    Target {
        chat_id: 7,
        reply_to: Some(3),
        private: true,
        ..Target::default()
    }
}

async fn calls(server: &MockServer) -> Vec<(String, Value)> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| {
            (
                r.url.path().rsplit('/').next().unwrap().to_owned(),
                r.body_json().unwrap_or(Value::Null),
            )
        })
        .collect()
}

#[tokio::test]
async fn html_answer_with_reply() {
    let server = MockServer::start().await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(sent_message()))
        .mount(&server)
        .await;
    let f = Formatting {
        enabled: true,
        ..Formatting::default()
    };
    send_answer(&bot(&server).await, &target(), "**Готово** и a < b", &f)
        .await
        .unwrap();
    let c = calls(&server).await;
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].1["text"], "<b>Готово</b> и a &lt; b");
    assert_eq!(c[0].1["parse_mode"], "HTML");
    assert_eq!(c[0].1["reply_parameters"]["message_id"], 3);
}

#[tokio::test]
async fn rich_rejected_falls_back_with_table_as_code() {
    let server = MockServer::start().await;
    Mock::given(path_regex("sendRichMessage$"))
        .respond_with(bad("Bad Request: not supported"))
        .mount(&server)
        .await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(sent_message()))
        .mount(&server)
        .await;
    let f = Formatting {
        enabled: true,
        rich: RichMessages {
            enabled: true,
            ..RichMessages::default()
        },
    };
    send_answer(
        &bot(&server).await,
        &target(),
        "| a | b |\n|---|---|\n| 1 | 2 |",
        &f,
    )
    .await
    .unwrap();
    let c = calls(&server).await;
    assert_eq!(c[0].0, "sendRichMessage");
    assert_eq!(c[1].0, "sendMessage");
    assert!(
        c[1].1["text"]
            .as_str()
            .unwrap()
            .starts_with("<pre><code>a | b\n"),
        "{}",
        c[1].1["text"]
    );
}

#[tokio::test]
async fn rejected_html_part_resent_as_text() {
    let server = MockServer::start().await;
    Mock::given(path_regex("sendMessage$"))
        .and(body_string_contains("\"parse_mode\":\"HTML\""))
        .respond_with(bad("Bad Request: can't parse entities"))
        .mount(&server)
        .await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(sent_message()))
        .mount(&server)
        .await;
    let f = Formatting {
        enabled: true,
        ..Formatting::default()
    };
    send_answer(&bot(&server).await, &target(), "**жирно** &", &f)
        .await
        .unwrap();
    let c = calls(&server).await;
    assert_eq!(c.len(), 2);
    assert_eq!(c[1].1["text"], "жирно &");
    assert!(c[1].1.get("parse_mode").is_none());
}

fn slow_stream(parts: Vec<&'static str>, gap: Duration) -> TextStream {
    Box::pin(futures_util::stream::iter(parts).then(move |p| async move {
        tokio::time::sleep(gap).await;
        Ok(p.to_owned())
    }))
}

#[tokio::test]
async fn stream_uses_drafts_then_final_message() {
    let server = MockServer::start().await;
    Mock::given(path_regex("sendMessageDraft$"))
        .respond_with(ok(json!(true)))
        .mount(&server)
        .await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(sent_message()))
        .mount(&server)
        .await;
    let f = Formatting {
        enabled: true,
        rich: RichMessages {
            stream_draft_interval_seconds: 0.3,
            ..RichMessages::default()
        },
    };
    let parts = vec![
        "<think>хм</think>",
        "Первая часть ответа, ",
        "достаточно длинная для черновика. ",
        "**Итог**.",
    ];
    let out = stream_answer(
        &bot(&server).await,
        &target(),
        slow_stream(parts, Duration::from_millis(200)),
        &f,
        CancellationToken::new(),
        42,
    )
    .await
    .unwrap();
    assert!(!out.stopped);
    assert_eq!(
        out.text,
        "Первая часть ответа, достаточно длинная для черновика. **Итог**."
    );
    let c = calls(&server).await;
    assert_eq!(c[0].0, "sendMessageDraft");
    assert_eq!(c[0].1["text"], "", "сразу «Thinking…» с кнопкой");
    assert_eq!(c[0].1["can_stop"], true);
    assert!(c.iter().filter(|(m, _)| m == "sendMessageDraft").count() >= 2);
    let last = c.last().unwrap();
    assert_eq!(last.0, "sendMessage");
    assert!(last.1["text"].as_str().unwrap().contains("<b>Итог</b>"));
}

#[tokio::test]
async fn stop_button_ends_generation_and_keeps_text() {
    let server = MockServer::start().await;
    Mock::given(path_regex("sendMessageDraft$"))
        .respond_with(ok(json!(true)))
        .mount(&server)
        .await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(sent_message()))
        .mount(&server)
        .await;
    let stop = CancellationToken::new();
    let s = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(350)).await;
        s.cancel();
    });
    let parts = vec![
        "Начало ответа. ",
        "Продолжение ",
        "которое не придёт",
        "и это тоже",
    ];
    let out = stream_answer(
        &bot(&server).await,
        &target(),
        slow_stream(parts, Duration::from_millis(200)),
        &Formatting::default(),
        stop,
        1,
    )
    .await
    .unwrap();
    assert!(out.stopped);
    assert_eq!(out.text, "Начало ответа.");
    assert_eq!(
        calls(&server).await.last().unwrap().1["text"],
        "Начало ответа."
    );
}

#[tokio::test]
async fn group_stream_without_drafts() {
    let server = MockServer::start().await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(sent_message()))
        .mount(&server)
        .await;
    let t = Target {
        chat_id: -100,
        private: false,
        ..Target::default()
    };
    stream_answer(
        &bot(&server).await,
        &t,
        slow_stream(vec!["Привет"], Duration::ZERO),
        &Formatting::default(),
        CancellationToken::new(),
        1,
    )
    .await
    .unwrap();
    let c = calls(&server).await;
    assert_eq!(c.len(), 1, "в группе черновиков нет: {c:?}");
}
