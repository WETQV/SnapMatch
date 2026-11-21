//! Запуск SnapMatch без окна. Нужен на этапах 1–6, пока нет интерфейса на Tauri,
//! а потом для серверов без графики.
//!
//! ```text
//! snapmatch-headless [--data-dir DIR] check     # отчёт, ничего не меняет
//! snapmatch-headless [--data-dir DIR] upgrade   # нормализует config.json и мигрирует базу
//! snapmatch-headless [--data-dir DIR] ask [--model ID] [--no-stream] "вопрос"
//! snapmatch-headless [--data-dir DIR] run     # бот работает, пока не нажать Ctrl+C
//! snapmatch-headless version
//! ```

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use snapmatch_core::db;
use snapmatch_core::paths::{DataDir, DataDirSource};
use snapmatch_core::settings::{Settings, SettingsStore};

const USAGE: &str = "использование: snapmatch-headless [--data-dir DIR] <check|upgrade|run|ask [--model ID] [--no-stream] ТЕКСТ|version>";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "ошибка: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<ExitCode> {
    let mut data_dir = None;
    let mut command = None;
    let mut ask = AskArgs::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => {
                data_dir = Some(PathBuf::from(
                    args.next().context("после --data-dir нужен путь")?,
                ))
            }
            "--model" => ask.model = Some(args.next().context("после --model нужен ID модели")?),
            "--no-stream" => ask.stream = false,
            "-h" | "--help" => command = Some("help".to_owned()),
            _ if command.is_none() => command = Some(arg),
            _ if command.as_deref() == Some("ask") => ask.text.push(arg),
            _ => bail!("лишний аргумент «{arg}»\n{USAGE}"),
        }
    }

    // Для разовых команд — только консоль; для `run` — ещё и файлы (см. ниже).
    if command.as_deref() != Some("run") {
        use tracing_subscriber::layer::SubscriberExt as _;
        use tracing_subscriber::util::SubscriberInitExt as _;
        tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(std::io::stderr)
                    .with_target(false),
            )
            .init();
    }
    let mut out = std::io::stdout().lock();
    let dir = match data_dir {
        Some(path) => DataDir::at(path),
        None => DataDir::resolve().context("не удалось определить каталог данных")?,
    };
    match command.as_deref() {
        Some("version") => writeln!(out, "SnapMatch {}", snapmatch_core::APP_VERSION)?,
        Some("check") => return check(&mut out, dir),
        Some("upgrade") => upgrade(&mut out, dir)?,
        Some("run") => {
            // Бот без окна: логи в файлы <данные>/logs, как у приложения.
            let _log_guard = snapmatch_bot::journal::init_logging(&dir.root().join("logs"));
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(run_bot(dir))?;
        }
        Some("ask") => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(ask_model(&mut out, dir, ask))?;
        }
        Some("help") => writeln!(out, "{USAGE}")?,
        _ => bail!("{USAGE}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn check(out: &mut impl std::io::Write, dir: DataDir) -> anyhow::Result<ExitCode> {
    let source = match dir.source() {
        DataDirSource::Env => "SNAPMATCH_DATA_DIR",
        DataDirSource::Portable => "портативный режим",
        DataDirSource::User => "пользовательский каталог",
        DataDirSource::Explicit => "--data-dir",
    };
    writeln!(out, "Каталог данных: {} ({source})", dir.root().display())?;
    writeln!(out, "Ключ шифрования: {}", dir.key_file().display())?;

    let settings_file = dir.settings_file();
    if !settings_file.exists() {
        writeln!(out, "config.json: нет (будет создан при первом запуске)")?;
        return Ok(ExitCode::FAILURE);
    }
    if !dir.key_file().exists() {
        writeln!(
            out,
            "Внимание: ключа нет. check не создаёт его; зашифрованные поля не прочитать."
        )?;
        return Ok(ExitCode::FAILURE);
    }
    let store = SettingsStore::open_existing(dir.clone())?;
    let (settings, report) = store.read().context("чтение config.json")?;

    writeln!(out, "\nНастройки")?;
    if report.from_backup {
        writeln!(out, "  ! основной файл повреждён, прочитан config.json.bak")?;
    }
    describe_settings(out, &settings)?;
    if !report.rejected_fields.is_empty() {
        writeln!(
            out,
            "  Поля с неподходящим типом (будут сброшены к умолчанию):"
        )?;
        for f in &report.rejected_fields {
            writeln!(out, "    {f}")?;
        }
    }
    if report.moved_prompt_lists {
        writeln!(
            out,
            "  Списки промптов из config.json будут вынесены в отдельные файлы"
        )?;
    }
    let problems = settings.validate();
    if problems.is_empty() {
        writeln!(out, "  Готово к запуску бота: да")?;
    } else {
        writeln!(out, "  Готово к запуску бота: нет")?;
        for p in &problems {
            writeln!(out, "    - {p}")?;
        }
    }

    let db_path = dir.resolve_relative(&settings.database_path);
    writeln!(out, "\nБаза: {}", db_path.display())?;
    if !db_path.exists() {
        writeln!(out, "  нет (будет создана)")?;
    } else {
        let status = db::inspect(&db::open_read_only(&db_path)?)?;
        writeln!(
            out,
            "  Версия схемы: {} (эта сборка: {})",
            status.user_version,
            db::SCHEMA_VERSION
        )?;
        for (table, rows) in status.row_counts.iter().filter(|(_, n)| **n > 0) {
            writeln!(out, "  {table}: {rows}")?;
        }
        if status.up_to_date() {
            writeln!(out, "  Схема актуальна")?;
        } else {
            writeln!(
                out,
                "  Нужна миграция: нет таблиц {}, нет колонок {}",
                status.missing_tables.len(),
                status.missing_columns.len()
            )?;
        }
    }
    Ok(if problems.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    })
}

