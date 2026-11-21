//! Telegram-бот SnapMatch: входящие сообщения, контекст для модели, очередь, ответы,
//! команды, меню, группы, доступ, режим секретаря. Порт `bot/handlers/`.

pub mod access;
pub mod addressing;
pub mod context;
pub mod documents;
pub mod format;
pub mod history;
pub mod journal;
pub mod menu;
pub mod prompt;
pub mod queue;
pub mod reply;
pub mod rich;
pub mod runtime;
pub mod secretary;
pub mod sessions;
