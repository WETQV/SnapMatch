//! HTTP-клиент Bot API: вызов метода, разбор ответа, ожидание при flood control.

use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use snapmatch_core::secret::Secret;

use crate::types::{
    ALLOWED_UPDATES, ChatMember, File, InlineKeyboardMarkup, Message, Sticker, StickerSet, Update,
    User,
};

const API_URL: &str = "https://api.telegram.org";

#[derive(Debug, thiserror::Error)]
pub enum TgError {
    #[error("Telegram: {description} (код {code})")]
    Api {
        code: i64,
        description: String,
        retry_after: Option<u64>,
        migrate_to_chat_id: Option<i64>,
    },
    #[error("ошибка соединения с Telegram: {0}")]
    Network(#[from] reqwest::Error),
    #[error("неожиданный ответ Telegram: {0}")]
    Decode(String),
}

impl TgError {
    pub fn description(&self) -> Option<&str> {
        match self {
            Self::Api { description, .. } => Some(description),
            _ => None,
        }
    }

    /// «message is not modified» при правке тем же текстом — не ошибка.
    pub fn is_not_modified(&self) -> bool {
        self.description()
            .is_some_and(|d| d.contains("message is not modified"))
    }
}

#[derive(Clone)]
pub struct Bot {
    http: reqwest::Client,
    api_url: String,
    token: Secret,
}

impl std::fmt::Debug for Bot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bot")
            .field("api_url", &self.api_url)
            .finish_non_exhaustive()
    }
}

/// Сколько максимум ждать по `retry_after`, прежде чем отдать ошибку вызывающему.
const MAX_FLOOD_WAIT: u64 = 30;

impl Bot {
    /// `http` должен уметь TLS (см. `snapmatch_llm::client::http_client`).
    pub fn new(http: reqwest::Client, token: Secret) -> Self {
        Self::with_api_url(http, token, API_URL)
    }

    /// Свой адрес API (локальный Bot API server или mock в тестах).
    pub fn with_api_url(http: reqwest::Client, token: Secret, api_url: &str) -> Self {
        Self {
            http,
            api_url: api_url.trim_end_matches('/').to_owned(),
            token,
        }
    }

    fn method_url(&self, method: &str) -> String {
        format!("{}/bot{}/{method}", self.api_url, self.token.expose())
    }

    /// Вызов любого метода. При 429 один раз ждёт `retry_after` (до 30 с) и повторяет.
    pub async fn call<P: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<T, TgError> {
        match self.call_once(method, params, None).await {
            Err(TgError::Api {
                code: 429,
                retry_after: Some(wait),
                ..
            }) if wait <= MAX_FLOOD_WAIT => {
                tracing::warn!(method, wait, "flood control Telegram, жду");
                tokio::time::sleep(Duration::from_secs(wait)).await;
                self.call_once(method, params, None).await
            }
            other => other,
        }
    }

