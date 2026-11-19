//! Шифрование секретов в `config.json`, совместимое с `utils/encryption.py`.
//!
//! Формат значения: `"ENC:" + base64_standard(fernet_token)`. Fernet-токен уже в
//! url-safe base64, поверх него ещё обычный base64 — так исторически сложилось.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

pub const ENC_PREFIX: &str = "ENC:";

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("не удалось прочитать или создать ключ {path}: {source}")]
    KeyIo {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("файл {0} не содержит корректного ключа Fernet")]
    BadKey(PathBuf),
    #[error("секрет повреждён или зашифрован другим ключом")]
    Decrypt,
}

/// Шифратор с загруженным ключом. Сам ключ наружу не отдаётся.
pub struct Cipher {
    fernet: fernet::Fernet,
}

impl std::fmt::Debug for Cipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cipher(***)")
    }
}

impl Cipher {
    pub fn from_key(key: &str) -> Option<Self> {
        fernet::Fernet::new(key.trim()).map(|fernet| Self { fernet })
    }

    /// Читает ключ из файла или создаёт новый, как `_get_or_create_key`.
    pub fn load_or_create(path: &Path) -> Result<Self, CryptoError> {
        let io_err = |source| CryptoError::KeyIo {
            path: path.to_path_buf(),
            source,
        };
        match std::fs::read_to_string(path) {
            Ok(text) => {
                Self::from_key(&text).ok_or_else(|| CryptoError::BadKey(path.to_path_buf()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(io_err)?;
                }
                let key = fernet::Fernet::generate_key();
                let mut opts = OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
                let mut file = opts.open(path).map_err(io_err)?;
                file.write_all(key.as_bytes()).map_err(io_err)?;
                file.sync_all().map_err(io_err)?;
                Self::from_key(&key).ok_or_else(|| CryptoError::BadKey(path.to_path_buf()))
            }
            Err(e) => Err(io_err(e)),
        }
    }

    /// Пустая строка остаётся пустой, как в Python.
    pub fn encrypt(&self, plain: &str) -> String {
        if plain.is_empty() {
            return String::new();
        }
        let token = self.fernet.encrypt(plain.as_bytes());
        format!("{ENC_PREFIX}{}", STANDARD.encode(token))
    }

    /// Значение без `ENC:` считается открытым текстом (старые конфиги).
    pub fn decrypt(&self, value: &str) -> Result<String, CryptoError> {
        let Some(encoded) = value.strip_prefix(ENC_PREFIX) else {
            return Ok(value.to_owned());
        };
        let token = STANDARD.decode(encoded).map_err(|_| CryptoError::Decrypt)?;
        let token = std::str::from_utf8(&token).map_err(|_| CryptoError::Decrypt)?;
        let plain = self
            .fernet
            .decrypt(token)
            .map_err(|_| CryptoError::Decrypt)?;
        String::from_utf8(plain).map_err(|_| CryptoError::Decrypt)
    }
}

pub fn is_encrypted(value: &str) -> bool {
    value.starts_with(ENC_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_plain_passthrough() {
        let c = Cipher::from_key(&fernet::Fernet::generate_key()).unwrap();
        let enc = c.encrypt("123:abc");
        assert!(is_encrypted(&enc));
        assert_eq!(c.decrypt(&enc).unwrap(), "123:abc");
        assert_eq!(c.decrypt("plain").unwrap(), "plain");
        assert_eq!(c.encrypt(""), "");
    }

    #[test]
    fn wrong_key_fails() {
        let a = Cipher::from_key(&fernet::Fernet::generate_key()).unwrap();
        let b = Cipher::from_key(&fernet::Fernet::generate_key()).unwrap();
        assert!(matches!(
            b.decrypt(&a.encrypt("x")),
            Err(CryptoError::Decrypt)
        ));
    }

    #[test]
    fn creates_key_file_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(".encryption_key");
        let a = Cipher::load_or_create(&path).unwrap();
        let b = Cipher::load_or_create(&path).unwrap();
        assert_eq!(b.decrypt(&a.encrypt("s")).unwrap(), "s");
        assert_eq!(std::fs::read_to_string(&path).unwrap().len(), 44);
    }
}
