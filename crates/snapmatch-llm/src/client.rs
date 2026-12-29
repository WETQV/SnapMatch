//! HTTP-клиент модели: OpenAI Chat Completions и Anthropic Messages, обычный запрос и SSE-стрим.
//! Порт `AiohttpOpenAIClient` / `AiohttpAnthropicClient` с исправлениями:
//! - температура не возвращается в запрос, если сборщик её убрал (Anthropic + thinking);
//! - кэш-токены Anthropic попадают в учёт;
//! - стрим повторяется только до первого фрагмента, а не дублирует уже показанный текст;
//! - 4xx (кроме 429) не повторяются впустую.

use std::pin::Pin;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::{Map, Value, json};
use snapmatch_core::secret::Secret;
use snapmatch_core::settings::{ApiType, ModelConfig};

use crate::anthropic_format::to_anthropic;
use crate::provider::{BadBaseUrl, Provider, is_local_url, parse_base_url};
use crate::usage::Usage;

const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error(transparent)]
    BadUrl(#[from] BadBaseUrl),
    #[error("внешние API моделей должны работать по https:// ({0})")]
    InsecureExternal(String),
    #[error("API вернул {status}: {body}")]
    Api { status: u16, body: String },
    #[error("ошибка соединения: {0}")]
    Network(#[from] reqwest::Error),
    #[error("неожиданный ответ API: {0}")]
    Decode(String),
}

impl LlmError {
    /// Сервер не понял параметр (как проверка по тексту ошибки в 1.0.x).
    pub fn is_unsupported_param(&self) -> bool {
        let text = self.to_string().to_lowercase();
        [
            "unexpected keyword",
            "unrecognized",
            "unsupported",
            "unknown parameter",
        ]
        .iter()
        .any(|k| text.contains(k))
    }

    fn is_retryable(&self, provider: Provider) -> bool {
        match self {
            Self::Network(e) => !is_tls_error(e),
            Self::Api { status, body } => {
                *status == 429
                    || *status >= 500
                    || (provider == Provider::Chutes
                        && *status == 404
                        && body.contains("No matching cord"))
            }
            _ => false,
        }
    }
}

fn is_tls_error(e: &reqwest::Error) -> bool {
    let mut source: Option<&dyn std::error::Error> = Some(e);
    while let Some(err) = source {
        let text = err.to_string().to_lowercase();
        if text.contains("certificate") || text.contains("tls") {
            return true;
        }
        source = err.source();
    }
    false
}

/// Общий HTTP-пул для всех моделей.
pub fn http_client() -> Result<reqwest::Client, LlmError> {
    install_crypto_provider();
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(120))
        .pool_idle_timeout(Duration::from_secs(90))
        .user_agent(concat!("SnapMatch/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

fn install_crypto_provider() {
    // Повторная установка возвращает Err — значит провайдер уже есть, это нормально.
    #[expect(
        deprecated,
        reason = "rustls 0.23: сохраняем ring для совместимости сборок Android и Windows"
    )]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Ответ модели в общем виде.
#[derive(Debug, Clone, Default)]
pub struct Completion {
    pub text: String,
    /// Вызовы инструментов в формате OpenAI (`[{id, type, function: {name, arguments}}]`).
    pub tool_calls: Vec<Value>,
    /// Блоки `content` Anthropic как есть (нужны для `tool_use` / `tool_result`).
    pub anthropic_content: Vec<Value>,
    pub usage: Usage,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Delta(String),
    Usage(Usage),
}

pub type EventStream = Pin<Box<dyn Stream<Item = Result<StreamEvent, LlmError>> + Send>>;

#[derive(Debug, Clone)]
pub struct ModelClient {
    http: reqwest::Client,
    base_url: String,
    api_key: Secret,
    api_type: ApiType,
    provider: Provider,
}

impl ModelClient {
    pub fn new(http: reqwest::Client, model: &ModelConfig) -> Result<Self, LlmError> {
        let url = parse_base_url(&model.base_url)?;
        let local = is_local_url(&model.base_url)?;
        if !local && url.scheme() != "https" {
            return Err(LlmError::InsecureExternal(model.base_url.clone()));
        }
        let provider = Provider::detect(&model.base_url, model.api_type);
        let mut base_url = model.base_url.trim().trim_end_matches('/').to_owned();
        if provider == Provider::Chutes && !base_url.ends_with("/v1") {
            base_url.push_str("/v1");
        }
        Ok(Self {
            http,
            base_url,
            api_key: model.api_key.clone(),
            api_type: model.api_type,
            provider,
        })
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn is_anthropic(&self) -> bool {
        self.api_type == ApiType::Anthropic
    }

    fn max_attempts(&self) -> u32 {
        if self.provider == Provider::Chutes {
            12
        } else {
            3
        }
    }

    fn endpoint(&self) -> String {
        if self.is_anthropic() {
            if self.base_url.ends_with("/v1") {
                format!("{}/messages", self.base_url)
            } else {
                format!("{}/v1/messages", self.base_url)
            }
        } else if self.base_url.ends_with("/chat/completions") {
            self.base_url.clone()
        } else {
            format!("{}/chat/completions", self.base_url)
        }
    }

    fn headers(&self) -> HeaderMap {
        let mut h = HeaderMap::new();
        let key = self.api_key.expose();
        if self.is_anthropic() {
            if let Ok(v) = HeaderValue::from_str(key) {
                h.insert("x-api-key", v);
            }
            h.insert(
                "anthropic-version",
                HeaderValue::from_static(ANTHROPIC_VERSION),
            );
        } else if !key.is_empty()
            && let Ok(mut v) = HeaderValue::from_str(&format!("Bearer {key}"))
        {
            v.set_sensitive(true);
            h.insert(reqwest::header::AUTHORIZATION, v);
        }
        h
    }

    /// Тело запроса в формате нужного API. `params` — результат [`crate::request::build_request_params`].
    fn body(&self, params: &Map<String, Value>, stream: bool) -> Value {
        if !self.is_anthropic() {
            let mut body: Map<String, Value> = params
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if stream {
                body.insert("stream".into(), json!(true));
                if self.provider.streams_usage() {
                    body.insert("stream_options".into(), json!({"include_usage": true}));
                }
            }
            return Value::Object(body);
        }
        let messages = params
            .get("messages")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let (system, messages) = to_anthropic(messages);
        let max_tokens = params
            .get("max_tokens")
            .and_then(Value::as_i64)
            .filter(|n| *n > 0)
            .unwrap_or(4096);
        let mut body = Map::new();
        body.insert(
            "model".into(),
            params.get("model").cloned().unwrap_or(json!("")),
        );
        body.insert("messages".into(), Value::Array(messages));
        body.insert("max_tokens".into(), json!(max_tokens));
        if !system.is_empty() {
            body.insert("system".into(), json!(system));
        }
        for key in [
            "temperature",
            "top_p",
            "thinking",
            "output_config",
            "tools",
            "tool_choice",
        ] {
            if let Some(v) = params.get(key).filter(|v| !v.is_null()) {
                body.insert(key.into(), v.clone());
            }
        }
        if stream {
            body.insert("stream".into(), json!(true));
        }
        Value::Object(body)
    }

    async fn send(&self, body: &Value) -> Result<reqwest::Response, LlmError> {
        let response = self
            .http
            .post(self.endpoint())
            .headers(self.headers())
            .json(body)
            .send()
            .await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let body = response.text().await.unwrap_or_default();
        Err(LlmError::Api {
            status: status.as_u16(),
            body,
        })
    }

    /// Отправка с повторами: сеть, 429, 5xx; у Chutes ещё «No matching cord».
    async fn send_with_retry(&self, body: &Value) -> Result<reqwest::Response, LlmError> {
        let attempts = self.max_attempts();
        let mut attempt = 0;
        loop {
            match self.send(body).await {
                Ok(r) => return Ok(r),
                Err(e) if attempt + 1 < attempts && e.is_retryable(self.provider) => {
                    let wait = backoff(self.provider, attempt);
                    tracing::warn!(base_url = %self.base_url, attempt = attempt + 1, attempts, error = %e, "повтор запроса через {:.1} с", wait.as_secs_f32());
                    tokio::time::sleep(wait).await;
                    attempt += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub async fn complete(&self, params: &Map<String, Value>) -> Result<Completion, LlmError> {
        let body = self.body(params, false);
        let response = tokio::time::timeout(Duration::from_secs(300), async {
            let r = self.send_with_retry(&body).await?;
            r.json::<Value>().await.map_err(LlmError::from)
        })
        .await
        .map_err(|_| LlmError::Decode("ответ не получен за 300 с".into()))??;
        Ok(if self.is_anthropic() {
            parse_anthropic(&response)
        } else {
            parse_openai(&response, self.provider)
        })
    }

    /// SSE-стрим текста. Повторы возможны только до первого байта ответа.
    pub async fn stream(&self, params: &Map<String, Value>) -> Result<EventStream, LlmError> {
        let body = self.body(params, true);
        let response = self.send_with_retry(&body).await?;
        let anthropic = self.is_anthropic();
        let provider = self.provider;
        let lines = sse_data_lines(response.bytes_stream());
        let state = std::sync::Mutex::new(Usage::default());
        let events = lines
            .take_while(|line| futures_util::future::ready(!matches!(line, Ok(l) if l == "[DONE]")))
            .flat_map(move |line| {
                let events: Vec<Result<StreamEvent, LlmError>> = match line {
                    Err(e) => vec![Err(e)],
                    Ok(payload) => match serde_json::from_str::<Value>(&payload) {
                        Ok(chunk) if anthropic => anthropic_event(&chunk, &state)
                            .into_iter()
                            .map(Ok)
                            .collect(),
                        Ok(chunk) => openai_events(&chunk, provider)
                            .into_iter()
                            .map(Ok)
                            .collect(),
                        Err(_) => Vec::new(),
                    },
                };
                futures_util::stream::iter(events)
            });
        Ok(Box::pin(events))
    }
}

fn backoff(provider: Provider, attempt: u32) -> Duration {
    if provider != Provider::Chutes {
        return Duration::from_secs(1);
    }
    let jitter = f64::from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos())
            % 400,
    ) / 1000.0
        + 0.1;
    Duration::from_secs_f64(
        (1.5_f64.powi(i32::try_from(attempt).unwrap_or(i32::MAX)) + jitter).min(10.0),
    )
}

fn parse_openai(data: &Value, provider: Provider) -> Completion {
    let message = &data["choices"][0]["message"];
    let usage_value = data.get("usage").filter(|u| u.is_object()).unwrap_or(data);
    Completion {
        text: message["content"].as_str().unwrap_or("").trim().to_owned(),
        tool_calls: message["tool_calls"]
            .as_array()
            .map(|a| a.iter().filter(|c| c.is_object()).cloned().collect())
            .unwrap_or_default(),
        anthropic_content: Vec::new(),
        usage: Usage::from_json(usage_value, Some(provider)),
    }
}

fn parse_anthropic(data: &Value) -> Completion {
    let blocks = data["content"].as_array().cloned().unwrap_or_default();
    let text = blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .map(|b| b["text"].as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    Completion {
        text: text.trim().to_owned(),
        tool_calls: Vec::new(),
        anthropic_content: blocks,
        usage: Usage::from_json(&data["usage"], Some(Provider::Anthropic)),
    }
}

/// Один чанк может нести и текст, и usage (некоторые серверы шлют usage в каждом чанке).
fn openai_events(chunk: &Value, provider: Provider) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    if let Some(text) = chunk["choices"][0]["delta"]["content"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        events.push(StreamEvent::Delta(text.to_owned()));
    }
    if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
        let u = Usage::from_json(usage, Some(provider));
        if u.is_reported() {
            events.push(StreamEvent::Usage(u));
        }
    }
    events
}

/// Anthropic присылает вход в `message_start`, выход нарастающим итогом в `message_delta`.
fn anthropic_event(chunk: &Value, state: &std::sync::Mutex<Usage>) -> Option<StreamEvent> {
    match chunk["type"].as_str()? {
        "content_block_delta" if chunk["delta"]["type"] == "text_delta" => chunk["delta"]["text"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| StreamEvent::Delta(s.to_owned())),
        "message_start" => {
            let u = Usage::from_json(&chunk["message"]["usage"], Some(Provider::Anthropic));
            if let Ok(mut s) = state.lock() {
                s.input = u.input;
            }
            None
        }
        "message_delta" => {
            let out = chunk["usage"]["output_tokens"].as_u64();
            let mut s = state.lock().ok()?;
            s.output = out.or(s.output);
            s.total = Some(s.input.unwrap_or(0) + s.output.unwrap_or(0));
            Some(StreamEvent::Usage(*s))
        }
        _ => None,
    }
}

/// Строки `data: …` из SSE-потока. Байты копятся до перевода строки, поэтому UTF-8,
/// разрезанный между чанками, не портится.
fn sse_data_lines(
    bytes: impl Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> impl Stream<Item = Result<String, LlmError>> + Send {
    futures_util::stream::unfold(
        (Box::pin(bytes), Vec::<u8>::new(), false),
        |(mut bytes, mut buf, mut done)| async move {
            loop {
                if let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&line);
                    let line = line.trim_end_matches(['\n', '\r']);
                    if let Some(payload) = line.strip_prefix("data:") {
                        return Some((Ok(payload.trim().to_owned()), (bytes, buf, done)));
                    }
                    continue;
                }
                if done {
                    if buf.is_empty() {
                        return None;
                    }
                    buf.push(b'\n');
                    continue;
                }
                match bytes.next().await {
                    Some(Ok(chunk)) => buf.extend_from_slice(&chunk),
                    Some(Err(e)) => return Some((Err(LlmError::Network(e)), (bytes, buf, true))),
                    None => done = true,
                }
            }
        },
    )
}
