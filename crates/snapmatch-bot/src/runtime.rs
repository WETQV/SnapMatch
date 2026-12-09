//! Работающий бот: получение апдейтов, входящие сообщения, обработка запросов из очереди,
//! команды. Порт `main.py` (BotThread), `message_handlers.py`, `command_handlers.py`,
//! `request_processor.process_request`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use base64::Engine as _;
use rusqlite::Connection;
use serde_json::{Value, json};
use snapmatch_core::paths::DataDir;
use snapmatch_core::settings::{Settings, SettingsStore};
use snapmatch_core::store::mcp as mcp_store;
use snapmatch_core::store::messages::{self as msgs, HistoryFilter, NewMessage};
use snapmatch_core::store::users::{self, User};
use snapmatch_core::store::voice as voice_store;
use snapmatch_llm::engine::{Engine, RequestContext, ToolHost, UsageSink};
use snapmatch_llm::pool::{Lease, ModelPool, Requirements};
use snapmatch_llm::tokens::{Heuristic, count_message_tokens};
use snapmatch_mcp::{AuditEvent, McpHost};
use snapmatch_telegram::types::{ChatMemberUpdated, ChatType, ContentKind, Message, UpdateKind};
use snapmatch_telegram::{Bot, TgError};
use snapmatch_voice::{MediaKind, SttError, Transcriber};
use tokio_util::sync::CancellationToken;

use crate::access::{self, Source};
use crate::addressing::{self, BotIdentity};
use crate::context::{self, RICH_MARKDOWN_HINT, ROLE_PLACEHOLDER_HINT};
use crate::history;
use crate::prompt::{self, PromptUser, PromptVars};
use crate::queue::{self, Job, QueueNotice, Scheduler, Ticket};
use crate::reply::{self, Formatting, StopButtons, Target};

/// Сообщения старше этого считаются накопившимися, пока бот был выключен: сохраняются
/// в историю, но не обрабатываются.
const BACKLOG_AGE_SECS: i64 = 20;
const EPHEMERAL_TTL: Duration = Duration::from_secs(20);
const WATCHDOG_AFTER: Duration = Duration::from_secs(600);
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// Через сколько снова пробовать кастомные эмодзи после отказа Telegram.
pub const CUSTOM_EMOJI_RETRY: Duration = Duration::from_secs(30 * 60);

// ── база ────────────────────────────────────────────────────────────────

/// Одно соединение SQLite; запросы выполняются в пуле блокирующих задач.
#[derive(Clone, Debug)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn new(conn: Connection) -> Self {
        Self(Arc::new(Mutex::new(conn)))
    }

    pub async fn run<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<R> + Send + 'static,
    ) -> anyhow::Result<R> {
        let conn = Arc::clone(&self.0);
        Ok(tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            f(&mut guard)
        })
        .await??)
    }
}

// ── статистика ──────────────────────────────────────────────────────────

#[derive(Debug, Default)]
pub struct Stats {
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    pub input_tokens: AtomicU64,
    pub output_tokens: AtomicU64,
    /// Ожидание в очереди и время ответа (сумма, мс) — для средних.
    pub wait_ms: AtomicU64,
    pub response_ms: AtomicU64,
    pub responses: AtomicU64,
    /// Запросы, где история не влезла в окно модели и была урезана.
    pub truncated: AtomicU64,
}

impl Stats {
    fn avg_secs(total_ms: &AtomicU64, n: u64) -> f64 {
        if n == 0 {
            0.0
        } else {
            total_ms.load(Ordering::Relaxed) as f64 / n as f64 / 1000.0
        }
    }

    /// Среднее ожидание в очереди, с.
    pub fn avg_wait_secs(&self) -> f64 {
        Self::avg_secs(&self.wait_ms, self.requests.load(Ordering::Relaxed))
    }

    /// Среднее время ответа, с.
    pub fn avg_response_secs(&self) -> f64 {
        Self::avg_secs(&self.response_ms, self.responses.load(Ordering::Relaxed))
    }
}

/// Расход токенов: в статистику сеанса и в `token_usage`.
struct UsageRecorder {
    db: Db,
    stats: Arc<Stats>,
}

impl UsageSink for UsageRecorder {
    fn record(&self, model_id: &str, input: u64, output: u64) {
        self.stats.input_tokens.fetch_add(input, Ordering::Relaxed);
        self.stats
            .output_tokens
            .fetch_add(output, Ordering::Relaxed);
        let db = self.db.clone();
        let model = model_id.to_owned();
        tokio::spawn(async move {
            if let Err(e) = db
                .run(move |c| snapmatch_core::db::add_token_usage(c, &model, input, output))
                .await
            {
                tracing::warn!(error = %e, "учёт токенов по моделям недоступен");
            }
        });
    }
}

/// Аудит MCP в базу (`mcp_tool_calls`, `mcp_access_audit`, `mcp_server_status`).
struct McpAudit {
    db: Db,
    calls: mcp_store::Retention,
    denials: mcp_store::Retention,
}

impl snapmatch_mcp::Audit for McpAudit {
    fn record(&self, event: AuditEvent) {
        let (db, calls, denials) = (self.db.clone(), self.calls, self.denials);
        tokio::spawn(async move {
            let r = db
                .run(move |c| match &event {
                    AuditEvent::Call {
                        server,
                        tool,
                        actor,
                        status,
                        arguments_summary,
                        result_preview,
                        error,
                        duration_ms,
                    } => mcp_store::add_tool_call(
                        c,
                        &mcp_store::ToolCallRecord {
                            server,
                            tool,
                            actor,
                            status,
                            arguments_summary: arguments_summary.clone(),
                            result_preview,
                            error,
                            duration_ms: Some(*duration_ms),
                        },
                        calls,
                    ),
                    AuditEvent::Denied {
                        server,
                        tool,
                        actor,
                        reason,
                    } => mcp_store::add_access_denied(c, server, tool, actor, reason, denials),
                    AuditEvent::Status {
                        server,
                        status,
                        details,
                        tools,
                    } => mcp_store::upsert_server_status(c, server, status, details, *tools),
                })
                .await;
            if let Err(e) = r {
                tracing::warn!(error = %e, "аудит MCP не записан");
            }
        });
    }
}

// ── запрос в очереди ────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Attachment {
    /// Относительно каталога данных (`assets/uploads/…`), как в 1.0.x.
    pub path: String,
    pub mime: String,
}

#[derive(Debug)]
pub struct Request {
    pub message: Message,
    pub user: User,
    /// Текст для модели (без упоминаний бота, с аннотацией ответа).
    pub text: String,
    pub attachments: Vec<Attachment>,
    /// Запрос секретаря (Business): ответ по режиму владельца, ошибки собеседнику не показываются.
    pub secretary: Option<Arc<crate::secretary::Job>>,
}

// ── рантайм ─────────────────────────────────────────────────────────────

pub struct Runtime {
    pub bot: Bot,
    pub identity: BotIdentity,
    pub db: Db,
    pub data_dir: DataDir,
    settings: RwLock<Arc<Settings>>,
    pool: RwLock<ModelPool>,
    http: reqwest::Client,
    pub engine: Arc<Engine>,
    pub mcp: Arc<McpHost>,
    pub voice: Transcriber,
    pub secretary: crate::secretary::State,
    settings_write: Mutex<()>,
    pub scheduler: Arc<Scheduler<Request>>,
    pub stops: StopButtons,
    pub stats: Arc<Stats>,
    /// «Пауза»: сообщения сохраняются, но бот не отвечает.
    pub paused: AtomicBool,
    pub shutdown: CancellationToken,
    pub started_at: std::time::Instant,
    /// Когда Telegram отверг кастомные эмодзи (у владельца нет Premium). Через
    /// [`CUSTOM_EMOJI_RETRY`] меню снова пробует их — продлённый Premium подхватится сам.
    custom_emoji_failed_at: Mutex<Option<std::time::Instant>>,
    pub menu: crate::menu::MenuState,
    chat_queues: Mutex<HashMap<i64, tokio::sync::mpsc::UnboundedSender<UpdateKind>>>,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("bot", &self.identity.username)
            .finish_non_exhaustive()
    }
}

