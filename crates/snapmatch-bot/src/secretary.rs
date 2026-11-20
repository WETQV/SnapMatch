//! Секретарь: бот отвечает в личных чатах владельца через Telegram Business.
//! Порт `secretary_handlers.py`, `secretary_debounce_manager.py` и секретарской
//! части `request_processor.py`.
//!
//! Путь сообщения: Business-апдейт → проверки профиля и чата → история и сессия →
//! накопление реплик (собеседник часто пишет несколькими сообщениями подряд) →
//! очередь моделей → ответ по режиму: черновик, на подтверждение владельцу или сразу.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use snapmatch_core::settings::Settings;
use snapmatch_core::store::messages::{self as msgs, NewMessage};
use snapmatch_core::store::secretary::{
    self as store, EventRetention, Mode, NewPending, OwnerBehavior, Profile,
};
use snapmatch_core::store::users::{self, User};
use snapmatch_llm::engine::RequestContext;
use snapmatch_llm::pool::Lease;
use snapmatch_telegram::types::{
    BusinessConnection, BusinessMessagesDeleted, CallbackQuery, ContentKind, InlineKeyboardButton,
    InlineKeyboardMarkup, Message,
};

use crate::reply::{self, Formatting, Target};
use crate::runtime::{Attachment, Request, Runtime};

/// Что нужно знать обработчику ответа (едет вместе с запросом через очередь).
#[derive(Debug, Clone)]
pub struct Job {
    pub owner: i64,
    pub owner_name: String,
    pub connection_id: String,
    pub session_id: Option<i64>,
    pub mode: Mode,
    pub system_prompt: String,
    pub save_history: bool,
    pub close_after_reply: bool,
    pub allowed_mcp: Vec<String>,
    pub counterparty_id: Option<i64>,
    pub counterparty_name: String,
    pub batch_size: usize,
}

struct Buffered {
    message: Message,
    text: String,
    attachments: Vec<Attachment>,
}

#[derive(Default)]
struct Buffer {
    items: Vec<Buffered>,
    generation: u64,
}

/// Накопитель реплик по (владелец, чат).
#[derive(Default)]
pub struct State {
    buffers: Mutex<HashMap<(i64, i64), Buffer>>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("secretary::State").finish_non_exhaustive()
    }
}

fn retention(s: &Settings) -> EventRetention {
    EventRetention {
        days: s.audit_retention.secretary_events_days,
        max_per_owner: s.audit_retention.secretary_events_max_per_owner,
    }
}

/// Записать событие (ошибка записи — только в лог).
pub(crate) async fn event(
    rt: &Runtime,
    owner: i64,
    status: &'static str,
    details: impl Into<String>,
    chat_id: Option<i64>,
) {
    let (details, keep) = (details.into(), retention(&rt.settings()));
    tracing::debug!(owner, status, %details, "секретарь");
    if let Err(e) = rt
        .db
        .run(move |c| store::add_event(c, owner, status, &details, chat_id, keep))
        .await
    {
        tracing::warn!(error = %e, "событие секретаря не записано");
    }
}

fn display(u: Option<&snapmatch_telegram::types::User>) -> String {
    u.map(|u| {
        let n = u.full_name();
        if !n.is_empty() {
            n
        } else {
            u.username.clone().unwrap_or_else(|| u.id.to_string())
        }
    })
    .unwrap_or_default()
}

// ── подключение Business ────────────────────────────────────────────────

