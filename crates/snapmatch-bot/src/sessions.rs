//! История сеансов бота: `session_stats.txt` в каталоге данных, тот же формат, что у 1.0.x
//! (старая история читается, новая дописывается в конец).

use std::io::Write as _;
use std::path::Path;

use serde::Serialize;

pub const FILE: &str = "session_stats.txt";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Session {
    /// Локальное время, `ГГГГ-ММ-ДД ЧЧ:ММ:СС`.
    pub started: String,
    pub ended: String,
    pub duration_secs: u64,
    pub requests: u64,
    pub avg_wait_secs: f64,
    pub avg_response_secs: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

fn hms(secs: u64) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}

fn parse_hms(s: &str) -> Option<u64> {
    let mut it = s.trim().split(':').map(|x| x.trim().parse::<u64>());
    let (h, m, sec) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    Some(h * 3600 + m * 60 + sec)
}

impl Session {
    /// Блок в формате 1.0.x.
    pub fn to_block(&self) -> String {
        format!(
            "\nСеанс с {} по {}\nПродолжительность сеанса: {}\nКоличество запросов за сеанс: {}\nСреднее ожидание: {:.2} сек\nСреднее время ответа: {:.2} сек\nТокены: {} вход / {} выход\n",
            self.started,
            self.ended,
            hms(self.duration_secs),
            self.requests,
            self.avg_wait_secs,
            self.avg_response_secs,
            self.input_tokens,
            self.output_tokens
        )
    }
}

pub fn append(dir: &Path, s: &Session) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(FILE))?;
    f.write_all(s.to_block().as_bytes())
}

/// Все сеансы из файла (старые первыми). Нечитаемые блоки пропускаются.
pub fn read(dir: &Path) -> Vec<Session> {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
        return Vec::new();
    };
    text.split("\n\n").filter_map(parse_block).collect()
}

fn parse_block(block: &str) -> Option<Session> {
    let mut s = Session {
        started: String::new(),
        ended: String::new(),
        duration_secs: 0,
        requests: 0,
        avg_wait_secs: 0.0,
        avg_response_secs: 0.0,
        input_tokens: 0,
        output_tokens: 0,
    };
    let num = |v: &str| {
        v.trim()
            .trim_end_matches("сек")
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
    };
    for line in block.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Сеанс с ") {
            let (a, b) = rest.split_once(" по ")?;
            s.started = a.trim().to_owned();
            s.ended = b.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("Продолжительность сеанса:")
        {
            s.duration_secs = parse_hms(v)?;
        } else if let Some(v) = line.strip_prefix("Количество запросов за сеанс:")
        {
            s.requests = v.trim().parse().ok()?;
        } else if let Some(v) = line.strip_prefix("Среднее ожидание:") {
            s.avg_wait_secs = num(v)?;
        } else if let Some(v) = line.strip_prefix("Среднее время ответа:") {
            s.avg_response_secs = num(v)?;
        } else if let Some(v) = line.strip_prefix("Токены:") {
            let (i, o) = v.split_once('/')?;
            s.input_tokens = i.trim().trim_end_matches("вход").trim().parse().ok()?;
            s.output_tokens = o.trim().trim_end_matches("выход").trim().parse().ok()?;
        }
    }
    (!s.started.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_python_format_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("snapmatch-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(FILE),
            "\n\nСеанс с 2026-03-06 18:09:33 по 2026-03-06 18:17:07\nПродолжительность сеанса: 0:07:33\nКоличество запросов за сеанс: 2\nСреднее ожидание: 0.00 сек\nСреднее время ответа: 22.50 сек\nТокены: 0 вход / 0 выход\n",
        )
        .unwrap();
        let s = Session {
            started: "2026-11-21 10:00:00".into(),
            ended: "2026-11-21 12:14:05".into(),
            duration_secs: 8045,
            requests: 128,
            avg_wait_secs: 0.4,
            avg_response_secs: 3.25,
            input_tokens: 57_110,
            output_tokens: 19_130,
        };
        append(&dir, &s).unwrap();
        let all = read(&dir);
        assert_eq!(all.len(), 2);
        assert_eq!(
            (
                all[0].requests,
                all[0].duration_secs,
                all[0].avg_response_secs
            ),
            (2, 453, 22.5)
        );
        assert_eq!(all[1].duration_secs, 8045);
        assert_eq!(all[1].input_tokens, 57_110);
        assert!(s.to_block().contains("Продолжительность сеанса: 2:14:05"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
