//! Ядро SnapMatch: пути к данным, настройки (`config.json` + Fernet), база SQLite.
//!
//! Главное требование: читать файлы, созданные Python-версией 1.0.x, без миграции
//! со стороны пользователя. Подробности в `docs/rust/COMPAT.md`.

/// Версия приложения, берётся из `[workspace.package]`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
