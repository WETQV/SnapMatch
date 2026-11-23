//! Раздел «MCP»: серверы (добавить, изменить, подключить, остановить), инструменты
//! и подтверждения, права, лимиты, вызовы и отказы.
//!
//! Пока бот работает, подключения держит его MCP-хост. Когда бот остановлен, окно
//! подключается своим хостом (чтобы получить список инструментов); при запуске бота
//! этот хост закрывает свои процессы.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use snapmatch_core::settings::Settings;
use snapmatch_core::store::mcp::{self as store, CallRow, DenialRow, ServerStatus};
use snapmatch_mcp::config::{ServerConfig, Transport};
use snapmatch_mcp::select::requires_confirmation;
use snapmatch_mcp::{Audit, AuditEvent, McpHost};
use tauri::State;

use super::{App, Bot, edit_settings, lock, read_settings};
use crate::chats::with_db;

/// Хост окна, пока бот остановлен.
#[derive(Default)]
pub struct IdleHost(Mutex<Option<Arc<McpHost>>>);

/// Аудит хоста окна: статусы серверов в ту же базу, отдельным потоком.
struct IdleAudit {
    db: PathBuf,
}

impl Audit for IdleAudit {
    fn record(&self, event: AuditEvent) {
        let AuditEvent::Status {
            server,
            status,
            details,
            tools,
        } = event
        else {
            return;
        };
        let path = self.db.clone();
        std::thread::spawn(move || {
            if let Ok((c, _)) = snapmatch_core::db::open(&path)
                && let Err(e) = store::upsert_server_status(&c, &server, status, &details, tools)
            {
                tracing::warn!(error = %e, "статус MCP-сервера не записан");
            }
        });
    }
}

fn host(app: &App, idle: &IdleHost) -> Result<Arc<McpHost>, String> {
    if let Bot::Running(rt) = &*lock(app) {
        return Ok(Arc::clone(&rt.mcp));
    }
    let s = read_settings(&app.dir).ok_or("Настройки не прочитаны.")?;
    let mut slot = idle
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(h) = slot.as_ref() {
        h.reload(&s);
        return Ok(Arc::clone(h));
    }
    let http = snapmatch_llm::client::http_client().map_err(|e| e.to_string())?;
    let audit = Arc::new(IdleAudit {
        db: app.dir.resolve_relative(&s.database_path),
    });
    let h = Arc::new(McpHost::new(&s, http, audit, app.dir.root().to_path_buf()));
    *slot = Some(Arc::clone(&h));
    Ok(h)
}

/// Перед запуском бота: процессы окна закрываются, подключения переходят к боту.
pub async fn release_idle(idle: &IdleHost) {
    let h = idle
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(h) = h {
        h.stop_all().await;
    }
}

const SECRET_MARKERS: [&str; 5] = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASS"];

