//! Описание MCP-сервера из настроек (`mcp.servers[]`). Порт `normalize_server_config`.

use serde_json::{Map, Value};
use snapmatch_core::settings::McpSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Stdio,
    StreamableHttp,
    /// Устаревший транспорт MCP; в Rust SDK его нет — сервер помечается как неподдерживаемый.
    Sse,
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Access {
    pub admin: bool,
    pub private: bool,
    pub group: bool,
    pub secretary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    /// Явная отметка из настроек; `None` — решает правило по имени.
    pub requires_confirmation: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub enabled: bool,
    pub transport: Transport,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub url: String,
    pub env: Vec<(String, String)>,
    pub auto_start: bool,
    pub access: Access,
    pub description: String,
    /// Инструменты, найденные при последнем подключении (хранятся в конфиге, как в 1.0.x).
    pub tools: Vec<ToolInfo>,
}

fn s(v: &Map<String, Value>, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.trim().to_owned(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn b(v: &Map<String, Value>, k: &str, default: bool) -> bool {
    match v.get(k) {
        Some(Value::Bool(x)) => *x,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(x)) => !x.is_empty(),
        Some(Value::Null) => false,
        Some(_) => true,
        None => default,
    }
}

const SENSITIVE_ENV: &[&str] = &["KEY", "TOKEN", "SECRET", "PASSWORD", "PASS"];

impl ServerConfig {
    /// Те же процесс/адрес: смена прав или списка инструментов не требует переподключения.
    pub fn same_launch(&self, other: &Self) -> bool {
        (
            self.transport,
            &self.command,
            &self.args,
            &self.cwd,
            &self.url,
            &self.env,
        ) == (
            other.transport,
            &other.command,
            &other.args,
            &other.cwd,
            &other.url,
            &other.env,
        )
    }

    /// Переменные окружения для показа: секреты скрыты (`mask_env` из 1.0.x).
    pub fn masked_env(&self) -> Vec<(String, String)> {
        self.env
            .iter()
            .map(|(k, v)| {
                let secret = SENSITIVE_ENV.iter().any(|m| k.to_uppercase().contains(m));
                (
                    k.clone(),
                    if secret {
                        if v.is_empty() {
                            String::new()
                        } else {
                            "********".into()
                        }
                    } else {
                        v.clone()
                    },
                )
            })
            .collect()
    }

    pub fn from_value(v: &Value) -> Option<Self> {
        let m = v.as_object()?;
        let transport = match s(m, "transport").as_str() {
            "" | "stdio" => Transport::Stdio,
            "streamable_http" | "streamable-http" | "http" => Transport::StreamableHttp,
            "sse" => Transport::Sse,
            _ => Transport::Other,
        };
        let args = match m.get("args") {
            Some(Value::String(x)) => x
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        let env = m
            .get("env")
            .and_then(Value::as_object)
            .map(|e| {
                e.iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let acc = m
            .get("access")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let tools = m
            .get("tools")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_object)
                    .map(|t| ToolInfo {
                        name: s(t, "name"),
                        description: s(t, "description"),
                        input_schema: t
                            .get("input_schema")
                            .cloned()
                            .filter(Value::is_object)
                            .unwrap_or_else(|| serde_json::json!({})),
                        requires_confirmation: t
                            .contains_key("requires_confirmation")
                            .then(|| b(t, "requires_confirmation", false)),
                    })
                    .filter(|t| !t.name.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            name: s(m, "name"),
            enabled: b(m, "enabled", false),
            transport,
            command: s(m, "command"),
            args,
            cwd: s(m, "cwd"),
            url: s(m, "url"),
            env,
            auto_start: b(m, "auto_start", false),
            access: Access {
                admin: b(&acc, "admin", true),
                private: b(&acc, "private", false),
                group: b(&acc, "group", false),
                secretary: b(&acc, "secretary", false),
            },
            description: s(m, "description"),
            tools,
        })
    }
}

/// Лимиты MCP (каждый не меньше 1, как в 1.0.x).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub tool_timeout_seconds: u32,
    pub max_tool_calls_per_request: u32,
    pub max_tool_result_chars: u32,
}

impl Limits {
    pub fn from_settings(mcp: &McpSettings) -> Self {
        Self {
            tool_timeout_seconds: mcp.limits.tool_timeout_seconds.max(1),
            max_tool_calls_per_request: mcp.limits.max_tool_calls_per_request.max(1),
            max_tool_result_chars: mcp.limits.max_tool_result_chars.max(1),
        }
    }
}

/// Все серверы из настроек (кривые записи пропускаются).
pub fn servers(mcp: &McpSettings) -> Vec<ServerConfig> {
    mcp.servers
        .iter()
        .filter_map(ServerConfig::from_value)
        .filter(|s| !s.name.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_python_shapes() {
        let s = ServerConfig::from_value(&json!({
            "name": " fs ", "enabled": true, "command": "npx", "args": "-y\n@mcp/fs\n\n/tmp",
            "env": {"API_KEY": "x", "N": 5}, "access": {"private": true},
            "tools": [{"name": "read_file", "input_schema": {"type": "object"}}, {"name": "write_file", "requires_confirmation": false}, {"description": "без имени"}]
        }))
        .unwrap();
        assert_eq!(s.name, "fs");
        assert_eq!(s.transport, Transport::Stdio);
        assert_eq!(s.args, ["-y", "@mcp/fs", "/tmp"]);
        assert_eq!(
            s.env,
            [
                ("API_KEY".to_owned(), "x".to_owned()),
                ("N".to_owned(), "5".to_owned())
            ]
        );
        assert_eq!(
            s.access,
            Access {
                admin: true,
                private: true,
                group: false,
                secretary: false
            }
        );
        assert_eq!(s.tools.len(), 2);
        assert_eq!(s.tools[0].requires_confirmation, None);
        assert_eq!(s.tools[1].requires_confirmation, Some(false));
        assert_eq!(
            ServerConfig::from_value(&json!({"transport": "sse"}))
                .unwrap()
                .transport,
            Transport::Sse
        );
        assert_eq!(
            s.masked_env(),
            [
                ("API_KEY".to_owned(), "********".to_owned()),
                ("N".to_owned(), "5".to_owned())
            ]
        );
        let mut other = s.clone();
        other.access.group = true;
        other.tools.clear();
        assert!(s.same_launch(&other));
        other.args.push("--x".into());
        assert!(!s.same_launch(&other));
    }
}
