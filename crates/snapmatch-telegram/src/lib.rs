//! Тонкий клиент Telegram Bot API 10.4 (reqwest + serde): только нужные SnapMatch методы и поля.
//! Почему не teloxide: см. `docs/rust/TELEGRAM_API.md`.

pub mod api;
pub mod types;
pub mod utf16;

pub use api::{Bot, MessageDraft, SendMessage, TgError};