impl Runtime {
    /// Читает настройки и базу, проверяет токен (`getMe`), поднимает модели.
    pub async fn start(dir: DataDir) -> anyhow::Result<Arc<Self>> {
        Self::start_with(dir, None).await
    }

    /// То же, но с другим адресом Bot API (локальный Bot API server или тесты).
    pub async fn start_with(dir: DataDir, api_url: Option<&str>) -> anyhow::Result<Arc<Self>> {
        let store = SettingsStore::open(dir.clone())?;
        let (settings, report) = store.load()?;
        if !report.rejected_fields.is_empty() {
            tracing::warn!(fields = ?report.rejected_fields, "часть настроек сброшена к умолчанию");
        }
        let token = settings.telegram_token.clone();
        anyhow::ensure!(!token.is_empty(), "не указан токен Telegram-бота");
        let (conn, migration) =
            snapmatch_core::db::open(&dir.resolve_relative(&settings.database_path))?;
        if migration.from_version != migration.to_version {
            tracing::info!(
                from = migration.from_version,
                to = migration.to_version,
                "схема базы обновлена"
            );
        }
        let db = Db::new(conn);
        let http = snapmatch_llm::client::http_client()?;
        let bot = match api_url {
            Some(url) => Bot::with_api_url(http.clone(), token, url),
            None => Bot::new(http.clone(), token),
        };
        tracing::info!("проверяем подключение к Telegram");
        let me = bot.get_me().await?;
        let identity = BotIdentity {
            id: me.id,
            username: me.username.clone().unwrap_or_default().to_lowercase(),
            full_name: me.full_name(),
        };
        tracing::info!(id = me.id, username = %identity.username, "бот авторизован");

        let (pool, errors) = ModelPool::from_settings(&settings, &http);
        for (id, e) in errors {
            tracing::error!(model = %id, error = %e, "модель не подключена");
        }
        tracing::info!(models = ?pool.model_ids(), strategy = %settings.load_balancing_strategy, "модели готовы");
        let stats = Arc::new(Stats::default());
        let r = &settings.audit_retention;
        let mcp = Arc::new(McpHost::new(
            &settings,
            http.clone(),
            Arc::new(McpAudit {
                db: db.clone(),
                calls: mcp_store::Retention {
                    days: r.mcp_tool_calls_days,
                    max_rows: r.mcp_tool_calls_max,
                },
                denials: mcp_store::Retention {
                    days: r.mcp_access_audit_days,
                    max_rows: r.mcp_access_audit_max,
                },
            }),
            dir.root().to_path_buf(),
        ));
        let engine = Arc::new(Engine::new(
            Arc::clone(&mcp) as Arc<dyn ToolHost>,
            Arc::new(UsageRecorder {
                db: db.clone(),
                stats: Arc::clone(&stats),
            }),
            Arc::new(Heuristic),
        ));
        let voice = Transcriber::new(http.clone());
        let rt = Arc::new(Self {
            bot,
            identity,
            db,
            data_dir: dir,
            settings: RwLock::new(Arc::new(settings)),
            pool: RwLock::new(pool),
            http,
            engine,
            mcp,
            voice,
            secretary: crate::secretary::State::default(),
            settings_write: Mutex::new(()),
            scheduler: Scheduler::new(),
            stops: StopButtons::default(),
            stats,
            paused: AtomicBool::new(false),
            shutdown: CancellationToken::new(),
            started_at: std::time::Instant::now(),
            custom_emoji_failed_at: Mutex::new(None),
            menu: crate::menu::MenuState::default(),
            chat_queues: Mutex::new(HashMap::new()),
        });
        rt.mcp.auto_start();
        Ok(rt)
    }

    pub fn settings(&self) -> Arc<Settings> {
        Arc::clone(
            &self
                .settings
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    pub fn pool(&self) -> ModelPool {
        self.pool
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Перечитать настройки и пересоздать клиентов моделей.
    pub fn reload(&self) -> anyhow::Result<Vec<String>> {
        let (settings, _) = SettingsStore::open(self.data_dir.clone())?.load()?;
        let (pool, errors) = ModelPool::from_settings(&settings, &self.http);
        for (id, e) in errors {
            tracing::error!(model = %id, error = %e, "модель не подключена");
        }
        let ids = pool.model_ids();
        *self
            .pool
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = pool;
        *self
            .settings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(settings);
        self.mcp.reload(&self.settings());
        self.engine.reset();
        self.scheduler.kick();
        Ok(ids)
    }

    /// Можно ли сейчас показывать кастомные эмодзи.
    pub fn custom_emoji_allowed(&self) -> bool {
        let failed = *self
            .custom_emoji_failed_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        failed.is_none_or(|t| t.elapsed() >= CUSTOM_EMOJI_RETRY)
    }

    /// Telegram отверг кастомные эмодзи (`None` — снова пробовать сразу).
    pub fn set_custom_emoji_failed(&self, failed: bool) {
        *self
            .custom_emoji_failed_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            failed.then(std::time::Instant::now);
    }

    /// Перечитать настройки с диска (их сохранил кто-то другой, например шаблоны промпта).
    pub fn refresh_settings(&self) -> anyhow::Result<()> {
        let (settings, _) = SettingsStore::open(self.data_dir.clone())?.load()?;
        self.mcp.reload(&settings);
        *self
            .settings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(settings);
        Ok(())
    }

    /// Изменить и сохранить настройки (из меню). Модели не пересоздаются — для этого [`Self::reload`].
    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) -> anyhow::Result<Arc<Settings>> {
        // Прочитать → изменить → записать под замком, иначе параллельные правки теряются.
        let _write = self
            .settings_write
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let store = SettingsStore::open(self.data_dir.clone())?;
        let (mut settings, _) = store.load()?;
        f(&mut settings);
        store.save(&settings)?;
        self.mcp.reload(&settings);
        let settings = Arc::new(settings);
        *self
            .settings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::clone(&settings);
        Ok(settings)
    }

    /// Итог сеанса — в `session_stats.txt` (формат 1.0.x).
    fn save_session(&self) {
        let elapsed = self.started_at.elapsed();
        let end = chrono::Local::now();
        let start = end - chrono::Duration::from_std(elapsed).unwrap_or_default();
        let s = &self.stats;
        let record = crate::sessions::Session {
            started: start.format("%Y-%m-%d %H:%M:%S").to_string(),
            ended: end.format("%Y-%m-%d %H:%M:%S").to_string(),
            duration_secs: elapsed.as_secs(),
            requests: s.requests.load(Ordering::Relaxed),
            avg_wait_secs: s.avg_wait_secs(),
            avg_response_secs: s.avg_response_secs(),
            input_tokens: s.input_tokens.load(Ordering::Relaxed),
            output_tokens: s.output_tokens.load(Ordering::Relaxed),
        };
        if let Err(e) = crate::sessions::append(self.data_dir.root(), &record) {
            tracing::warn!(error = %e, "итог сеанса не записан");
        }
    }

    /// Очистка истории: в группе — разговор с ботом, в личке — переписка пользователя.
    pub async fn clear_history(
        &self,
        chat: i64,
        group: bool,
        user_id: i64,
    ) -> anyhow::Result<usize> {
        let (deleted, images) = if group {
            self.db
                .run(move |c| msgs::delete_group_conversation(c, chat))
                .await?
        } else {
            self.db
                .run(move |c| msgs::delete_chat_user(c, chat, user_id))
                .await?
        };
        self.remove_images(images).await;
        Ok(deleted)
    }

    /// Забыть всю историю чата (вместе с картинками).
    pub async fn wipe_chat(&self, chat: i64) -> anyhow::Result<usize> {
        let (deleted, images) = self.db.run(move |c| msgs::delete_chat(c, chat)).await?;
        self.remove_images(images).await;
        Ok(deleted)
    }

    /// Главный цикл: long polling до `shutdown`.
    pub async fn run(self: Arc<Self>) -> anyhow::Result<()> {
        tokio::select! {
            biased;
            () = self.shutdown.cancelled() => (),
            result = self.bot.delete_webhook() => {
                if let Err(e) = result {
                    tracing::warn!(error = %e, "не удалось снять webhook перед polling");
                }
            }
        }
        let handler: Arc<dyn queue::Handler<Request>> = Arc::new(QueueHandler(Arc::clone(&self)));
        let scheduler = tokio::spawn(Arc::clone(&self.scheduler).run(handler));
        let mut offset = 0;
        let mut backoff = Duration::from_secs(1);
        tracing::info!("бот слушает Telegram");
        let result = loop {
            let updates = tokio::select! {
                biased;
                () = self.shutdown.cancelled() => break Ok(()),
                r = self.bot.get_updates(offset, 30) => r,
            };
            let retry = match updates {
                Ok(list) => {
                    backoff = Duration::from_secs(1);
                    for u in list {
                        offset = offset.max(u.update_id + 1);
                        self.dispatch(u.kind);
                    }
                    continue;
                }
                Err(TgError::Api { code: 409, .. }) => {
                    tracing::error!(
                        "этот токен уже опрашивает другой экземпляр бота (409 Conflict)"
                    );
                    Duration::from_secs(10)
                }
                Err(TgError::Api {
                    code: 401 | 404,
                    description,
                    ..
                }) => {
                    break Err(anyhow::anyhow!("Telegram отверг токен: {description}"));
                }
                Err(e) => {
                    tracing::warn!(error = %e, wait = backoff.as_secs(), "ошибка getUpdates, повтор");
                    let retry = backoff;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                    retry
                }
            };
            tokio::select! {
                () = self.shutdown.cancelled() => break Ok(()),
                () = tokio::time::sleep(retry) => (),
            }
        };
        scheduler.abort();
        self.mcp.stop_all().await;
        self.save_session();
        tracing::info!("бот остановлен");
        result
    }

    /// Сообщения одного чата обрабатываются строго по порядку (иначе обращение к боту
    /// могло обогнать болтовню секундой раньше, и модель её не видела); разные чаты —
    /// параллельно. Остальные апдейты — сразу.
    fn dispatch(self: &Arc<Self>, update: UpdateKind) {
        let chat = match &update {
            UpdateKind::Message(m)
            | UpdateKind::EditedMessage(m)
            | UpdateKind::BusinessMessage(m) => Some(m.chat.id),
            // Кнопки меню — в той же очереди: два быстрых нажатия выполняются по порядку.
            UpdateKind::CallbackQuery(q) => q.origin().map(|(chat, _)| chat),
            _ => None,
        };
        let Some(chat) = chat else {
            let rt = Arc::clone(self);
            tokio::spawn(async move { rt.handle(update).await });
            return;
        };
        let mut queues = self
            .chat_queues
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Очередь чата есть — кладём туда; если её задача уже завершилась, создаём новую.
        let update = match queues.get(&chat) {
            Some(tx) => match tx.send(update) {
                Ok(()) => return,
                Err(tokio::sync::mpsc::error::SendError(u)) => u,
            },
            None => update,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = tx.send(update);
        queues.insert(chat, tx);
        drop(queues);
        let rt = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match tokio::time::timeout(Duration::from_secs(600), rx.recv()).await {
                    Ok(Some(u)) => Arc::clone(&rt).handle(u).await,
                    Ok(None) => break,
                    Err(_) => {
                        let mut q = rt
                            .chat_queues
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if rx.is_empty() {
                            q.remove(&chat);
                            break;
                        }
                    }
                }
            }
        });
    }