pub async fn on_connection(rt: &Arc<Runtime>, e: BusinessConnection) -> anyhow::Result<()> {
    let owner = e.user.id;
    let (id, chat, enabled) = (e.id.clone(), e.user_chat_id, e.is_enabled);
    rt.db
        .run(move |c| store::upsert_connection(c, &id, owner, Some(chat), enabled))
        .await?;
    let Some(mut p) = rt.db.run(move |c| store::profile(c, owner)).await? else {
        event(
            rt,
            owner,
            "unknown_owner",
            "Business connection received for unknown owner",
            None,
        )
        .await;
        tracing::info!(
            owner,
            "подключение Business от владельца без профиля секретаря"
        );
        return Ok(());
    };
    p.business_connection_id = Some(e.id.clone());
    p.owner_display_name = Some(display(Some(&e.user)));
    // Отключили бота в Telegram — профиль выключается; включение — только явно в меню.
    p.enabled = p.enabled && e.is_enabled;
    rt.db.run(move |c| store::save_profile(c, &p)).await?;
    let status = if e.is_enabled {
        "connection_enabled"
    } else {
        "connection_disabled"
    };
    event(
        rt,
        owner,
        status,
        format!("business_connection_id={}", e.id),
        None,
    )
    .await;
    Ok(())
}

async fn owner_of(
    rt: &Arc<Runtime>,
    connection: &str,
) -> anyhow::Result<Option<(i64, Option<Profile>)>> {
    let id = connection.to_owned();
    if let Some(p) = rt
        .db
        .run(move |c| store::profile_by_connection(c, &id))
        .await?
    {
        return Ok(Some((p.owner_telegram_id, Some(p))));
    }
    let id = connection.to_owned();
    let mut owner = rt.db.run(move |c| store::connection_owner(c, &id)).await?;
    if owner.is_none() {
        // Перезапуск без апдейта business_connection: спрашиваем Telegram.
        match rt.bot.get_business_connection(connection).await {
            Ok(bc) => {
                let (id, o, chat, en) = (bc.id.clone(), bc.user.id, bc.user_chat_id, bc.is_enabled);
                rt.db
                    .run(move |c| store::upsert_connection(c, &id, o, Some(chat), en))
                    .await?;
                owner = Some(o);
            }
            Err(e) => {
                tracing::warn!(error = %e, "не удалось узнать владельца Business-подключения")
            }
        }
    }
    let Some(owner) = owner else { return Ok(None) };
    let p = rt.db.run(move |c| store::profile(c, owner)).await?;
    Ok(Some((owner, p)))
}

// ── входящие ────────────────────────────────────────────────────────────

fn preview(m: &Message) -> String {
    let text = m
        .text
        .as_deref()
        .or(m.caption.as_deref())
        .unwrap_or("")
        .trim()
        .replace('\n', " ");
    let p = if !text.is_empty() {
        text
    } else {
        match m.content_kind() {
            ContentKind::Photo => "[Фото]".into(),
            ContentKind::VideoNote => "[Кружочек]".into(),
            ContentKind::Voice => "[Голосовое]".into(),
            ContentKind::Document => "[Документ]".into(),
            _ if m.extra.contains_key("video") => "[Видео]".into(),
            _ if m.extra.contains_key("sticker") => "[Стикер]".into(),
            _ => "[Неподдержанное сообщение]".into(),
        }
    };
    if p.chars().count() > 160 {
        format!("{}...", p.chars().take(157).collect::<String>())
    } else {
        p
    }
}

