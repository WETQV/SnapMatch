//! Распознавание голосовых и кружочков. Порт `utils/voice_processor.py`.
//!
//! Движки (`stt_engine`, как в 1.0.x):
//! - `vosk` — локально, модель Vosk на этой машине (без ffmpeg: аудио декодируется в Rust);
//! - `custom` — свой сервер с OpenAI-совместимым API: локальный whisper.cpp,
//!   faster-whisper, speaches и т. п. или любой удалённый;
//! - `openai`, `groq` — облако. Файл уходит как есть (OGG/MP4), без перекодирования.

pub mod audio;
pub mod vosk;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use snapmatch_core::settings::Settings;

const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
const GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
const CLOUD_TIMEOUT: Duration = Duration::from_secs(180);
const VOSK_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Voice,
    VideoNote,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::VideoNote => "video_note",
        }
    }

    fn file(self) -> (&'static str, &'static str) {
        match self {
            Self::Voice => ("voice.ogg", "audio/ogg"),
            Self::VideoNote => ("video_note.mp4", "video/mp4"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Vosk,
    OpenAi,
    Groq,
    Custom,
}

impl Engine {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "vosk" => Self::Vosk,
            "openai" => Self::OpenAi,
            "groq" => Self::Groq,
            "custom" => Self::Custom,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Vosk => "vosk",
            Self::OpenAi => "openai",
            Self::Groq => "groq",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Vosk => "Vosk (на этом компьютере)",
            Self::OpenAi => "OpenAI",
            Self::Groq => "Groq",
            Self::Custom => "Свой сервер (локальный или удалённый)",
        }
    }

    pub fn is_local(self) -> bool {
        matches!(self, Self::Vosk)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SttError {
    #[error("распознавание выключено")]
    Disabled,
    #[error("неизвестный движок распознавания «{0}»")]
    UnknownEngine(String),
    #[error("{0}")]
    Config(String),
    #[error("Vosk недоступен: {0}")]
    Vosk(String),
    #[error(transparent)]
    Decode(#[from] audio::DecodeError),
    #[error("файл больше лимита {0} МБ")]
    TooLarge(u32),
    #[error("ошибка {engine}: {message}")]
    Api {
        engine: &'static str,
        message: String,
    },
    #[error("распознавание не уложилось в {0} с")]
    Timeout(u64),
    #[error("не удалось скачать файл из Telegram: {0}")]
    Download(String),
}

impl SttError {
    /// Что сказать пользователю в чате (без технических подробностей и путей).
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Disabled => "Поддержка голосовых сообщений и кружочков отключена в настройках.",
            Self::Vosk(_) => {
                "Локальное распознавание речи (Vosk) не настроено. Владельцу бота нужно установить Vosk и модель или выбрать другой движок в разделе «Голос»."
            }
            Self::TooLarge(_) => "Сообщение слишком длинное для распознавания.",
            Self::Config(_) | Self::UnknownEngine(_) => {
                "Распознавание речи настроено не до конца. Владельцу бота стоит заглянуть в раздел «Голос»."
            }
            _ => {
                "Произошла ошибка при обработке голосового сообщения или кружочка. Пожалуйста, попробуйте ещё раз."
            }
        }
    }
}

/// Пробелы и табы схлопываются, края обрезаются (как в 1.0.x).
pub fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.trim().chars() {
        if c == ' ' || c == '\t' {
            space = true;
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out
}

/// Whisper иногда «слышит» в тишине титры из обучающих данных.
pub fn looks_like_hallucination(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    t.starts_with("субтитры сделал")
        || t.starts_with("subtitles by")
        || t.starts_with("subtitle by")
}

#[derive(Debug)]
pub struct Transcriber {
    http: reqwest::Client,
    /// Каталог данных: от него считаются относительные пути (модель Vosk, библиотека).
    base_dir: PathBuf,
    vosk: Arc<vosk::Vosk>,
}

/// Итог распознавания.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub engine: Engine,
    pub duration_sec: Option<f64>,
}

impl Transcriber {
    pub fn new(http: reqwest::Client, base_dir: PathBuf) -> Self {
        Self {
            http,
            base_dir,
            vosk: Arc::default(),
        }
    }

    pub fn model_path(&self, s: &Settings) -> PathBuf {
        let p = Path::new(s.stt_model_path.trim());
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.base_dir.join(p)
        }
    }

    /// Готов ли выбранный движок (для меню). `Ok` — короткое описание, `Err` — что не так.
    pub fn check(&self, s: &Settings) -> Result<String, String> {
        let engine = Engine::parse(&s.stt_engine)
            .ok_or_else(|| format!("неизвестный движок «{}»", s.stt_engine))?;
        match engine {
            Engine::Vosk => {
                let model = self.model_path(s);
                let lib = self.vosk.library(&self.base_dir, &model)?;
                if !model.is_dir() {
                    return Err(format!("нет модели: {}", model.display()));
                }
                Ok(format!(
                    "библиотека {}, модель {}",
                    lib.display(),
                    model.display()
                ))
            }
            _ => cloud_config(s, engine)
                .map(|c| format!("{} · модель {}", c.base_url, c.model))
                .map_err(|e| e.to_string()),
        }
    }

    /// Распознать голосовое или кружочек. Пустая строка — речь не найдена.
    pub async fn transcribe(
        &self,
        s: &Settings,
        bytes: Vec<u8>,
        kind: MediaKind,
    ) -> Result<Transcript, SttError> {
        if !s.stt_enabled {
            return Err(SttError::Disabled);
        }
        let engine = Engine::parse(&s.stt_engine)
            .ok_or_else(|| SttError::UnknownEngine(s.stt_engine.clone()))?;
        let limit_mb = s.stt_max_upload_mb.max(1);
        if bytes.len() as u64 > u64::from(limit_mb) * 1024 * 1024 {
            return Err(SttError::TooLarge(limit_mb));
        }
        let (text, duration_sec) = match engine {
            Engine::Vosk => {
                let vosk = Arc::clone(&self.vosk);
                let (base, model) = (self.base_dir.clone(), self.model_path(s));
                let job =
                    tokio::task::spawn_blocking(move || -> Result<(String, f64), SttError> {
                        let pcm = audio::decode_16k_mono(&bytes)?;
                        let secs = audio::duration_secs(&pcm);
                        let text = vosk
                            .transcribe(&base, &model, &pcm)
                            .map_err(SttError::Vosk)?;
                        Ok((text, secs))
                    });
                let (text, secs) = tokio::time::timeout(VOSK_TIMEOUT, job)
                    .await
                    .map_err(|_| SttError::Timeout(VOSK_TIMEOUT.as_secs()))?
                    .map_err(|e| SttError::Vosk(e.to_string()))??;
                (text, Some(secs))
            }
            _ => {
                let cfg = cloud_config(s, engine)?;
                (transcribe_http(&self.http, &cfg, bytes, kind).await?, None)
            }
        };
        let text = clean_text(&text);
        if looks_like_hallucination(&text) {
            tracing::warn!(
                len = text.chars().count(),
                "распознавание вернуло подозрительно шаблонный текст"
            );
        }
        Ok(Transcript {
            text,
            engine,
            duration_sec,
        })
    }
}

