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
    world_with(updates, |_| {}).await
}

async fn world_with(updates: Value, tweak: impl FnOnce(&mut Settings)) -> World {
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
    let mut settings = settings;
    tweak(&mut settings);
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
    for m in ["editMessageText$", "answerCallbackQuery$", "deleteMessage$"] {
        Mock::given(path_regex(m))
            .respond_with(ok(json!(true)))
            .mount(&tg)
            .await;
    }
    Mock::given(path_regex("getStickerSet$"))
        .respond_with(ok(json!({"name": "Pack", "title": "Мой пак", "sticker_type": "custom_emoji", "stickers": [
            {"file_id": "a", "type": "custom_emoji", "is_animated": true, "emoji": "📊", "custom_emoji_id": "111"},
            {"file_id": "b", "type": "custom_emoji", "is_animated": true, "emoji": "⚙️", "custom_emoji_id": "222"},
            {"file_id": "c", "type": "custom_emoji", "emoji": "🐱", "custom_emoji_id": "333"}
        ]})))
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
        // Wiremock видит sendMessage до HTTP-ответа. Задание завершается после записи истории.
        if done().await && rt.scheduler.counts() == (0, 0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    rt.shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
    rt
}

#[tokio::test]
async fn stopping_interrupts_polling_conflict_wait() {
    let w = world(json!([])).await;
    let rt = Runtime::start_with(w.data.clone(), Some(&w.tg.uri()))
        .await
        .unwrap();
    let conflict = Mock::given(path_regex("getUpdates$"))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({
            "ok": false, "error_code": 409, "description": "Conflict"
        })))
        .with_priority(1)
        .expect(1)
        .mount_as_scoped(&w.tg)
        .await;
    let run = tokio::spawn(std::sync::Arc::clone(&rt).run());
    tokio::time::timeout(Duration::from_secs(3), conflict.wait_until_satisfied())
        .await
        .unwrap();
    // Дать HTTP-ответу попасть в ветку 409, где раньше была пауза в 10 секунд.
    tokio::time::sleep(Duration::from_millis(100)).await;
    rt.shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(2), run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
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

async fn calls(tg: &MockServer, method: &str) -> Vec<Value> {
    tg.received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with(method))
        .map(|r| r.body_json().unwrap())
        .collect()
}

fn text_msg(id: i64, from: i64, text: &str, entities: Value) -> Value {
    json!({"message_id": id, "date": now(), "chat": {"id": from, "type": "private"}, "from": {"id": from, "is_bot": false, "first_name": "Ветка"}, "text": text, "entities": entities})
}

fn callback(id: &str, from: i64, data: &str, menu_message: i64) -> Value {
    json!({"id": id, "from": {"id": from, "first_name": "Ветка"}, "data": data,
        "message": {"message_id": menu_message, "date": now(), "chat": {"id": from, "type": "private"}}})
}

