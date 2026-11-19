//! Чтение и запись `config.json` так же, как `SettingsManager.load_settings` / `save_settings`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use super::model::Settings;
use super::normalize::parse_settings;
use crate::crypto::{Cipher, CryptoError};
use crate::fsutil::{to_python_json, write_atomic};
use crate::paths::DataDir;

/// Поля верхнего уровня, которые хранятся зашифрованными (`ENCRYPTED_FIELDS`).
pub const ENCRYPTED_FIELDS: [&str; 6] = [
    "telegram_token",
    "api_key",
    "openai_api_key",
    "stt_openai_key",
    "stt_groq_key",
    "stt_custom_key",
];

pub const PROMPT_HISTORY_FILE: &str = "system_prompt_history.json";
pub const PROMPT_TEMPLATES_FILE: &str = "system_prompt_templates.json";

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("ошибка ввода-вывода {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} не является JSON-объектом: {reason}")]
    Format { path: PathBuf, reason: String },
    #[error("{path}: поле {field}: {source}")]
    Secret {
        path: PathBuf,
        field: String,
        source: CryptoError,
    },
    #[error(transparent)]
    Key(#[from] CryptoError),
    #[error("не удалось загрузить ни {main}, ни резервную копию: {backup_error}")]
    BothBroken {
        main: PathBuf,
        backup_error: Box<SettingsError>,
    },
}

/// Что произошло при загрузке. Пригодится для отчёта в UI и `check`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LoadReport {
    /// `config.json` не было, создан новый со значениями по умолчанию.
    pub created: bool,
    /// Основной файл повреждён, загружен `config.json.bak`.
    pub from_backup: bool,
    /// Поля, сброшенные к умолчанию из-за неподходящего типа (JSON Pointer).
    pub rejected_fields: Vec<String>,
    /// Старые `system_prompt_history` / `system_prompt_templates` вынесены в отдельные файлы.
    pub moved_prompt_lists: bool,
}

#[derive(Debug)]
pub struct SettingsStore {
    dir: DataDir,
    cipher: Cipher,
}

impl SettingsStore {
    /// Открывает хранилище; ключ шифрования читается или создаётся.
    pub fn open(dir: DataDir) -> Result<Self, SettingsError> {
        let cipher = Cipher::load_or_create(&dir.key_file())?;
        Ok(Self { dir, cipher })
    }

    /// Только чтение: ключ должен уже существовать, ничего не создаётся.
    pub fn open_existing(dir: DataDir) -> Result<Self, SettingsError> {
        let path = dir.key_file();
        let text = std::fs::read_to_string(&path).map_err(|source| SettingsError::Io {
            path: path.clone(),
            source,
        })?;
        let cipher = Cipher::from_key(&text).ok_or(CryptoError::BadKey(path))?;
        Ok(Self { dir, cipher })
    }

    pub fn with_cipher(dir: DataDir, cipher: Cipher) -> Self {
        Self { dir, cipher }
    }

    pub fn data_dir(&self) -> &DataDir {
        &self.dir
    }

    /// Загрузка с побочными эффектами, как в 1.0.x: создаёт конфиг, если его нет,
    /// и пересохраняет его после переноса старых списков промптов.
    pub fn load(&self) -> Result<(Settings, LoadReport), SettingsError> {
        if !self.dir.settings_file().exists() {
            let settings = Settings::default();
            self.save(&settings)?;
            return Ok((
                settings,
                LoadReport {
                    created: true,
                    ..LoadReport::default()
                },
            ));
        }
        let (settings, report) = self.read_inner(true)?;
        if report.moved_prompt_lists {
            self.save(&settings)?;
        }
        Ok((settings, report))
    }

    /// Чтение без записи на диск. `moved_prompt_lists` в отчёте значит «будут вынесены».
    pub fn read(&self) -> Result<(Settings, LoadReport), SettingsError> {
        self.read_inner(false)
    }

    fn read_inner(&self, write: bool) -> Result<(Settings, LoadReport), SettingsError> {
        let path = self.dir.settings_file();
        let mut report = LoadReport::default();
        let mut raw = match self.read_decrypted(&path) {
            Ok(raw) => raw,
            Err(main_error) => {
                let mut bak = path.clone().into_os_string();
                bak.push(".bak");
                let bak = PathBuf::from(bak);
                if !bak.exists() {
                    return Err(main_error);
                }
                tracing::warn!(error = %main_error, "config.json повреждён, читаю резервную копию");
                report.from_backup = true;
                self.read_decrypted(&bak)
                    .map_err(|e| SettingsError::BothBroken {
                        main: path.clone(),
                        backup_error: Box::new(e),
                    })?
            }
        };
        report.moved_prompt_lists = self.move_legacy_prompt_lists(&mut raw, write)?;
        let (settings, rejected) = parse_settings(raw, today());
        if !rejected.is_empty() {
            tracing::warn!(fields = ?rejected, "поля config.json сброшены к значениям по умолчанию");
        }
        report.rejected_fields = rejected;
        Ok((settings, report))
    }

