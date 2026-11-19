//! Где лежат данные. Повторяет `utils/app_paths.py` и поиск ключа из
//! `utils/encryption.py`, но без `chdir`: все пути строятся от [`DataDir`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const SETTINGS_FILENAME: &str = "config.json";
pub const KEY_FILENAME: &str = ".encryption_key";
pub const DATA_DIR_ENV: &str = "SNAPMATCH_DATA_DIR";

const APP_DIR_WINDOWS: &str = "SnapMatch";
const APP_DIR_POSIX: &str = "snapmatch";

/// Почему выбран именно этот каталог. Влияет на то, где искать ключ шифрования.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataDirSource {
    /// Задан через `SNAPMATCH_DATA_DIR`.
    Env,
    /// В текущей папке есть `config.json` (портативный режим).
    Portable,
    /// Стандартный пользовательский каталог.
    User,
    /// Указан явно (тесты, `--data-dir`).
    Explicit,
}

#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
    source: DataDirSource,
}

impl DataDir {
    /// Каталог по правилам 1.0.x: переменная окружения → портативный режим → пользовательский.
    ///
    /// Четвёртое правило Python-версии (корень проекта при запуске из исходников) не
    /// переносим: для разработки есть `SNAPMATCH_DATA_DIR` и `--data-dir`.
    pub fn resolve() -> std::io::Result<Self> {
        let cwd = std::env::current_dir()?;
        Ok(Self::resolve_with(|k| std::env::var_os(k), &cwd))
    }

    /// То же, что [`DataDir::resolve`], но окружение и текущая папка передаются явно.
    pub fn resolve_with(env: impl Fn(&str) -> Option<OsString>, cwd: &Path) -> Self {
        if let Some(dir) = env(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
            return Self {
                root: expand_home(PathBuf::from(dir), &env),
                source: DataDirSource::Env,
            };
        }
        if cwd.join(SETTINGS_FILENAME).exists() {
            return Self {
                root: cwd.to_path_buf(),
                source: DataDirSource::Portable,
            };
        }
        Self {
            root: user_data_dir_with(&env),
            source: DataDirSource::User,
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            source: DataDirSource::Explicit,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn source(&self) -> DataDirSource {
        self.source
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join(SETTINGS_FILENAME)
    }

    /// Относительные пути из настроек (`database_path`, `log_file`) считаются от каталога данных,
    /// как в Python-версии после `chdir`.
    pub fn resolve_relative(&self, path: impl AsRef<Path>) -> PathBuf {
        self.root.join(path)
    }

    /// Файл ключа. Порядок как в `encryption.py`: ключ рядом с данными, если он там уже есть
    /// (или каталог задан явно), иначе в пользовательском каталоге — даже в портативном режиме.
    pub fn key_file(&self) -> PathBuf {
        let local = self.root.join(KEY_FILENAME);
        match self.source {
            DataDirSource::Env | DataDirSource::Explicit | DataDirSource::User => local,
            DataDirSource::Portable if local.exists() => local,
            DataDirSource::Portable => user_data_dir().join(KEY_FILENAME),
        }
    }
}

/// `%LOCALAPPDATA%\SnapMatch` или `$XDG_DATA_HOME/snapmatch` (`~/.local/share/snapmatch`).
pub fn user_data_dir() -> PathBuf {
    user_data_dir_with(&|k: &str| std::env::var_os(k))
}

fn user_data_dir_with(env: &impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let non_empty = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        let base = non_empty("LOCALAPPDATA")
            .or_else(|| home_dir(env))
            .unwrap_or_default();
        base.join(APP_DIR_WINDOWS)
    } else {
        let base = non_empty("XDG_DATA_HOME")
            .or_else(|| home_dir(env).map(|h| h.join(".local").join("share")))
            .unwrap_or_default();
        base.join(APP_DIR_POSIX)
    }
}

fn home_dir(env: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn expand_home(path: PathBuf, env: &impl Fn(&str) -> Option<OsString>) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home_dir(env).map_or(path.clone(), |h| h.join(rest)),
        Err(_) => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn env_wins_and_expands_home() {
        let tmp = tempfile::tempdir().unwrap();
        let d = DataDir::resolve_with(
            env_of(&[
                (DATA_DIR_ENV, "~/sm"),
                ("HOME", "/h"),
                ("USERPROFILE", "/h"),
            ]),
            tmp.path(),
        );
        assert_eq!(d.source(), DataDirSource::Env);
        assert_eq!(d.root(), Path::new("/h/sm"));
        assert_eq!(d.key_file(), Path::new("/h/sm").join(KEY_FILENAME));
    }

    #[test]
    fn portable_when_config_in_cwd_but_key_from_user_dir() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(SETTINGS_FILENAME), "{}").unwrap();
        let d = DataDir::resolve_with(env_of(&[]), tmp.path());
        assert_eq!(d.source(), DataDirSource::Portable);
        assert_eq!(d.root(), tmp.path());
        assert_ne!(d.key_file(), tmp.path().join(KEY_FILENAME));

        std::fs::write(tmp.path().join(KEY_FILENAME), "k").unwrap();
        assert_eq!(d.key_file(), tmp.path().join(KEY_FILENAME));
    }

    #[test]
    #[cfg(not(windows))]
    fn user_dir_follows_xdg() {
        let tmp = tempfile::tempdir().unwrap();
        let d = DataDir::resolve_with(
            env_of(&[("XDG_DATA_HOME", "/x"), ("HOME", "/h")]),
            tmp.path(),
        );
        assert_eq!(d.root(), Path::new("/x/snapmatch"));
        let d = DataDir::resolve_with(env_of(&[("HOME", "/h")]), tmp.path());
        assert_eq!(d.root(), Path::new("/h/.local/share/snapmatch"));
    }
}