    async fn handle(self: Arc<Self>, update: UpdateKind) {
        let result = match update {
            UpdateKind::Message(m) => self.on_message(m).await,
            UpdateKind::EditedMessage(m) => self.on_edited(m).await,
            UpdateKind::MyChatMember(e) => self.on_membership(e).await,
            UpdateKind::StoppedMessageGeneration(s) => {
                if !self.stops.stop(s.chat.id, s.draft_id) {
                    tracing::debug!(
                        chat = s.chat.id,
                        draft = s.draft_id,
                        "«Стоп» для уже завершённого ответа"
                    );
                }
                Ok(())
            }
            UpdateKind::CallbackQuery(q)
                if q.data
                    .as_deref()
                    .is_some_and(|d| d.starts_with("secretary:")) =>
            {
                crate::secretary::on_callback(&self, &q).await
            }
            UpdateKind::CallbackQuery(q) => crate::menu::on_callback(&self, q).await,
            UpdateKind::BusinessConnection(e) => crate::secretary::on_connection(&self, e).await,
            UpdateKind::BusinessMessage(m) => crate::secretary::on_message(&self, m).await,
            UpdateKind::DeletedBusinessMessages(d) => crate::secretary::on_deleted(&self, d).await,
            // Правки в Business-чатах 1.0.x тоже не обрабатывал.
            UpdateKind::EditedBusinessMessage(_) => Ok(()),
            UpdateKind::Other(_) => Ok(()),
        };
        if let Err(e) = result {
            tracing::error!(error = %e, "ошибка обработки апдейта");
        }
    }

    fn target(m: &Message) -> Target {
        Target {
            chat_id: m.chat.id,
            reply_to: Some(m.message_id),
            thread_id: m.message_thread_id,
            business_connection_id: m.business_connection_id.clone(),
            private: m.chat.kind == ChatType::Private,
        }
    }

    async fn ephemeral(&self, m: &Message, text: &str) {
        reply::send_ephemeral(&self.bot, &Self::target(m), text, EPHEMERAL_TTL).await;
    }

    // ── входящие ────────────────────────────────────────────────────────

    async fn on_edited(&self, m: Message) -> anyhow::Result<()> {
        let Some(text) = m.text.clone().or_else(|| m.caption.clone()) else {
            return Ok(());
        };
        let (chat, id) = (m.chat.id, m.message_id);
        let updated = self
            .db
            .run(move |c| msgs::update_content(c, id, chat, &text))
            .await?;
        if updated {
            tracing::info!(
                chat,
                message = id,
                "сообщение отредактировано, история обновлена"
            );
        }
        Ok(())
    }

    async fn on_membership(&self, e: ChatMemberUpdated) -> anyhow::Result<()> {
        if e.new_chat_member.user.id != self.identity.id || !e.chat.kind.is_group() {
            return Ok(());
        }
        let member = matches!(
            e.new_chat_member.status.as_str(),
            "member" | "administrator" | "creator"
        );
        if member {
            let title = e
                .chat
                .title
                .clone()
                .unwrap_or_else(|| format!("Chat {}", e.chat.id));
            let (id, kind) = (e.chat.id, e.chat.kind.as_str().to_owned());
            self.db
                .run(move |c| msgs::upsert_group(c, id, &kind, Some(&title)))
                .await?;
            tracing::info!(chat = id, "бота добавили в группу");
        } else {
            tracing::info!(chat = e.chat.id, status = %e.new_chat_member.status, "бота убрали из группы");
        }
        Ok(())
    }

