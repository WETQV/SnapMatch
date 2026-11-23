//! Журнал событий для админки: последние записи лога в памяти (tracing-слой).

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{LazyLock, Mutex};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Сколько записей держать.
pub const CAPACITY: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Локальное время, `ЧЧ:ММ:СС`.
    pub time: String,
    pub date: String,
    pub level: Level,
    pub text: String,
}

impl Entry {
    pub fn is_problem(&self) -> bool {
        self.level <= Level::WARN
    }
}

#[derive(Debug, Default)]
pub struct Journal(Mutex<VecDeque<Entry>>);

impl Journal {
    pub fn push(&self, entry: Entry) {
        let mut q = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if q.len() == CAPACITY {
            q.pop_front();
        }
        q.push_back(entry);
    }

    /// Новые сверху; `problems_only` — только ошибки и предупреждения.
    pub fn recent(&self, problems_only: bool) -> Vec<Entry> {
        let q = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        q.iter()
            .rev()
            .filter(|e| !problems_only || e.is_problem())
            .cloned()
            .collect()
    }

    pub fn counts(&self) -> (usize, usize) {
        let q = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            q.iter().filter(|e| e.level == Level::ERROR).count(),
            q.iter().filter(|e| e.level == Level::WARN).count(),
        )
    }
}

/// Общий журнал процесса: слой пишет, меню читает.
pub static JOURNAL: LazyLock<Journal> = LazyLock::new(Journal::default);

/// Слой `tracing`: записи INFO и важнее попадают в [`JOURNAL`].
#[derive(Debug, Clone, Copy, Default)]
pub struct JournalLayer;

#[derive(Default)]
struct Collect {
    message: String,
    fields: String,
}

impl Visit for Collect {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for JournalLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let level = *event.metadata().level();
        if level > Level::INFO {
            return;
        }
        let mut c = Collect::default();
        event.record(&mut c);
        let now = chrono::Local::now();
        JOURNAL.push(Entry {
            time: now.format("%H:%M:%S").to_string(),
            date: now.format("%d.%m").to_string(),
            level,
            text: format!("{}{}", c.message, c.fields),
        });
    }
}

/// Дописывает буфер логов в файл, когда его отпускают.
pub type LogFlush = tracing_appender::non_blocking::WorkerGuard;

/// Логи в файлы: `<данные>/logs/snapmatch.log.ГГГГ-ММ-ДД`, новый файл каждый день,
/// хранятся последние 14. Плюс вывод в stderr и журнал в памяти ([`JOURNAL`]).
/// Возвращённый guard держать до выхода: он дописывает буфер в файл.
pub fn init_logging(
    logs_dir: &std::path::Path,
) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::filter::LevelFilter;
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;
    let file = std::fs::create_dir_all(logs_dir).ok().and_then(|()| {
        tracing_appender::rolling::Builder::new()
            .rotation(tracing_appender::rolling::Rotation::DAILY)
            .filename_prefix("snapmatch")
            .filename_suffix("log")
            .max_log_files(14)
            .build(logs_dir)
            .ok()
    });
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false);
    match file {
        Some(appender) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let file_layer = tracing_subscriber::fmt::layer()
                .with_writer(writer)
                .with_target(false)
                .with_ansi(false);
            tracing_subscriber::registry()
                .with(stderr)
                .with(file_layer)
                .with(JournalLayer)
                .with(LevelFilter::INFO)
                .init();
            Some(guard)
        }
        None => {
            tracing_subscriber::registry()
                .with(stderr)
                .with(JournalLayer)
                .with(LevelFilter::INFO)
                .init();
            tracing::warn!(dir = %logs_dir.display(), "папка логов недоступна, пишу только в консоль");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt as _;

    #[test]
    fn captures_levels_and_fields() {
        let subscriber = tracing_subscriber::registry().with(JournalLayer);
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!("не попадёт");
            tracing::info!(model = "m", "модели готовы");
            tracing::error!(error = %"таймаут", "запрос упал");
        });
        let all = JOURNAL.recent(false);
        assert!(
            all.iter().any(|e| e.text == "модели готовы model=m"),
            "{all:?}"
        );
        let problems = JOURNAL.recent(true);
        assert!(
            problems
                .iter()
                .any(|e| e.text == "запрос упал error=таймаут")
        );
        assert!(!all.iter().any(|e| e.text.contains("не попадёт")));
    }

    #[test]
    fn ring_buffer_drops_oldest() {
        let j = Journal::default();
        for i in 0..CAPACITY + 5 {
            j.push(Entry {
                time: String::new(),
                date: String::new(),
                level: Level::INFO,
                text: i.to_string(),
            });
        }
        let r = j.recent(false);
        assert_eq!(r.len(), CAPACITY);
        assert_eq!(r[0].text, (CAPACITY + 4).to_string());
    }
}