#[tokio::test]
async fn admin_menu_pause_stops_answers() {
    let cmd = json!([{"type": "bot_command", "offset": 0, "length": 5}]);
    let w = world_with(
        json!([
            {"update_id": 1, "message": text_msg(1, 7, "/menu", cmd)},
            {"update_id": 2, "callback_query": callback("c1", 7, "menu:server:pause", 500)},
        ]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;

    let menu = &calls(&w.tg, "/sendMessage").await[0];
    assert_eq!(menu["parse_mode"], "HTML");
    assert!(
        menu["text"].as_str().unwrap().contains("Привет, Ветка!"),
        "{}",
        menu["text"]
    );
    let buttons: Vec<&str> = menu["reply_markup"]["inline_keyboard"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r.as_array().unwrap())
        .map(|b| b["text"].as_str().unwrap())
        .collect();
    // Тестовый Telegram отдаёт /menu и нажатие одной пачкой, нажатие может обработаться
    // раньше открытия меню — тогда меню уже показывает «Продолжить».
    assert!(buttons.contains(&"📊 Сводка"), "{buttons:?}");
    assert!(
        buttons
            .iter()
            .any(|b| b.contains("Пауза") || b.contains("Продолжить")),
        "{buttons:?}"
    );
    assert!(rt.paused.load(std::sync::atomic::Ordering::Relaxed));
    let edits = calls(&w.tg, "/editMessageText").await;
    assert!(
        edits
            .iter()
            .any(|e| e["text"].as_str().unwrap().contains("на паузе")),
        "{edits:?}"
    );
}

#[tokio::test]
async fn regular_user_cannot_open_admin_sections() {
    let w = world(
        json!([{"update_id": 1, "callback_query": callback("c1", 8, "menu:models:open", 500)}]),
    )
    .await;
    let tg = &w.tg;
    run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    let answer = &calls(&w.tg, "/answerCallbackQuery").await[0];
    assert_eq!(answer["text"], "Это только для администраторов.");
    assert!(calls(&w.tg, "/editMessageText").await.is_empty());
}

#[tokio::test]
async fn emoji_pack_link_sets_custom_icons() {
    let w = world_with(
        json!([
            {"update_id": 1, "callback_query": callback("c1", 7, "menu:appearance:pack", 500)},
        ]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    // Ссылка приходит отдельным сообщением.
    let link =
        serde_json::from_value(text_msg(2, 7, "https://t.me/addemoji/Pack", json!([]))).unwrap();
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &link)
            .await
            .unwrap()
    );
    let ids = rt.settings().telegram_menu.custom_emoji_ids.clone();
    assert_eq!(ids.get("status"), Some(&json!("111")));
    assert_eq!(
        ids.get("settings"),
        Some(&json!("222")),
        "⚙️ совпал с ⚙ несмотря на U+FE0F"
    );
    let reply = calls(&w.tg, "/sendMessage").await.last().unwrap()["text"].clone();
    assert!(
        reply.as_str().unwrap().contains("поставил 2 эмодзи"),
        "{reply}"
    );
}

fn seed_users(w: &World, list: &[(i64, &str, i64)]) {
    let (conn, _) = snapmatch_core::db::open(&w.data.resolve_relative("database.db")).unwrap();
    for (id, name, prio) in list {
        let u =
            snapmatch_core::store::users::ensure(&conn, *id, Some(name), Some(name), None).unwrap();
        snapmatch_core::store::users::set_priority(&conn, u.id, *prio).unwrap();
    }
}

async fn user(rt: &Runtime, id: i64) -> snapmatch_core::store::users::User {
    rt.db
        .run(move |c| snapmatch_core::store::users::by_telegram_id(c, id))
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn users_card_ban_with_confirm_and_priority_cap() {
    let w = world_with(
        json!([
            {"update_id": 1, "callback_query": callback("c1", 7, "menu:users:view:20", 500)},
            {"update_id": 2, "callback_query": callback("c2", 7, "menu:users:ban_confirm:20", 500)},
            {"update_id": 3, "callback_query": callback("c3", 7, "menu:users:ban:20", 500)},
            {"update_id": 4, "callback_query": callback("c4", 7, "menu:users:prio_up:21", 500)},
            {"update_id": 5, "callback_query": callback("c5", 7, "menu:users:ban:7", 500)},
        ]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    seed_users(&w, &[(7, "admin", 0), (20, "anya", 0), (21, "vip", 99)]);
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        calls(tg, "/answerCallbackQuery").await.len() >= 5
    })
    .await;

    let edits = calls(&w.tg, "/editMessageText").await;
    assert!(
        edits
            .iter()
            .any(|e| e["text"].as_str().unwrap().contains("Заблокировать anya?")),
        "подтверждение показано"
    );
    assert!(user(&rt, 20).await.is_banned);
    assert_eq!(
        user(&rt, 21).await.priority,
        99,
        "выше 99 нельзя — иначе станет админом"
    );
    assert!(!user(&rt, 7).await.is_banned, "себя не заблокировать");
    let answers: Vec<String> = calls(&w.tg, "/answerCallbackQuery")
        .await
        .iter()
        .filter_map(|a| a["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        answers.iter().any(|a| a.contains("Себя и администраторов")),
        "{answers:?}"
    );
}

#[tokio::test]
async fn users_find_by_text() {
    let w = world_with(
        json!([{"update_id": 1, "callback_query": callback("c1", 7, "menu:users:find", 500)}]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    seed_users(
        &w,
        &[
            (7, "admin", 0),
            (30, "kate", 0),
            (31, "katya", 0),
            (32, "bob", 0),
        ],
    );
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    let msg = serde_json::from_value(text_msg(2, 7, "kat", json!([]))).unwrap();
    assert!(snapmatch_bot::menu::consume_input(&rt, &msg).await.unwrap());
    let list = calls(&w.tg, "/sendMessage").await.last().unwrap().clone();
    let buttons: Vec<String> = list["reply_markup"]["inline_keyboard"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r.as_array().unwrap().clone())
        .map(|b| b["text"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        buttons.iter().any(|b| b.contains("kate")) && buttons.iter().any(|b| b.contains("katya"))
    );
    assert!(!buttons.iter().any(|b| b.contains("bob")), "{buttons:?}");
}

#[tokio::test]
async fn last_model_cannot_be_disabled() {
    let w = world_with(
        json!([{"update_id": 1, "callback_query": callback("c1", 7, "menu:models:toggle:0", 500)}]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    assert!(rt.settings().models[0].active);
    assert_eq!(
        calls(&w.tg, "/answerCallbackQuery").await[0]["text"],
        "Нельзя выключить последнюю включённую модель."
    );
}

async fn admin_world(updates: Value) -> World {
    world_with(updates, |s| {
        s.admin_telegram_ids = vec![7];
        s.system_prompt = "Старый промпт".into();
    })
    .await
}

fn msg(text: &str) -> snapmatch_telegram::types::Message {
    serde_json::from_value(text_msg(2, 7, text, json!([]))).unwrap()
}

#[tokio::test]
async fn prompt_edit_and_template_without_automatic_history() {
    let w = admin_world(
        json!([{"update_id": 1, "callback_query": callback("c1", 7, "menu:prompt:edit", 500)}]),
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &msg("Ты {{char}}, отвечай кратко. {{usr_name}}"))
            .await
            .unwrap()
    );
    assert_eq!(
        rt.settings().system_prompt,
        "Ты {{char}}, отвечай кратко. {{usr_name}}"
    );
    let screen = calls(&w.tg, "/sendMessage").await.last().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        screen.contains("<blockquote expandable>") && screen.contains("usr_name"),
        "{screen}"
    );

    let store = SettingsStore::open(w.data.clone()).unwrap();
    assert!(store.load_prompt_history().is_empty());

    // Сохранить текущий промпт как шаблон «Кратко».
    let key = snapmatch_bot::menu::test_hooks::set_pending_template_name(&rt, 7, 7);
    assert!(key);
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &msg("Кратко"))
            .await
            .unwrap()
    );
    let templates = store.load_prompt_templates();
    assert_eq!(templates[0]["name"], "Кратко");
}

#[tokio::test]
async fn generation_param_validation() {
    let w = admin_world(json!([{"update_id": 1, "callback_query": callback("c1", 7, "menu:gen:set:temperature", 500)}])).await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &msg("5"))
            .await
            .unwrap()
    );
    assert!(
        calls(&w.tg, "/sendMessage").await.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Нужно от 0 до 2")
    );
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &msg("0,3"))
            .await
            .unwrap(),
        "ждём повторного ввода"
    );
    assert!((rt.settings().temperature - 0.3).abs() < 1e-9);
}

fn seed_group(w: &World, chat: i64, title: &str) {
    use snapmatch_core::store::{messages as m, users as u};
    let (conn, _) = snapmatch_core::db::open(&w.data.resolve_relative("database.db")).unwrap();
    m::upsert_group(&conn, chat, "supergroup", Some(title)).unwrap();
    let user = u::ensure(&conn, 40, Some("member"), Some("Участник"), None).unwrap();
    for (role, text, addressed) in [
        ("user", "болтовня", false),
        ("user", "@snapbot привет", true),
        ("assistant", "привет!", true),
    ] {
        m::add(
            &conn,
            &m::NewMessage {
                chat_id: Some(chat),
                chat_type: Some("supergroup".into()),
                is_addressed: addressed,
                ..m::NewMessage::new(user.id, role, text)
            },
        )
        .unwrap();
    }
}

#[tokio::test]
async fn groups_ban_with_confirm_and_reset_keeps_chatter() {
    let w = world_with(
        json!([
            {"update_id": 1, "callback_query": callback("c1", 7, "menu:groups:ban_confirm:-100", 500)},
            {"update_id": 2, "callback_query": callback("c2", 7, "menu:groups:ban:-100", 500)},
            {"update_id": 3, "callback_query": callback("c3", 7, "menu:groups:reset:-100", 500)},
        ]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    seed_group(&w, -100, "Котики");
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        calls(tg, "/answerCallbackQuery").await.len() >= 3
    })
    .await;
    let edits = calls(&w.tg, "/editMessageText").await;
    assert!(edits.iter().any(|e| {
        e["text"]
            .as_str()
            .unwrap()
            .contains("Заблокировать «Котики»?")
    }));
    assert!(
        rt.db
            .run(|c| messages::is_group_banned(c, -100))
            .await
            .unwrap()
    );
    let left = rt
        .db
        .run(|c| {
            messages::active(
                c,
                &HistoryFilter {
                    chat_id: Some(-100),
                    ..Default::default()
                },
                10,
            )
        })
        .await
        .unwrap();
    assert_eq!(
        left.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
        ["болтовня"],
        "разговор с ботом забыт, болтовня осталась"
    );
}

#[tokio::test]
async fn group_menu_history_respects_administrator_permissions() {
    for (status, expected_count) in [("member", 3), ("administrator", 1)] {
        let mut confirm = callback("confirm", 40, "menu:history:clear_confirm", 500);
        confirm["message"]["chat"] = json!({"id": -100, "type": "supergroup"});
        let w = world(json!([])).await;
        seed_group(&w, -100, "Котики");
        Mock::given(path_regex("getChatMember$"))
            .respond_with(ok(json!({"status": status, "user": confirm["from"]})))
            .mount(&w.tg)
            .await;
        let rt = Runtime::start_with(w.data.clone(), Some(&w.tg.uri()))
            .await
            .unwrap();
        let mut clear = confirm.clone();
        clear["id"] = json!("clear");
        clear["data"] = json!("menu:history:clear");
        for press in [confirm, clear] {
            snapmatch_bot::menu::on_callback(&rt, serde_json::from_value(press).unwrap())
                .await
                .unwrap();
        }
        let replies = calls(&w.tg, "/answerCallbackQuery").await;
        assert_eq!(replies.len(), 2);
        assert!(replies.iter().all(|reply| {
            reply["show_alert"].as_bool().unwrap_or(false) == (status == "member")
        }));
        let stored = rt
            .db
            .run(|c| {
                messages::active(
                    c,
                    &HistoryFilter {
                        chat_id: Some(-100),
                        ..Default::default()
                    },
                    10,
                )
            })
            .await
            .unwrap();
        assert_eq!(stored.len(), expected_count);
        assert!(stored.iter().any(|m| m.content == "болтовня"));
    }
}

#[tokio::test]
async fn old_group_menu_button_opens_current_group() {
    let cb = json!({"id": "c1", "from": {"id": 7, "first_name": "Ветка"}, "data": "menu:group:open",
        "message": {"message_id": 500, "date": now(), "chat": {"id": -100, "type": "supergroup", "title": "Котики"}}});
    let w = world_with(json!([{"update_id": 1, "callback_query": cb}]), |s| {
        s.admin_telegram_ids = vec![7]
    })
    .await;
    seed_group(&w, -100, "Котики");
    let tg = &w.tg;
    run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    let edit = &calls(&w.tg, "/editMessageText").await[0];
    assert!(
        edit["text"].as_str().unwrap().contains("Котики")
            && edit["text"]
                .as_str()
                .unwrap()
                .contains("Сообщений в истории: 3"),
        "{}",
        edit["text"]
    );
}

#[tokio::test]
async fn access_admins_and_bot_policy() {
    let w = world_with(
        json!([
            {"update_id": 1, "callback_query": callback("c1", 7, "menu:access:rm_admin:7", 500)},
            {"update_id": 2, "callback_query": callback("c2", 7, "menu:access:mode", 500)},
        ]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        calls(tg, "/answerCallbackQuery").await.len() >= 2
    })
    .await;
    assert_eq!(rt.settings().admin_telegram_ids, vec![7], "себя не убрать");
    assert_eq!(
        rt.settings().bot_access_policy.mode,
        snapmatch_core::settings::AccessMode::Allowlist
    );

    assert!(snapmatch_bot::menu::test_hooks::set_pending_admin_add(
        &rt, 7, 7
    ));
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &msg("не число"))
            .await
            .unwrap()
    );
    assert!(
        calls(&w.tg, "/sendMessage").await.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Нужен числовой")
    );
    assert!(
        snapmatch_bot::menu::consume_input(&rt, &msg("12345"))
            .await
            .unwrap(),
        "ждём повторного ввода"
    );
    assert_eq!(rt.settings().admin_telegram_ids, vec![7, 12345]);
}

