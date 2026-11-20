//! Запрос к модели целиком: параметры, вызовы инструментов, повторы, очистка ответа,
//! учёт токенов. Порт `get_response_from_model` и `stream_from_model`.
//!
//! MCP подключается через [`ToolHost`] (реализация — этап 4), учёт токенов — через [`UsageSink`].
//! Тексты ошибок для пользователя — как в 1.0.x.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use serde_json::{Map, Value, json};
use snapmatch_core::settings::Settings;

use crate::client::{Completion, LlmError, StreamEvent};
use crate::pool::Lease;
use crate::provider::Provider;
use crate::pyjson::dumps;
use crate::request::{build_request_params, has_reasoning_params, strip_reasoning_params};
use crate::text::{
    clean_response, contains_raw_tool_call, extract_raw_tool_calls, strip_raw_tool_calls,
};
use crate::tokens::{TokenCounter, count_message_tokens};
use crate::usage::Usage;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Текст ответа по кускам; бронь модели держится, пока поток жив.
pub type TextStream = Pin<Box<dyn Stream<Item = Result<String, LlmError>> + Send>>;

/// Кто и где спрашивает: от этого зависят разрешённые инструменты.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestContext {
    pub actor_telegram_id: Option<i64>,
    pub chat_id: Option<i64>,
    pub chat_type: Option<String>,
    /// `normal` или `secretary`.
    pub source_mode: String,
    pub is_admin: bool,
    /// Текст вопроса (для подбора инструментов).
    pub query_text: String,
    /// Последние реплики диалога (для уточнений вроде «а завтра?»).
    pub recent_context: String,
    /// Явно разрешённые MCP (`сервер` или `сервер__инструмент`); пусто — по правилам доступа.
    pub allowed_mcp: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    /// Имя функции вида `сервер__инструмент`.
    pub name: String,
    /// JSON-строка аргументов.
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub call_id: String,
    pub name: String,
    pub content: String,
}

/// Источник инструментов (MCP). Пустой список инструментов = запрос без инструментов.
pub trait ToolHost: Send + Sync {
    fn openai_tools(&self, ctx: &RequestContext) -> Vec<Value>;
    fn anthropic_tools(&self, ctx: &RequestContext) -> Vec<Value>;
    fn max_calls_per_request(&self) -> usize;
    /// Выполняет разрешённые вызовы; запрещённые пропускаются (и пишутся в аудит хостом).
    fn execute<'a>(
        &'a self,
        calls: Vec<ToolCall>,
        ctx: &'a RequestContext,
    ) -> BoxFuture<'a, Vec<ToolOutput>>;
}

/// Без инструментов (MCP выключен или ещё не подключён).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTools;

impl ToolHost for NoTools {
    fn openai_tools(&self, _: &RequestContext) -> Vec<Value> {
        Vec::new()
    }
    fn anthropic_tools(&self, _: &RequestContext) -> Vec<Value> {
        Vec::new()
    }
    fn max_calls_per_request(&self) -> usize {
        5
    }
    fn execute<'a>(
        &'a self,
        _: Vec<ToolCall>,
        _: &'a RequestContext,
    ) -> BoxFuture<'a, Vec<ToolOutput>> {
        Box::pin(async { Vec::new() })
    }
}

/// Куда писать расход токенов (статистика сеанса и `token_usage` в базе).
pub trait UsageSink: Send + Sync {
    fn record(&self, model_id: &str, input: u64, output: u64);
}

#[derive(Debug, thiserror::Error)]
pub enum AnswerError {
    #[error(
        "Извините, произошла ошибка при обращении к модели {model_id}. Попробуйте ещё раз позже."
    )]
    Request { model_id: String, source: LlmError },
    #[error("Извините, модель вернула пустой ответ. Пожалуйста, повторите ваш запрос.")]
    Empty,
    #[error("Извините, ответ не сформирован. Пожалуйста, повторите вопрос или перефразируйте его.")]
    Placeholder,
    #[error(
        "Извините, не получилось корректно выполнить инструмент. Пожалуйста, повторите запрос."
    )]
    OnlyToolCall,
}

