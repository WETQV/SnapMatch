//! MCP-клиент на rmcp: запуск серверов (stdio, SSE, streamable HTTP), список
//! инструментов, вызовы, права доступа и аудит. Порт `mcp_runtime.py`,
//! `mcp_registry.py`, `mcp_permissions.py`.

pub mod config;
pub mod runtime;
pub mod select;

pub use runtime::{Audit, AuditEvent, McpHost, NoAudit};
