//! Объекты Bot API, которые нужны SnapMatch. Описаны только читаемые поля, остальное
//! попадает в `extra`, так что новые поля API ничего не ломают.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type Extra = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    #[serde(default)]
    pub is_bot: bool,
    #[serde(default)]
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl User {
    /// «Имя Фамилия», как `full_name` в aiogram.
    pub fn full_name(&self) -> String {
        match &self.last_name {
            Some(last) if !last.is_empty() => format!("{} {last}", self.first_name),
            _ => self.first_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatType {
    Private,
    Group,
    Supergroup,
    Channel,
    #[serde(other)]
    Other,
}

impl ChatType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Group => "group",
            Self::Supergroup => "supergroup",
            Self::Channel => "channel",
            Self::Other => "other",
        }
    }

    pub fn is_group(self) -> bool {
        matches!(self, Self::Group | Self::Supergroup)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: ChatType,
    pub title: Option<String>,
    pub username: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageEntity {
    #[serde(rename = "type")]
    pub kind: String,
    /// Смещение в кодовых единицах UTF-16.
    pub offset: usize,
    /// Длина в кодовых единицах UTF-16.
    pub length: usize,
    pub user: Option<User>,
    /// Для `custom_emoji`.
    pub custom_emoji_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoSize {
    pub file_id: String,
    pub file_unique_id: String,
    pub width: u32,
    pub height: u32,
    pub file_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub file_id: String,
    pub file_unique_id: String,
    pub file_name: Option<String>,
    pub mime_type: Option<String>,
    pub file_size: Option<u64>,
}

/// Голосовое (`voice`) или кружочек (`video_note`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub file_id: String,
    pub file_unique_id: String,
    #[serde(default)]
    pub duration: u32,
    pub mime_type: Option<String>,
    pub file_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub message_id: i64,
    pub date: i64,
    pub chat: Chat,
    pub from: Option<User>,
    pub sender_chat: Option<Chat>,
    pub message_thread_id: Option<i64>,
    pub business_connection_id: Option<String>,
    pub edit_date: Option<i64>,
    pub text: Option<String>,
    #[serde(default)]
    pub entities: Vec<MessageEntity>,
    pub caption: Option<String>,
    #[serde(default)]
    pub caption_entities: Vec<MessageEntity>,
    #[serde(default)]
    pub photo: Vec<PhotoSize>,
    pub document: Option<Document>,
    pub voice: Option<Media>,
    pub video_note: Option<Media>,
    pub reply_to_message: Option<Box<Message>>,
    pub migrate_to_chat_id: Option<i64>,
    pub migrate_from_chat_id: Option<i64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Тип содержимого, как `content_type` в aiogram (только нужные нам).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentKind {
    Text,
    Photo,
    Document,
    Voice,
    VideoNote,
    Other,
}

impl Message {
    pub fn content_kind(&self) -> ContentKind {
        if self.text.is_some() {
            ContentKind::Text
        } else if !self.photo.is_empty() {
            ContentKind::Photo
        } else if self.document.is_some() {
            ContentKind::Document
        } else if self.voice.is_some() {
            ContentKind::Voice
        } else if self.video_note.is_some() {
            ContentKind::VideoNote
        } else {
            ContentKind::Other
        }
    }

    /// Текст или подпись, с соответствующими сущностями.
    pub fn text_and_entities(&self) -> (&str, &[MessageEntity]) {
        match &self.text {
            Some(t) => (t, &self.entities),
            None => (
                self.caption.as_deref().unwrap_or(""),
                &self.caption_entities,
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallbackQuery {
    pub id: String,
    pub from: User,
    /// Сообщение с кнопкой; у очень старых сообщений Telegram присылает урезанную форму.
    pub message: Option<Value>,
    pub inline_message_id: Option<String>,
    pub data: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl CallbackQuery {
    /// Чат и id сообщения с кнопкой, если они есть.
    pub fn origin(&self) -> Option<(i64, i64)> {
        let m = self.message.as_ref()?;
        Some((
            m.pointer("/chat/id")?.as_i64()?,
            m.get("message_id")?.as_i64()?,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMember {
    pub status: String,
    pub user: User,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMemberUpdated {
    pub chat: Chat,
    pub from: User,
    pub date: i64,
    pub old_chat_member: ChatMember,
    pub new_chat_member: ChatMember,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusinessConnection {
    pub id: String,
    pub user: User,
    pub user_chat_id: i64,
    pub date: i64,
    pub is_enabled: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusinessMessagesDeleted {
    pub business_connection_id: String,
    pub chat: Chat,
    pub message_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageGenerationStopped {
    pub chat: Chat,
    pub message_thread_id: Option<i64>,
    pub draft_id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sticker {
    pub file_id: String,
    /// `regular`, `mask` или `custom_emoji`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub is_animated: bool,
    #[serde(default)]
    pub is_video: bool,
    /// Обычный эмодзи, к которому привязан стикер.
    pub emoji: Option<String>,
    pub custom_emoji_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StickerSet {
    pub name: String,
    pub title: String,
    pub sticker_type: String,
    pub stickers: Vec<Sticker>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub file_id: String,
    pub file_unique_id: String,
    pub file_size: Option<u64>,
    pub file_path: Option<String>,
}

/// Апдейт: известный тип или «другое» (тип, который мы не запрашивали).
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateKind {
    Message(Message),
    EditedMessage(Message),
    CallbackQuery(CallbackQuery),
    MyChatMember(ChatMemberUpdated),
    BusinessConnection(BusinessConnection),
    BusinessMessage(Message),
    EditedBusinessMessage(Message),
    DeletedBusinessMessages(BusinessMessagesDeleted),
    StoppedMessageGeneration(MessageGenerationStopped),
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub update_id: i64,
    pub kind: UpdateKind,
}

impl<'de> Deserialize<'de> for Update {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut map = Map::deserialize(d)?;
        let update_id = map
            .remove("update_id")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| D::Error::missing_field("update_id"))?;
        let Some((key, value)) = map.into_iter().next() else {
            return Ok(Self {
                update_id,
                kind: UpdateKind::Other(String::new()),
            });
        };
        fn parse<T: serde::de::DeserializeOwned, E: Error>(v: Value) -> Result<T, E> {
            serde_json::from_value(v).map_err(E::custom)
        }
        let kind = match key.as_str() {
            "message" => UpdateKind::Message(parse(value)?),
            "edited_message" => UpdateKind::EditedMessage(parse(value)?),
            "callback_query" => UpdateKind::CallbackQuery(parse(value)?),
            "my_chat_member" => UpdateKind::MyChatMember(parse(value)?),
            "business_connection" => UpdateKind::BusinessConnection(parse(value)?),
            "business_message" => UpdateKind::BusinessMessage(parse(value)?),
            "edited_business_message" => UpdateKind::EditedBusinessMessage(parse(value)?),
            "deleted_business_messages" => UpdateKind::DeletedBusinessMessages(parse(value)?),
            "stopped_message_generation" => UpdateKind::StoppedMessageGeneration(parse(value)?),
            _ => UpdateKind::Other(key),
        };
        Ok(Self { update_id, kind })
    }
}

/// Типы апдейтов, которые запрашивает бот.
pub const ALLOWED_UPDATES: [&str; 9] = [
    "message",
    "edited_message",
    "callback_query",
    "my_chat_member",
    "business_connection",
    "business_message",
    "edited_business_message",
    "deleted_business_messages",
    "stopped_message_generation",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    Primary,
    Success,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InlineKeyboardButton {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_custom_emoji_id: Option<String>,
    /// Bot API 10.3: неактивная кнопка (`{}`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<Map<String, Value>>,
}

impl InlineKeyboardButton {
    pub fn callback(text: impl Into<String>, data: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            callback_data: Some(data.into()),
            url: None,
            style: None,
            icon_custom_emoji_id: None,
            disabled: None,
        }
    }

    #[must_use]
    pub fn styled(mut self, style: Option<ButtonStyle>) -> Self {
        self.style = style;
        self
    }

    #[must_use]
    pub fn disabled(mut self) -> Self {
        self.disabled = Some(Map::new());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InlineKeyboardMarkup {
    pub inline_keyboard: Vec<Vec<InlineKeyboardButton>>,
}