#[tokio::test]
async fn journal_shows_problems() {
    use snapmatch_bot::journal::{Entry, JOURNAL};
    JOURNAL.push(Entry {
        time: "12:00:00".into(),
        date: "20.11".into(),
        level: tracing::Level::ERROR,
        text: "модель m недоступна <тест>".into(),
    });
    let w = world_with(
        json!([{"update_id": 1, "callback_query": callback("c1", 7, "menu:logs:open", 500)}]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    let tg = &w.tg;
    run_until(&w, async || {
        !calls(tg, "/answerCallbackQuery").await.is_empty()
    })
    .await;
    let text = calls(&w.tg, "/editMessageText").await[0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        text.contains("только проблемы")
            && text.contains("🔴")
            && text.contains("модель m недоступна &lt;тест&gt;"),
        "{text}"
    );
}

#[tokio::test]
async fn model_calls_mcp_tool() {
    let python = std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !python {
        return;
    }
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../snapmatch-mcp/tests/fixtures/echo_server.py"
    );
    let w = world_with(
        json!([{"update_id": 1, "message": text_msg(1, 7, "повтори hi", json!([]))}]),
        |s| {
            s.admin_telegram_ids = vec![7];
            s.mcp.enabled = true;
            s.mcp.servers = vec![json!({
                "name": "echo", "enabled": true, "command": "python3", "args": [script],
                "tools": [{"name": "echo", "description": "Повторяет текст",
                    "input_schema": {"type": "object", "properties": {"text": {"type": "string"}}}}]
            })];
        },
    )
    .await;
    Mock::given(path_regex("chat/completions$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices": [{"message": {
            "content": null,
            "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "echo__echo", "arguments": "{\"text\": \"hi\"}"}}]
        }}]})))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&w.llm)
        .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;

    let reqs = w.llm.received_requests().await.unwrap();
    assert_eq!(
        reqs.len(),
        2,
        "запрос с инструментами и запрос с результатом"
    );
    let first: Value = reqs[0].body_json().unwrap();
    assert_eq!(first["tools"][0]["function"]["name"], "echo__echo");
    let second: Value = reqs[1].body_json().unwrap();
    let tool_msg = second["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool")
        .cloned()
        .unwrap();
    assert_eq!(tool_msg["content"], "эхо: hi");
    assert_eq!(tool_msg["tool_call_id"], "call_1");
    assert_eq!(sent(&w.tg).await[0]["text"], "Привет, Аня!");

    // Аудит пишется в фоне.
    let mut audited = Vec::new();
    for _ in 0..20 {
        audited = rt
            .db
            .run(|c| snapmatch_core::store::mcp::recent_calls(c, 10))
            .await
            .unwrap();
        if !audited.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(audited.len(), 1);
    assert_eq!(
        (audited[0].tool.as_str(), audited[0].status.as_str()),
        ("echo", "completed")
    );
}