/// «Ответ на владельца: "…"» — что видит модель про сообщение, на которое ответили.
fn reply_context(m: &Message, owner: i64) -> Option<String> {
    let quote = m
        .extra
        .get("quote")
        .and_then(|q| q.get("text"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let reply = m.reply_to_message.as_deref();
    let (prefix, text) = match (quote, reply) {
        (Some(q), _) => ("Цитата", q.replace('\n', " ")),
        (None, Some(r)) => ("Ответ", preview(r)),
        (None, None) => return None,
    };
    let author = match reply.and_then(|r| r.from.as_ref()) {
        Some(u) if u.id == owner => "владельца".to_owned(),
        Some(u) if u.is_bot => "ответ бота".to_owned(),
        Some(u) => display(Some(u)),
        None => "сообщение".to_owned(),
    };
    Some(format!("{prefix} на {author}: \"{text}\""))
}

/// Сообщение со стороны владельца: сам владелец, бот или другой бизнес-бот.
fn from_owner_side(rt: &Runtime, m: &Message, owner: i64) -> bool {
    m.extra.contains_key("sender_business_bot")
        || m.from
            .as_ref()
            .is_some_and(|u| u.id == owner || u.id == rt.identity.id)
}

pub async fn on_message(rt: &Arc<Runtime>, m: Message) -> anyhow::Result<()> {
    let Some(connection) = m.business_connection_id.clone() else {
        return Ok(());
    };
    let Some((owner, profile)) = owner_of(rt, &connection).await? else {
        tracing::debug!("Business-сообщение без известного владельца");
        return Ok(());
    };
    let chat = m.chat.id;
    let started = chrono::Utc::now().timestamp()
        - i64::try_from(rt.started_at.elapsed().as_secs()).unwrap_or(0);
    if m.date < started - 5 {
        event(
            rt,
            owner,
            "skipped",
            "Stale business message ignored after restart",
            Some(chat),
        )
        .await;
        return Ok(());
    }
    let Some(profile) = profile.filter(|p| p.enabled) else {
        event(
            rt,
            owner,
            "skipped",
            "Secretary profile missing or disabled",
            Some(chat),
        )
        .await;
        return Ok(());
    };
    if let Err(reason) = profile.chat_allowed(chat) {
        event(rt, owner, "skipped", reason, Some(chat)).await;
        return Ok(());
    }
    let from = m.from.clone();
    if profile.ignore_bot_messages
        && from
            .as_ref()
            .is_some_and(|u| u.is_bot && u.id != rt.identity.id)
    {
        event(rt, owner, "skipped", "Bot author ignored", Some(chat)).await;
        return Ok(());
    }
    let p2 = profile.clone();
    let cfg = rt.db.run(move |c| store::resolve(c, &p2, chat)).await?;
    let session = rt
        .db
        .run(move |c| store::active_session(c, owner, chat))
        .await?;

    // Сначала — сообщения самого владельца (в 1.0.x их отбрасывал режим «по очереди»,
    // и «перехват разговора» не срабатывал никогда).
    if from.as_ref().is_some_and(|u| u.id == owner) {
        match cfg.owner_behavior {
            OwnerBehavior::Takeover | OwnerBehavior::CloseSession => {
                if let Some(s) = session {
                    let reason = cfg.owner_behavior.as_str();
                    rt.db
                        .run(move |c| store::close_session(c, s.id, reason))
                        .await?;
                    event(
                        rt,
                        owner,
                        "session_closed",
                        format!("owner_message_behavior={reason}"),
                        Some(chat),
                    )
                    .await;
                } else {
                    event(
                        rt,
                        owner,
                        "skipped",
                        "Owner message, no active session",
                        Some(chat),
                    )
                    .await;
                }
            }
            OwnerBehavior::Ignore => {
                event(rt, owner, "skipped", "Owner message ignored", Some(chat)).await
            }
            OwnerBehavior::AddToContext => {
                // В контекст — как реплика «нашей» стороны; отвечать на неё не нужно.
                if cfg.save_history
                    && let Some(s) = session
                {
                    save_owner_message(rt, &m, owner, s.id).await?;
                    event(
                        rt,
                        owner,
                        "context_added",
                        "Owner message added to context",
                        Some(chat),
                    )
                    .await;
                }
            }
        }
        return Ok(());
    }
    if cfg.turn_based_replies && from_owner_side(rt, &m, owner) {
        event(
            rt,
            owner,
            "skipped",
            "Outgoing business message ignored by turn-based mode",
            Some(chat),
        )
        .await;
        return Ok(());
    }

    let owner_name = profile
        .owner_display_name
        .clone()
        .unwrap_or_else(|| format!("Secretary owner {owner}"));
    let name = owner_name.clone();
    let user = rt
        .db
        .run(move |c| users::ensure(c, owner, None, Some(&name), None))
        .await?;

    // Медиа: картинки и голос — только если разрешены в профиле.
    let settings = rt.settings();
    let mut attachments = Vec::new();
    let mut media_text = None;
    let kind = m.content_kind();
    let content_type = match kind {
        ContentKind::Photo | ContentKind::Document => {
            let image = match kind {
                ContentKind::Photo => m
                    .photo
                    .iter()
                    .max_by_key(|p| p.width * p.height)
                    .map(|p| (p.file_id.clone(), "image/jpeg".to_owned())),
                _ => m.document.as_ref().and_then(|d| {
                    d.mime_type
                        .clone()
                        .filter(|t| t.starts_with("image/"))
                        .map(|t| (d.file_id.clone(), t))
                }),
            };
            let Some((file_id, mime)) = image else {
                event(
                    rt,
                    owner,
                    "skipped",
                    "Document ignored because only images are supported",
                    Some(chat),
                )
                .await;
                return Ok(());
            };
            if !cfg.media_images_enabled {
                event(
                    rt,
                    owner,
                    "skipped",
                    "Image ignored because secretary image handling is disabled",
                    Some(chat),
                )
                .await;
                return Ok(());
            }
            attachments.extend(rt.save_image(&file_id, &mime).await);
            "image"
        }
        ContentKind::Voice | ContentKind::VideoNote => {
            if !cfg.media_stt_enabled || !settings.stt_enabled {
                event(
                    rt,
                    owner,
                    "skipped",
                    "Voice/video note ignored because STT is disabled",
                    Some(chat),
                )
                .await;
                return Ok(());
            }
            match rt.transcribe_media(&m, kind, &settings).await {
                Ok(Some(text)) => {
                    let prefix = if kind == ContentKind::VideoNote {
                        "[Кружочек]"
                    } else {
                        "[Голосовое]"
                    };
                    media_text = Some(format!("{prefix}: {text}"));
                }
                _ => {
                    event(
                        rt,
                        owner,
                        "skipped",
                        "Voice/video note was not transcribed",
                        Some(chat),
                    )
                    .await;
                    return Ok(());
                }
            }
            if kind == ContentKind::VideoNote {
                "video_note"
            } else {
                "voice"
            }
        }
        _ => "text",
    };
    let base = media_text.unwrap_or_else(|| {
        let t = m
            .text
            .as_deref()
            .or(m.caption.as_deref())
            .unwrap_or("")
            .trim()
            .to_owned();
        if t.is_empty() { preview(&m) } else { t }
    });
    let content = match reply_context(&m, owner) {
        Some(r) => format!("{r}\n\n{base}"),
        None => base,
    };
    if content.trim().is_empty() {
        event(
            rt,
            owner,
            "skipped",
            "Empty/non-text business message",
            Some(chat),
        )
        .await;
        return Ok(());
    }

    // Новая сессия начинается с чистого контекста.
    if session.is_none() && cfg.save_history {
        let deleted = rt
            .db
            .run(move |c| store::delete_context(c, owner, Some(chat)))
            .await?;
        if deleted > 0 {
            event(
                rt,
                owner,
                "context_reset",
                format!("new session started with clean context deleted={deleted}"),
                Some(chat),
            )
            .await;
        }
    }
    let (counterparty, ttl) = (from.as_ref().map(|u| u.id), cfg.session_ttl_seconds);
    let session = rt
        .db
        .run(move |c| store::session_for(c, owner, chat, counterparty, ttl))
        .await?;
    if cfg.save_history {
        let record = NewMessage {
            chat_id: Some(chat),
            chat_type: Some(m.chat.kind.as_str().into()),
            chat_title: m.chat.title.clone(),
            author_telegram_id: counterparty,
            author_username: from.as_ref().and_then(|u| u.username.clone()),
            author_full_name: Some(display(from.as_ref())),
            telegram_message_id: Some(m.message_id),
            content_type: content_type.into(),
            image_path: attachments.first().map(|a: &Attachment| a.path.clone()),
            image_mime: attachments.first().map(|a| a.mime.clone()),
            is_addressed: true,
            author_is_bot: from.as_ref().is_some_and(|u| u.is_bot),
            source_mode: "secretary".into(),
            secretary_owner_telegram_id: Some(owner),
            secretary_source_chat_id: Some(chat),
            secretary_counterparty_id: counterparty,
            secretary_session_id: Some(session.id),
            secretary_reply_status: Some("received".into()),
            ..NewMessage::new(user.id, "user", content.clone())
        };
        rt.db.run(move |c| msgs::add(c, &record)).await?;
    }
    rt.db.run(move |c| store::touch_profile(c, owner)).await?;
    event(
        rt,
        owner,
        "received",
        format!("Business message attached to session_id={}", session.id),
        Some(chat),
    )
    .await;
    if cfg.mode == Mode::Off {
        event(
            rt,
            owner,
            "skipped",
            "Secretary response mode is off",
            Some(chat),
        )
        .await;
        return Ok(());
    }

    let job = Job {
        owner,
        owner_name,
        connection_id: connection,
        session_id: Some(session.id),
        mode: cfg.mode,
        system_prompt: cfg.system_prompt.clone(),
        save_history: cfg.save_history,
        close_after_reply: cfg.close_after_reply,
        allowed_mcp: cfg.allowed_mcp.clone(),
        counterparty_id: counterparty,
        counterparty_name: display(from.as_ref()),
        batch_size: 1,
    };
    let wait = Duration::from_secs_f64(cfg.delay_seconds.max(cfg.burst_window_seconds).min(600.0));
    buffer(
        rt,
        job,
        user,
        Buffered {
            message: m,
            text: content,
            attachments,
        },
        cfg.max_batch_messages,
        wait,
    );
    event(
        rt,
        owner,
        "queued",
        "Secretary request buffered",
        Some(chat),
    )
    .await;
    Ok(())
}

async fn save_owner_message(
    rt: &Runtime,
    m: &Message,
    owner: i64,
    session: i64,
) -> anyhow::Result<()> {
    let text = m
        .text
        .as_deref()
        .or(m.caption.as_deref())
        .unwrap_or("")
        .trim()
        .to_owned();
    if text.is_empty() {
        return Ok(());
    }
    let user = rt
        .db
        .run(move |c| users::ensure(c, owner, None, None, None))
        .await?;
    let record = NewMessage {
        chat_id: Some(m.chat.id),
        chat_type: Some(m.chat.kind.as_str().into()),
        author_telegram_id: Some(owner),
        author_full_name: Some(display(m.from.as_ref())),
        telegram_message_id: Some(m.message_id),
        is_addressed: true,
        source_mode: "secretary".into(),
        secretary_owner_telegram_id: Some(owner),
        secretary_source_chat_id: Some(m.chat.id),
        secretary_session_id: Some(session),
        secretary_reply_status: Some("owner".into()),
        ..NewMessage::new(user.id, "assistant", text)
    };
    rt.db.run(move |c| msgs::add(c, &record)).await?;
    Ok(())
}

/// Копим реплики: после тишины `wait` уходит одна пачка.
fn buffer(rt: &Arc<Runtime>, job: Job, user: User, item: Buffered, max: usize, wait: Duration) {
    let key = (job.owner, item.message.chat.id);
    let generation = {
        let mut map = rt
            .secretary
            .buffers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let b = map.entry(key).or_default();
        b.items.push(item);
        if b.items.len() > max {
            let extra = b.items.len() - max;
            b.items.drain(..extra);
        }
        b.generation += 1;
        b.generation
    };
    let rt = Arc::clone(rt);
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        let items = {
            let mut map = rt
                .secretary
                .buffers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // Пришла новая реплика — её таймер отправит всю пачку.
            if map.get(&key).is_none_or(|b| b.generation != generation) {
                return;
            }
            map.remove(&key).map(|b| b.items).unwrap_or_default()
        };
        let Some(latest) = items.last().map(|b| b.message.clone()) else {
            return;
        };
        let text = items
            .iter()
            .map(|b| b.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let attachments: Vec<Attachment> = items.into_iter().flat_map(|b| b.attachments).collect();
        let job = Job {
            batch_size: text.lines().count().max(1),
            ..job
        };
        let requires_vision = !attachments.is_empty() && rt.pool().has_vision_model();
        let (prio, uid, chat) = (user.priority, user.id, latest.chat.id);
        rt.scheduler.submit(
            prio,
            uid,
            chat,
            true,
            requires_vision,
            Request {
                message: latest,
                user,
                text,
                attachments,
                secretary: Some(Arc::new(job)),
            },
        );
    });
}

// ── ответ ───────────────────────────────────────────────────────────────

/// Плейсхолдеры промпта секретаря.
pub fn placeholders(job: &Job, chat: i64) -> Vec<(String, String)> {
    vec![
        ("owner_name".into(), job.owner_name.clone()),
        ("owner_id".into(), job.owner.to_string()),
        ("counterparty_name".into(), job.counterparty_name.clone()),
        (
            "counterparty_id".into(),
            job.counterparty_id
                .map(|i| i.to_string())
                .unwrap_or_default(),
        ),
        ("secretary_chat_id".into(), chat.to_string()),
    ]
}

pub fn tool_context(job: &Job, m: &Message, query: &str, recent: String) -> RequestContext {
    RequestContext {
        actor_telegram_id: Some(job.owner),
        chat_id: Some(m.chat.id),
        chat_type: Some(m.chat.kind.as_str().into()),
        source_mode: "secretary".into(),
        is_admin: false,
        query_text: query.to_owned(),
        recent_context: recent,
        allowed_mcp: job.allowed_mcp.clone(),
    }
}

/// Сгенерировать ответ и распорядиться им по режиму. Собеседнику ошибки не показываются.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn respond(
    rt: &Arc<Runtime>,
    job: &Job,
    lease: &Lease,
    prepared: Vec<Value>,
    settings: &Settings,
    ctx: &RequestContext,
    m: &Message,
    user: &User,
    formatting: &Formatting,
    target: &Target,
) -> anyhow::Result<()> {
    let chat = m.chat.id;
    let owner = job.owner;
    // «Прочитано» в чате владельца — собеседник видит, что сообщение увидели.
    match rt
        .bot
        .read_business_message(&job.connection_id, chat, m.message_id)
        .await
    {
        Ok(_) => {
            event(
                rt,
                owner,
                "read",
                format!("message_id={}", m.message_id),
                Some(chat),
            )
            .await
        }
        Err(e) => {
            event(
                rt,
                owner,
                "read_failed",
                e.to_string().chars().take(180).collect::<String>(),
                Some(chat),
            )
            .await
        }
    }
    let text = match rt
        .engine
        .respond(lease, prepared, settings, Some(ctx))
        .await
    {
        Ok(t) if !t.trim().is_empty() => t,
        Ok(_) => {
            event(
                rt,
                owner,
                "error",
                "Secretary model returned empty response",
                Some(chat),
            )
            .await;
            return Ok(());
        }
        Err(e) => {
            tracing::warn!(model = %lease.model_id, error = %e, "секретарь: модель не дала ответа");
            event(
                rt,
                owner,
                "error",
                format!("Secretary model error suppressed: {e}"),
                Some(chat),
            )
            .await;
            return Ok(());
        }
    };

    let status = match job.mode {
        Mode::Auto => {
            let message_id = m.message_id;
            let duplicate = rt
                .db
                .run(move |c| {
                    Ok(store::has_reply(c, owner, chat, message_id)?
                        || !store::claim_lock(c, owner, chat, message_id)?)
                })
                .await?;
            if duplicate {
                event(
                    rt,
                    owner,
                    "skipped",
                    format!("Duplicate auto response suppressed for message_id={message_id}"),
                    Some(chat),
                )
                .await;
                return Ok(());
            }
            let sent = reply::send_answer(&rt.bot, target, &text, formatting).await;
            let ok = sent.is_ok();
            rt.db
                .run(move |c| store::finish_lock(c, owner, chat, message_id, ok))
                .await?;
            if let Err(e) = sent {
                event(
                    rt,
                    owner,
                    "error",
                    format!("Auto response not delivered: {e}"),
                    Some(chat),
                )
                .await;
                return Ok(());
            }
            event(rt, owner, "sent", "Auto response sent", Some(chat)).await;
            "sent"
        }
        Mode::Confirm => {
            let (conn, session, reply_to, t) = (
                job.connection_id.clone(),
                job.session_id,
                Some(m.message_id),
                text.clone(),
            );
            let id = rt
                .db
                .run(move |c| {
                    store::add_pending(
                        c,
                        &NewPending {
                            owner,
                            business_connection_id: &conn,
                            chat_id: chat,
                            session_id: session,
                            reply_to_message_id: reply_to,
                            text: &t,
                            status: "pending",
                        },
                    )
                })
                .await?;
            let mut body: String = text.trim().chars().take(3500).collect();
            if text.trim().chars().count() > 3500 {
                body.push('…');
            }
            let who = if job.counterparty_name.is_empty() {
                "собеседника".to_owned()
            } else {
                job.counterparty_name.clone()
            };
            let req = snapmatch_telegram::api::SendMessage {
                reply_markup: Some(InlineKeyboardMarkup {
                    inline_keyboard: vec![vec![
                        InlineKeyboardButton::callback("Отправить", format!("secretary:send:{id}")),
                        InlineKeyboardButton::callback("Отмена", format!("secretary:cancel:{id}")),
                    ]],
                }),
                ..snapmatch_telegram::api::SendMessage::new(
                    owner,
                    format!("Черновик ответа для {who}:\n\n{body}"),
                )
            };
            if let Err(e) = rt.bot.send_message(&req).await {
                // Владелец не начинал диалог с ботом — черновик останется в истории.
                event(
                    rt,
                    owner,
                    "error",
                    format!("Draft not delivered to owner: {e}"),
                    Some(chat),
                )
                .await;
            } else {
                event(
                    rt,
                    owner,
                    "pending_confirmation",
                    format!("pending_id={id}"),
                    Some(chat),
                )
                .await;
            }
            "pending_confirm"
        }
        Mode::Draft | Mode::Off => {
            event(rt, owner, "draft", "Draft generated and saved", Some(chat)).await;
            "drafted"
        }
    };

    if job.save_history {
        let record = NewMessage {
            chat_id: Some(chat),
            chat_type: Some(m.chat.kind.as_str().into()),
            chat_title: m.chat.title.clone(),
            author_telegram_id: Some(rt.identity.id),
            author_username: Some(rt.identity.username.clone()),
            author_full_name: Some(rt.identity.full_name.clone()),
            reply_to_message_id: Some(m.message_id),
            is_addressed: true,
            author_is_bot: true,
            source_mode: "secretary".into(),
            secretary_owner_telegram_id: Some(owner),
            secretary_source_chat_id: Some(chat),
            secretary_counterparty_id: job.counterparty_id,
            secretary_session_id: job.session_id,
            secretary_reply_status: Some(status.into()),
            ..NewMessage::new(user.id, "assistant", text)
        };
        rt.db.run(move |c| msgs::add(c, &record)).await?;
    }
    if job.mode == Mode::Auto
        && job.close_after_reply
        && let Some(id) = job.session_id
    {
        rt.db
            .run(move |c| store::close_session(c, id, "close_after_reply"))
            .await?;
        event(rt, owner, "session_closed", "close_after_reply", Some(chat)).await;
    }
    Ok(())
}

