#![allow(clippy::unwrap_used)]
//! Настоящие файлы (сгенерированы ffmpeg один раз, лежат в fixtures) и поддельный сервер распознавания.

use snapmatch_core::secret::Secret;
use snapmatch_core::settings::Settings;
use snapmatch_voice::audio::{SAMPLE_RATE, decode_16k_mono};
use snapmatch_voice::{MediaKind, SttError, Transcriber};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// 1,5 с синуса 440 Гц: длина ≈ 24000 отсчётов, есть сигнал.
fn assert_tone(pcm: &[i16]) {
    let secs = pcm.len() as f64 / f64::from(SAMPLE_RATE);
    assert!((1.3..1.7).contains(&secs), "длительность {secs}");
    let peak = pcm.iter().map(|x| i32::from(*x).abs()).max().unwrap();
    assert!(peak > 3000, "пик {peak}");
    // Частота по пересечениям нуля: ~440 Гц.
    let mid = &pcm[pcm.len() / 4..pcm.len() * 3 / 4];
    let crossings = mid.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    let hz = crossings as f64 / 2.0 / (mid.len() as f64 / f64::from(SAMPLE_RATE));
    assert!((400.0..480.0).contains(&hz), "частота {hz}");
}

#[test]
fn decodes_telegram_voice_ogg_opus() {
    assert_tone(&decode_16k_mono(&fixture("voice.ogg")).unwrap());
}

#[test]
fn decodes_video_note_mp4_aac() {
    assert_tone(&decode_16k_mono(&fixture("note.mp4")).unwrap());
}

fn settings(base: &str) -> Settings {
    Settings {
        stt_enabled: true,
        stt_engine: "custom".into(),
        stt_custom_base_url: format!("{base}/v1"),
        stt_custom_key: Secret::new("sk-local"),
        stt_custom_model: "whisper-small".into(),
        stt_max_upload_mb: 1,
        ..Settings::default()
    }
}

#[tokio::test]
async fn custom_server_gets_file_as_is() {
    let srv = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .and(header("authorization", "Bearer sk-local"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"text": "  привет,\tмир "})),
        )
        .mount(&srv)
        .await;
    let t = Transcriber::new(
        snapmatch_llm::client::http_client().unwrap(),
        std::env::temp_dir(),
    );
    let voice = fixture("voice.ogg");
    let r = t
        .transcribe(&settings(&srv.uri()), voice.clone(), MediaKind::Voice)
        .await
        .unwrap();
    assert_eq!(r.text, "привет, мир");

    let req = &srv.received_requests().await.unwrap()[0];
    let body = &req.body;
    let has = |needle: &[u8]| body.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"filename=\"voice.ogg\""));
    assert!(has(b"whisper-small"));
    assert!(has(b"name=\"language\""));
    assert!(has(&voice[..64]), "файл ушёл без перекодирования");
}

#[tokio::test]
async fn errors_are_typed() {
    let srv = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(serde_json::json!({"error": {"message": "Invalid API key"}})),
        )
        .mount(&srv)
        .await;
    let t = Transcriber::new(
        snapmatch_llm::client::http_client().unwrap(),
        std::env::temp_dir(),
    );
    let s = settings(&srv.uri());
    match t
        .transcribe(&s, fixture("voice.ogg"), MediaKind::Voice)
        .await
    {
        Err(SttError::Api { message, .. }) => assert_eq!(message, "HTTP 401: Invalid API key"),
        other => panic!("{other:?}"),
    }
    let big = vec![0u8; 2 * 1024 * 1024];
    assert!(matches!(
        t.transcribe(&s, big, MediaKind::Voice).await,
        Err(SttError::TooLarge(1))
    ));
    let mut off = s.clone();
    off.stt_enabled = false;
    assert!(matches!(
        t.transcribe(&off, vec![], MediaKind::Voice).await,
        Err(SttError::Disabled)
    ));
    let mut vosk = s.clone();
    vosk.stt_engine = "vosk".into();
    // libvosk в тестовом окружении нет — понятная ошибка, не паника.
    if let Err(e) = t
        .transcribe(&vosk, fixture("voice.ogg"), MediaKind::Voice)
        .await
    {
        assert!(matches!(e, SttError::Vosk(_)), "{e:?}");
    }
}
