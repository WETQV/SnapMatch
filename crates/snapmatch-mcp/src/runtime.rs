//! Подключения к MCP-серверам и вызовы инструментов. Порт `mcp_runtime.py` и
//! `_execute_mcp_tool_calls`.
//!
//! В 1.0.x каждый вызов инструмента заново запускал процесс сервера (`npx …` — секунды
//! на каждый вызов). Здесь подключение живёт, пока сервер не остановят, не поменяют
//! его настройки или он сам не упадёт; при падении следующий вызов переподключится.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt as _};
use serde_json::{Map, Value, json};
use snapmatch_core::settings::Settings;
use snapmatch_core::store::mcp::{Actor, summarize_arguments};
use snapmatch_llm::engine::{BoxFuture, RequestContext, ToolCall, ToolHost, ToolOutput};
use tokio::io::AsyncBufReadExt as _;

use crate::config::{Limits, ServerConfig, ToolInfo, Transport, servers};
use crate::select::{ToolRef, allowed_tools};

/// Сколько ждать подключения и списка инструментов (как discovery в 1.0.x).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const STDERR_LINES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpError(pub String);

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for McpError {}

fn err(s: impl Into<String>) -> McpError {
    McpError(s.into())
}

/// Событие для аудита в базе (пишет вызывающая сторона, у неё база).
#[derive(Debug, Clone, PartialEq)]
pub enum AuditEvent {
    Call {
        server: String,
        tool: String,
        actor: Actor,
        /// `completed` / `failed` / `rejected`
        status: &'static str,
        arguments_summary: String,
        result_preview: String,
        error: String,
        duration_ms: i64,
    },
    Denied {
        server: String,
        tool: String,
        actor: Actor,
        reason: String,
    },
    Status {
        server: String,
        status: &'static str,
        details: String,
        tools: usize,
    },
}

pub trait Audit: Send + Sync {
    fn record(&self, event: AuditEvent);
}

/// Аудит в никуда (CLI, тесты).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAudit;

impl Audit for NoAudit {
    fn record(&self, _: AuditEvent) {}
}

/// Что сервер умеет (результат подключения).
#[derive(Debug, Clone, PartialEq)]
pub struct Discovery {
    pub tools: Vec<ToolInfo>,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
}

/// Метаданные для просмотра, в формате `mcp.servers` из Python-версии.
#[derive(Debug, Default)]
pub struct Catalog {
    pub resources: Vec<Value>,
    pub resource_templates: Vec<Value>,
    pub prompts: Vec<Value>,
}

struct Conn {
    service: RunningService<RoleClient, ()>,
    /// С какими настройками подключались: поменяли — переподключаемся.
    config: ServerConfig,
    stderr: Arc<Mutex<VecDeque<String>>>,
}

impl Conn {
    fn stderr_tail(&self) -> String {
        stderr_tail(&self.stderr)
    }
}

