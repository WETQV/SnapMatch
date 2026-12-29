#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use serde_json::{Value, json};
use snapmatch_core::secret::Secret;
use snapmatch_telegram::types::{
    ButtonStyle, ContentKind, InlineKeyboardButton, InlineKeyboardMarkup, Update, UpdateKind,
};
use snapmatch_telegram::{Bot, MessageDraft, SendMessage, TgError};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "123456:SECRET-token";

fn http() -> reqwest::Client {
    #[expect(
        deprecated,
        reason = "rustls 0.23: сохраняем ring для совместимости сборок Android и Windows"
    )]
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().build().unwrap()
}

async fn bot(server: &MockServer) -> Bot {
    Bot::with_api_url(http(), Secret::new(TOKEN), &server.uri())
}

fn ok(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": result}))
}

#[test]
fn parses_update_kinds() {
    let updates: Vec<Update> = serde_json::from_value(json!([
        {"update_id": 1, "message": {"message_id": 5, "date": 1, "chat": {"id": -100, "type": "supergroup", "title": "G"},
            "from": {"id": 7, "is_bot": false, "first_name": "Аня", "last_name": "К"},
            "text": "😀 @bot hi", "entities": [{"type": "mention", "offset": 3, "length": 4}],
            "some_future_field": {"x": 1}}},
        {"update_id": 2, "edited_message": {"message_id": 5, "date": 1, "edit_date": 2, "chat": {"id": 7, "type": "private"}, "text": "new"}},
        {"update_id": 3, "callback_query": {"id": "q", "from": {"id": 7, "first_name": "A"}, "data": "menu:main",
            "message": {"message_id": 9, "date": 0, "chat": {"id": 7, "type": "private"}}}},
        {"update_id": 4, "business_message": {"message_id": 1, "date": 1, "business_connection_id": "bc", "chat": {"id": 8, "type": "private"},
            "voice": {"file_id": "f", "file_unique_id": "u", "duration": 3}}},
        {"update_id": 5, "deleted_business_messages": {"business_connection_id": "bc", "chat": {"id": 8, "type": "private"}, "message_ids": [1, 2]}},
        {"update_id": 6, "stopped_message_generation": {"chat": {"id": 7, "type": "private"}, "draft_id": 42}},
        {"update_id": 7, "poll": {"id": "p"}},
        {"update_id": 8, "message": {"message_id": 1, "date": 1, "chat": {"id": 1, "type": "weird_new_type"}, "photo": [
            {"file_id": "s", "file_unique_id": "s", "width": 90, "height": 90},
            {"file_id": "b", "file_unique_id": "b", "width": 1280, "height": 720}], "caption": "что тут?"}}
    ]))
    .unwrap();

    let UpdateKind::Message(m) = &updates[0].kind else {
        panic!()
    };
    assert_eq!(m.from.as_ref().unwrap().full_name(), "Аня К");
    assert!(m.chat.kind.is_group());
    assert_eq!(
        m.extra["some_future_field"],
        json!({"x": 1}),
        "новые поля не теряются"
    );
    assert!(matches!(&updates[1].kind, UpdateKind::EditedMessage(e) if e.edit_date == Some(2)));
    let UpdateKind::CallbackQuery(q) = &updates[2].kind else {
        panic!()
    };
    assert_eq!(q.origin(), Some((7, 9)));
    let UpdateKind::BusinessMessage(b) = &updates[3].kind else {
        panic!()
    };
    assert_eq!(b.content_kind(), ContentKind::Voice);
    assert!(
        matches!(&updates[4].kind, UpdateKind::DeletedBusinessMessages(d) if d.message_ids == vec![1, 2])
    );
    assert!(
        matches!(&updates[5].kind, UpdateKind::StoppedMessageGeneration(s) if s.draft_id == 42)
    );
    assert_eq!(updates[6].kind, UpdateKind::Other("poll".into()));
    let UpdateKind::Message(p) = &updates[7].kind else {
        panic!()
    };
    assert_eq!(p.content_kind(), ContentKind::Photo);
    assert_eq!(p.text_and_entities().0, "что тут?");
}