const PLACEHOLDERS: [&str; 3] = ["[нет ответа — служебный плейсхолдер]", "...", "…"];
const PLACEHOLDER_REMINDER: &str = "Прошлый ответ был пустым/служебным. Сформулируй новый полноценно, без цитирования плейсхолдеров.";
const TOOL_LIMIT_NOTE: &str = "Лимит вызовов инструментов исчерпан. Сформулируй лучший возможный ответ по уже полученным результатам, без новых tool calls.";

pub struct Engine {
    tools: Arc<dyn ToolHost>,
    usage: Arc<dyn UsageSink>,
    counter: Arc<dyn TokenCounter>,
    /// Модели, отвергнувшие reasoning-параметры: до перезагрузки шлём без них.
    reasoning_off: Mutex<HashMap<String, String>>,
    retry_pause: Duration,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

impl Engine {
    pub fn new(
        tools: Arc<dyn ToolHost>,
        usage: Arc<dyn UsageSink>,
        counter: Arc<dyn TokenCounter>,
    ) -> Self {
        Self {
            tools,
            usage,
            counter,
            reasoning_off: Mutex::new(HashMap::new()),
            retry_pause: Duration::from_millis(200),
        }
    }

    /// Для тестов: без пауз между попытками.
    #[must_use]
    pub fn without_pauses(mut self) -> Self {
        self.retry_pause = Duration::ZERO;
        self
    }

    fn reasoning_disabled(&self, model_id: &str) -> bool {
        self.reasoning_off
            .lock()
            .is_ok_and(|m| m.contains_key(model_id))
    }

    fn disable_reasoning(&self, model_id: &str, reason: &LlmError) {
        tracing::info!(model_id, %reason, "reasoning отключён для модели до перезагрузки");
        if let Ok(mut m) = self.reasoning_off.lock() {
            m.insert(model_id.to_owned(), reason.to_string());
        }
    }

    /// Сбросить отключения reasoning (после перезагрузки моделей).
    pub fn reset(&self) {
        if let Ok(mut m) = self.reasoning_off.lock() {
            m.clear();
        }
    }

    fn base_params(
        &self,
        lease: &Lease,
        messages: Vec<Value>,
        settings: &Settings,
    ) -> Map<String, Value> {
        let params = build_request_params(
            &lease.model_id,
            messages,
            settings,
            &lease.config,
            lease.client.is_anthropic(),
        );
        if self.reasoning_disabled(&lease.model_id) && has_reasoning_params(&params) {
            strip_reasoning_params(&params)
        } else {
            params
        }
    }

    /// Запрос с откатом: без reasoning, если сервер его не понял; затем минимальный набор параметров.
    async fn perform(
        &self,
        lease: &Lease,
        settings: &Settings,
        params: &Map<String, Value>,
    ) -> Result<Completion, LlmError> {
        let err = match lease.client.complete(params).await {
            Ok(c) => return Ok(c),
            Err(e) => e,
        };
        if !err.is_unsupported_param() {
            return Err(err);
        }
        if has_reasoning_params(params) {
            tracing::warn!(model_id = %lease.model_id, error = %err, "reasoning-параметры отвергнуты, повтор без них");
            let response = lease
                .client
                .complete(&strip_reasoning_params(params))
                .await?;
            self.disable_reasoning(&lease.model_id, &err);
            return Ok(response);
        }
        tracing::warn!(model_id = %lease.model_id, error = %err, "модель не поддерживает часть параметров, повтор с минимальным набором");
        let mut basic = Map::new();
        for key in ["model", "messages"] {
            if let Some(v) = params.get(key) {
                basic.insert(key.into(), v.clone());
            }
        }
        basic.insert("temperature".into(), json!(settings.temperature));
        let max_tokens = settings.max_tokens.max(0);
        if lease.client.is_anthropic() {
            basic.insert(
                "max_tokens".into(),
                json!(if max_tokens > 0 { max_tokens } else { 4096 }),
            );
        } else {
            basic.insert("presence_penalty".into(), json!(settings.presence_penalty));
            basic.insert(
                "frequency_penalty".into(),
                json!(settings.frequency_penalty),
            );
            if max_tokens > 0 {
                basic.insert("max_tokens".into(), json!(max_tokens));
            }
        }
        lease.client.complete(&basic).await
    }