fn stderr_tail(buf: &Mutex<VecDeque<String>>) -> String {
    buf.lock()
        .map(|b| b.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
struct Snapshot {
    enabled: bool,
    servers: Vec<ServerConfig>,
    limits: Limits,
    confirm_dangerous: bool,
}

impl Snapshot {
    fn from_settings(s: &Settings) -> Self {
        let confirm_dangerous = s
            .extra
            .get("telegram_menu")
            .and_then(|m| m.get("require_confirm_for_dangerous_actions"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        Self {
            enabled: s.mcp.enabled,
            servers: servers(&s.mcp),
            limits: Limits::from_settings(&s.mcp),
            confirm_dangerous,
        }
    }
}

type Slot = Arc<tokio::sync::Mutex<Option<Arc<Conn>>>>;

/// MCP для движка: какие инструменты показать модели и как их выполнить.
pub struct McpHost {
    snapshot: RwLock<Arc<Snapshot>>,
    slots: Mutex<HashMap<String, Slot>>,
    http: reqwest::Client,
    audit: Arc<dyn Audit>,
    /// Рабочий каталог серверов по умолчанию и база для относительного `cwd`.
    base_dir: PathBuf,
}

impl std::fmt::Debug for McpHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpHost")
            .field("base_dir", &self.base_dir)
            .finish_non_exhaustive()
    }
}

/// Команда похожа на запуск самого SnapMatch (частая ошибка в 1.0.x: указывали snapmatch.exe).
fn launches_snapmatch(s: &ServerConfig) -> bool {
    let name = |p: &str| {
        Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let cmd = name(&s.command);
    let cmd = cmd.trim_end_matches(".exe");
    matches!(cmd, "snapmatch" | "snapmatch-headless")
        || s.args.iter().any(|a| name(a.trim()) == "main.py")
}

fn truncate_chars(s: &str, limit: usize) -> String {
    match s.char_indices().nth(limit) {
        Some((i, _)) => format!("{}\n...[truncated]", &s[..i]),
        None => s.to_owned(),
    }
}

/// Текст результата для модели: структурированный JSON или склеенные текстовые блоки.
fn result_text(r: &rmcp::model::CallToolResult) -> String {
    if let Some(v) = &r.structured_content {
        return v.to_string();
    }
    r.content
        .iter()
        .map(|b| {
            b.as_text().map_or_else(
                || serde_json::to_string(b).unwrap_or_default(),
                |t| t.text.clone(),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn tool_info(t: &rmcp::model::Tool) -> ToolInfo {
    // Подсказки сервера (MCP annotations) точнее догадки по имени.
    let requires_confirmation =
        t.annotations
            .as_ref()
            .and_then(|a| match (a.read_only_hint, a.destructive_hint) {
                (Some(true), _) => Some(false),
                (_, Some(d)) => Some(d),
                _ => None,
            });
    ToolInfo {
        name: t.name.to_string(),
        description: t.description.as_deref().unwrap_or_default().to_owned(),
        input_schema: Value::Object((*t.input_schema).clone()),
        requires_confirmation,
    }
}

impl McpHost {
    pub fn new(
        settings: &Settings,
        http: reqwest::Client,
        audit: Arc<dyn Audit>,
        base_dir: PathBuf,
    ) -> Self {
        Self {
            snapshot: RwLock::new(Arc::new(Snapshot::from_settings(settings))),
            slots: Mutex::default(),
            http,
            audit,
            base_dir,
        }
    }

    fn snap(&self) -> Arc<Snapshot> {
        self.snapshot
            .read()
            .map(|s| Arc::clone(&s))
            .unwrap_or_else(|p| Arc::clone(&p.into_inner()))
    }

    pub fn enabled(&self) -> bool {
        self.snap().enabled
    }

    pub fn limits(&self) -> Limits {
        self.snap().limits
    }

    pub fn servers(&self) -> Vec<ServerConfig> {
        self.snap().servers.clone()
    }

    /// Новые настройки. Подключения к удалённым или выключенным серверам закрываются;
    /// к изменённым — переподключатся при следующем вызове.
    /// Закрытие ненужных подключений идёт в фоне (нужен запущенный tokio).
    pub fn reload(self: &Arc<Self>, settings: &Settings) {
        let snap = Arc::new(Snapshot::from_settings(settings));
        let keep: Vec<String> = if snap.enabled {
            snap.servers
                .iter()
                .filter(|s| s.enabled)
                .map(|s| s.name.clone())
                .collect()
        } else {
            Vec::new()
        };
        if let Ok(mut w) = self.snapshot.write() {
            *w = snap;
        }
        let stale: Vec<String> = self
            .slots
            .lock()
            .map(|m| m.keys().filter(|k| !keep.contains(k)).cloned().collect())
            .unwrap_or_default();
        if stale.is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let host = Arc::clone(self);
            handle.spawn(async move {
                for name in stale {
                    host.stop(&name).await;
                }
            });
        }
    }

    /// Подключает серверы с `auto_start` (в фоне, ошибки — в статус сервера).
    pub fn auto_start(self: &Arc<Self>) {
        let snap = self.snap();
        if !snap.enabled {
            return;
        }
        for s in snap.servers.iter().filter(|s| s.enabled && s.auto_start) {
            let host = Arc::clone(self);
            let name = s.name.clone();
            tokio::spawn(async move {
                if let Err(e) = host.discover(&name).await {
                    tracing::warn!(server = %name, "MCP-сервер не запустился: {e}");
                }
            });
        }
    }

    fn slot(&self, name: &str) -> Slot {
        let mut m = self
            .slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(m.entry(name.to_owned()).or_default())
    }

    fn config_of(&self, name: &str) -> Result<ServerConfig, McpError> {
        self.snap()
            .servers
            .iter()
            .find(|s| s.name == name)
            .cloned()
            .ok_or_else(|| err(format!("MCP-сервер «{name}» не найден в настройках")))
    }

    fn status(&self, server: &str, status: &'static str, details: impl Into<String>, tools: usize) {
        self.audit.record(AuditEvent::Status {
            server: server.to_owned(),
            status,
            details: details.into(),
            tools,
        });
    }

    /// Живое подключение (создаёт или пересоздаёт при необходимости).
    async fn conn(&self, name: &str) -> Result<Arc<Conn>, McpError> {
        let config = self.config_of(name)?;
        let slot = self.slot(name);
        let mut guard = slot.lock().await;
        if let Some(c) = guard.as_ref()
            && c.config.same_launch(&config)
            && !c.service.is_transport_closed()
        {
            return Ok(Arc::clone(c));
        }
        *guard = None;
        let conn = Arc::new(self.connect(config).await?);
        *guard = Some(Arc::clone(&conn));
        Ok(conn)
    }

    async fn connect(&self, s: ServerConfig) -> Result<Conn, McpError> {
        let stderr = Arc::new(Mutex::new(VecDeque::new()));
        let fut = async {
            match s.transport {
                Transport::Stdio => {
                    let (proc, pipe) = self.spawn(&s)?;
                    if let Some(pipe) = pipe {
                        let buf = Arc::clone(&stderr);
                        let name = s.name.clone();
                        tokio::spawn(async move {
                            let mut lines = tokio::io::BufReader::new(pipe).lines();
                            while let Ok(Some(line)) = lines.next_line().await {
                                tracing::debug!(server = %name, "stderr: {line}");
                                if let Ok(mut b) = buf.lock() {
                                    if b.len() == STDERR_LINES {
                                        b.pop_front();
                                    }
                                    b.push_back(line);
                                }
                            }
                        });
                    }
                    ().serve(proc)
                        .await
                        .map_err(|e| err(format!("сервер не ответил на initialize: {e}")))
                }
                Transport::StreamableHttp => {
                    if s.url.is_empty() {
                        return Err(err("не задан URL сервера"));
                    }
                    let t = StreamableHttpClientTransport::with_client(
                        self.http.clone(),
                        StreamableHttpClientTransportConfig::with_uri(s.url.as_str()),
                    );
                    ().serve(t)
                        .await
                        .map_err(|e| err(format!("не удалось подключиться к {}: {e}", s.url)))
                }
                Transport::Sse => Err(err(
                    "транспорт SSE устарел и не поддерживается; укажите streamable_http (обычно тот же адрес с /mcp вместо /sse)",
                )),
                Transport::Other => Err(err("неизвестный транспорт MCP")),
            }
        };
        let service = match tokio::time::timeout(CONNECT_TIMEOUT, fut).await {
            Ok(Ok(service)) => service,
            Ok(Err(e)) => return Err(with_stderr(e, &stderr_tail(&stderr))),
            Err(_) => {
                return Err(with_stderr(
                    err(format!(
                        "сервер не ответил за {} с",
                        CONNECT_TIMEOUT.as_secs()
                    )),
                    &stderr_tail(&stderr),
                ));
            }
        };
        Ok(Conn {
            service,
            config: s,
            stderr,
        })
    }

    fn spawn(
        &self,
        s: &ServerConfig,
    ) -> Result<(TokioChildProcess, Option<tokio::process::ChildStderr>), McpError> {
        if s.command.is_empty() {
            return Err(err("не задана команда запуска сервера"));
        }
        if launches_snapmatch(s) {
            return Err(err(
                "команда похожа на запуск самого SnapMatch; укажите команду MCP-сервера, например node, python или npx и файл/пакет сервера",
            ));
        }
        let mut cmd = rmcp::transport::child_process::which_command(&s.command)
            .unwrap_or_else(|_| tokio::process::Command::new(&s.command));
        cmd.args(&s.args).envs(s.env.iter().map(|(k, v)| (k, v)));
        let cwd = if s.cwd.is_empty() {
            self.base_dir.clone()
        } else {
            self.base_dir.join(&s.cwd)
        };
        cmd.current_dir(cwd);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut wrap = process_wrap::tokio::CommandWrap::from(cmd);
        // Своя группа процессов / job object: при остановке гасим и потомков (npx → node).
        #[cfg(unix)]
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(windows)]
        wrap.wrap(process_wrap::tokio::JobObject);
        TokioChildProcess::builder(wrap)
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| err(format!("не удалось запустить «{}»: {e}", s.command)))
    }

    /// Подключиться и получить список инструментов (кнопка «Обновить инструменты»).
    pub async fn discover(&self, name: &str) -> Result<Discovery, McpError> {
        let result = async {
            let conn = self.conn(name).await?;
            let info = conn.service.peer_info();
            let tools = if info
                .as_ref()
                .is_some_and(|i| i.capabilities.tools.is_none())
            {
                Vec::new()
            } else {
                tokio::time::timeout(CONNECT_TIMEOUT, conn.service.list_all_tools())
                    .await
                    .map_err(|_| err("сервер не прислал список инструментов вовремя"))?
                    .map_err(|e| {
                        with_stderr(
                            err(format!("ошибка списка инструментов: {e}")),
                            &conn.stderr_tail(),
                        )
                    })?
            };
            Ok::<_, McpError>(Discovery {
                tools: tools.iter().map(tool_info).collect(),
                server_name: info
                    .as_ref()
                    .and_then(|i| i.server_info.as_ref().map(|s| s.name.clone())),
                server_version: info
                    .as_ref()
                    .and_then(|i| i.server_info.as_ref().map(|s| s.version.clone())),
            })
        }
        .await;
        match &result {
            Ok(d) => self.status(
                name,
                "discovered",
                format!("tools={}", d.tools.len()),
                d.tools.len(),
            ),
            Err(e) => self.status(name, "failed", e.0.clone(), 0),
        }
        result
    }

    /// Получить только списки. Содержимое ресурсов и промптов не запрашивается.
    pub async fn discover_catalog(&self, name: &str) -> Result<Catalog, McpError> {
        let conn = self.conn(name).await?;
        let Some(info) = conn.service.peer_info() else {
            return Ok(Catalog::default());
        };
        let catalog = async {
            let resources = async {
                if info.capabilities.resources.is_some() {
                    conn.service.list_all_resources().await
                } else {
                    Ok(Vec::new())
                }
            };
            let templates = async {
                if info.capabilities.resources.is_some() {
                    conn.service.list_all_resource_templates().await
                } else {
                    Ok(Vec::new())
                }
            };
            let prompts = async {
                if info.capabilities.prompts.is_some() {
                    conn.service.list_all_prompts().await
                } else {
                    Ok(Vec::new())
                }
            };
            tokio::try_join!(resources, templates, prompts)
        };
        let (resources, templates, prompts) = tokio::time::timeout(CONNECT_TIMEOUT, catalog)
            .await
            .map_err(|_| err("сервер не прислал каталог MCP вовремя"))?
            .map_err(|e| err(format!("ошибка каталога MCP: {e}")))?;
        Ok(Catalog {
            resources: resources
                .into_iter()
                .map(|r| {
                    json!({
                        "name": r.name, "title": r.title, "uri": r.uri,
                        "description": r.description, "mime_type": r.mime_type,
                    })
                })
                .collect(),
            resource_templates: templates
                .into_iter()
                .map(|r| {
                    json!({
                        "name": r.name, "title": r.title, "uri_template": r.uri_template,
                        "description": r.description, "mime_type": r.mime_type,
                    })
                })
                .collect(),
            prompts: prompts
                .into_iter()
                .map(|p| {
                    json!({
                        "name": p.name, "title": p.title, "description": p.description,
                        "arguments": p.arguments.unwrap_or_default(),
                    })
                })
                .collect(),
        })
    }

    /// Закрыть подключение (процесс stdio-сервера завершается вместе с потомками).
    pub async fn stop(&self, name: &str) -> bool {
        let slot = self.slots.lock().ok().and_then(|mut m| m.remove(name));
        let Some(slot) = slot else { return false };
        let conn = slot.lock().await.take();
        let Some(conn) = conn else { return false };
        match Arc::try_unwrap(conn) {
            Ok(c) => {
                let _ = tokio::time::timeout(Duration::from_secs(5), c.service.cancel()).await;
            }
            // Идёт вызов: подключение закроется, когда он закончится.
            Err(shared) => drop(shared),
        }
        self.status(name, "stopped", "", 0);
        true
    }

    pub async fn stop_all(&self) {
        let names: Vec<String> = self
            .slots
            .lock()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for n in names {
            self.stop(&n).await;
        }
    }

    /// Подключён ли сервер сейчас.
    pub async fn is_connected(&self, name: &str) -> bool {
        let slot = self.slots.lock().ok().and_then(|m| m.get(name).cloned());
        match slot {
            Some(s) => s
                .lock()
                .await
                .as_ref()
                .is_some_and(|c| !c.service.is_transport_closed()),
            None => false,
        }
    }

    /// Один вызов инструмента. `Ok` — текст результата (может быть ошибкой самого инструмента:
    /// второй элемент `true`).
    pub async fn call(
        &self,
        server: &str,
        tool: &str,
        args: Map<String, Value>,
    ) -> Result<(String, bool), McpError> {
        let timeout = Duration::from_secs(u64::from(self.limits().tool_timeout_seconds));
        let conn = tokio::time::timeout(timeout, self.conn(server))
            .await
            .map_err(|_| err(format!("сервер не ответил за {} с", timeout.as_secs())))??;
        let params = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
        match tokio::time::timeout(timeout, conn.service.call_tool(params)).await {
            Err(_) => Err(err(format!(
                "инструмент не ответил за {} с",
                timeout.as_secs()
            ))),
            Ok(Err(e)) => Err(with_stderr(
                err(format!("ошибка вызова: {e}")),
                &conn.stderr_tail(),
            )),
            Ok(Ok(r)) => {
                let text = result_text(&r);
                let failed = r.is_error == Some(true) || {
                    let l = text.trim_start().to_lowercase();
                    l.starts_with("error:") || l.starts_with("mcp error:")
                };
                Ok((text, failed))
            }
        }
    }

    fn tools_for(&self, ctx: &RequestContext) -> Vec<ToolRef> {
        let snap = self.snap();
        if !snap.enabled {
            return Vec::new();
        }
        allowed_tools(&snap.servers, ctx)
    }

    async fn execute_one(
        &self,
        call: ToolCall,
        allowed: &[ToolRef],
        index: usize,
        ctx: &RequestContext,
        actor: &Actor,
    ) -> ToolOutput {
        let snap = self.snap();
        let out = |content: String| ToolOutput {
            call_id: call.id.clone(),
            name: call.name.clone(),
            content,
        };
        let deny = |server: &str, tool: &str, reason: &str| {
            self.audit.record(AuditEvent::Denied {
                server: server.into(),
                tool: tool.into(),
                actor: actor.clone(),
                reason: reason.into(),
            });
        };
        if index >= snap.limits.max_tool_calls_per_request as usize {
            deny("", &call.name, "max_tool_calls_per_request exceeded");
            return out("Лимит вызовов инструментов на один запрос исчерпан.".into());
        }
        let candidates: Vec<&ToolRef> = allowed
            .iter()
            .filter(|t| t.function_name() == call.name)
            .collect();
        let [tool] = candidates.as_slice() else {
            deny("", &call.name, "tool not allowed or ambiguous for request");
            return out("Этот инструмент недоступен в данном чате.".into());
        };
        if snap.confirm_dangerous && tool.requires_confirmation {
            deny(
                &tool.server,
                &tool.name,
                "tool requires explicit user confirmation",
            );
            self.audit.record(AuditEvent::Call {
                server: tool.server.clone(),
                tool: tool.name.clone(),
                actor: actor.clone(),
                status: "rejected",
                arguments_summary: String::new(),
                result_preview: String::new(),
                error: "requires confirmation".into(),
                duration_ms: 0,
            });
            return out(
                "Инструмент требует явного подтверждения пользователя и не был выполнен.".into(),
            );
        }
        let args = match serde_json::from_str::<Value>(if call.arguments.trim().is_empty() {
            "{}"
        } else {
            &call.arguments
        }) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let summary = summarize_arguments(&args);
        let started = Instant::now();
        let (text, status, error) = match self.call(&tool.server, &tool.name, args).await {
            Ok((text, false)) => (text, "completed", String::new()),
            Ok((text, true)) => {
                let e: String = text.chars().take(1000).collect();
                (text, "failed", e)
            }
            Err(e) => {
                tracing::warn!(server = %tool.server, tool = %tool.name, "MCP-вызов не удался: {e}");
                (format!("MCP error: {e}"), "failed", e.0)
            }
        };
        let text = truncate_chars(&text, snap.limits.max_tool_result_chars as usize);
        self.audit.record(AuditEvent::Call {
            server: tool.server.clone(),
            tool: tool.name.clone(),
            actor: actor.clone(),
            status,
            arguments_summary: summary,
            result_preview: text.clone(),
            error,
            duration_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
        });
        let _ = ctx;
        out(text)
    }
}

fn with_stderr(e: McpError, tail: &str) -> McpError {
    if tail.trim().is_empty() {
        e
    } else {
        err(format!("{}\nstderr:\n{tail}", e.0))
    }
}

impl ToolHost for McpHost {
    fn openai_tools(&self, ctx: &RequestContext) -> Vec<Value> {
        self.tools_for(ctx)
            .iter()
            .map(ToolRef::openai_schema)
            .collect()
    }

    fn anthropic_tools(&self, ctx: &RequestContext) -> Vec<Value> {
        self.tools_for(ctx)
            .iter()
            .map(ToolRef::anthropic_schema)
            .collect()
    }

    fn max_calls_per_request(&self) -> usize {
        self.limits().max_tool_calls_per_request as usize
    }

    fn execute<'a>(
        &'a self,
        calls: Vec<ToolCall>,
        ctx: &'a RequestContext,
    ) -> BoxFuture<'a, Vec<ToolOutput>> {
        Box::pin(async move {
            let allowed = self.tools_for(ctx);
            let actor = Actor {
                telegram_id: ctx.actor_telegram_id,
                chat_id: ctx.chat_id,
                source_mode: Some(ctx.source_mode.clone()).filter(|s| !s.is_empty()),
            };
            let mut out = Vec::with_capacity(calls.len());
            // По очереди, как в 1.0.x: инструменты могут зависеть от порядка (geocoding → forecast).
            for (i, call) in calls.into_iter().enumerate() {
                out.push(self.execute_one(call, &allowed, i, ctx, &actor).await);
            }
            out
        })
    }
}

/// Записать найденные инструменты в `mcp.servers[i].tools` (как хранит 1.0.x).
/// Явные отметки `requires_confirmation` из настроек сохраняются.
pub fn store_tools(servers: &mut [Value], name: &str, tools: &[ToolInfo]) -> bool {
    let Some(entry) = servers
        .iter_mut()
        .filter_map(Value::as_object_mut)
        .find(|m| m.get("name").and_then(Value::as_str).map(str::trim) == Some(name))
    else {
        return false;
    };
    let old: HashMap<String, Value> = entry
        .get("tools")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    Some((
                        t.get("name")?.as_str()?.to_owned(),
                        t.get("requires_confirmation")?.clone(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let list = tools
        .iter()
        .map(|t| {
            let mut m = Map::new();
            m.insert("name".into(), t.name.clone().into());
            m.insert("description".into(), t.description.clone().into());
            m.insert("input_schema".into(), t.input_schema.clone());
            if let Some(v) = old
                .get(&t.name)
                .cloned()
                .or_else(|| t.requires_confirmation.map(Value::Bool))
            {
                m.insert("requires_confirmation".into(), v);
            }
            Value::Object(m)
        })
        .collect();
    entry.insert("tools".into(), Value::Array(list));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guard_and_truncate() {
        let mut s =
            ServerConfig::from_value(&json!({"name": "x", "command": "C:/apps/SnapMatch.exe"}))
                .unwrap();
        assert!(launches_snapmatch(&s));
        s.command = "python".into();
        s.args = vec!["main.py".into()];
        assert!(launches_snapmatch(&s));
        s.args = vec!["server.py".into()];
        assert!(!launches_snapmatch(&s));
        assert_eq!(truncate_chars("привет", 3), "при\n...[truncated]");
        assert_eq!(truncate_chars("при", 3), "при");
    }

    #[test]
    fn store_tools_keeps_explicit_flags() {
        let mut servers = vec![
            json!({"name": "fs", "tools": [{"name": "write_file", "requires_confirmation": false}]}),
        ];
        let tools = vec![
            ToolInfo {
                name: "write_file".into(),
                description: "d".into(),
                input_schema: json!({}),
                requires_confirmation: Some(true),
            },
            ToolInfo {
                name: "read_file".into(),
                description: String::new(),
                input_schema: json!({}),
                requires_confirmation: None,
            },
        ];
        assert!(store_tools(&mut servers, "fs", &tools));
        assert_eq!(
            servers[0]["tools"][0]["requires_confirmation"],
            json!(false)
        );
        assert!(
            servers[0]["tools"][1]
                .get("requires_confirmation")
                .is_none()
        );
        assert!(!store_tools(&mut servers, "nope", &tools));
    }
}