    async fn on_message(self: Arc<Self>, m: Message) -> anyhow::Result<()> {
        if self.handle_migration(&m).await? {
            return Ok(());
        }
        if let Some(cmd) = self.command_of(&m) {
            return self.on_command(&cmd, m).await;
        }
        if m.chat.kind == ChatType::Private
            && m.text.is_some()
            && crate::menu::consume_input(&self, &m).await?
        {
            return Ok(());
        }
        if self.paused.load(Ordering::Relaxed) {
            return Ok(());
        }
        let kind = m.content_kind();
        if kind == ContentKind::Other {
            return Ok(());
        }
        let Some(from) = m.from.clone() else {
            return Ok(());
        };
        let settings = self.settings();
        let is_group = m.chat.kind.is_group();

        if from.is_bot {
            let source = if is_group {
                Source::Group
            } else {
                Source::Private
            };
            let (allowed, reason) = access::bot_message_allowed(&settings, from.id, source);
            if !allowed {
                tracing::debug!(bot = from.id, reason, "сообщение бота отклонено политикой");
                return Ok(());
            }
        }

        let age = chrono::Utc::now().timestamp() - m.date;
        let is_old = age > BACKLOG_AGE_SECS;
        let addressing = addressing::evaluate(&m, &self.identity, settings.respond_only_on_mention);

        let (tg_id, username, first, last) = (
            from.id,
            from.username.clone(),
            from.first_name.clone(),
            from.last_name.clone(),
        );
        let user = self
            .db
            .run(move |c| {
                let u =
                    users::ensure(c, tg_id, username.as_deref(), Some(&first), last.as_deref())?;
                if !is_old {
                    users::touch_activity(c, tg_id, 60)?;
                }
                Ok(u)
            })
            .await?;
        if user.is_banned {
            return Ok(());
        }
        if is_group {
            let (id, kind, title) = (
                m.chat.id,
                m.chat.kind.as_str().to_owned(),
                m.chat.title.clone(),
            );
            let banned = self
                .db
                .run(move |c| {
                    msgs::upsert_group(c, id, &kind, title.as_deref())?;
                    msgs::is_group_banned(c, id)
                })
                .await?;
            if banned {
                return Ok(());
            }
        }

        let should = addressing.should_process && !is_old;
        let mut reply_note = self.reply_annotation(&m).await;
        let mut attachments = Vec::new();
        let mut transcript = None;
        // Текст прикреплённого файла (уже в обёртке «[Файл …]»).
        let mut file_text: Option<String> = None;
        match kind {
            ContentKind::Voice | ContentKind::VideoNote => {
                if !settings.stt_enabled {
                    if should {
                        self.ephemeral(
                            &m,
                            "Поддержка голосовых сообщений и кружочков отключена в настройках.",
                        )
                        .await;
                    }
                    return Ok(());
                }
                match self.transcribe_media(&m, kind, &settings).await {
                    Ok(Some(text)) => {
                        if settings.stt_annotate {
                            let prefix = if kind == ContentKind::VideoNote {
                                "[Кружочек]"
                            } else {
                                "[Голосовое]"
                            };
                            reply_note = Some(match reply_note {
                                Some(note) => format!("{prefix}: {note}"),
                                None => prefix.to_owned(),
                            });
                        }
                        transcript = Some(text);
                    }
                    Ok(None) => {
                        if should {
                            self.ephemeral(
                                &m,
                                "Не удалось распознать речь в голосовом сообщении или кружочке.",
                            )
                            .await;
                        }
                        return Ok(());
                    }
                    Err(text) => {
                        if should {
                            self.ephemeral(&m, text).await;
                        }
                        return Ok(());
                    }
                }
            }
            ContentKind::Photo => {
                if let Some(p) = m.photo.iter().max_by_key(|p| p.width * p.height) {
                    attachments.extend(self.save_image(&p.file_id, "image/jpeg").await);
                }
            }
            ContentKind::Document => {
                let doc = m.document.clone();
                match doc.and_then(|d| {
                    d.mime_type
                        .clone()
                        .filter(|t| t.starts_with("image/"))
                        .map(|t| (d.file_id, t))
                }) {
                    Some((id, mime)) => attachments.extend(self.save_image(&id, &mime).await),
                    None => match self.read_document(&m, &settings, should).await {
                        Ok(text) => file_text = Some(text),
                        Err(text) => {
                            if should {
                                self.ephemeral(&m, &text).await;
                            }
                            return Ok(());
                        }
                    },
                }
            }
            ContentKind::Text => attachments.extend(self.reply_image(&m).await),
            _ => {}
        }

        let raw = transcript
            .clone()
            .or_else(|| m.text.clone())
            .or_else(|| m.caption.clone())
            .unwrap_or_default();
        let clean = snapmatch_llm::text::clean_hidden_characters(&raw);
        // У голосового нет упоминаний в тексте: для модели — вся расшифровка.
        let mentionless = snapmatch_llm::text::clean_hidden_characters(
            transcript
                .as_deref()
                .unwrap_or(&addressing.text_without_mentions),
        );
        let join = |base: &str| {
            let base = match (&reply_note, base.trim().is_empty()) {
                (Some(note), false) => format!("{note}\n{base}").trim().to_owned(),
                (Some(note), true) => note.clone(),
                (None, _) => base.trim().to_owned(),
            };
            match &file_text {
                Some(f) if base.is_empty() => f.clone(),
                Some(f) => format!("{base}\n\n{f}"),
                None => base,
            }
        };
        let stored = join(&clean);
        let payload_text = join(&mentionless);

        let mut should = should;
        if should
            && settings.respond_only_on_mention
            && settings.reject_empty_mentions
            && payload_text.trim().is_empty()
            && attachments.is_empty()
        {
            self.ephemeral(
                &m,
                "Добавьте текст или вложение к обращению, чтобы я мог ответить.",
            )
            .await;
            should = false;
        }
        if stored.is_empty() && attachments.is_empty() {
            if should {
                self.ephemeral(&m, "Пожалуйста, отправьте текстовое сообщение.")
                    .await;
            }
            return Ok(());
        }

        let content_type = match (kind, attachments.is_empty()) {
            (ContentKind::Document, true) if file_text.is_some() => "document",
            (ContentKind::Photo | ContentKind::Document, false) => "image",
            (_, false) => "image_ref",
            (ContentKind::Voice, true) => "voice",
            (ContentKind::VideoNote, true) => "video_note",
            _ => "text",
        };
        let chat_title = if is_group {
            m.chat.title.clone()
        } else {
            m.chat.title.clone().or_else(|| Some(from.full_name()))
        };
        let record = NewMessage {
            content_type: content_type.into(),
            chat_id: Some(m.chat.id),
            chat_type: Some(m.chat.kind.as_str().into()),
            chat_title,
            image_path: attachments.first().map(|a| a.path.clone()),
            image_mime: attachments.first().map(|a| a.mime.clone()),
            telegram_file_id: m
                .photo
                .last()
                .map(|p| p.file_id.clone())
                .or_else(|| m.document.as_ref().map(|d| d.file_id.clone())),
            author_telegram_id: Some(from.id),
            author_username: from.username.clone(),
            author_full_name: Some(from.full_name())
                .filter(|n| !n.is_empty())
                .or_else(|| from.username.clone()),
            telegram_message_id: Some(m.message_id),
            reply_to_message_id: m.reply_to_message.as_ref().map(|r| r.message_id),
            is_addressed: should,
            author_is_bot: from.is_bot,
            source_mode: if from.is_bot {
                "bot_to_bot".into()
            } else {
                "normal".into()
            },
            ..NewMessage::new(user.id, "user", stored)
        };
        self.db.run(move |c| msgs::add(c, &record)).await?;
        if !should {
            return Ok(());
        }

        let has_vision = self.pool().has_vision_model();
        if !attachments.is_empty() && !has_vision && payload_text.trim().is_empty() {
            self.ephemeral(
                &m,
                "Добавьте текст-задание к изображению, чтобы я мог помочь.",
            )
            .await;
            return Ok(());
        }
        let requires_vision = !attachments.is_empty() && has_vision;
        let sequential = is_group && !settings.group_parallel_mode;
        let (prio, uid, chat) = (user.priority, user.id, m.chat.id);
        self.scheduler.submit(
            prio,
            uid,
            chat,
            sequential,
            requires_vision,
            Request {
                message: m,
                user,
                text: payload_text,
                attachments,
                secretary: None,
            },
        );
        Ok(())
    }