    /// Ответ модели одной строкой (без стриминга), с вызовами инструментов.
    pub async fn respond(
        &self,
        lease: &Lease,
        messages: Vec<Value>,
        settings: &Settings,
        ctx: Option<&RequestContext>,
    ) -> Result<String, AnswerError> {
        let anthropic = lease.client.is_anthropic();
        let mut completion_params = self.base_params(lease, messages, settings);
        if let Some(ctx) = ctx {
            let tools = if anthropic {
                self.tools.anthropic_tools(ctx)
            } else {
                self.tools.openai_tools(ctx)
            };
            if !tools.is_empty() {
                completion_params.insert("tools".into(), Value::Array(tools));
                if !anthropic {
                    completion_params.insert("tool_choice".into(), json!("auto"));
                }
            }
        }
        let empty_ctx = RequestContext::default();
        let ctx = ctx.unwrap_or(&empty_ctx);
        let attempts = if lease.client.provider() == Provider::Chutes {
            1
        } else {
            2
        };

        for attempt in 0..attempts {
            let last = attempt + 1 == attempts;
            let result = self.attempt(lease, settings, &completion_params, ctx).await;
            let (response, sent_messages) = match result {
                Ok(r) => r,
                Err(e) => {
                    tracing::error!(model_id = %lease.model_id, error = %e, "ошибка запроса к модели");
                    if !last {
                        tokio::time::sleep(self.retry_pause).await;
                        continue;
                    }
                    lease.record_error();
                    return Err(AnswerError::Request {
                        model_id: lease.model_id.clone(),
                        source: e,
                    });
                }
            };
            self.record_usage(
                &lease.model_id,
                response.usage,
                &sent_messages,
                &response.text,
            );

            if response.text.is_empty() {
                tracing::warn!(model_id = %lease.model_id, attempt = attempt + 1, "модель вернула пустой ответ");
                if !last {
                    tokio::time::sleep(self.retry_pause).await;
                    continue;
                }
                return Err(AnswerError::Empty);
            }

            let mut cleaned = clean_response(&response.text);
            if contains_raw_tool_call(&cleaned) {
                let stripped = strip_raw_tool_calls(&cleaned);
                if stripped.is_empty() {
                    return Err(AnswerError::OnlyToolCall);
                }
                cleaned = stripped;
            }
            if PLACEHOLDERS.contains(&cleaned.trim().to_lowercase().as_str()) {
                tracing::warn!(model_id = %lease.model_id, "модель вернула служебный плейсхолдер");
                if !last {
                    push_message(
                        &mut completion_params,
                        json!({"role": "system", "content": PLACEHOLDER_REMINDER}),
                    );
                    tokio::time::sleep(self.retry_pause).await;
                    continue;
                }
                return Err(AnswerError::Placeholder);
            }
            return Ok(cleaned);
        }
        Err(AnswerError::Empty)
    }

