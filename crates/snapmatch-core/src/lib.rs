//! Ядро SnapMatch: пути к данным, настройки (`config.json` + Fernet), база SQLite.
//!
//! Главное требование: читать файлы, созданные Python-версией 1.0.x, без миграции
//! со стороны пользователя. Подробности в `docs/rust/COMPAT.md`.

pub mod crypto;
pub mod db;
mod fsutil;
pub mod paths;
pub mod secret;
pub mod settings;
pub mod store;

pub use fsutil::write_atomic;

/// Версия приложения, берётся из `[workspace.package]`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