    /// Группа стала супергруппой: переносим историю на новый id.
    async fn handle_migration(&self, m: &Message) -> anyhow::Result<bool> {
        let (old, new) = match (m.migrate_to_chat_id, m.migrate_from_chat_id) {
            (Some(to), _) => (m.chat.id, to),
            (None, Some(from)) => (from, m.chat.id),
            (None, None) => return Ok(false),
        };
        let title = m.chat.title.clone();
        let moved = self
            .db
            .run(move |c| msgs::migrate_group(c, old, new, title.as_deref()))
            .await?;
        tracing::info!(old, new, moved, "группа стала супергруппой");
        Ok(true)
    }

    /// «Ответ на Аня: "…"» или «Цитата на …» — что видит модель про сообщение, на которое ответили.
    async fn reply_annotation(&self, m: &Message) -> Option<String> {
        let quote = m
            .extra
            .get("quote")
            .and_then(|q| q.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let reply = m.reply_to_message.as_deref();
        if reply.is_none() && quote.is_none() {
            return None;
        }
        let author = reply
            .and_then(|r| {
                r.from
                    .as_ref()
                    .map(|u| {
                        let n = u.full_name();
                        if n.trim().is_empty() {
                            u.username.clone().unwrap_or_else(|| "User".into())
                        } else {
                            n
                        }
                    })
                    .or_else(|| r.sender_chat.as_ref().and_then(|c| c.title.clone()))
            })
            .unwrap_or_else(|| "Сообщение".into());
        let mut preview = quote.clone();
        if preview.is_none()
            && let Some(r) = reply
        {
            preview = r
                .text
                .clone()
                .or_else(|| r.caption.clone())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            if preview.is_none() {
                let (id, chat) = (r.message_id, m.chat.id);
                preview = self
                    .db
                    .run(move |c| msgs::by_telegram_id(c, id, chat))
                    .await
                    .ok()
                    .flatten()
                    .map(|x| x.content.trim().to_owned())
                    .filter(|s| !s.is_empty());
            }
            if preview.is_none() {
                preview = Some(
                    match r.content_kind() {
                        ContentKind::Photo => "[Фото]",
                        ContentKind::VideoNote => "[Кружочек]",
                        ContentKind::Voice => "[Голосовое]",
                        ContentKind::Document => "[Документ]",
                        _ if r.extra.contains_key("video") => "[Видео]",
                        _ if r.extra.contains_key("sticker") => "[Стикер]",
                        _ => return None,
                    }
                    .to_owned(),
                );
            }
        }
        let preview = preview?.replace('\n', " ");
        let preview = preview.trim();
        let preview = if preview.chars().count() > 160 {
            format!("{}...", preview.chars().take(157).collect::<String>())
        } else {
            preview.to_owned()
        };
        Some(format!(
            "{} на {author}: \"{preview}\"",
            if quote.is_some() {
                "Цитата"
            } else {
                "Ответ"
            }
        ))
    }

    /// Распознать голосовое или кружочек и записать в историю расшифровок.
    /// `Ok(None)` — речи не нашлось; `Err` — что сказать пользователю.
    pub(crate) async fn transcribe_media(
        &self,
        m: &Message,
        kind: ContentKind,
        settings: &Settings,
    ) -> Result<Option<String>, &'static str> {
        let (media, media_kind) = match kind {
            ContentKind::Voice => (m.voice.as_ref(), MediaKind::Voice),
            _ => (m.video_note.as_ref(), MediaKind::VideoNote),
        };
        let Some(media) = media else {
            return Ok(None);
        };
        let limit_mb = settings.stt_max_upload_mb.max(1);
        let limit = u64::from(limit_mb) * 1024 * 1024;
        let result = async {
            if media.file_size.is_some_and(|size| size > limit) {
                return Err(SttError::TooLarge(limit_mb));
            }
            let file = self
                .bot
                .get_file(&media.file_id)
                .await
                .map_err(|e| SttError::Download(e.to_string()))?;
            let path = file
                .file_path
                .ok_or_else(|| SttError::Download("у файла нет пути".into()))?;
            let bytes = self
                .bot
                .download(&path, limit)
                .await
                .map_err(|e| SttError::Download(e.to_string()))?;
            self.voice.transcribe(settings, bytes, media_kind).await
        }
        .await;
        let from = m.from.as_ref();
        let mut log = voice_store::Transcription {
            chat_id: Some(m.chat.id),
            chat_type: Some(m.chat.kind.as_str().into()),
            telegram_message_id: Some(m.message_id),
            author_telegram_id: from.map(|u| u.id),
            author_username: from.and_then(|u| u.username.clone()),
            media_type: media_kind.as_str().into(),
            engine: Some(settings.stt_engine.clone()),
            duration_sec: Some(f64::from(media.duration)),
            ..Default::default()
        };
        let answer = match result {
            Ok(t) => {
                log.status = if t.text.is_empty() { "empty" } else { "ok" }.into();
                log.text = t.text.clone();
                tracing::info!(
                    kind = media_kind.as_str(),
                    engine = t.engine.key(),
                    chars = t.text.chars().count(),
                    "речь распознана"
                );
                Ok(Some(t.text).filter(|t| !t.is_empty()))
            }
            Err(e) => {
                tracing::warn!(kind = media_kind.as_str(), error = %e, "распознавание речи не удалось");
                log.status = "error".into();
                log.error = e.to_string();
                Err(e.user_message())
            }
        };
        if let Err(e) = self.db.run(move |c| voice_store::add(c, &log)).await {
            tracing::warn!(error = %e, "расшифровка не записана в историю");
        }
        answer
    }

    /// Скачивает картинку в `assets/uploads/` каталога данных.
    /// Текст прикреплённого файла для модели. Ошибка — готовый ответ пользователю.
    /// Если бот не отвечает на это сообщение, файл не скачивается: в историю идёт только имя.
    async fn read_document(
        &self,
        m: &Message,
        settings: &Settings,
        should: bool,
    ) -> Result<String, String> {
        use crate::documents;
        let Some(d) = m.document.as_ref() else {
            return Err("Файл не пришёл.".into());
        };
        let name = d.file_name.clone().unwrap_or_else(|| "без имени".into());
        let cfg = &settings.documents;
        if !cfg.enabled {
            return Err("Чтение файлов выключено в настройках бота.".into());
        }
        let Some(kind) = documents::kind(d.file_name.as_deref(), d.mime_type.as_deref()) else {
            return Err(format!(
                "Не умею читать «{name}». Подходят текст и код (txt, md, csv, json…), docx, odt, pdf и картинки."
            ));
        };
        if !should {
            return Ok(format!("[Файл {name}]"));
        }
        let max_bytes = u64::from(cfg.max_file_kb) * 1024;
        if d.file_size.is_some_and(|s| s > max_bytes) {
            return Err(format!(
                "Файл «{name}» больше {} КБ: такие бот не читает.",
                cfg.max_file_kb
            ));
        }
        let file = self.bot.get_file(&d.file_id).await.map_err(|e| {
            tracing::warn!(error = %e, "файл не получен");
            format!("Не удалось получить «{name}» от Telegram.")
        })?;
        let path = file
            .file_path
            .ok_or_else(|| format!("Telegram не отдал «{name}»."))?;
        let bytes = self.bot.download(&path, max_bytes).await.map_err(|e| {
            tracing::warn!(error = %e, "файл не скачан");
            format!("Не удалось скачать «{name}».")
        })?;
        let max_chars = usize::try_from(cfg.max_chars).unwrap_or(usize::MAX);
        let (text, truncated) =
            tokio::task::spawn_blocking(move || documents::extract(kind, &bytes, max_chars))
                .await
                .map_err(|_| format!("Не удалось прочитать «{name}»."))?
                .map_err(|e| format!("«{name}»: {e}."))?;
        tracing::info!(file = %name, chars = text.chars().count(), truncated, "файл прочитан");
        Ok(documents::for_model(&name, &text, truncated))
    }