/// Куда и с чем ходить за распознаванием.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudConfig {
    pub engine: Engine,
    pub base_url: String,
    pub key: String,
    pub model: String,
}

pub fn cloud_config(s: &Settings, engine: Engine) -> Result<CloudConfig, SttError> {
    let (base_url, key, model) = match engine {
        Engine::OpenAi => (
            OPENAI_BASE_URL.to_owned(),
            s.stt_openai_key.expose().trim().to_owned(),
            s.stt_openai_model.trim().to_owned(),
        ),
        Engine::Groq => (
            GROQ_BASE_URL.to_owned(),
            s.stt_groq_key.expose().trim().to_owned(),
            s.stt_groq_model.trim().to_owned(),
        ),
        Engine::Custom => (
            s.stt_custom_base_url
                .trim()
                .trim_end_matches('/')
                .to_owned(),
            s.stt_custom_key.expose().trim().to_owned(),
            s.stt_custom_model.trim().to_owned(),
        ),
        Engine::Vosk => {
            return Err(SttError::Config(
                "Vosk работает локально, без адреса".into(),
            ));
        }
    };
    if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
        return Err(SttError::Config(
            "адрес сервера распознавания должен начинаться с http:// или https://".into(),
        ));
    }
    // Своему серверу ключ не обязателен (локальные обычно без него).
    if engine != Engine::Custom && key.is_empty() {
        return Err(SttError::Config(format!(
            "не указан API-ключ для {}",
            engine.label()
        )));
    }
    if model.is_empty() {
        return Err(SttError::Config("не указана модель распознавания".into()));
    }
    Ok(CloudConfig {
        engine,
        base_url,
        key,
        model,
    })
}

