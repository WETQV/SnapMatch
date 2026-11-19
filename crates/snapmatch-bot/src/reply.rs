//! Отправка ответа в Telegram: rich-сообщение, HTML по частям с откатом на простой текст,
//! стриминг через черновики с кнопкой «Стоп», временные служебные сообщения.
//! Порт `_send_response_in_parts`, `_send_response_*streaming`, `send_ephemeral_reply`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use regex::Regex;
use serde_json::json;
use snapmatch_core::settings::RichMessages;
use snapmatch_llm::client::LlmError;
use snapmatch_llm::engine::TextStream;
use snapmatch_telegram::{Bot, MessageDraft, SendMessage, TgError};
use tokio_util::sync::CancellationToken;

use crate::{format, rich};

/// Куда отвечаем.
#[derive(Debug, Clone, Default)]
pub struct Target {
    pub chat_id: i64,
    /// На какое сообщение отвечаем (первая часть ответа — reply на него).
    pub reply_to: Option<i64>,
    pub thread_id: Option<i64>,
    pub business_connection_id: Option<String>,
    pub private: bool,
}

/// Как форматировать.
#[derive(Debug, Clone, Default)]
pub struct Formatting {
    /// Markdown/HTML разрешены (`format_markdown || format_html`).
    pub enabled: bool,
    pub rich: RichMessages,
}

impl Formatting {
    fn rich_allowed(&self, t: &Target) -> bool {
        // Telegram не принимает rich-сообщения в Business-чатах.
        self.rich.enabled && t.business_connection_id.is_none()
    }
}

fn message(t: &Target, text: String, html: bool, reply: bool) -> SendMessage {
    let mut m = SendMessage::new(t.chat_id, text);
    if html {
        m.parse_mode = Some("HTML".into());
    }
    if reply && let Some(id) = t.reply_to {
        m = m.reply_to(id);
    }
    m.message_thread_id = t.thread_id;
    m.business_connection_id
        .clone_from(&t.business_connection_id);
    m
}

/// Отправляет готовый ответ. Порядок: rich → HTML по частям → простой текст для части,
/// которую Telegram не принял.
pub async fn send_answer(bot: &Bot, t: &Target, text: &str, f: &Formatting) -> Result<(), TgError> {
    if f.rich_allowed(t)
        && let Some(rich_message) = rich::input_message(text, &f.rich, false)
    {
        let mut req = json!({"chat_id": t.chat_id, "rich_message": rich_message});
        if let Some(id) = t.reply_to {
            req["reply_parameters"] =
                json!({"message_id": id, "allow_sending_without_reply": true});
        }
        if let Some(th) = t.thread_id {
            req["message_thread_id"] = json!(th);
        }
        match bot.send_rich_message(&req).await {
            Ok(_) => return Ok(()),
            Err(e) if !f.rich.fallback_to_legacy => return Err(e),
            Err(e) => {
                tracing::warn!(error = %e, "sendRichMessage не прошёл, отправляю обычным сообщением")
            }
        }
    }
    // Ответ писался под rich (формулы, таблицы) — в обычном сообщении их надо упростить.
    // В 1.0.x это делалось только для Business, остальные получали сырые `| таблицы |`.
    let text = if f.rich.enabled || t.business_connection_id.is_some() {
        rich::legacy_fallback(text)
    } else {
        text.to_owned()
    };
    send_legacy(bot, t, &text, f.enabled).await
}