// ── кнопки «Отправить / Отмена» у владельца ─────────────────────────────

pub async fn on_callback(rt: &Arc<Runtime>, q: &CallbackQuery) -> anyhow::Result<()> {
    let data = q.data.clone().unwrap_or_default();
    let mut parts = data.split(':').skip(1);
    let (Some(action), Some(Ok(id))) = (parts.next(), parts.next().map(str::parse::<i64>)) else {
        rt.bot
            .answer_callback_query(&q.id, Some("Некорректное действие."), true)
            .await?;
        return Ok(());
    };
    let Some(p) = rt
        .db
        .run(move |c| store::pending(c, id))
        .await?
        .filter(|p| p.status == "pending")
    else {
        rt.bot
            .answer_callback_query(&q.id, Some("Черновик уже обработан или устарел."), true)
            .await?;
        return Ok(());
    };
    if p.owner != q.from.id {
        rt.bot
            .answer_callback_query(&q.id, Some("Нет прав."), true)
            .await?;
        return Ok(());
    }
    let origin = q.origin();
    let edit = |text: &'static str| async move {
        if let Some((chat, msg)) = origin {
            let _ = rt.bot.edit_message_text(chat, msg, text, None, None).await;
        }
    };
    match action {
        "cancel" => {
            if !rt
                .db
                .run(move |c| store::transition_pending(c, id, "pending", "cancelled"))
                .await?
            {
                rt.bot
                    .answer_callback_query(&q.id, Some("Черновик уже обрабатывается."), true)
                    .await?;
                return Ok(());
            }
            event(
                rt,
                p.owner,
                "cancelled",
                format!("pending_id={id}"),
                Some(p.chat_id),
            )
            .await;
            edit("Черновик отменён.").await;
            rt.bot.answer_callback_query(&q.id, None, false).await?;
        }
        "send" => {
            if !rt
                .db
                .run(move |c| store::transition_pending(c, id, "pending", "sending"))
                .await?
            {
                rt.bot
                    .answer_callback_query(&q.id, Some("Черновик уже обрабатывается."), true)
                    .await?;
                return Ok(());
            }
            let settings = rt.settings();
            let target = Target {
                chat_id: p.chat_id,
                reply_to: p.reply_to_message_id,
                thread_id: None,
                business_connection_id: Some(p.business_connection_id.clone()),
                private: true,
            };
            let formatting = Formatting {
                enabled: settings.format_markdown || settings.format_html,
                rich: settings.rich_messages.clone(),
            };
            if let Err(e) = reply::send_answer(&rt.bot, &target, &p.text, &formatting).await {
                rt.db
                    .run(move |c| store::transition_pending(c, id, "sending", "pending"))
                    .await?;
                event(
                    rt,
                    p.owner,
                    "error",
                    format!("pending_id={id} not sent: {e}"),
                    Some(p.chat_id),
                )
                .await;
                rt.bot
                    .answer_callback_query(
                        &q.id,
                        Some("Не удалось отправить. Можно попробовать ещё раз."),
                        true,
                    )
                    .await?;
                return Ok(());
            }
            rt.db
                .run(move |c| store::transition_pending(c, id, "sending", "sent"))
                .await?;
            event(
                rt,
                p.owner,
                "sent",
                format!("pending_id={id}"),
                Some(p.chat_id),
            )
            .await;
            edit("Ответ отправлен.").await;
            rt.bot.answer_callback_query(&q.id, None, false).await?;
        }
        _ => {
            rt.bot
                .answer_callback_query(&q.id, Some("Неизвестное действие."), true)
                .await?;
        }
    }
    Ok(())
}

pub async fn on_deleted(rt: &Arc<Runtime>, d: BusinessMessagesDeleted) -> anyhow::Result<()> {
    let chat = d.chat.id;
    let ids = d.message_ids.clone();
    let n = rt
        .db
        .run(move |c| {
            let mut n = 0;
            for id in ids {
                n += usize::from(msgs::mark_deleted(c, id, chat)?);
            }
            Ok(n)
        })
        .await?;
    tracing::debug!(chat, n, "удалённые Business-сообщения отмечены");
    Ok(())
}
