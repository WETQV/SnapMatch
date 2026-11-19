//! Сверка с эталонами, снятыми с Python-версии 1.0.5.0 (`tests/fixtures/`):
//! - `python_fernet_vector.json` — `encrypt_config()` на одноразовом тестовом ключе;
//! - `python_schema.json` — `PRAGMA table_info` после `BaseDB.create_tables()` на пустой базе.

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::Value;
use snapmatch_core::crypto::Cipher;
use snapmatch_core::db;
use snapmatch_core::paths::DataDir;
use snapmatch_core::settings::SettingsStore;

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn decrypts_config_encrypted_by_python() {
    let fx = fixture("python_fernet_vector.json");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.json"), fx["encrypted"].to_string()).unwrap();
    let cipher = Cipher::from_key(fx["key"].as_str().unwrap()).unwrap();
    let store = SettingsStore::with_cipher(DataDir::at(dir.path()), cipher);

    let (s, _) = store.load().unwrap();
    assert_eq!(
        s.telegram_token.expose(),
        fx["plain"]["telegram_token"].as_str().unwrap()
    );
    assert_eq!(
        s.models[0].api_key.expose(),
        fx["plain"]["models"][0]["api_key"].as_str().unwrap()
    );
    assert_eq!(s.extra["openai_api_key"], fx["plain"]["openai_api_key"]);
    assert_eq!(s.extra["other"], fx["plain"]["other"]);
}

type Columns = Vec<(String, String, i64, Option<String>, i64)>;

pub fn schema_of(conn: &Connection) -> BTreeMap<String, Columns> {
    db::user_tables(conn)
        .unwrap()
        .into_iter()
        .map(|t| {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?1)",
                )
                .unwrap();
            let cols = stmt
                .query_map([&t], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .unwrap()
                .collect::<Result<Columns, _>>()
                .unwrap();
            (t, cols)
        })
        .collect()
}

fn python_schema() -> BTreeMap<String, Columns> {
    let fx = fixture("python_schema.json");
    fx["tables"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(t, cols)| {
            let cols = cols
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    (
                        c["name"].as_str().unwrap().to_owned(),
                        c["type"].as_str().unwrap().to_owned(),
                        c["notnull"].as_i64().unwrap(),
                        c["default"].as_str().map(str::to_owned),
                        c["pk"].as_i64().unwrap(),
                    )
                })
                .collect();
            (t.clone(), cols)
        })
        .collect()
}

#[test]
fn fresh_database_matches_python_exactly() {
    let mut conn = Connection::open_in_memory().unwrap();
    db::migrate(&mut conn).unwrap();
    assert_eq!(schema_of(&conn), python_schema());

    let fx = fixture("python_schema.json");
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND sql IS NOT NULL ORDER BY name",
        )
        .unwrap();
    let ours: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let theirs: Vec<String> = fx["indexes"].as_object().unwrap().keys().cloned().collect();
    assert_eq!(ours, theirs);
}
