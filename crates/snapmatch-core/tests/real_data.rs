//! Проверка на копиях настоящих данных 1.0.x из `testdata/private/` (в git не попадают).
//! Если файлов нет (CI, чужая машина), тесты молча пропускаются.
//! Работаем только с временными копиями: исходники в `testdata/private/` не меняются.
//!
//! - `legacy/`  — старый `config.json` с секретами `ENC:` + его `.encryption_key` + база из 4 таблиц;
//! - `current/` — `config.json` и `database.db` от 1.0.5.0.

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use std::path::{Path, PathBuf};

use snapmatch_core::db;
use snapmatch_core::paths::DataDir;
use snapmatch_core::settings::SettingsStore;

fn private(set: &str) -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/private")
        .join(set);
    dir.join("config.json").exists().then_some(dir)
}

fn copy_to_temp(src: &Path, files: &[&str]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    for f in files {
        if src.join(f).exists() {
            std::fs::copy(src.join(f), tmp.path().join(f)).unwrap();
        }
    }
    tmp
}

#[test]
fn legacy_config_decrypts_and_roundtrips() {
    let Some(src) = private("legacy") else { return };
    let tmp = copy_to_temp(&src, &["config.json", ".encryption_key"]);
    let store = SettingsStore::open(DataDir::at(tmp.path())).unwrap();

    let (s, report) = store.load().unwrap();
    assert!(!report.from_backup);
    assert_eq!(report.rejected_fields, Vec::<String>::new());
    let token = s.telegram_token.expose();
    assert!(
        !token.starts_with("ENC:") && token.split(':').count() == 2,
        "токен не расшифрован"
    );
    assert!(!s.models.is_empty());
    for m in &s.models {
        assert!(
            !m.api_key.is_empty() && !m.api_key.expose().starts_with("ENC:"),
            "ключ модели {}",
            m.id
        );
    }

    store.save(&s).unwrap();
    let (again, _) = store.load().unwrap();
    assert_eq!(again, s);
}

#[test]
fn current_config_loads_cleanly() {
    let Some(src) = private("current") else {
        return;
    };
    let tmp = copy_to_temp(&src, &["config.json"]);
    let store = SettingsStore::open(DataDir::at(tmp.path())).unwrap();
    let (s, report) = store.load().unwrap();
    assert_eq!(report.rejected_fields, Vec::<String>::new());
    assert!(!s.models.is_empty());
    for key in [
        "ui_theme",
        "ui_accent",
        "audit_retention",
        "placeholder_defaults",
        "stt_custom_key",
    ] {
        let v = serde_json::to_value(&s).unwrap();
        assert!(v.get(key).is_some(), "{key} потерян");
    }
}

fn check_db(set: &str, expect_rows: &[(&str, i64)]) {
    let Some(src) = private(set) else { return };
    let tmp = copy_to_temp(&src, &["database.db"]);
    let path = tmp.path().join("database.db");

    let before = db::inspect(&db::open_read_only(&path).unwrap()).unwrap();
    let (conn, report) = db::open(&path).unwrap();
    assert_eq!(report.to_version, db::SCHEMA_VERSION);
    let after = db::inspect(&conn).unwrap();
    assert!(after.up_to_date(), "{after:?}");
    for (table, rows) in expect_rows {
        assert_eq!(after.row_counts.get(*table), Some(rows), "{table}");
        assert_eq!(
            before.row_counts.get(*table),
            Some(rows),
            "{table} до миграции"
        );
    }
    drop(conn);
    let (_, second) = db::open(&path).unwrap();
    assert!(second.added_columns.is_empty());
}

#[test]
fn legacy_database_migrates_without_losing_rows() {
    check_db("legacy", &[("users", 4), ("messages", 677)]);
}

#[test]
fn current_database_migrates() {
    check_db("current", &[("users", 0)]);
}

#[test]
fn legacy_rows_read_through_store() {
    use snapmatch_core::store::{messages, users};
    let Some(src) = private("legacy") else { return };
    let tmp = copy_to_temp(&src, &["database.db"]);
    let (conn, _) = db::open(&tmp.path().join("database.db")).unwrap();
    let all = users::all(&conn).unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|u| !u.display_name().is_empty()));
    let history = messages::active(&conn, &messages::HistoryFilter::default(), 10_000).unwrap();
    assert!(history.len() <= 677 && !history.is_empty());
    assert!(
        history
            .iter()
            .all(|m| m.role == "user" || m.role == "assistant" || m.role == "system"),
        "роли"
    );
    let groups = messages::groups(&conn, 50).unwrap();
    assert!(groups.len() <= 1);
}