fn is_secret(name: &str) -> bool {
    let up = name.to_uppercase();
    SECRET_MARKERS.iter().any(|m| up.contains(m))
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvVar {
    name: String,
    /// Для секретов — пусто: значение не уходит в окно.
    value: String,
    secret: bool,
    set: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolView {
    name: String,
    description: String,
    confirm: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccessView {
    admin: bool,
    private: bool,
    group: bool,
    secretary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerView {
    index: usize,
    name: String,
    enabled: bool,
    /// `stdio` / `streamable_http` / `sse` / другое.
    transport: String,
    command: String,
    args: Vec<String>,
    cwd: String,
    url: String,
    env: Vec<EnvVar>,
    auto_start: bool,
    access: AccessView,
    description: String,
    tools: Vec<ToolView>,
    resources: Vec<Value>,
    resource_templates: Vec<Value>,
    prompts: Vec<Value>,
    connected: bool,
    status: Option<ServerStatus>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpView {
    enabled: bool,
    timeout: u32,
    max_calls: u32,
    max_chars: u32,
    servers: Vec<ServerView>,
    calls: Vec<CallRow>,
    denials: Vec<DenialRow>,
    running: bool,
}

fn transport_key(t: Transport) -> &'static str {
    match t {
        Transport::Stdio => "stdio",
        Transport::StreamableHttp => "streamable_http",
        Transport::Sse => "sse",
        Transport::Other => "other",
    }
}

async fn view(app: &App, idle: &IdleHost) -> Result<McpView, String> {
    let s = read_settings(&app.dir).unwrap_or_default();
    let h = host(app, idle).ok();
    let (statuses, calls, denials) = with_db(app, |c| {
        Ok((
            store::server_statuses(c)?,
            store::recent_calls(c, 20)?,
            store::recent_denials(c, 20)?,
        ))
    })
    .await?;
    let mut servers = Vec::new();
    for (index, raw) in s.mcp.servers.iter().enumerate() {
        let Some(cfg) = ServerConfig::from_value(raw) else {
            continue;
        };
        let connected = match &h {
            Some(h) if !cfg.name.is_empty() => h.is_connected(&cfg.name).await,
            _ => false,
        };
        let catalog = |key: &str| {
            raw.get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        servers.push(ServerView {
            index,
            enabled: cfg.enabled,
            transport: transport_key(cfg.transport).into(),
            command: cfg.command.clone(),
            args: cfg.args.clone(),
            cwd: cfg.cwd.clone(),
            url: cfg.url.clone(),
            env: cfg
                .env
                .iter()
                .map(|(k, v)| {
                    let secret = is_secret(k);
                    EnvVar {
                        name: k.clone(),
                        value: if secret { String::new() } else { v.clone() },
                        secret,
                        set: !v.is_empty(),
                    }
                })
                .collect(),
            auto_start: cfg.auto_start,
            access: AccessView {
                admin: cfg.access.admin,
                private: cfg.access.private,
                group: cfg.access.group,
                secretary: cfg.access.secretary,
            },
            description: cfg.description.clone(),
            resources: catalog("resources"),
            resource_templates: catalog("resource_templates"),
            prompts: catalog("prompts"),
            tools: cfg
                .tools
                .iter()
                .map(|t| ToolView {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    confirm: requires_confirmation(&t.name, t.requires_confirmation),
                })
                .collect(),
            connected,
            status: statuses.iter().find(|st| st.server == cfg.name).cloned(),
            name: cfg.name,
        });
    }
    Ok(McpView {
        enabled: s.mcp.enabled,
        timeout: s.mcp.limits.tool_timeout_seconds,
        max_calls: s.mcp.limits.max_tool_calls_per_request,
        max_chars: s.mcp.limits.max_tool_result_chars,
        servers,
        calls,
        denials,
        running: matches!(&*lock(app), Bot::Running(_)),
    })
}

#[tauri::command]
pub async fn mcp(app: State<'_, App>, idle: State<'_, IdleHost>) -> Result<McpView, String> {
    view(&app, &idle).await
}

#[tauri::command]
pub async fn set_mcp(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
    enabled: Option<bool>,
    timeout: Option<u32>,
    max_calls: Option<u32>,
    max_chars: Option<u32>,
) -> Result<McpView, String> {
    edit_settings(&app, |s| {
        if let Some(v) = enabled {
            s.mcp.enabled = v;
        }
        if let Some(v) = timeout {
            s.mcp.limits.tool_timeout_seconds = v.clamp(1, 600);
        }
        if let Some(v) = max_calls {
            s.mcp.limits.max_tool_calls_per_request = v.clamp(1, 50);
        }
        if let Some(v) = max_chars {
            s.mcp.limits.max_tool_result_chars = v.clamp(500, 200_000);
        }
    })?;
    sync_bot(&app);
    view(&app, &idle).await
}

/// Работающий бот получает новый список серверов (правила доступа, инструменты).
fn sync_bot(app: &App) {
    if let Bot::Running(rt) = &*lock(app) {
        rt.mcp.reload(&rt.settings());
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct EnvInput {
    name: String,
    /// `None` — оставить прежнее значение (секреты не уходят в окно).
    value: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerInput {
    name: String,
    enabled: bool,
    transport: String,
    command: String,
    args: Vec<String>,
    cwd: String,
    url: String,
    env: Vec<EnvInput>,
    auto_start: bool,
    admin: bool,
    private: bool,
    group: bool,
    secretary: bool,
    description: String,
}

fn validate(input: &ServerInput, others: &[String]) -> Result<(), String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err("Дай серверу короткое название латиницей, например weather.".into());
    }
    if name.contains("__")
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return Err("В названии только буквы, цифры, «-» и «_» (без двойного «__»): из него собираются имена инструментов.".into());
    }
    if others.iter().any(|o| o == name) {
        return Err(format!("Сервер «{name}» уже есть."));
    }
    match input.transport.as_str() {
        "stdio" if input.command.trim().is_empty() => {
            Err("Укажи команду запуска: например node, python или npx.".into())
        }
        "streamable_http" if !input.url.trim().starts_with("http") => {
            Err("Укажи адрес сервера, начинающийся с http:// или https://.".into())
        }
        "stdio" | "streamable_http" => Ok(()),
        _ => Err("Поддерживаются запуск процессом (stdio) и streamable HTTP.".into()),
    }
}

#[tauri::command]
pub async fn save_server(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
    index: Option<usize>,
    server: ServerInput,
) -> Result<McpView, String> {
    let s = read_settings(&app.dir).unwrap_or_default();
    let others: Vec<String> = s
        .mcp
        .servers
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != index)
        .filter_map(|(_, v)| {
            v.get("name")
                .and_then(Value::as_str)
                .map(|n| n.trim().to_owned())
        })
        .collect();
    validate(&server, &others)?;
    edit_settings(&app, |s: &mut Settings| {
        let old = index
            .and_then(|i| s.mcp.servers.get(i))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let old_env = old
            .get("env")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut env = Map::new();
        for e in &server.env {
            let name = e.name.trim();
            if name.is_empty() {
                continue;
            }
            let value = match &e.value {
                Some(v) => Value::String(v.clone()),
                None => old_env
                    .get(name)
                    .cloned()
                    .unwrap_or(Value::String(String::new())),
            };
            env.insert(name.to_owned(), value);
        }
        // Неизвестные поля (resources, prompts, tools…) сохраняются как были.
        let mut obj = old;
        obj.insert("name".into(), json!(server.name.trim()));
        obj.insert("enabled".into(), json!(server.enabled));
        obj.insert("transport".into(), json!(server.transport));
        obj.insert("command".into(), json!(server.command.trim()));
        obj.insert(
            "args".into(),
            json!(
                server
                    .args
                    .iter()
                    .map(|a| a.trim())
                    .filter(|a| !a.is_empty())
                    .collect::<Vec<_>>()
            ),
        );
        obj.insert("cwd".into(), json!(server.cwd.trim()));
        obj.insert("url".into(), json!(server.url.trim()));
        obj.insert("env".into(), Value::Object(env));
        obj.insert("auto_start".into(), json!(server.auto_start));
        obj.insert(
            "access".into(),
            json!({"admin": server.admin, "private": server.private, "group": server.group, "secretary": server.secretary}),
        );
        obj.insert("description".into(), json!(server.description.trim()));
        match index.filter(|i| *i < s.mcp.servers.len()) {
            Some(i) => s.mcp.servers[i] = Value::Object(obj),
            None => s.mcp.servers.push(Value::Object(obj)),
        }
    })?;
    sync_bot(&app);
    view(&app, &idle).await
}

/// Путь к примеру-калькулятору: лежит рядом с программой (в сборке и при разработке).
fn calc_example_path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(format!(
        "snapmatch-calc-mcp{}",
        std::env::consts::EXE_SUFFIX
    ));
    path.exists().then_some(path)
}

/// Добавить пример MCP-сервера: калькулятор (snapmatch-calc-mcp рядом с программой).
#[tauri::command]
pub async fn add_calc_example(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
) -> Result<McpView, String> {
    let path = calc_example_path().ok_or(
        "Калькулятор не найден рядом с программой. При сборке из исходников: cargo build -p snapmatch-calc-mcp.",
    )?;
    let s = read_settings(&app.dir).unwrap_or_default();
    let taken = |n: &str| {
        s.mcp
            .servers
            .iter()
            .any(|v| v.get("name").and_then(Value::as_str).map(str::trim) == Some(n))
    };
    let name = ["calc", "calc-example", "calc-2", "calc-3"]
        .into_iter()
        .find(|n| !taken(n))
        .ok_or("Пример уже добавлен.")?;
    let command = path.display().to_string();
    edit_settings(&app, move |s: &mut Settings| {
        s.mcp.servers.push(json!({
            "name": name,
            "enabled": true,
            "transport": "stdio",
            "command": command,
            "args": [],
            "cwd": "",
            "url": "",
            "env": {},
            "auto_start": true,
            "access": {"admin": true, "private": true, "group": true, "secretary": false},
            "description": "Пример: калькулятор. Считает арифметические выражения.",
            "tools": []
        }));
    })?;
    sync_bot(&app);
    view(&app, &idle).await
}

fn server_name(app: &App, index: usize) -> Result<String, String> {
    read_settings(&app.dir)
        .and_then(|s| {
            s.mcp
                .servers
                .get(index)
                .and_then(|v| v.get("name"))
                .and_then(Value::as_str)
                .map(|n| n.trim().to_owned())
        })
        .ok_or_else(|| "Сервер не найден.".into())
}

#[tauri::command]
pub async fn delete_server(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
    index: usize,
) -> Result<McpView, String> {
    let name = server_name(&app, index)?;
    if let Ok(h) = host(&app, &idle) {
        h.stop(&name).await;
    }
    edit_settings(&app, |s| {
        if index < s.mcp.servers.len() {
            s.mcp.servers.remove(index);
        }
    })?;
    sync_bot(&app);
    view(&app, &idle).await
}

/// Подключиться (заново) и обновить список инструментов в настройках.
#[tauri::command]
pub async fn connect_server(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
    index: usize,
) -> Result<McpView, String> {
    let name = server_name(&app, index)?;
    let h = host(&app, &idle)?;
    h.stop(&name).await;
    let d = h.discover(&name).await.map_err(|e| e.to_string())?;
    let catalog = h.discover_catalog(&name).await;
    let n = d.tools.len();
    edit_settings(&app, |s| {
        snapmatch_mcp::runtime::store_tools(&mut s.mcp.servers, &name, &d.tools);
        if let Ok(catalog) = catalog.as_ref()
            && let Some(entry) = s
                .mcp
                .servers
                .iter_mut()
                .filter_map(Value::as_object_mut)
                .find(|m| m.get("name").and_then(Value::as_str).map(str::trim) == Some(&name))
        {
            entry.insert("resources".into(), Value::Array(catalog.resources.clone()));
            entry.insert(
                "resource_templates".into(),
                Value::Array(catalog.resource_templates.clone()),
            );
            entry.insert("prompts".into(), Value::Array(catalog.prompts.clone()));
        }
    })?;
    sync_bot(&app);
    tracing::info!(server = %name, tools = n, "MCP-сервер подключён из окна");
    if let Err(e) = catalog {
        tracing::warn!(server = %name, error = %e, "каталог MCP не обновился");
    }
    view(&app, &idle).await
}

#[tauri::command]
pub async fn stop_server(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
    index: usize,
) -> Result<McpView, String> {
    let name = server_name(&app, index)?;
    host(&app, &idle)?.stop(&name).await;
    view(&app, &idle).await
}

#[tauri::command]
pub async fn set_tool_confirm(
    app: State<'_, App>,
    idle: State<'_, IdleHost>,
    index: usize,
    tool: String,
    confirm: bool,
) -> Result<McpView, String> {
    edit_settings(&app, |s| {
        if let Some(list) = s
            .mcp
            .servers
            .get_mut(index)
            .and_then(|v| v.get_mut("tools"))
            .and_then(Value::as_array_mut)
            && let Some(t) = list.iter_mut().filter_map(Value::as_object_mut).find(|t| {
                t.get("name").and_then(Value::as_str).map(str::trim) == Some(tool.as_str())
            })
        {
            t.insert("requires_confirmation".into(), Value::Bool(confirm));
        }
    })?;
    sync_bot(&app);
    view(&app, &idle).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, transport: &str) -> ServerInput {
        ServerInput {
            name: name.into(),
            enabled: true,
            transport: transport.into(),
            command: "npx".into(),
            args: vec![],
            cwd: String::new(),
            url: String::new(),
            env: vec![],
            auto_start: false,
            admin: true,
            private: false,
            group: false,
            secretary: false,
            description: String::new(),
        }
    }

    #[test]
    fn validation() {
        assert!(validate(&input("weather", "stdio"), &[]).is_ok());
        assert!(validate(&input("", "stdio"), &[]).is_err());
        assert!(validate(&input("a__b", "stdio"), &[]).is_err());
        assert!(validate(&input("с пробелом", "stdio"), &[]).is_err());
        assert!(validate(&input("weather", "stdio"), &["weather".into()]).is_err());
        assert!(
            validate(&input("web", "streamable_http"), &[]).is_err(),
            "без адреса"
        );
        assert!(validate(&input("old", "sse"), &[]).is_err());
        assert!(is_secret("API_KEY") && is_secret("github_token") && !is_secret("REGION"));
    }
}