fn upgrade(out: &mut impl std::io::Write, dir: DataDir) -> anyhow::Result<()> {
    let store = SettingsStore::open(dir.clone())?;
    let (settings, report) = store.load().context("чтение config.json")?;
    store.save(&settings).context("запись config.json")?;
    writeln!(
        out,
        "config.json сохранён (резервная копия: config.json.bak)"
    )?;
    if !report.rejected_fields.is_empty() {
        writeln!(
            out,
            "  сброшено к умолчанию: {}",
            report.rejected_fields.join(", ")
        )?;
    }
    let (_, migration) =
        db::open(&dir.resolve_relative(&settings.database_path)).context("миграция базы")?;
    writeln!(
        out,
        "База: схема {} → {}, добавлено колонок: {}",
        migration.from_version,
        migration.to_version,
        migration.added_columns.len()
    )?;
    Ok(())
}

fn describe_settings(out: &mut impl std::io::Write, s: &Settings) -> std::io::Result<()> {
    let set = |empty: bool| if empty { "пусто" } else { "задан" };
    writeln!(
        out,
        "  Telegram-токен: {}",
        set(s.telegram_token.is_empty())
    )?;
    writeln!(
        out,
        "  Моделей: {} (активных {})",
        s.models.len(),
        s.models.iter().filter(|m| m.active).count()
    )?;
    for m in &s.models {
        writeln!(
            out,
            "    {} [{:?}] {} ключ: {}",
            m.id,
            m.api_type,
            m.base_url,
            set(m.api_key.is_empty())
        )?;
    }
    writeln!(
        out,
        "  MCP: {}, серверов {}",
        on(s.mcp.enabled),
        s.mcp.servers.len()
    )?;
    writeln!(out, "  Голос: {} ({})", on(s.stt_enabled), s.stt_engine)?;
    writeln!(out, "  Секретарь: {}", on(s.secretary_mode.enabled))?;
    writeln!(out, "  Тема: {:?}, акцент {}", s.ui_theme, s.ui_accent)?;
    if !s.extra.is_empty() {
        let keys: Vec<_> = s.extra.keys().map(String::as_str).collect();
        writeln!(out, "  Сохраняются как есть: {}", keys.join(", "))?;
    }
    Ok(())
}

fn on(flag: bool) -> &'static str {
    if flag {
        "включён"
    } else {
        "выключен"
    }
}

#[derive(Debug)]
struct AskArgs {
    model: Option<String>,
    stream: bool,
    text: Vec<String>,
}

impl Default for AskArgs {
    fn default() -> Self {
        Self {
            model: None,
            stream: true,
            text: Vec::new(),
        }
    }
}

/// Расход токенов печатается в stderr: проверочный запрос не пишет в базу.
struct PrintUsage;

impl snapmatch_llm::engine::UsageSink for PrintUsage {
    fn record(&self, model_id: &str, input: u64, output: u64) {
        let _ = writeln!(
            std::io::stderr(),
            "[{model_id}] токены: вход {input}, выход {output}"
        );
    }
}

async fn ask_model(
    out: &mut impl std::io::Write,
    dir: DataDir,
    args: AskArgs,
) -> anyhow::Result<()> {
    use futures_util::StreamExt as _;
    use snapmatch_llm::engine::{Engine, NoTools};
    use snapmatch_llm::pool::{ModelPool, Requirements};
    use std::sync::Arc;

    let question = args.text.join(" ");
    if question.trim().is_empty() {
        bail!("нужен текст вопроса\n{USAGE}");
    }
    let store = SettingsStore::open_existing(dir)?;
    let (settings, _) = store.read().context("чтение config.json")?;
    let http = snapmatch_llm::client::http_client()?;
    let (pool, errors) = ModelPool::from_settings(&settings, &http);
    for (id, e) in &errors {
        writeln!(out, "модель {id} пропущена: {e}")?;
    }
    let req = Requirements {
        eligible: args.model.clone().map(|m| vec![m]),
        ..Requirements::default()
    };
    let lease = pool.select(&req).context(match &args.model {
        Some(m) => format!("модель {m} не найдена среди активных"),
        None => "нет активных моделей".to_owned(),
    })?;
    writeln!(
        out,
        "Модель: {} ({})",
        lease.model_id,
        lease.client.provider().as_str()
    )?;

    let mut messages = Vec::new();
    if !settings.system_prompt.trim().is_empty() {
        messages.push(serde_json::json!({"role": "system", "content": settings.system_prompt}));
    }
    messages.push(serde_json::json!({"role": "user", "content": question}));
    let engine = Arc::new(Engine::new(
        Arc::new(NoTools),
        Arc::new(PrintUsage),
        Arc::new(snapmatch_llm::tokens::Heuristic),
    ));

    if args.stream {
        let mut stream = engine.stream(Arc::new(lease), messages, &settings).await?;
        while let Some(part) = stream.next().await {
            write!(out, "{}", part?)?;
            out.flush()?;
        }
        writeln!(out)?;
    } else {
        match engine.respond(&lease, messages, &settings, None).await {
            Ok(text) => writeln!(out, "{text}")?,
            Err(e) => writeln!(out, "{e}\n  причина: {:?}", std::error::Error::source(&e))?,
        }
    }
    Ok(())
}

async fn run_bot(dir: DataDir) -> anyhow::Result<()> {
    let bot = snapmatch_bot::runtime::Runtime::start(dir).await?;
    let stop = bot.shutdown.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = writeln!(std::io::stderr(), "Останавливаю бота…");
            stop.cancel();
        }
    });
    bot.run().await
}