    async fn call_once<P: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout: Option<Duration>,
    ) -> Result<T, TgError> {
        let mut req = self.http.post(self.method_url(method)).json(params);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        // Ошибка reqwest содержит URL с токеном — убираем его из текста.
        let response = req
            .send()
            .await
            .map_err(|e| TgError::Network(e.without_url()))?;
        let body: Value = response
            .json()
            .await
            .map_err(|e| TgError::Network(e.without_url()))?;
        if body["ok"].as_bool() == Some(true) {
            return serde_json::from_value(body["result"].clone())
                .map_err(|e| TgError::Decode(format!("{method}: {e}")));
        }
        Err(TgError::Api {
            code: body["error_code"].as_i64().unwrap_or(0),
            description: body["description"]
                .as_str()
                .unwrap_or("нет описания")
                .to_owned(),
            retry_after: body
                .pointer("/parameters/retry_after")
                .and_then(Value::as_u64),
            migrate_to_chat_id: body
                .pointer("/parameters/migrate_to_chat_id")
                .and_then(Value::as_i64),
        })
    }

    pub async fn get_me(&self) -> Result<User, TgError> {
        self.call("getMe", &json!({})).await
    }

    /// Long polling без потери накопившихся апдейтов (`drop_pending_updates = false`).
    pub async fn delete_webhook(&self) -> Result<bool, TgError> {
        self.call("deleteWebhook", &json!({"drop_pending_updates": false}))
            .await
    }

    pub async fn get_updates(
        &self,
        offset: i64,
        timeout_secs: u32,
    ) -> Result<Vec<Update>, TgError> {
        let params =
            json!({"offset": offset, "timeout": timeout_secs, "allowed_updates": ALLOWED_UPDATES});
        // Сетевой таймаут больше серверного, иначе пустой long poll считался бы ошибкой.
        self.call_once(
            "getUpdates",
            &params,
            Some(Duration::from_secs(u64::from(timeout_secs) + 15)),
        )
        .await
    }

    pub async fn send_message(&self, req: &SendMessage) -> Result<Message, TgError> {
        self.call("sendMessage", req).await
    }

    pub async fn edit_message_text(
        &self,
        chat_id: i64,
        message_id: i64,
        text: &str,
        parse_mode: Option<&str>,
        markup: Option<&InlineKeyboardMarkup>,
    ) -> Result<(), TgError> {
        let mut p = json!({"chat_id": chat_id, "message_id": message_id, "text": text});
        if let Some(m) = parse_mode {
            p["parse_mode"] = json!(m);
        }
        if let Some(k) = markup {
            p["reply_markup"] = json!(k);
        }
        match self.call::<_, Value>("editMessageText", &p).await {
            Ok(_) => Ok(()),
            Err(e) if e.is_not_modified() => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub async fn delete_message(&self, chat_id: i64, message_id: i64) -> Result<bool, TgError> {
        self.call(
            "deleteMessage",
            &json!({"chat_id": chat_id, "message_id": message_id}),
        )
        .await
    }

    pub async fn answer_callback_query(
        &self,
        id: &str,
        text: Option<&str>,
        show_alert: bool,
    ) -> Result<bool, TgError> {
        let mut p = json!({"callback_query_id": id, "show_alert": show_alert});
        if let Some(t) = text {
            p["text"] = json!(t);
        }
        self.call("answerCallbackQuery", &p).await
    }

    pub async fn send_chat_action(
        &self,
        chat_id: i64,
        action: &str,
        business_connection_id: Option<&str>,
    ) -> Result<bool, TgError> {
        let mut p = json!({"chat_id": chat_id, "action": action});
        if let Some(b) = business_connection_id {
            p["business_connection_id"] = json!(b);
        }
        self.call("sendChatAction", &p).await
    }

    pub async fn get_chat_member(&self, chat_id: i64, user_id: i64) -> Result<ChatMember, TgError> {
        self.call(
            "getChatMember",
            &json!({"chat_id": chat_id, "user_id": user_id}),
        )
        .await
    }

    pub async fn get_business_connection(
        &self,
        id: &str,
    ) -> Result<crate::types::BusinessConnection, TgError> {
        self.call(
            "getBusinessConnection",
            &json!({"business_connection_id": id}),
        )
        .await
    }

    pub async fn read_business_message(
        &self,
        business_connection_id: &str,
        chat_id: i64,
        message_id: i64,
    ) -> Result<bool, TgError> {
        let p = json!({"business_connection_id": business_connection_id, "chat_id": chat_id, "message_id": message_id});
        self.call("readBusinessMessage", &p).await
    }

    /// Набор стикеров или эмодзи по имени (из ссылки `t.me/addemoji/<имя>`).
    pub async fn get_sticker_set(&self, name: &str) -> Result<StickerSet, TgError> {
        self.call("getStickerSet", &json!({"name": name})).await
    }

    /// Сведения о кастомных эмодзи; Telegram принимает до 200 id за раз.
    pub async fn get_custom_emoji_stickers(&self, ids: &[String]) -> Result<Vec<Sticker>, TgError> {
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(200) {
            let part: Vec<Sticker> = self
                .call(
                    "getCustomEmojiStickers",
                    &json!({"custom_emoji_ids": chunk}),
                )
                .await?;
            out.extend(part);
        }
        Ok(out)
    }

    pub async fn get_file(&self, file_id: &str) -> Result<File, TgError> {
        self.call("getFile", &json!({"file_id": file_id})).await
    }

    /// Скачивает файл по `file_path` из [`Bot::get_file`] с ограничением размера.
    pub async fn download(&self, file_path: &str, max_bytes: u64) -> Result<Vec<u8>, TgError> {
        let url = format!(
            "{}/file/bot{}/{}",
            self.api_url,
            self.token.expose(),
            file_path
        );
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| TgError::Network(e.without_url()))?;
        if !response.status().is_success() {
            return Err(TgError::Api {
                code: i64::from(response.status().as_u16()),
                description: "файл недоступен".into(),
                retry_after: None,
                migrate_to_chat_id: None,
            });
        }
        if response.content_length().is_some_and(|n| n > max_bytes) {
            return Err(TgError::Decode(format!("файл больше {max_bytes} байт")));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| TgError::Network(e.without_url()))?;
        if bytes.len() as u64 > max_bytes {
            return Err(TgError::Decode(format!("файл больше {max_bytes} байт")));
        }
        Ok(bytes.to_vec())
    }

    /// Черновик ответа (Bot API 9.3+), только личные чаты. Пустой текст = «Thinking…».
    pub async fn send_message_draft(&self, draft: &MessageDraft<'_>) -> Result<bool, TgError> {
        self.call("sendMessageDraft", draft).await
    }

    /// Rich-сообщение (Bot API 10.1+). `rich_message` — `{"markdown": …}` или `{"html": …}`.
    pub async fn send_rich_message(&self, req: &Value) -> Result<Message, TgError> {
        self.call("sendRichMessage", req).await
    }

    pub async fn send_rich_message_draft(&self, req: &Value) -> Result<bool, TgError> {
        self.call("sendRichMessageDraft", req).await
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SendMessage {
    pub chat_id: i64,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_markup: Option<InlineKeyboardMarkup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_parameters: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub business_connection_id: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disable_notification: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_preview_options: Option<Value>,
}

impl SendMessage {
    pub fn new(chat_id: i64, text: impl Into<String>) -> Self {
        Self {
            chat_id,
            text: text.into(),
            ..Self::default()
        }
    }

    /// Ответ на сообщение; если оно уже удалено, Telegram всё равно отправит текст.
    #[must_use]
    pub fn reply_to(mut self, message_id: i64) -> Self {
        self.reply_parameters =
            Some(json!({"message_id": message_id, "allow_sending_without_reply": true}));
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MessageDraft<'a> {
    pub chat_id: i64,
    pub draft_id: i64,
    pub text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_mode: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<i64>,
    /// Bot API 10.3: кнопка «Стоп»; нажатие приходит апдейтом `stopped_message_generation`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub can_stop: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep_on_stop: bool,
}
