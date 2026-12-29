//! История расшифровок голосовых (`voice_transcriptions`). Порт `voice_db.py`.

use rusqlite::{Connection, params};

use super::text_col;

/// Храним только последние записи.
pub const MAX_ROWS: i64 = 2000;
const MAX_TEXT: usize = 4000;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Transcription {
    pub chat_id: Option<i64>,
    pub chat_type: Option<String>,
    pub telegram_message_id: Option<i64>,
    pub author_telegram_id: Option<i64>,
    pub author_username: Option<String>,
    /// `voice` / `video_note`
    pub media_type: String,
    pub engine: Option<String>,
    pub duration_sec: Option<f64>,
    /// `ok` / `empty` / `error`
    pub status: String,
    pub text: String,
    pub error: String,
    pub created_at: Option<String>,
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn add(c: &Connection, t: &Transcription) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO voice_transcriptions (chat_id, chat_type, telegram_message_id, author_telegram_id, author_username,
            media_type, engine, duration_sec, status, text, error) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            t.chat_id,
            t.chat_type,
            t.telegram_message_id,
            t.author_telegram_id,
            t.author_username,
            t.media_type,
            t.engine,
            t.duration_sec,
            t.status,
            cut(&t.text, MAX_TEXT),
            cut(&t.error, 1000)
        ],
    )?;
    c.execute("DELETE FROM voice_transcriptions WHERE id <= (SELECT MAX(id) FROM voice_transcriptions) - ?1", [MAX_ROWS])?;
    Ok(())
}

pub fn recent(
    c: &Connection,
    limit: usize,
    status: Option<&str>,
) -> rusqlite::Result<Vec<Transcription>> {
    let mut stmt = c.prepare(
        "SELECT chat_id, chat_type, telegram_message_id, author_telegram_id, author_username, media_type, engine,
            duration_sec, status, text, error, created_at FROM voice_transcriptions
         WHERE (?1 IS NULL OR status = ?1) ORDER BY id DESC LIMIT ?2",
    )?;
    stmt.query_map(
        params![status, i64::try_from(limit).unwrap_or(i64::MAX)],
        |r| {
            Ok(Transcription {
                chat_id: r.get(0)?,
                chat_type: text_col(r, "chat_type")?,
                telegram_message_id: r.get(2)?,
                author_telegram_id: r.get(3)?,
                author_username: text_col(r, "author_username")?,
                media_type: text_col(r, "media_type")?.unwrap_or_default(),
                engine: text_col(r, "engine")?,
                duration_sec: r.get(7)?,
                status: text_col(r, "status")?.unwrap_or_default(),
                text: text_col(r, "text")?.unwrap_or_default(),
                error: text_col(r, "error")?.unwrap_or_default(),
                created_at: text_col(r, "created_at")?,
            })
        },
    )?
    .collect()
}

pub fn clear(c: &Connection) -> rusqlite::Result<usize> {
    c.execute("DELETE FROM voice_transcriptions", [])
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Stats {
    pub total: i64,
    pub ok: i64,
    pub empty: i64,
    pub error: i64,
    pub voice: i64,
    pub video_note: i64,
    pub duration_sec: f64,
    /// Успешные по движкам, по убыванию.
    pub engines: Vec<(String, i64)>,
    pub since: Option<String>,
}

pub fn stats(c: &Connection) -> rusqlite::Result<Stats> {
    let mut s = c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(status = 'ok'), 0), COALESCE(SUM(status = 'empty'), 0), COALESCE(SUM(status = 'error'), 0),
            COALESCE(SUM(status = 'ok' AND media_type = 'voice'), 0), COALESCE(SUM(status = 'ok' AND media_type = 'video_note'), 0),
            COALESCE(SUM(CASE WHEN status = 'ok' THEN duration_sec END), 0), MIN(created_at) FROM voice_transcriptions",
        [],
        |r| {
            Ok(Stats {
                total: r.get(0)?,
                ok: r.get(1)?,
                empty: r.get(2)?,
                error: r.get(3)?,
                voice: r.get(4)?,
                video_note: r.get(5)?,
                duration_sec: r.get(6)?,
                engines: Vec::new(),
                since: r.get(7)?,
            })
        },
    )?;
    let mut stmt = c.prepare(
        "SELECT COALESCE(NULLIF(engine, ''), '—'), COUNT(*) FROM voice_transcriptions WHERE status = 'ok' GROUP BY 1 ORDER BY 2 DESC",
    )?;
    s.engines = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_db;

    #[test]
    fn add_list_stats_clear() {
        let c = test_db();
        for (status, media, engine) in [
            ("ok", "voice", "custom"),
            ("ok", "video_note", "groq"),
            ("ok", "voice", "custom"),
            ("error", "voice", "custom"),
        ] {
            add(
                &c,
                &Transcription {
                    media_type: media.into(),
                    engine: Some(engine.into()),
                    status: status.into(),
                    duration_sec: Some(2.5),
                    text: "т".repeat(5000),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let all = recent(&c, 10, None).unwrap();
        assert_eq!(all.len(), 4);
        assert_eq!(all[1].text.chars().count(), 4000);
        assert_eq!(recent(&c, 10, Some("error")).unwrap().len(), 1);
        let s = stats(&c).unwrap();
        assert_eq!(
            (s.total, s.ok, s.error, s.voice, s.video_note),
            (4, 3, 1, 2, 1)
        );
        assert!((s.duration_sec - 7.5).abs() < 1e-9);
        assert_eq!(s.engines[0], ("custom".to_owned(), 2));
        assert_eq!(clear(&c).unwrap(), 4);
    }
}
