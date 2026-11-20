//! Распознавание голосовых и кружочков. Порт `utils/voice_processor.py`.
//!
//! Движки (`stt_engine`, как в 1.0.x):
//! - `custom` — свой сервер с OpenAI-совместимым API: локальный whisper.cpp,
//!   faster-whisper, speaches и т. п. на этой машине или любой удалённый;
//! - `openai`, `groq` — облако.
//!
//! Файл уходит как есть (OGG/MP4), без перекодирования и без ffmpeg.
//! Vosk из 1.0.x не переносится (решение владельца): в настройках он даёт понятную ошибку.

use std::time::Duration;

use snapmatch_core::settings::Settings;

const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
const GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
const CLOUD_TIMEOUT: Duration = Duration::from_secs(180);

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
    Custom,
    OpenAi,
    Groq,
}

impl Engine {
    pub const ALL: [Self; 3] = [Self::Custom, Self::OpenAi, Self::Groq];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "openai" => Self::OpenAi,
            "groq" => Self::Groq,
            "custom" => Self::Custom,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Groq => "groq",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Groq => "Groq",
            Self::Custom => "Свой сервер (локальный или удалённый)",
        }
    }
}

fn unknown_engine(name: &str) -> String {
    if name.trim() == "vosk" {
        "Vosk больше не поддерживается: выберите свой сервер (например, локальный whisper.cpp), OpenAI или Groq".into()
    } else {
        format!("неизвестный движок распознавания «{name}»")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SttError {
    #[error("распознавание выключено")]
    Disabled,
    #[error("{}", unknown_engine(.0))]
    UnknownEngine(String),
    #[error("{0}")]
    Config(String),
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
    /// Что сказать пользователю в чате (без технических подробностей).
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Disabled => "Поддержка голосовых сообщений и кружочков отключена в настройках.",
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

/// Итог распознавания.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    pub engine: Engine,
}

#[derive(Debug, Clone)]
pub struct Transcriber {
    http: reqwest::Client,
}

impl Transcriber {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    /// Готов ли выбранный движок (для меню). `Ok` — куда пойдёт запрос, `Err` — что не так.
    pub fn check(&self, s: &Settings) -> Result<String, String> {
        let engine = Engine::parse(&s.stt_engine).ok_or_else(|| unknown_engine(&s.stt_engine))?;
        cloud_config(s, engine)
            .map(|c| format!("{} · модель {}", c.base_url, c.model))
            .map_err(|e| e.to_string())
    }

    /// Распознать голосовое или кружочек. Пустой текст — речь не найдена.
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
        let cfg = cloud_config(s, engine)?;
        let text = clean_text(&transcribe_http(&self.http, &cfg, bytes, kind).await?);
        if looks_like_hallucination(&text) {
            tracing::warn!(
                len = text.chars().count(),
                "распознавание вернуло подозрительно шаблонный текст"
            );
        }
        Ok(Transcript { text, engine })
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
        assert!(
            SttError::UnknownEngine("vosk".into())
                .to_string()
                .contains("больше не поддерживается")
        );
    }
}