    pub fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        let path = self.dir.settings_file();
        let mut value = serde_json::to_value(settings).map_err(|e| SettingsError::Format {
            path: path.clone(),
            reason: e.to_string(),
        })?;
        if let Value::Object(map) = &mut value {
            map.remove("system_prompt_history");
            map.remove("system_prompt_templates");
            self.encrypt_fields(map);
        }
        let bytes = to_python_json(&value).map_err(|e| SettingsError::Format {
            path: path.clone(),
            reason: e.to_string(),
        })?;
        write_atomic(&path, &bytes, true).map_err(|source| SettingsError::Io { path, source })
    }

    pub fn load_prompt_history(&self) -> Vec<Value> {
        read_json_list(&self.dir.resolve_relative(PROMPT_HISTORY_FILE))
    }

    pub fn load_prompt_templates(&self) -> Vec<Value> {
        read_json_list(&self.dir.resolve_relative(PROMPT_TEMPLATES_FILE))
    }

    pub fn save_prompt_history(&self, items: &[Value]) -> Result<(), SettingsError> {
        write_json_list(&self.dir.resolve_relative(PROMPT_HISTORY_FILE), items)
    }

    pub fn save_prompt_templates(&self, items: &[Value]) -> Result<(), SettingsError> {
        write_json_list(&self.dir.resolve_relative(PROMPT_TEMPLATES_FILE), items)
    }

    fn read_decrypted(&self, path: &Path) -> Result<Map<String, Value>, SettingsError> {
        let text = std::fs::read_to_string(path).map_err(|source| SettingsError::Io {
            path: path.into(),
            source,
        })?;
        let value: Value = serde_json::from_str(&text).map_err(|e| SettingsError::Format {
            path: path.into(),
            reason: e.to_string(),
        })?;
        let Value::Object(mut map) = value else {
            return Err(SettingsError::Format {
                path: path.into(),
                reason: "ожидался объект".into(),
            });
        };
        self.decrypt_fields(path, &mut map)?;
        Ok(map)
    }

    /// `decrypt_config`: поля верхнего уровня и `models[].api_key`.
    fn decrypt_fields(
        &self,
        path: &Path,
        map: &mut Map<String, Value>,
    ) -> Result<(), SettingsError> {
        let fail = |field: String| {
            move |source| SettingsError::Secret {
                path: path.into(),
                field,
                source,
            }
        };
        for field in ENCRYPTED_FIELDS {
            if let Some(Value::String(s)) = map.get_mut(field) {
                *s = self.cipher.decrypt(s).map_err(fail(field.into()))?;
            }
        }
        if let Some(Value::Array(models)) = map.get_mut("models") {
            for (i, model) in models.iter_mut().enumerate() {
                if let Some(Value::String(s)) = model.get_mut("api_key") {
                    *s = self
                        .cipher
                        .decrypt(s)
                        .map_err(fail(format!("models[{i}].api_key")))?;
                }
            }
        }
        Ok(())
    }

    /// `encrypt_config`: пустые значения не шифруются.
    fn encrypt_fields(&self, map: &mut Map<String, Value>) {
        for field in ENCRYPTED_FIELDS {
            if let Some(Value::String(s)) = map.get_mut(field)
                && !s.is_empty()
            {
                *s = self.cipher.encrypt(s);
            }
        }
        if let Some(Value::Array(models)) = map.get_mut("models") {
            for model in models {
                if let Some(Value::String(s)) = model.get_mut("api_key")
                    && !s.is_empty()
                {
                    *s = self.cipher.encrypt(s);
                }
            }
        }
    }

    /// `_migrate_legacy_prompt_history/templates`: список из конфига переезжает в файл,
    /// если файл пуст. Возвращает true, если в конфиге было хотя бы одно из полей.
    fn move_legacy_prompt_lists(
        &self,
        raw: &mut Map<String, Value>,
        write: bool,
    ) -> Result<bool, SettingsError> {
        let mut had_any = false;
        for (key, file) in [
            ("system_prompt_history", PROMPT_HISTORY_FILE),
            ("system_prompt_templates", PROMPT_TEMPLATES_FILE),
        ] {
            let Some(legacy) = raw.remove(key) else {
                continue;
            };
            had_any = true;
            if !write {
                continue;
            }
            let path = self.dir.resolve_relative(file);
            if let Value::Array(items) = legacy
                && !items.is_empty()
                && read_json_list(&path).is_empty()
            {
                write_json_list(&path, &items)?;
            }
        }
        Ok(had_any)
    }
}