    pub(crate) async fn save_image(&self, file_id: &str, mime: &str) -> Option<Attachment> {
        let result: anyhow::Result<Attachment> = async {
            let file = self.bot.get_file(file_id).await?;
            let tg_path = file
                .file_path
                .ok_or_else(|| anyhow::anyhow!("у файла нет пути"))?;
            let bytes = self.bot.download(&tg_path, MAX_IMAGE_BYTES).await?;
            let ext = std::path::Path::new(&tg_path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("jpg");
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let rel = format!("assets/uploads/{nanos:x}.{ext}");
            let abs = self.data_dir.resolve_relative(&rel);
            if let Some(dir) = abs.parent() {
                tokio::fs::create_dir_all(dir).await?;
            }
            tokio::fs::write(&abs, bytes).await?;
            Ok(Attachment {
                path: rel,
                mime: mime.to_owned(),
            })
        }
        .await;
        result
            .map_err(|e| tracing::error!(error = %e, "не удалось сохранить изображение"))
            .ok()
    }

    /// Картинка из сообщения, на которое ответили (из базы или скачать).
    async fn reply_image(&self, m: &Message) -> Option<Attachment> {
        let r = m.reply_to_message.as_deref()?;
        let (id, chat) = (r.message_id, m.chat.id);
        let record = self
            .db
            .run(move |c| msgs::by_telegram_id(c, id, chat))
            .await
            .ok()
            .flatten();
        if let Some(rec) = &record
            && let Some(path) = rec.image_path.clone().filter(|p| !p.is_empty())
        {
            return Some(Attachment {
                path,
                mime: rec
                    .image_mime
                    .clone()
                    .unwrap_or_else(|| "image/jpeg".into()),
            });
        }
        let (file_id, mime) = if let Some(p) = r.photo.iter().max_by_key(|p| p.width * p.height) {
            (p.file_id.clone(), "image/jpeg".to_owned())
        } else {
            let d = r.document.as_ref()?;
            (
                d.file_id.clone(),
                d.mime_type.clone().filter(|t| t.starts_with("image/"))?,
            )
        };
        let att = self.save_image(&file_id, &mime).await?;
        let (path, mime2) = (att.path.clone(), att.mime.clone());
        let _ = self
            .db
            .run(move |c| msgs::update_image(c, id, chat, &path, Some(&mime2), Some(&file_id)))
            .await;
        Some(att)
    }

    // ── команды ─────────────────────────────────────────────────────────

    /// Команда этому боту в начале сообщения (`/cmd` или `/cmd@наш_бот`).
    fn command_of(&self, m: &Message) -> Option<String> {
        let text = m.text.as_deref()?;
        let e = m
            .entities
            .iter()
            .find(|e| e.kind == "bot_command" && e.offset == 0)?;
        let cmd = snapmatch_telegram::utf16::slice(text, e.offset, e.length).to_lowercase();
        addressing::command_targets_bot(&cmd, &self.identity.username)
            .then(|| cmd.split('@').next().unwrap_or("").to_owned())
    }

    async fn on_command(self: &Arc<Self>, cmd: &str, m: Message) -> anyhow::Result<()> {
        let Some(from) = m.from.clone() else {
            return Ok(());
        };
        let settings = self.settings();
        let (tg_id, username, first, last) = (
            from.id,
            from.username.clone(),
            from.first_name.clone(),
            from.last_name.clone(),
        );
        let user = self
            .db
            .run(move |c| {
                users::ensure(c, tg_id, username.as_deref(), Some(&first), last.as_deref())
            })
            .await?;
        let admin = access::is_admin(&settings, Some(&user), from.id);
        match cmd {
            "/start" => {
                self.bot
                    .send_message(
                        &snapmatch_telegram::SendMessage::new(
                            m.chat.id,
                            "Привет! Я ваш AI-ассистент.",
                        )
                        .reply_to(m.message_id),
                    )
                    .await?;
            }
            "/clear_history" => {
                let group = m.chat.kind.is_group();
                if !self
                    .can_clear_history(m.chat.id, group, from.id, admin)
                    .await
                {
                    self.ephemeral(
                        &m,
                        "⛔ Очищать общую историю могут только администраторы группы.",
                    )
                    .await;
                    return Ok(());
                }
                let deleted = self.clear_history(m.chat.id, group, user.id).await?;
                let text = if m.chat.kind.is_group() {
                    format!(
                        "✅ Очищены обращения к боту и ответы в этой группе.\nУдалено сообщений: {deleted}."
                    )
                } else {
                    format!("✅ Ваша история сообщений очищена.\nУдалено сообщений: {deleted}.")
                };
                self.ephemeral(&m, &text).await;
            }
            "/reset_context" => {
                if !m.chat.kind.is_group() {
                    self.ephemeral(&m, "ℹ️ Команда /reset_context доступна только в групповых чатах. Пожалуйста, используйте /clear_history в личном диалоге.").await;
                } else if !admin {
                    self.ephemeral(&m, "⛔ У вас нет прав для выполнения этой команды.")
                        .await;
                } else {
                    let chat = m.chat.id;
                    let (_, images) = self.db.run(move |c| msgs::delete_chat(c, chat)).await?;
                    self.remove_images(images).await;
                    self.ephemeral(&m, "✅ Контекст бота полностью сброшен.\nСледующее сообщение начнёт новый диалог.").await;
                }
            }
            "/reload_models" => {
                if !admin {
                    self.ephemeral(&m, "⛔ У вас нет прав для выполнения этой команды.")
                        .await;
                } else {
                    match self.reload() {
                        Ok(ids) => {
                            let text = format!(
                                "✅ Модели успешно перезагружены.\nАктивных моделей: {}\nСписок: {}",
                                ids.len(),
                                ids.join(", ")
                            );
                            self.ephemeral(&m, &text).await;
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "перезагрузка моделей");
                            self.ephemeral(&m, "❌ Ошибка при перезагрузке моделей.")
                                .await;
                        }
                    }
                }
            }
            "/menu" => return crate::menu::open(self, &m).await,
            _ => {}
        }
        Ok(())
    }

    pub(crate) async fn can_clear_history(
        &self,
        chat_id: i64,
        group: bool,
        user_id: i64,
        bot_admin: bool,
    ) -> bool {
        if !group || bot_admin {
            return true;
        }
        self.bot
            .get_chat_member(chat_id, user_id)
            .await
            .is_ok_and(|m| matches!(m.status.as_str(), "administrator" | "creator" | "owner"))
    }