async fn send_legacy(bot: &Bot, t: &Target, text: &str, formatting: bool) -> Result<(), TgError> {
    let (body, html) = if formatting {
        format::render(text)
    } else {
        (text.to_owned(), false)
    };
    for (i, part) in format::split(&body, html, 4096).into_iter().enumerate() {
        let first = i == 0;
        match bot
            .send_message(&message(t, part.clone(), html, first))
            .await
        {
            Ok(_) => {}
            Err(e) if html => {
                tracing::warn!(error = %e, "часть ответа не принята как HTML, отправляю текстом");
                bot.send_message(&message(t, format::html_to_plain(&part), false, first))
                    .await?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Служебное сообщение, которое само удаляется через `ttl` (ошибки, «ждите»).
pub async fn send_ephemeral(bot: &Bot, t: &Target, text: &str, ttl: Duration) {
    match bot
        .send_message(&message(t, text.to_owned(), false, true))
        .await
    {
        Ok(sent) => {
            let bot = bot.clone();
            let chat = sent.chat.id;
            tokio::spawn(async move {
                tokio::time::sleep(ttl).await;
                let _ = bot.delete_message(chat, sent.message_id).await;
            });
        }
        Err(e) => tracing::warn!(error = %e, "не удалось отправить служебное сообщение"),
    }
}

#[expect(clippy::expect_used, reason = "константные шаблоны")]
static THINK_CLOSED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<think>[\s\S]*?</think>").expect("шаблон"));
#[expect(clippy::expect_used, reason = "константные шаблоны")]
static THINK_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<think>[\s\S]*$").expect("шаблон"));

/// Убирает мысли модели, в том числе ещё не закрытый `<think>` во время генерации.
pub fn strip_think(text: &str) -> String {
    let text = THINK_CLOSED.replace_all(text, "");
    THINK_OPEN.replace_all(&text, "").trim().to_owned()
}

/// Активные стримы по (чат, draft_id): кнопка «Стоп» отменяет нужный.
#[derive(Debug, Default)]
pub struct StopButtons(Mutex<HashMap<(i64, i64), CancellationToken>>);

impl StopButtons {
    pub fn register(&self, chat_id: i64, draft_id: i64) -> CancellationToken {
        let token = CancellationToken::new();
        if let Ok(mut m) = self.0.lock() {
            m.insert((chat_id, draft_id), token.clone());
        }
        token
    }

    pub fn finish(&self, chat_id: i64, draft_id: i64) {
        if let Ok(mut m) = self.0.lock() {
            m.remove(&(chat_id, draft_id));
        }
    }

    /// Пользователь нажал «Стоп». `true`, если такой стрим был.
    pub fn stop(&self, chat_id: i64, draft_id: i64) -> bool {
        self.0
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&(chat_id, draft_id)))
            .is_some_and(|t| {
                t.cancel();
                true
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Streamed {
    /// Финальный текст (без мыслей модели), который ушёл пользователю.
    pub text: String,
    pub stopped: bool,
}

/// Стриминг в личку черновиками (`sendMessageDraft` / `sendRichMessageDraft`) с кнопкой
/// «Стоп»; в конце — обычный ответ через [`send_answer`]. Ошибка — только если модель не
/// прислала ни одного куска (тогда вызывающий пробует обычный путь).
pub async fn stream_answer(
    bot: &Bot,
    t: &Target,
    mut stream: TextStream,
    f: &Formatting,
    stop: CancellationToken,
    draft_id: i64,
) -> Result<Streamed, LlmError> {
    let interval = Duration::from_secs_f64(f.rich.stream_draft_interval_seconds.clamp(0.3, 5.0));
    let rich_drafts = f.rich_allowed(t) && f.rich.streaming_enabled;
    let mut drafts_on = t.private && t.business_connection_id.is_none();
    let mut failures = 0;
    let mut last_sent = Instant::now() - interval;
    let mut last_len = 0;
    let mut acc = String::new();
    let mut stopped = false;

    if drafts_on {
        // Пустой черновик = «Thinking…» с кнопкой «Стоп» сразу.
        let draft = MessageDraft {
            chat_id: t.chat_id,
            draft_id,
            text: "",
            parse_mode: None,
            message_thread_id: t.thread_id,
            can_stop: true,
            keep_on_stop: false,
        };
        if let Err(e) = bot.send_message_draft(&draft).await {
            tracing::debug!(error = %e, "черновики недоступны");
            drafts_on = false;
        }
    }

    loop {
        let next = tokio::select! {
            () = stop.cancelled() => { stopped = true; break; }
            item = stream.next() => item,
        };
        match next {
            Some(Ok(piece)) => acc.push_str(&piece),
            Some(Err(e)) if acc.is_empty() => return Err(e),
            Some(Err(e)) => {
                tracing::warn!(error = %e, "стрим оборвался, отправляю то, что успело прийти");
                break;
            }
            None => break,
        }
        if !drafts_on || last_sent.elapsed() < interval {
            continue;
        }
        let preview = strip_think(&acc);
        if preview.chars().count() < last_len + 20 {
            continue;
        }
        let sent = if rich_drafts {
            match rich::input_message(&preview, &f.rich, true) {
                Some(rm) => bot
                    .send_rich_message_draft(&json!({"chat_id": t.chat_id, "draft_id": draft_id, "rich_message": rm, "can_stop": true}))
                    .await
                    .map(|_| ()),
                None => Ok(()),
            }
        } else {
            let short: String = preview.chars().take(3900).collect();
            let (body, html) = if f.enabled {
                format::render(&short)
            } else {
                (short, false)
            };
            let body = if html {
                format::close_open_tags(&body)
            } else {
                body
            };
            let draft = MessageDraft {
                chat_id: t.chat_id,
                draft_id,
                text: &body,
                parse_mode: html.then_some("HTML"),
                message_thread_id: t.thread_id,
                can_stop: true,
                keep_on_stop: false,
            };
            bot.send_message_draft(&draft).await.map(|_| ())
        };
        match sent {
            Ok(()) => {
                failures = 0;
                last_sent = Instant::now();
                last_len = preview.chars().count();
            }
            Err(e) => {
                failures += 1;
                if failures >= 3 {
                    tracing::warn!(error = %e, "черновики отключены для этого ответа");
                    drafts_on = false;
                }
            }
        }
    }
    drop(stream); // закрываем соединение с моделью — при «Стоп» генерация прекращается

    let text = strip_think(&acc);
    if text.is_empty() {
        if stopped {
            return Ok(Streamed { text, stopped });
        }
        return Err(LlmError::Decode("модель вернула пустой ответ".into()));
    }
    let text = snapmatch_llm::text::clean_response(&text);
    if let Err(e) = send_answer(bot, t, &text, f).await {
        tracing::error!(error = %e, "не удалось отправить ответ после стриминга");
    }
    Ok(Streamed { text, stopped })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn think_is_removed_even_unclosed() {
        assert_eq!(strip_think("<think>план</think>Ответ"), "Ответ");
        assert_eq!(strip_think("Начало <think>ещё думаю"), "Начало");
    }

    #[test]
    fn stop_buttons() {
        let s = StopButtons::default();
        let token = s.register(1, 42);
        assert!(!s.stop(1, 43));
        assert!(s.stop(1, 42));
        assert!(token.is_cancelled());
        assert!(!s.stop(1, 42), "повторное нажатие ничего не делает");
    }
}