#[tokio::test]
async fn admin_menu_mcp_section() {
    let python = std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !python {
        return;
    }
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../snapmatch-mcp/tests/fixtures/echo_server.py"
    );
    let cmd = json!([{"type": "bot_command", "offset": 0, "length": 5}]);
    let w = world_with(
        json!([
            {"update_id": 1, "message": text_msg(1, 7, "/menu", cmd)},
            {"update_id": 2, "callback_query": callback("c1", 7, "menu:mcp:open", 500)},
            {"update_id": 3, "callback_query": callback("c2", 7, "menu:mcp:refresh:0", 500)},
            {"update_id": 4, "callback_query": callback("c3", 7, "menu:mcp:access:0.group", 500)},
            {"update_id": 5, "callback_query": callback("c4", 7, "menu:mcp:confirm:0.1", 500)},
            {"update_id": 6, "callback_query": callback("c5", 7, "menu:mcp:audit", 500)},
        ]),
        |s| {
            s.admin_telegram_ids = vec![7];
            s.mcp.enabled = true;
            s.mcp.servers = vec![json!({
                "name": "echo", "enabled": true, "command": "python3", "args": [script],
                "env": {"API_TOKEN": "секрет"}
            })];
        },
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        calls(tg, "/answerCallbackQuery").await.len() >= 5
    })
    .await;

    let edits = calls(&w.tg, "/editMessageText").await;
    let texts: Vec<&str> = edits.iter().filter_map(|e| e["text"].as_str()).collect();
    assert!(texts.iter().any(|t| t.contains("<b>MCP</b>")), "{texts:#?}");
    assert!(
        texts.iter().all(|t| !t.contains("секрет")),
        "секрет из env не показывается"
    );
    assert!(texts.iter().any(|t| t.contains("API_TOKEN=********")));
    let toasts: Vec<String> = calls(&w.tg, "/answerCallbackQuery")
        .await
        .iter()
        .filter_map(|c| c["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        toasts.iter().any(|t| t == "Подключён, инструментов: 4"),
        "{toasts:?}"
    );

    let s = rt.settings();
    let server = &s.mcp.servers[0];
    assert_eq!(server["tools"].as_array().unwrap().len(), 4);
    assert_eq!(server["access"]["group"], true);
    // delete_all пришёл с destructiveHint → подтверждение; кнопка его сняла.
    assert_eq!(server["tools"][1]["name"], "delete_all");
    assert_eq!(server["tools"][1]["requires_confirmation"], false);
    assert!(texts.iter().any(|t| t.contains("вызовы и отказы")));
}