    /// Одна попытка: запрос, цикл инструментов, «сырые» вызовы в тексте.
    /// Возвращает ответ и сообщения последнего запроса (для локального подсчёта токенов).
    async fn attempt(
        &self,
        lease: &Lease,
        settings: &Settings,
        completion_params: &Map<String, Value>,
        ctx: &RequestContext,
    ) -> Result<(Completion, Vec<Value>), LlmError> {
        let anthropic = lease.client.is_anthropic();
        let mut current = completion_params.clone();
        let mut response = self.perform(lease, settings, &current).await?;
        let max_calls = self.tools.max_calls_per_request().max(1);
        let mut executed = 0;
        let mut used_tools = false;

        while executed < max_calls {
            let remaining = max_calls - executed;
            let (calls, assistant) = if anthropic {
                let uses: Vec<Value> = response
                    .anthropic_content
                    .iter()
                    .filter(|b| b["type"] == "tool_use")
                    .take(remaining)
                    .cloned()
                    .collect();
                let ids: Vec<&Value> = uses.iter().map(|u| &u["id"]).collect();
                let content: Vec<Value> = response
                    .anthropic_content
                    .iter()
                    .filter(|b| b["type"] != "tool_use" || ids.contains(&&b["id"]))
                    .cloned()
                    .collect();
                let calls = uses
                    .iter()
                    .map(|u| ToolCall {
                        id: u["id"].as_str().unwrap_or("").to_owned(),
                        name: u["name"].as_str().unwrap_or("").to_owned(),
                        arguments: dumps(
                            u.get("input")
                                .filter(|v| !v.is_null())
                                .unwrap_or(&json!({})),
                        ),
                    })
                    .collect::<Vec<_>>();
                (calls, json!({"role": "assistant", "content": content}))
            } else {
                let selected: Vec<Value> = response
                    .tool_calls
                    .iter()
                    .take(remaining)
                    .cloned()
                    .collect();
                let calls = selected
                    .iter()
                    .map(|c| ToolCall {
                        id: c["id"].as_str().unwrap_or("").to_owned(),
                        name: c["function"]["name"].as_str().unwrap_or("").to_owned(),
                        arguments: c["function"]["arguments"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("{}")
                            .to_owned(),
                    })
                    .collect::<Vec<_>>();
                (
                    calls,
                    json!({"role": "assistant", "content": response.text, "tool_calls": selected}),
                )
            };
            if calls.is_empty() {
                break;
            }
            let count = calls.len();
            let outputs = self.tools.execute(calls, ctx).await;
            if outputs.is_empty() {
                break;
            }
            executed += count;
            used_tools = true;
            push_message(&mut current, assistant);
            if anthropic {
                let blocks: Vec<Value> = outputs
                    .iter()
                    .map(|o| json!({"type": "tool_result", "tool_use_id": o.call_id, "content": [{"type": "text", "text": o.content}]}))
                    .collect();
                push_message(&mut current, json!({"role": "user", "content": blocks}));
            } else {
                for o in &outputs {
                    push_message(
                        &mut current,
                        json!({"role": "tool", "tool_call_id": o.call_id, "name": o.name, "content": o.content}),
                    );
                }
            }
            response = self.perform(lease, settings, &current).await?;
        }

        let still_wants_tools = if anthropic {
            response
                .anthropic_content
                .iter()
                .any(|b| b["type"] == "tool_use")
        } else {
            !response.tool_calls.is_empty()
        };
        if used_tools && still_wants_tools {
            tracing::warn!(model_id = %lease.model_id, max_calls, "достигнут лимит вызовов MCP-инструментов");
            current.remove("tools");
            current.remove("tool_choice");
            push_message(
                &mut current,
                json!({"role": "user", "content": TOOL_LIMIT_NOTE}),
            );
            response = self.perform(lease, settings, &current).await?;
        }

        if contains_raw_tool_call(&response.text) {
            let raw = extract_raw_tool_calls(&response.text);
            if !raw.is_empty() {
                tracing::warn!(model_id = %lease.model_id, calls = ?raw.iter().map(|c| &c.name).collect::<Vec<_>>(), "модель напечатала tool_call текстом, выполняю");
                let calls = raw
                    .into_iter()
                    .map(|c| ToolCall {
                        id: c.id,
                        name: c.name,
                        arguments: c.arguments,
                    })
                    .collect();
                let outputs = self.tools.execute(calls, ctx).await;
                if !outputs.is_empty() {
                    let results = outputs
                        .iter()
                        .map(|o| {
                            format!(
                                "{}:\n{}",
                                if o.name.is_empty() { "tool" } else { &o.name },
                                o.content
                            )
                        })
                        .collect::<Vec<_>>();
                    let visible = strip_raw_tool_calls(&response.text);
                    let mut fin = completion_params.clone();
                    fin.insert(
                        "messages".into(),
                        current.get("messages").cloned().unwrap_or(json!([])),
                    );
                    fin.remove("tools");
                    fin.remove("tool_choice");
                    push_message(
                        &mut fin,
                        json!({"role": "assistant", "content": if visible.is_empty() { "Я запросил данные через инструмент.".to_owned() } else { visible }}),
                    );
                    push_message(
                        &mut fin,
                        json!({"role": "user", "content": format!(
                            "Результаты MCP-инструментов:\n\n{}\n\nСформулируй обычный ответ пользователю. Не печатай XML, tool_call, function или служебные теги.",
                            results.join("\n\n")
                        )}),
                    );
                    response = self.perform(lease, settings, &fin).await?;
                    current = fin;
                }
            }
        }

        let sent = current
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok((response, sent))
    }

    /// Токены от API, а если API промолчал — локальная оценка (как `_record_usage`).
    fn record_usage(&self, model_id: &str, usage: Usage, messages: &[Value], text: &str) {
        if usage.is_reported() {
            self.usage.record(
                model_id,
                usage.input.unwrap_or(0),
                usage.output.unwrap_or(0),
            );
            return;
        }
        if messages.is_empty() && text.is_empty() {
            tracing::warn!(
                model_id,
                "не удалось учесть токены: нет данных от API и нет текста"
            );
            return;
        }
        let input = count_message_tokens(messages, Some(model_id), self.counter.as_ref()) as u64;
        let output = if text.is_empty() {
            0
        } else {
            self.counter.count(text) as u64
        };
        self.usage.record(model_id, input, output);
    }

    /// Стрим текста ответа (без инструментов). Токены учитываются, когда стрим дочитан.
    pub async fn stream(
        self: &Arc<Self>,
        lease: Arc<Lease>,
        messages: Vec<Value>,
        settings: &Settings,
    ) -> Result<TextStream, LlmError> {
        let params = self.base_params(&lease, messages.clone(), settings);
        let events = match lease.client.stream(&params).await {
            Ok(s) => s,
            Err(e) if e.is_unsupported_param() && has_reasoning_params(&params) => {
                tracing::warn!(model_id = %lease.model_id, error = %e, "reasoning отвергнут в стриме, повтор без него");
                self.disable_reasoning(&lease.model_id, &e);
                lease
                    .client
                    .stream(&strip_reasoning_params(&params))
                    .await?
            }
            Err(e) => return Err(e),
        };

        struct State {
            events: crate::client::EventStream,
            engine: Arc<Engine>,
            lease: Arc<Lease>,
            messages: Vec<Value>,
            text: String,
            usage: Usage,
            finished: bool,
        }
        let state = State {
            events,
            engine: Arc::clone(self),
            lease,
            messages,
            text: String::new(),
            usage: Usage::default(),
            finished: false,
        };
        Ok(Box::pin(futures_util::stream::unfold(
            state,
            |mut st| async move {
                if st.finished {
                    return None;
                }
                loop {
                    match st.events.next().await {
                        Some(Ok(StreamEvent::Delta(d))) => {
                            st.text.push_str(&d);
                            return Some((Ok(d), st));
                        }
                        Some(Ok(StreamEvent::Usage(u))) => st.usage = u,
                        Some(Err(e)) => {
                            st.finished = true;
                            st.lease.record_error();
                            return Some((Err(e), st));
                        }
                        None => {
                            st.engine.record_usage(
                                &st.lease.model_id,
                                st.usage,
                                &st.messages,
                                &st.text,
                            );
                            return None;
                        }
                    }
                }
            },
        )))
    }
}

fn push_message(params: &mut Map<String, Value>, message: Value) {
    match params.get_mut("messages") {
        Some(Value::Array(list)) => list.push(message),
        _ => {
            params.insert("messages".into(), json!([message]));
        }
    }
}