#[tokio::test]
async fn send_message_and_markup_serialization() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{TOKEN}/sendMessage")))
        .and(body_partial_json(json!({
            "chat_id": 7, "text": "меню",
            "reply_parameters": {"message_id": 3, "allow_sending_without_reply": true},
            "reply_markup": {"inline_keyboard": [[
                {"text": "Да", "callback_data": "y", "style": "success"},
                {"text": "Нет", "callback_data": "n", "disabled": {}}
            ]]}
        })))
        .respond_with(ok(json!({"message_id": 10, "date": 1, "chat": {"id": 7, "type": "private"}, "text": "меню"})))
        .expect(1)
        .mount(&server)
        .await;
    let markup = InlineKeyboardMarkup {
        inline_keyboard: vec![vec![
            InlineKeyboardButton::callback("Да", "y").styled(Some(ButtonStyle::Success)),
            InlineKeyboardButton::callback("Нет", "n").disabled(),
        ]],
    };
    let req = SendMessage {
        reply_markup: Some(markup),
        ..SendMessage::new(7, "меню").reply_to(3)
    };
    let sent = bot(&server).await.send_message(&req).await.unwrap();
    assert_eq!(sent.message_id, 10);
    let body: Value = server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    assert!(
        body.get("parse_mode").is_none() && body.get("disable_notification").is_none(),
        "пустые поля не шлются: {body}"
    );
}

#[tokio::test]
async fn api_error_and_not_modified() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/bot{TOKEN}/editMessageText")))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"ok": false, "error_code": 400, "description": "Bad Request: message is not modified"})))
        .mount(&server)
        .await;
    Mock::given(path(format!("/bot{TOKEN}/deleteMessage")))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"ok": false, "error_code": 400, "description": "Bad Request: message to delete not found"})))
        .mount(&server)
        .await;
    let b = bot(&server).await;
    b.edit_message_text(1, 2, "same", None, None).await.unwrap();
    let err = b.delete_message(1, 2).await.unwrap_err();
    assert!(matches!(err, TgError::Api { code: 400, .. }));
    assert_eq!(
        err.to_string(),
        "Telegram: Bad Request: message to delete not found (код 400)"
    );
}

#[tokio::test]
async fn flood_control_waits_once() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/bot{TOKEN}/sendChatAction")))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({"ok": false, "error_code": 429, "description": "Too Many Requests", "parameters": {"retry_after": 1}})))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/bot{TOKEN}/sendChatAction")))
        .respond_with(ok(json!(true)))
        .mount(&server)
        .await;
    let started = std::time::Instant::now();
    assert!(
        bot(&server)
            .await
            .send_chat_action(1, "typing", None)
            .await
            .unwrap()
    );
    assert!(started.elapsed() >= std::time::Duration::from_secs(1));
}

#[tokio::test]
async fn draft_with_stop_button() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/bot{TOKEN}/sendMessageDraft")))
        .and(body_partial_json(
            json!({"chat_id": 7, "draft_id": 42, "text": "", "can_stop": true}),
        ))
        .respond_with(ok(json!(true)))
        .expect(1)
        .mount(&server)
        .await;
    let draft = MessageDraft {
        chat_id: 7,
        draft_id: 42,
        text: "",
        parse_mode: None,
        message_thread_id: None,
        can_stop: true,
        keep_on_stop: false,
    };
    assert!(bot(&server).await.send_message_draft(&draft).await.unwrap());
}

#[tokio::test]
async fn token_never_in_error_text() {
    // Порт, на котором никто не слушает: ошибка соединения.
    let b = Bot::with_api_url(http(), Secret::new(TOKEN), "http://127.0.0.1:9");
    let err = b.get_me().await.unwrap_err();
    let text = format!("{err} {err:?}");
    assert!(!text.contains("SECRET-token"), "{text}");
    assert!(!format!("{b:?}").contains("SECRET"));
}

#[tokio::test]
async fn download_respects_size_limit() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/file/bot{TOKEN}/voice/a.oga")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1u8; 100]))
        .mount(&server)
        .await;
    let b = bot(&server).await;
    assert_eq!(b.download("voice/a.oga", 100).await.unwrap().len(), 100);
    assert!(b.download("voice/a.oga", 99).await.is_err());
}

#[tokio::test]
async fn emoji_pack_by_name() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/bot{TOKEN}/getStickerSet")))
        .and(body_partial_json(json!({"name": "SnapIcons"})))
        .respond_with(ok(json!({"name": "SnapIcons", "title": "Snap", "sticker_type": "custom_emoji", "stickers": [
            {"file_id": "f1", "file_unique_id": "u1", "type": "custom_emoji", "is_animated": true, "is_video": false, "width": 100, "height": 100, "emoji": "📊", "custom_emoji_id": "5368324170671202286"}
        ]})))
        .mount(&server)
        .await;
    let set = bot(&server)
        .await
        .get_sticker_set("SnapIcons")
        .await
        .unwrap();
    assert_eq!(set.sticker_type, "custom_emoji");
    assert!(set.stickers[0].is_animated);
    assert_eq!(set.stickers[0].emoji.as_deref(), Some("📊"));
    assert_eq!(
        set.stickers[0].custom_emoji_id.as_deref(),
        Some("5368324170671202286")
    );
}
