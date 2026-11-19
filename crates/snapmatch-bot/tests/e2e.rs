//! Бот целиком: фальшивый Telegram и фальшивая модель на wiremock, настоящие база и настройки
//! во временном каталоге.

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use std::time::Duration;

use serde_json::{Value, json};
use snapmatch_bot::runtime::Runtime;
use snapmatch_core::paths::DataDir;
use snapmatch_core::secret::Secret;
use snapmatch_core::settings::{ModelConfig, Settings, SettingsStore};
use snapmatch_core::store::messages::{self, HistoryFilter};
use wiremock::matchers::path_regex;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn ok(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": result}))
}

struct World {
    _dir: tempfile::TempDir,
    data: DataDir,
    tg: MockServer,
    llm: MockServer,
}

async fn world(updates: Value) -> World {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir::at(dir.path());
    let tg = MockServer::start().await;
    let llm = MockServer::start().await;
    let settings = Settings {
        telegram_token: Secret::new("1:TEST"),
        models: vec![ModelConfig {
            id: "m".into(),
            api_key: Secret::new("k"),
            base_url: format!("{}/v1", llm.uri()),
            ..ModelConfig::default()
        }],
        ..Settings::default()
    };
    SettingsStore::open(data.clone())
        .unwrap()
        .save(&settings)
        .unwrap();

    Mock::given(path_regex("getMe$"))
        .respond_with(ok(
            json!({"id": 99, "is_bot": true, "first_name": "Snap", "username": "SnapBot"}),
        ))
        .mount(&tg)
        .await;
    Mock::given(path_regex("deleteWebhook$"))
        .respond_with(ok(json!(true)))
        .mount(&tg)
        .await;
    Mock::given(path_regex("getUpdates$"))
        .respond_with(ok(updates))
        .up_to_n_times(1)
        .mount(&tg)
        .await;
    Mock::given(path_regex("getUpdates$"))
        .respond_with(ok(json!([])).set_delay(Duration::from_millis(200)))
        .mount(&tg)
        .await;
    Mock::given(path_regex("sendChatAction$"))
        .respond_with(ok(json!(true)))
        .mount(&tg)
        .await;
    Mock::given(path_regex("sendMessage$"))
        .respond_with(ok(
            json!({"message_id": 500, "date": 0, "chat": {"id": 7, "type": "private"}}),
        ))
        .mount(&tg)
        .await;
    Mock::given(path_regex("chat/completions$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices": [{"message": {"content": "Привет, Аня!"}}], "usage": {"prompt_tokens": 20, "completion_tokens": 3}})))
        .mount(&llm)
        .await;
    World {
        _dir: dir,
        data,
        tg,
        llm,
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

async fn sent(tg: &MockServer) -> Vec<Value> {
    tg.received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/sendMessage"))
        .map(|r| r.body_json().unwrap())
        .collect()
}

async fn run_until(w: &World, done: impl AsyncFn() -> bool) -> std::sync::Arc<Runtime> {
    let rt = Runtime::start_with(w.data.clone(), Some(&w.tg.uri()))
        .await
        .unwrap();
    let handle = tokio::spawn(std::sync::Arc::clone(&rt).run());
    for _ in 0..50 {
        if done().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    rt.shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
    rt
}

#[tokio::test]
async fn private_message_gets_answer_and_history() {
    let w = world(json!([{"update_id": 1, "message": {
        "message_id": 10, "date": now(), "chat": {"id": 7, "type": "private"},
        "from": {"id": 7, "is_bot": false, "first_name": "Аня"}, "text": "привет"
    }}]))
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;

    let replies = sent(&w.tg).await;
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["text"], "Привет, Аня!");
    assert_eq!(replies[0]["reply_parameters"]["message_id"], 10);

    let model_req: Value = w.llm.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    let msgs = model_req["messages"].as_array().unwrap();
    assert_eq!(msgs[0]["role"], "system");
    assert_eq!(
        msgs.last().unwrap(),
        &json!({"role": "user", "content": "привет"})
    );

    let history = rt
        .db
        .run(|c| {
            messages::active(
                c,
                &HistoryFilter {
                    chat_id: Some(7),
                    ..Default::default()
                },
                10,
            )
        })
        .await
        .unwrap();
    assert_eq!(
        history
            .iter()
            .map(|m| (m.role.as_str(), m.content.as_str()))
            .collect::<Vec<_>>(),
        [("user", "привет"), ("assistant", "Привет, Аня!")]
    );
    assert_eq!(
        rt.stats
            .input_tokens
            .load(std::sync::atomic::Ordering::Relaxed),
        20
    );
}

#[tokio::test]
async fn group_without_mention_is_stored_not_answered() {
    let w = world(json!([
        {"update_id": 1, "message": {"message_id": 1, "date": now(), "chat": {"id": -5, "type": "supergroup", "title": "Чат"},
            "from": {"id": 8, "is_bot": false, "first_name": "Бо"}, "text": "просто болтаем"}},
        {"update_id": 2, "message": {"message_id": 2, "date": now(), "chat": {"id": -5, "type": "supergroup", "title": "Чат"},
            "from": {"id": 8, "is_bot": false, "first_name": "Бо"}, "text": "@snapbot как дела?",
            "entities": [{"type": "mention", "offset": 0, "length": 8}]}}
    ]))
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;
    assert_eq!(sent(&w.tg).await.len(), 1, "ответ только на обращение");
    let model_req: Value = w.llm.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    let last = model_req["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(
        last["content"], "Бо: @snapbot как дела?",
        "в истории группы — с автором"
    );
    let system = model_req["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("просто болтаем"),
        "болтовня видна в снимке контекста группы"
    );
    let stored = rt
        .db
        .run(|c| {
            messages::active(
                c,
                &HistoryFilter {
                    chat_id: Some(-5),
                    ..Default::default()
                },
                10,
            )
        })
        .await
        .unwrap();
    assert_eq!(stored.len(), 3);
}

#[tokio::test]
async fn old_backlog_is_stored_silently() {
    let w = world(json!([{"update_id": 1, "message": {
        "message_id": 10, "date": now() - 3600, "chat": {"id": 7, "type": "private"},
        "from": {"id": 7, "is_bot": false, "first_name": "Аня"}, "text": "пока бот спал"
    }}]))
    .await;
    let rt = run_until(&w, async || false).await;
    assert!(sent(&w.tg).await.is_empty());
    let stored = rt
        .db
        .run(|c| {
            messages::active(
                c,
                &HistoryFilter {
                    chat_id: Some(7),
                    ..Default::default()
                },
                10,
            )
        })
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
}