/// Номер текущего дня от 1970-01-01 (UTC).
fn today() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400)
}

/// Битый файл не затирается, а откладывается в `<path>.corrupt-<unix>`, как в Python.
fn read_json_list(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(items)) => items,
        _ => {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let mut aside = path.as_os_str().to_owned();
            aside.push(format!(".corrupt-{secs}"));
            if let Err(e) = std::fs::rename(path, &aside) {
                tracing::warn!(path = %path.display(), error = %e, "не удалось отложить битый список");
            } else {
                tracing::warn!(path = %path.display(), "битый список отложен в {}", Path::new(&aside).display());
            }
            Vec::new()
        }
    }
}

fn write_json_list(path: &Path, items: &[Value]) -> Result<(), SettingsError> {
    let bytes =
        to_python_json(&Value::Array(items.to_vec())).map_err(|e| SettingsError::Format {
            path: path.into(),
            reason: e.to_string(),
        })?;
    write_atomic(path, &bytes, false).map_err(|source| SettingsError::Io {
        path: path.into(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::Secret;
    use serde_json::json;

    fn store() -> (tempfile::TempDir, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::open(DataDir::at(dir.path())).unwrap();
        (dir, store)
    }

    #[test]
    fn creates_default_config_and_key() {
        let (dir, store) = store();
        let (s, report) = store.load().unwrap();
        assert!(report.created);
        assert_eq!(s, Settings::default());
        assert!(dir.path().join(".encryption_key").exists());
        let (again, report) = store.load().unwrap();
        assert!(!report.created);
        assert_eq!(again, s);
    }

    #[test]
    fn secrets_are_encrypted_on_disk() {
        let (dir, store) = store();
        let mut s = Settings {
            telegram_token: Secret::new("123:abc"),
            ..Settings::default()
        };
        s.models[0].api_key = Secret::new("sk-1");
        s.extra.insert("openai_api_key".into(), json!("legacy-key"));
        store.save(&s).unwrap();

        let disk: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join("config.json")).unwrap())
                .unwrap();
        for v in [
            &disk["telegram_token"],
            &disk["models"][0]["api_key"],
            &disk["openai_api_key"],
        ] {
            assert!(v.as_str().unwrap().starts_with("ENC:"), "{v}");
        }
        assert_eq!(disk["stt_groq_key"], json!(""));
        assert_eq!(store.load().unwrap().0, s);
    }

    #[test]
    fn falls_back_to_backup() {
        let (dir, store) = store();
        let mut s = Settings {
            system_prompt: "первый".into(),
            ..Settings::default()
        };
        store.save(&s).unwrap();
        s.system_prompt = "второй".into();
        store.save(&s).unwrap();
        std::fs::write(dir.path().join("config.json"), "{broken").unwrap();
        let (loaded, report) = store.load().unwrap();
        assert!(report.from_backup);
        assert_eq!(loaded.system_prompt, "первый");
    }

    #[test]
    fn legacy_prompt_lists_move_to_files() {
        let (dir, store) = store();
        std::fs::write(
            dir.path().join("config.json"),
            r#"{"system_prompt_history": [{"text": "a"}], "system_prompt_templates": []}"#,
        )
        .unwrap();
        let (_, report) = store.load().unwrap();
        assert!(report.moved_prompt_lists);
        assert_eq!(store.load_prompt_history(), vec![json!({"text": "a"})]);
        let disk = std::fs::read_to_string(dir.path().join("config.json")).unwrap();
        assert!(!disk.contains("system_prompt_history"));
    }

    #[test]
    fn read_has_no_side_effects() {
        let dir = tempfile::tempdir().unwrap();
        assert!(SettingsStore::open_existing(DataDir::at(dir.path())).is_err());
        assert!(!dir.path().join(".encryption_key").exists());

        let store = SettingsStore::open(DataDir::at(dir.path())).unwrap();
        let body = r#"{"system_prompt_history": [{"text": "a"}]}"#;
        std::fs::write(dir.path().join("config.json"), body).unwrap();
        let ro = SettingsStore::open_existing(DataDir::at(dir.path())).unwrap();
        let (_, report) = ro.read().unwrap();
        assert!(report.moved_prompt_lists);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.json")).unwrap(),
            body
        );
        assert!(store.load_prompt_history().is_empty());
    }

    #[test]
    fn corrupt_list_is_set_aside() {
        let (dir, store) = store();
        std::fs::write(dir.path().join(PROMPT_TEMPLATES_FILE), "nope").unwrap();
        assert!(store.load_prompt_templates().is_empty());
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(names.iter().any(|n| {
            n.to_string_lossy()
                .starts_with("system_prompt_templates.json.corrupt-")
        }));
    }
}