#[tokio::test]
async fn voice_message_is_transcribed_and_answered() {
    let ogg = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../snapmatch-voice/tests/fixtures/voice.ogg"
    ))
    .unwrap();
    let voice = |id: i64| {
        json!({"message_id": id, "date": now(), "chat": {"id": 7, "type": "private"},
            "from": {"id": 7, "is_bot": false, "first_name": "Ветка", "username": "vetka"},
            "voice": {"file_id": format!("f{id}"), "file_unique_id": "u", "duration": 2, "mime_type": "audio/ogg", "file_size": ogg.len()}})
    };
    let w = world_with(json!([{"update_id": 1, "message": voice(1)}]), |s| {
        s.stt_enabled = true;
        s.stt_engine = "custom".into();
        s.stt_annotate = true;
        s.stt_custom_model = "whisper-local".into();
    })
    .await;
    // Сервер распознавания — тот же мок, что у модели (свой путь).
    let llm_uri = w.llm.uri();
    let store = SettingsStore::open(w.data.clone()).unwrap();
    let (mut s, _) = store.load().unwrap();
    s.stt_custom_base_url = format!("{llm_uri}/v1");
    store.save(&s).unwrap();

    Mock::given(path_regex("getFile$"))
        .respond_with(ok(
            json!({"file_id": "f1", "file_unique_id": "u", "file_path": "voice/file_1.oga"}),
        ))
        .mount(&w.tg)
        .await;
    Mock::given(path_regex("/file/bot1:TEST/voice/file_1.oga$"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(ogg.clone()))
        .mount(&w.tg)
        .await;
    Mock::given(path_regex("audio/transcriptions$"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"text": "какая сегодня погода"})),
        )
        .mount(&w.llm)
        .await;

    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;

    assert_eq!(sent(&w.tg).await[0]["text"], "Привет, Аня!");
    let chat: Vec<Value> = w
        .llm
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("chat/completions"))
        .map(|r| r.body_json().unwrap())
        .collect();
    let last_user = chat[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .cloned()
        .unwrap();
    let content = last_user["content"].as_str().unwrap();
    assert!(content.contains("[Голосовое]"), "{content}");
    assert!(content.contains("какая сегодня погода"), "{content}");

    let log = rt
        .db
        .run(|c| snapmatch_core::store::voice::recent(c, 5, None))
        .await
        .unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (
            log[0].status.as_str(),
            log[0].media_type.as_str(),
            log[0].text.as_str()
        ),
        ("ok", "voice", "какая сегодня погода")
    );
    assert_eq!(log[0].author_username.as_deref(), Some("vetka"));
}

