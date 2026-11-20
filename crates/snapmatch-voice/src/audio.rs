//! Декодирование голосовых и кружочков в PCM 16 кГц моно — без ffmpeg.
//!
//! - голосовые Telegram: OGG + Opus → `ogg` + `ropus` (сразу в 16 кГц);
//! - кружочки: MP4 + AAC → `symphonia`;
//! - на всякий случай: WAV и OGG/Vorbis-подобное через `symphonia`.

use std::io::Cursor;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "не удалось декодировать аудио: {}", self.0)
    }
}

impl std::error::Error for DecodeError {}

fn err(s: impl std::fmt::Display) -> DecodeError {
    DecodeError(s.to_string())
}

/// PCM 16 кГц моно, i16.
pub fn decode_16k_mono(bytes: &[u8]) -> Result<Vec<i16>, DecodeError> {
    if is_ogg_opus(bytes) {
        return decode_ogg_opus(bytes);
    }
    decode_symphonia(bytes)
}

fn is_ogg_opus(bytes: &[u8]) -> bool {
    bytes.starts_with(b"OggS") && bytes.windows(8).take(200).any(|w| w == b"OpusHead")
}

fn decode_ogg_opus(bytes: &[u8]) -> Result<Vec<i16>, DecodeError> {
    let mut reader = ogg::PacketReader::new(Cursor::new(bytes));
    let mut decoder = ropus::Decoder::new(SAMPLE_RATE, ropus::Channels::Mono).map_err(err)?;
    let mut frame = vec![0i16; decoder.max_frame_samples_per_channel()];
    let mut out = Vec::new();
    let mut pre_skip = 0usize;
    let mut stream: Option<u32> = None;
    let mut index = 0usize;
    while let Some(packet) = reader.read_packet().map_err(err)? {
        // Только первый логический поток (в голосовых он один).
        let serial = packet.stream_serial();
        if *stream.get_or_insert(serial) != serial {
            continue;
        }
        let data = &packet.data;
        match index {
            0 => {
                if !data.starts_with(b"OpusHead") || data.len() < 12 {
                    return Err(err("нет заголовка OpusHead"));
                }
                // pre-skip задан в отсчётах 48 кГц.
                pre_skip = usize::from(u16::from_le_bytes([data[10], data[11]]))
                    * SAMPLE_RATE as usize
                    / 48_000;
            }
            1 => {} // OpusTags
            _ => match decoder.decode(data, &mut frame, ropus::DecodeMode::Normal) {
                Ok(n) => out.extend_from_slice(&frame[..n.min(frame.len())]),
                // Битый пакет — пропускаем, остальное распознаем.
                Err(e) => tracing::debug!("пакет Opus пропущен: {e}"),
            },
        }
        index += 1;
    }
    if index < 2 {
        return Err(err("пустой OGG"));
    }
    out.drain(..pre_skip.min(out.len()));
    Ok(out)
}

fn decode_symphonia(bytes: &[u8]) -> Result<Vec<i16>, DecodeError> {
    let mss = MediaSourceStream::new(
        Box::new(Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let mut format = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(err)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| err("в файле нет звуковой дорожки"))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .cloned()
        .ok_or_else(|| err("неизвестные параметры звука"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(err)?;
    let mut mono: Vec<f32> = Vec::new();
    let mut rate = params.sample_rate.unwrap_or(0);
    let mut buf: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet().map_err(err)? {
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(e)) => {
                tracing::debug!("пакет пропущен: {e}");
                continue;
            }
            Err(e) => return Err(err(e)),
        };
        rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count().max(1);
        buf.clear();
        decoded.copy_to_vec_interleaved(&mut buf);
        mono.extend(
            buf.chunks(channels)
                .map(|f| f.iter().sum::<f32>() / channels as f32),
        );
    }
    if rate == 0 {
        return Err(err("неизвестная частота"));
    }
    Ok(resample(&mono, rate, SAMPLE_RATE)
        .into_iter()
        .map(to_i16)
        .collect())
}

fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

/// Простой ресемплер для речи: усреднение окном (против наложения частот) и линейная интерполяция.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let smoothed: Vec<f32> = if ratio > 1.0 {
        let w = ratio.ceil() as usize;
        let half = w / 2;
        // Скользящее среднее через префиксные суммы.
        let mut prefix = Vec::with_capacity(input.len() + 1);
        prefix.push(0.0f64);
        for &x in input {
            let last = prefix.last().copied().unwrap_or(0.0);
            prefix.push(last + f64::from(x));
        }
        (0..input.len())
            .map(|i| {
                let a = i.saturating_sub(half);
                let b = (i + w - half).min(input.len());
                ((prefix[b] - prefix[a]) / (b - a) as f64) as f32
            })
            .collect()
    } else {
        input.to_vec()
    };
    let n = ((input.len() as f64) / ratio).floor() as usize;
    (0..n)
        .map(|i| {
            let pos = i as f64 * ratio;
            let j = pos.floor() as usize;
            let frac = (pos - j as f64) as f32;
            let a = smoothed[j.min(smoothed.len() - 1)];
            let b = smoothed[(j + 1).min(smoothed.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

/// Длительность в секундах.
pub fn duration_secs(pcm: &[i16]) -> f64 {
    pcm.len() as f64 / f64::from(SAMPLE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_keeps_length_and_tone() {
        let tone: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        let out = resample(&tone, 48_000, 16_000);
        assert_eq!(out.len(), 16_000);
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((0.4..0.55).contains(&peak), "{peak}");
        assert_eq!(resample(&tone[..10], 16_000, 16_000).len(), 10);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(decode_16k_mono(b"not audio at all").is_err());
        assert!(decode_16k_mono(b"OggS\0\0\0OpusHead").is_err());
        assert!(decode_16k_mono(&[]).is_err());
    }
}
