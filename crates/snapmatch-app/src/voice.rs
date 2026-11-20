//! Раздел «Голос»: движок, ключ, адрес, модель, пометка; расшифровки и их счётчики.

use serde::{Deserialize, Serialize};
use snapmatch_core::secret::Secret;
use snapmatch_core::store::voice::{self as store, Stats, Transcription};
use snapmatch_voice::{Engine, Transcriber};
use tauri::State;

use super::{App, edit_settings, mask_secret as mask, read_settings};
use crate::chats::with_db;

#[derive(Debug, Clone, Serialize)]
pub struct VoiceView {
    enabled: bool,
    engine: String,
    annotate: bool,
    /// `Ok`: куда пойдёт запрос; `Err`: что не так.
    ready: Result<String, String>,
    key_masked: Option<String>,
    custom_base_url: String,
    model: String,
    max_upload_mb: u32,
    stats: Stats,
    recent: Vec<Transcription>,
}

async fn view(app: &App) -> Result<VoiceView, String> {
    let s = read_settings(&app.dir).unwrap_or_default();
    let engine = Engine::parse(&s.stt_engine);
    let http = snapmatch_llm::client::http_client().map_err(|e| e.to_string())?;
    let ready = Transcriber::new(http).check(&s);
    let (key, model) = match engine {
        Some(Engine::OpenAi) => (s.stt_openai_key.expose(), s.stt_openai_model.clone()),
        Some(Engine::Groq) => (s.stt_groq_key.expose(), s.stt_groq_model.clone()),
        _ => (s.stt_custom_key.expose(), s.stt_custom_model.clone()),
    };
    let key_masked = mask(key);
    let (stats, recent) =
        with_db(app, |c| Ok((store::stats(c)?, store::recent(c, 30, None)?))).await?;
    Ok(VoiceView {
        enabled: s.stt_enabled,
        engine: s.stt_engine.clone(),
        annotate: s.stt_annotate,
        ready,
        key_masked,
        custom_base_url: s.stt_custom_base_url.clone(),
        model,
        max_upload_mb: s.stt_max_upload_mb,
        stats,
        recent,
    })
}

#[tauri::command]
pub async fn voice(app: State<'_, App>) -> Result<VoiceView, String> {
    view(&app).await
}

/// Изменение из окна: только присланные поля. Ключ и модель относятся к текущему движку.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VoicePatch {
    enabled: Option<bool>,
    engine: Option<String>,
    annotate: Option<bool>,
    key: Option<String>,
    base_url: Option<String>,
    model: Option<String>,
    max_upload_mb: Option<u32>,
}

#[tauri::command]
pub async fn set_voice(app: State<'_, App>, patch: VoicePatch) -> Result<VoiceView, String> {
    if let Some(e) = &patch.engine
        && Engine::parse(e).is_none()
    {
        return Err("Неизвестный движок.".into());
    }
    if let Some(u) = &patch.base_url {
        let u = u.trim();
        if !u.starts_with("http://") && !u.starts_with("https://") {
            return Err("Адрес должен начинаться с http:// или https://.".into());
        }
    }
    if let Some(m) = &patch.model
        && m.trim().is_empty()
    {
        return Err("Нужно имя модели.".into());
    }
    edit_settings(&app, |s| {
        if let Some(v) = patch.enabled {
            s.stt_enabled = v;
        }
        if let Some(v) = &patch.engine {
            s.stt_engine.clone_from(v);
        }
        if let Some(v) = patch.annotate {
            s.stt_annotate = v;
        }
        if let Some(v) = patch.max_upload_mb {
            s.stt_max_upload_mb = v.clamp(1, 100);
        }
        if let Some(v) = &patch.base_url {
            s.stt_custom_base_url = v.trim().trim_end_matches('/').to_owned();
        }
        let engine = Engine::parse(&s.stt_engine).unwrap_or(Engine::Custom);
        if let Some(k) = &patch.key {
            let k = Secret::new(k.trim());
            match engine {
                Engine::OpenAi => s.stt_openai_key = k,
                Engine::Groq => s.stt_groq_key = k,
                Engine::Custom => s.stt_custom_key = k,
            }
        }
        if let Some(m) = &patch.model {
            let m = m.trim().to_owned();
            match engine {
                Engine::OpenAi => s.stt_openai_model = m,
                Engine::Groq => s.stt_groq_model = m,
                Engine::Custom => s.stt_custom_model = m,
            }
        }
    })?;
    view(&app).await
}

#[tauri::command]
pub async fn clear_transcriptions(app: State<'_, App>) -> Result<VoiceView, String> {
    let n = with_db(&app, |c| store::clear(c)).await?;
    tracing::info!(deleted = n, "история расшифровок очищена из окна");
    view(&app).await
}