#[tokio::test]
async fn voice_error_is_explained_and_logged() {
    let w = world_with(
        json!([{"update_id": 1, "message": {"message_id": 1, "date": now(), "chat": {"id": 7, "type": "private"},
            "from": {"id": 7, "is_bot": false, "first_name": "Ветка"},
            "voice": {"file_id": "f1", "file_unique_id": "u", "duration": 2}}}]),
        |s| {
            s.stt_enabled = true;
            s.stt_engine = "openai".into(); // ключа нет
        },
    )
    .await;
    Mock::given(path_regex("getFile$"))
        .respond_with(ok(
            json!({"file_id": "f1", "file_unique_id": "u", "file_path": "voice/a.oga"}),
        ))
        .mount(&w.tg)
        .await;
    Mock::given(path_regex("/file/"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"OggS".to_vec()))
        .mount(&w.tg)
        .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;
    let text = sent(&w.tg).await[0]["text"].as_str().unwrap().to_owned();
    assert!(text.contains("раздел «Голос»"), "{text}");
    let log = rt
        .db
        .run(|c| snapmatch_core::store::voice::recent(c, 5, None))
        .await
        .unwrap();
    assert_eq!(log[0].status, "error");
    assert!(log[0].error.contains("API-ключ"), "{}", log[0].error);
}

#[tokio::test]
async fn admin_menu_voice_key_is_deleted_and_masked() {
    let cmd = json!([{"type": "bot_command", "offset": 0, "length": 5}]);
    let key = "gsk_SuperSecret1234567890wxyz";
    let w = world_with(
        json!([
            {"update_id": 1, "message": text_msg(1, 7, "/menu", cmd)},
            {"update_id": 2, "callback_query": callback("c1", 7, "menu:voice:open", 500)},
            {"update_id": 3, "callback_query": callback("c2", 7, "menu:voice:engine:groq", 500)},
            {"update_id": 4, "callback_query": callback("c3", 7, "menu:voice:input:key", 500)},
            {"update_id": 5, "message": text_msg(42, 7, key, json!([]))},
            {"update_id": 6, "callback_query": callback("c4", 7, "menu:voice:toggle", 500)},
        ]),
        |s| {
            s.admin_telegram_ids = vec![7];
            s.stt_engine = "legacy-engine".into();
        },
    )
    .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        calls(tg, "/answerCallbackQuery").await.len() >= 4
    })
    .await;

    let s = rt.settings();
    assert_eq!(s.stt_engine, "groq");
    assert_eq!(s.stt_groq_key.expose(), key);
    assert!(s.stt_enabled);
    let deleted = calls(&w.tg, "/deleteMessage").await;
    assert!(deleted.iter().any(|d| d["message_id"] == 42), "{deleted:?}");

    let mut outgoing = calls(&w.tg, "/sendMessage").await;
    outgoing.extend(calls(&w.tg, "/editMessageText").await);
    let all = serde_json::to_string(&outgoing).unwrap();
    assert!(!all.contains("SuperSecret"), "ключ утёк в ответ бота");
    assert!(all.contains("gsk…wxyz"), "маска показана");
    assert!(all.contains("Выбери движок распознавания"));
    assert!(!all.contains("legacy-engine"));

    // На диске ключ зашифрован.
    let raw = std::fs::read_to_string(w.data.settings_file()).unwrap();
    assert!(!raw.contains("SuperSecret"));
}

// ── секретарь (Telegram Business) ───────────────────────────────────────

use snapmatch_core::store::secretary as sec;

/// Профиль владельца 7, подключение `bc1`, без задержки накопления.
fn seed_secretary(w: &World, mode: &str) {
    let (conn, _) = snapmatch_core::db::open(&w.data.resolve_relative("database.db")).unwrap();
    let mut p = sec::Profile::new(7);
    p.enabled = true;
    p.business_connection_id = Some("bc1".into());
    p.owner_display_name = Some("Ветка".into());
    p.response_mode = mode.into();
    p.system_prompt = "Ты секретарь {{owner_name}}. Собеседник: {{counterparty_name}}.".into();
    p.default_delay_seconds = 0.0;
    p.burst_window_seconds = 0.0;
    sec::save_profile(&conn, &p).unwrap();
}

fn business_msg(id: i64, from: i64, name: &str, text: &str) -> Value {
    json!({"message_id": id, "date": now(), "business_connection_id": "bc1",
        "chat": {"id": 55, "type": "private"},
        "from": {"id": from, "is_bot": false, "first_name": name}, "text": text})
}