/// `POST {base}/audio/transcriptions` (OpenAI-совместимый API).
pub async fn transcribe_http(
    http: &reqwest::Client,
    cfg: &CloudConfig,
    bytes: Vec<u8>,
    kind: MediaKind,
) -> Result<String, SttError> {
    let engine = cfg.engine.key();
    let api = |message: String| SttError::Api { engine, message };
    let (name, mime) = kind.file();
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name(name)
        .mime_str(mime)
        .map_err(|e| api(e.to_string()))?;
    let mut form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("model", cfg.model.clone());
    // gpt-transcribe принимает список языков, остальные — один (как в 1.0.x: русский).
    form = if cfg.engine == Engine::OpenAi && cfg.model.to_lowercase().starts_with("gpt-transcribe")
    {
        form.text("languages[]", "ru")
    } else {
        form.text("language", "ru")
    };
    let mut req = http
        .post(format!("{}/audio/transcriptions", cfg.base_url))
        .multipart(form)
        .timeout(CLOUD_TIMEOUT);
    if !cfg.key.is_empty() {
        req = req.bearer_auth(&cfg.key);
    }
    let resp = req.send().await.map_err(|e| {
        if e.is_timeout() {
            SttError::Timeout(CLOUD_TIMEOUT.as_secs())
        } else {
            // Без URL в тексте: в нём бывают токены.
            api(e.without_url().to_string())
        }
    })?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| api(e.without_url().to_string()))?;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    if !status.is_success() {
        let msg = json["error"]["message"]
            .as_str()
            .or_else(|| json["error"].as_str())
            .or_else(|| json["detail"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| body.chars().take(300).collect());
        return Err(api(format!("HTTP {}: {msg}", status.as_u16())));
    }
    match json["text"].as_str() {
        Some(t) => Ok(t.to_owned()),
        // Некоторые серверы отвечают простым текстом.
        None if !body.trim_start().starts_with('{') => Ok(body),
        None => Err(api("в ответе нет поля text".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_and_flags() {
        assert_eq!(clean_text("  привет \t  мир  "), "привет мир");
        assert_eq!(clean_text("строка\nвторая"), "строка\nвторая");
        assert!(looks_like_hallucination("Субтитры сделал DimaTorzok"));
        assert!(!looks_like_hallucination("сделал субтитры"));
    }

    #[test]
    fn cloud_config_rules() {
        let mut s = Settings::default();
        assert!(
            matches!(cloud_config(&s, Engine::OpenAi), Err(SttError::Config(_))),
            "без ключа"
        );
        let c = cloud_config(&s, Engine::Custom).unwrap();
        assert_eq!(
            (c.base_url.as_str(), c.key.as_str()),
            ("http://localhost:8000/v1", "")
        );
        s.stt_custom_base_url = "localhost:8000".into();
        assert!(cloud_config(&s, Engine::Custom).is_err());
        assert_eq!(Engine::parse("groq"), Some(Engine::Groq));
        assert_eq!(Engine::parse("whisper"), None);
    }
}