    async fn remove_images(&self, images: Vec<String>) {
        for rel in images {
            let path = self.data_dir.resolve_relative(&rel);
            if let Err(e) = tokio::fs::remove_file(&path).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(path = %path.display(), error = %e, "не удалось удалить картинку");
            }
        }
    }

    // ── обработка запроса ───────────────────────────────────────────────

    fn load_image(&self, path: &str, mime: Option<&str>) -> Option<String> {
        let abs = self.data_dir.resolve_relative(path);
        let bytes = std::fs::read(&abs)
            .map_err(|e| tracing::warn!(path = %abs.display(), error = %e, "картинка не найдена"))
            .ok()?;
        let mime = mime.map(str::to_owned).unwrap_or_else(|| {
            match abs
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase)
                .as_deref()
            {
                Some("png") => "image/png",
                Some("webp") => "image/webp",
                Some("gif") => "image/gif",
                _ => "image/jpeg",
            }
            .to_owned()
        });
        Some(format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }

    async fn process(self: Arc<Self>, job: Job<Request>, lease: Lease, ticket: Ticket) {
        let _ticket = ticket;
        let waited = job.waited();
        self.stats.wait_ms.fetch_add(
            u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        let req = job.payload;
        let m = &req.message;
        let target = Self::target(m);
        let typing = CancellationToken::new();
        let secretary = req.secretary.clone();
        // Собеседник секретаря видит «печатает» только при автоответе.
        if secretary
            .as_ref()
            .is_none_or(|j| j.mode == snapmatch_core::store::secretary::Mode::Auto)
        {
            let (bot, chat, stop) = (self.bot.clone(), m.chat.id, typing.clone());
            let business = m.business_connection_id.clone();
            tokio::spawn(async move {
                loop {
                    if bot
                        .send_chat_action(chat, "typing", business.as_deref())
                        .await
                        .is_err()
                    {
                        break;
                    }
                    tokio::select! {
                        () = stop.cancelled() => break,
                        () = tokio::time::sleep(Duration::from_secs(4)) => {}
                    }
                }
            });
        }
        // Собеседнику секретаря служебные сообщения бота не показываются.
        // «Модель всё ещё формирует ответ» — служебное уведомление (настройка chat_system_notifications).
        let notify = self.settings().chat_system_notifications;
        let watchdog = (secretary.is_none() && notify).then(|| {
            let rt = Arc::clone(&self);
            let msg = m.clone();
            tokio::spawn(async move {
                tokio::time::sleep(WATCHDOG_AFTER).await;
                rt.ephemeral(&msg, "⏳ Модель всё ещё формирует ответ. Пожалуйста, подождите — запрос обрабатывается.").await;
            })
        });
        self.stats.requests.fetch_add(1, Ordering::Relaxed);
        let started = std::time::Instant::now();
        let result = Arc::clone(&self).answer(&req, lease, &target).await;
        self.stats.response_ms.fetch_add(
            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        self.stats.responses.fetch_add(1, Ordering::Relaxed);
        if let Err(e) = result {
            self.stats.errors.fetch_add(1, Ordering::Relaxed);
            tracing::error!(error = %e, "ошибка при обработке запроса");
            match &secretary {
                Some(j) => crate::secretary::event(&self, j.owner, "error", e.to_string(), Some(m.chat.id)).await,
                None => self.ephemeral(m, "Извините, произошла техническая ошибка при обработке запроса. Пожалуйста, попробуйте ещё раз через некоторое время.").await,
            }
        }
        if let Some(w) = watchdog {
            w.abort();
        }
        typing.cancel();
    }

    async fn answer(
        self: Arc<Self>,
        req: &Request,
        lease: Lease,
        target: &Target,
    ) -> anyhow::Result<()> {
        let m = &req.message;
        let mut settings = (*self.settings()).clone();
        for (key, value) in req.user.preferences_map() {
            let v = value.as_bool().unwrap_or(false);
            match key.as_str() {
                "stream_mode" => settings.stream_mode = v,
                "format_markdown" => settings.format_markdown = v,
                "format_html" => settings.format_html = v,
                _ => {}
            }
        }
        let is_group = m.chat.kind.is_group();
        let chat = m.chat.id;
        let uid = req.user.id;
        let sec = req.secretary.clone();
        let sec_owner = sec.as_ref().map(|j| j.owner);

        let (rows, recent) = self
            .db
            .run(move |c| {
                let limit = if is_group { 120 } else { 200 };
                let mut rows = msgs::active(
                    c,
                    &HistoryFilter {
                        chat_id: Some(chat),
                        source_mode: Some(
                            if sec_owner.is_some() {
                                "secretary"
                            } else {
                                "normal"
                            }
                            .into(),
                        ),
                        secretary_owner_telegram_id: sec_owner,
                        secretary_source_chat_id: sec_owner.map(|_| chat),
                        ..Default::default()
                    },
                    limit,
                )?;
                if rows.is_empty() && !is_group && sec_owner.is_none() {
                    rows = msgs::active(
                        c,
                        &HistoryFilter {
                            user_id: Some(uid),
                            chat_type: Some("private".into()),
                            chat_id: Some(chat),
                            ..Default::default()
                        },
                        limit,
                    )?;
                }
                let recent = if is_group {
                    msgs::active(
                        c,
                        &HistoryFilter {
                            chat_id: Some(chat),
                            ..Default::default()
                        },
                        120,
                    )?
                } else {
                    Vec::new()
                };
                Ok((rows, recent))
            })
            .await?;
        let rows = if is_group {
            history::select_group_history(rows)
        } else {
            rows
        };
        let snapshot = if is_group {
            history::group_snapshot(&recent, &self.identity.full_name, 40)
        } else {
            String::new()
        };

        let relevant: HashSet<i64> = std::iter::once(m.message_id)
            .chain(m.reply_to_message.as_ref().map(|r| r.message_id))
            .collect();
        let mut entries = history::entries(&rows, is_group, &relevant, &HashSet::new());
        if let (Some(att), Some(last)) = (req.attachments.first(), entries.last_mut())
            && last.get("image_path").is_none_or(Value::is_null)
        {
            last["image_path"] = json!(att.path);
            last["image_mime"] = json!(att.mime);
            if last["content_type"] == "text" {
                last["content_type"] = json!("image");
            }
        }

        // Если история не влезает в окно выбранной модели — пробуем модель с окном побольше.
        let counter = Heuristic;
        let mut lease = lease;
        let raw_tokens = count_message_tokens(&entries, None, &counter);
        let fits =
            |window: u32| raw_tokens <= context::available_context(window, settings.max_tokens);
        if !fits(lease.config.context_window_size) {
            let eligible: Vec<String> = settings
                .models
                .iter()
                .filter(|x| x.active && fits(x.context_window_size))
                .map(|x| x.id.clone())
                .collect();
            if !eligible.is_empty()
                && let Some(bigger) = self.pool().select(&Requirements {
                    vision: !req.attachments.is_empty() && lease.config.supports_vision,
                    eligible: Some(eligible),
                    min_context: None,
                })
            {
                tracing::info!(from = %lease.model_id, to = %bigger.model_id, raw_tokens, "переход на модель с большим окном");
                lease = bigger;
            }
        }
        let available =
            context::available_context(lease.config.context_window_size, settings.max_tokens);

        if is_group
            && let Some(plan) = history::plan_summary(&entries, available, &settings, &counter)
        {
            let (content, ids, chat_type) = (
                plan.content.clone(),
                plan.archive_ids.clone(),
                m.chat.kind.as_str().to_owned(),
            );
            let saved = self
                .db
                .run(move |c| {
                    let id = msgs::add(
                        c,
                        &NewMessage {
                            chat_id: Some(chat),
                            chat_type: Some(chat_type),
                            author_full_name: Some("[Сводка истории]".into()),
                            is_summary: true,
                            summary_source_ids: Some(
                                ids.iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join(","),
                            ),
                            ..NewMessage::new(uid, "assistant", content)
                        },
                    )?;
                    msgs::archive(c, &ids)?;
                    Ok(id)
                })
                .await;
            match saved {
                Ok(_) => {
                    tracing::info!(
                        chat,
                        archived = plan.archive_ids.len(),
                        "история группы сжата в сводку"
                    );
                    entries = plan.messages;
                }
                Err(e) => tracing::warn!(error = %e, "сводку сохранить не удалось"),
            }
        }

        let (summaries, entries) = history::split_summaries(entries);
        let (entries, removed) = context::trim_history(entries, available, &counter);
        if removed > 0 {
            self.stats.truncated.fetch_add(1, Ordering::Relaxed);
            tracing::info!(removed, "история обрезана под окно модели");
        }

        let mut parts = Vec::new();
        // У секретаря свой промпт (из профиля или настроек чата), иначе — общий.
        let base_prompt = sec
            .as_ref()
            .map(|j| j.system_prompt.clone())
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(|| settings.system_prompt.clone());
        if !base_prompt.trim().is_empty() {
            parts.push(base_prompt);
        }
        if !snapshot.is_empty() {
            parts.push(format!("--- Контекст чата ---\n{snapshot}"));
        }
        if !summaries.is_empty() {
            let keep = (settings.max_summaries_in_prompt as usize).clamp(1, 3);
            parts.push(format!(
                "--- Сводка истории ---\n{}",
                summaries[summaries.len().saturating_sub(keep)..].join("\n\n")
            ));
        }
        parts.push(ROLE_PLACEHOLDER_HINT.into());
        if settings.rich_messages.enabled {
            parts.push(RICH_MARKDOWN_HINT.into());
        }
        let mut vars = PromptVars::new(lease.model_id.clone());
        vars.model_name_override = Some(settings.placeholder_defaults.model_name.clone());
        vars.user = Some(PromptUser {
            first_name: req.user.first_name.clone(),
            username: req.user.username.clone(),
            telegram_id: req.user.telegram_id,
        });
        vars.chat_id = Some(chat);
        vars.chat_type = Some(m.chat.kind.as_str().into());
        vars.chat_title = m.chat.title.clone();
        vars.bot_name = Some(self.identity.full_name.clone());
        vars.pending_requests = Some(self.scheduler.counts().0 as u64);
        if let Some(j) = &sec {
            vars.extra = crate::secretary::placeholders(j, chat);
        }
        let system = prompt::render(&parts.join("\n\n"), &vars)
            .map(|p| json!({"role": "system", "content": p}));

        let merged = context::merge_roles(&entries, system.as_ref());
        let (merged, _) = context::trim_final(merged, available, &counter);
        let rt = Arc::clone(&self);
        let loader = move |p: &str, mime: Option<&str>| rt.load_image(p, mime);
        let mut prepared = context::prepare(&merged, lease.config.supports_vision, &loader);
        if prepared
            .last()
            .and_then(|x| x.get("role"))
            .and_then(Value::as_str)
            != Some("user")
        {
            let content = match (req.attachments.first(), lease.config.supports_vision) {
                (Some(a), true) => json!([
                    {"type": "text", "text": if req.text.is_empty() { context::IMAGE_PLACEHOLDER.to_owned() } else { format!("[Изображение пользователя]: {}", req.text) }},
                    {"type": "image_url", "image_url": {"url": self.load_image(&a.path, Some(&a.mime))}}
                ]),
                _ => json!(req.text),
            };
            prepared.push(json!({"role": "user", "content": content}));
        }

        let formatting = Formatting {
            enabled: settings.format_markdown || settings.format_html,
            rich: settings.rich_messages.clone(),
        };
        let tool_ctx = RequestContext {
            actor_telegram_id: Some(req.user.telegram_id),
            chat_id: Some(chat),
            chat_type: Some(if is_group { "group" } else { "private" }.to_owned()),
            source_mode: "normal".to_owned(),
            is_admin: access::is_admin(&settings, Some(&req.user), req.user.telegram_id),
            query_text: req.text.clone(),
            recent_context: recent_text(&prepared, 6),
            allowed_mcp: Vec::new(),
        };
        if let Some(j) = &sec {
            let ctx = crate::secretary::tool_context(j, m, &req.text, recent_text(&prepared, 6));
            return crate::secretary::respond(
                &self,
                j,
                &lease,
                prepared,
                &settings,
                &ctx,
                m,
                &req.user,
                &formatting,
                target,
            )
            .await;
        }
        // Стрим идёт без инструментов: если модели есть что вызвать — обычный ответ.
        let has_tools = !self.mcp.openai_tools(&tool_ctx).is_empty();
        let use_stream = settings.stream_mode
            && !has_tools
            && target.private
            && target.business_connection_id.is_none();
        let answer = if use_stream {
            let draft_id = i64::from(chrono::Utc::now().timestamp_subsec_nanos()).max(1);
            let stop = self.stops.register(chat, draft_id);
            let lease = Arc::new(lease);
            let result = match self
                .engine
                .stream(Arc::clone(&lease), prepared.clone(), &settings)
                .await
            {
                Ok(stream) => {
                    reply::stream_answer(&self.bot, target, stream, &formatting, stop, draft_id)
                        .await
                        .map(|s| s.text)
                }
                Err(e) => Err(e),
            };
            self.stops.finish(chat, draft_id);
            match result {
                Ok(text) => Some(text),
                Err(e) => {
                    tracing::warn!(error = %e, "стриминг не удался, обычный запрос");
                    self.respond_plain(&lease, prepared, &settings, target, &formatting, &tool_ctx)
                        .await?
                }
            }
        } else {
            self.respond_plain(&lease, prepared, &settings, target, &formatting, &tool_ctx)
                .await?
        };

        if let Some(text) = answer.filter(|t| !t.is_empty()) {
            let identity = self.identity.clone();
            let (chat_type, chat_title, reply_to) = (
                m.chat.kind.as_str().to_owned(),
                m.chat.title.clone(),
                m.message_id,
            );
            self.db
                .run(move |c| {
                    msgs::add(
                        c,
                        &NewMessage {
                            chat_id: Some(chat),
                            chat_type: Some(chat_type),
                            chat_title,
                            author_telegram_id: Some(identity.id),
                            author_username: Some(identity.username.clone()),
                            author_full_name: Some(if identity.full_name.is_empty() {
                                identity.username
                            } else {
                                identity.full_name
                            }),
                            reply_to_message_id: Some(reply_to),
                            is_addressed: true,
                            author_is_bot: true,
                            ..NewMessage::new(uid, "assistant", text)
                        },
                    )
                })
                .await?;
        }
        Ok(())
    }

    /// Обычный (не потоковый) ответ. `None` — модель не ответила, пользователь уже уведомлён.
    async fn respond_plain(
        &self,
        lease: &Lease,
        prepared: Vec<Value>,
        settings: &Settings,
        target: &Target,
        formatting: &Formatting,
        ctx: &RequestContext,
    ) -> anyhow::Result<Option<String>> {
        match self
            .engine
            .respond(lease, prepared, settings, Some(ctx))
            .await
        {
            Ok(text) => {
                reply::send_answer(&self.bot, target, &text, formatting).await?;
                Ok(Some(text))
            }
            Err(e) => {
                tracing::warn!(model = %lease.model_id, error = %e, "модель не дала ответа");
                reply::send_ephemeral(&self.bot, target, &e.to_string(), EPHEMERAL_TTL).await;
                Ok(None)
            }
        }
    }
}

struct QueueHandler(Arc<Runtime>);

impl queue::Handler<Request> for QueueHandler {
    fn start(&self, job: Job<Request>, lease: Lease, ticket: Ticket) {
        let rt = Arc::clone(&self.0);
        tokio::spawn(rt.process(job, lease, ticket));
    }

    fn notice(&self, job: &Job<Request>, notice: QueueNotice) {
        // Уведомления очереди — служебные: их можно выключить в настройках.
        if !self.0.settings().chat_system_notifications && job.payload.secretary.is_none() {
            tracing::debug!(
                ?notice,
                "уведомление очереди не отправлено: выключено в настройках"
            );
            return;
        }
        // Собеседнику секретаря «модели заняты» не пишем (в 1.0.x — настройка, по умолчанию так же).
        if let Some(j) = &job.payload.secretary {
            let (rt, owner, chat) = (Arc::clone(&self.0), j.owner, job.payload.message.chat.id);
            let status = if matches!(notice, QueueNotice::Dropped) {
                "error"
            } else {
                "waiting"
            };
            tokio::spawn(async move {
                crate::secretary::event(&rt, owner, status, format!("{notice:?}"), Some(chat))
                    .await;
            });
            return;
        }
        let text = match notice {
            QueueNotice::WaitingForChat => {
                "Запрос принят и ожидает своей очереди. Я вернусь с ответом чуть позже 🕐"
            }
            QueueNotice::WaitingForModel => {
                "Все модели заняты. Я сохраню ваш запрос и отвечу, как только освобожусь."
            }
            QueueNotice::Dropped => {
                "Сейчас нет доступных моделей. Попробуйте отправить запрос чуть позже."
            }
        };
        let rt = Arc::clone(&self.0);
        let m = job.payload.message.clone();
        tokio::spawn(async move { rt.ephemeral(&m, text).await });
    }

    fn has_vision(&self) -> bool {
        self.0.pool().has_vision_model()
    }

    fn pool(&self) -> ModelPool {
        self.0.pool()
    }
}

/// Последние реплики (текстом) — чтобы понять уточнения вроде «а завтра?».
fn recent_text(messages: &[Value], n: usize) -> String {
    let start = messages.len().saturating_sub(n);
    messages[start..]
        .iter()
        .filter_map(|m| match &m["content"] {
            Value::String(t) => Some(t.clone()),
            Value::Array(parts) => Some(
                parts
                    .iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}