async fn secretary_events(rt: &Runtime) -> Vec<String> {
    rt.db
        .run(|c| sec::events(c, Some(7), 50))
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.status)
        .collect()
}

#[tokio::test]
async fn secretary_auto_reply_goes_through_business_connection() {
    let w = world(json!([{"update_id": 1, "business_message": business_msg(1, 55, "Аня", "Привет, Ветка дома?")}])).await;
    seed_secretary(&w, "auto");
    Mock::given(path_regex("readBusinessMessage$"))
        .respond_with(ok(json!(true)))
        .mount(&w.tg)
        .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;

    let out = sent(&w.tg).await;
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0]["chat_id"], 55);
    assert_eq!(out[0]["business_connection_id"], "bc1");
    assert_eq!(out[0]["text"], "Привет, Аня!");
    assert_eq!(calls(&w.tg, "/readBusinessMessage").await.len(), 1);

    let model: Value = w.llm.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    let system = model["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("Ты секретарь Ветка. Собеседник: Аня."),
        "{system}"
    );

    let history = rt
        .db
        .run(|c| {
            messages::active(
                c,
                &HistoryFilter {
                    chat_id: Some(55),
                    source_mode: Some("secretary".into()),
                    secretary_owner_telegram_id: Some(7),
                    ..Default::default()
                },
                10,
            )
        })
        .await
        .unwrap();
    assert_eq!(history.len(), 2, "вопрос и ответ в истории секретаря");
    let ev = secretary_events(&rt).await;
    assert!(ev.contains(&"sent".to_owned()), "{ev:?}");
    assert!(ev.contains(&"read".to_owned()));
}

#[tokio::test]
async fn secretary_confirm_mode_asks_owner_and_sends_on_button() {
    let w = world(json!([{"update_id": 1, "business_message": business_msg(1, 55, "Аня", "Когда встречаемся?")}])).await;
    seed_secretary(&w, "confirm");
    Mock::given(path_regex("readBusinessMessage$"))
        .respond_with(ok(json!(true)))
        .mount(&w.tg)
        .await;
    let tg = &w.tg;
    let rt = run_until(&w, async || !sent(tg).await.is_empty()).await;

    let out = sent(&w.tg).await;
    assert_eq!(
        out.len(),
        1,
        "собеседнику ничего, владельцу черновик: {out:?}"
    );
    assert_eq!(out[0]["chat_id"], 7);
    assert!(
        out[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Черновик ответа для Аня")
    );
    let data = out[0]["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(data.starts_with("secretary:send:"));

    // Чужой человек нажать не может; владелец — отправляет; второе нажатие ничего не делает.
    let press = |from: i64| -> snapmatch_telegram::types::CallbackQuery {
        serde_json::from_value(json!({"id": format!("q{from}"), "from": {"id": from, "is_bot": false, "first_name": "x"},
            "data": data, "message": {"message_id": 500, "date": now(), "chat": {"id": 7, "type": "private"}}}))
        .unwrap()
    };
    snapmatch_bot::secretary::on_callback(&rt, &press(99))
        .await
        .unwrap();
    snapmatch_bot::secretary::on_callback(&rt, &press(7))
        .await
        .unwrap();
    snapmatch_bot::secretary::on_callback(&rt, &press(7))
        .await
        .unwrap();

    let out = sent(&w.tg).await;
    let to_chat: Vec<&Value> = out.iter().filter(|m| m["chat_id"] == 55).collect();
    assert_eq!(to_chat.len(), 1, "ответ ушёл ровно один раз: {out:?}");
    assert_eq!(to_chat[0]["business_connection_id"], "bc1");
    let answers: Vec<String> = calls(&w.tg, "/answerCallbackQuery")
        .await
        .iter()
        .filter_map(|a| a["text"].as_str().map(str::to_owned))
        .collect();
    assert!(answers.iter().any(|t| t == "Нет прав."), "{answers:?}");
    assert!(
        answers.iter().any(|t| t.contains("уже обработан")),
        "{answers:?}"
    );
}

#[tokio::test]
async fn secretary_owner_message_takes_over_session() {
    let w = world(json!([
        {"update_id": 1, "business_message": business_msg(1, 55, "Аня", "Ты тут?")},
        {"update_id": 2, "business_message": business_msg(2, 7, "Ветка", "Да, отвечу сама")},
    ]))
    .await;
    seed_secretary(&w, "draft");
    // Ждём, пока оба апдейта обработаются (в режиме черновика бот ничего не отправляет).
    let rt = run_until(&w, async || {
        tokio::time::sleep(Duration::from_millis(300)).await;
        true
    })
    .await;
    let ev = secretary_events(&rt).await;
    assert!(
        ev.contains(&"session_closed".to_owned()),
        "владелец перехватил разговор: {ev:?}"
    );
    assert!(
        rt.db
            .run(|c| sec::active_session(c, 7, 55))
            .await
            .unwrap()
            .is_none(),
        "сессия закрыта"
    );
    assert!(
        sent(&w.tg).await.is_empty(),
        "собеседнику бот ничего не писал"
    );
}

#[tokio::test]
async fn secretary_menu_admin_and_owner() {
    let cmd = json!([{"type": "bot_command", "offset": 0, "length": 5}]);
    let w = world_with(
        json!([
            {"update_id": 1, "message": text_msg(1, 7, "/menu", cmd.clone())},
            {"update_id": 2, "callback_query": callback("c1", 7, "menu:admin_secretaries:open", 500)},
            {"update_id": 3, "callback_query": callback("c2", 7, "menu:secretary:add", 500)},
            {"update_id": 4, "message": text_msg(2, 7, "43", json!([]))},
            {"update_id": 5, "callback_query": callback("c3", 7, "menu:secretary:mode:42", 500)},
            {"update_id": 6, "callback_query": callback("c4", 7, "menu:secretary:toggle:42.stt", 500)},
            // Владелец 42 (не админ) — своя карточка; попытка открыть чужую ведёт на свою.
            {"update_id": 7, "callback_query": callback("c5", 42, "menu:secretary:enable:7", 501)},
            // Посторонний — нет доступа.
            {"update_id": 8, "callback_query": callback("c6", 99, "menu:secretary:view:42", 502)},
        ]),
        |s| s.admin_telegram_ids = vec![7],
    )
    .await;
    {
        let (conn, _) = snapmatch_core::db::open(&w.data.resolve_relative("database.db")).unwrap();
        sec::save_profile(&conn, &sec::Profile::new(42)).unwrap();
    }
    let tg = &w.tg;
    let rt = run_until(&w, async || {
        calls(tg, "/answerCallbackQuery").await.len() >= 6
    })
    .await;

    assert!(
        rt.db.run(|c| sec::profile(c, 43)).await.unwrap().is_some(),
        "профиль создан по ID"
    );
    let p = rt.db.run(|c| sec::profile(c, 42)).await.unwrap().unwrap();
    assert_eq!(p.response_mode, "confirm", "draft → confirm");
    assert!(p.media_stt_enabled);
    assert!(p.enabled, "владелец включил свой секретарь");
    assert!(
        rt.db.run(|c| sec::profile(c, 7)).await.unwrap().is_none(),
        "чужой профиль не создан и не тронут"
    );
    let toasts: Vec<String> = calls(&w.tg, "/answerCallbackQuery")
        .await
        .iter()
        .filter_map(|a| a["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        toasts
            .iter()
            .any(|t| t == "Это только для администраторов."),
        "{toasts:?}"
    );
}

#[tokio::test]
async fn text_file_is_read_and_given_to_model() {
    let body = "Список покупок:\n- молоко\n- хлеб\n";
    let doc = json!({"message_id": 1, "date": now(), "chat": {"id": 7, "type": "private"},
        "from": {"id": 7, "is_bot": false, "first_name": "Ветка", "username": "vetka"},
        "caption": "что тут?",
        "document": {"file_id": "d1", "file_unique_id": "u", "file_name": "list.txt", "mime_type": "text/plain", "file_size": body.len()}});
    let w = world_with(json!([{"update_id": 1, "message": doc}]), |_| {}).await;
    Mock::given(path_regex("getFile$"))
        .respond_with(ok(
            json!({"file_id": "d1", "file_unique_id": "u", "file_path": "documents/file_1.txt"}),
        ))
        .mount(&w.tg)
        .await;
    Mock::given(path_regex("/file/bot1:TEST/documents/file_1.txt$"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.as_bytes().to_vec()))
        .mount(&w.tg)
        .await;

    let tg = &w.tg;
    let _rt = run_until(&w, async || !sent(tg).await.is_empty()).await;

    let chat: Vec<Value> = w
        .llm
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("chat/completions"))
        .map(|r| r.body_json().unwrap())
        .collect();
    let last_user = chat[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .cloned()
        .unwrap();
    let content = last_user["content"].as_str().unwrap();
    assert!(content.starts_with("что тут?"), "{content}");
    assert!(
        content
            .contains("[Файл list.txt]\nСписок покупок:\n- молоко\n- хлеб\n[Конец файла list.txt]"),
        "{content}"
    );
}

#[tokio::test]
async fn unsupported_file_is_explained() {
    let doc = json!({"message_id": 1, "date": now(), "chat": {"id": 7, "type": "private"},
        "from": {"id": 7, "is_bot": false, "first_name": "Ветка", "username": "vetka"},
        "document": {"file_id": "d1", "file_unique_id": "u", "file_name": "song.mp3", "mime_type": "audio/mpeg", "file_size": 10}});
    let w = world_with(json!([{"update_id": 1, "message": doc}]), |_| {}).await;
    let tg = &w.tg;
    let _rt = run_until(&w, async || !sent(tg).await.is_empty()).await;
    let text = sent(&w.tg).await[0]["text"].as_str().unwrap().to_owned();
    assert!(text.contains("Не умею читать «song.mp3»"), "{text}");
}
