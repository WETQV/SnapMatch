//! Пример MCP-сервера: калькулятор. Протокол MCP поверх stdio (JSON-RPC 2.0, по сообщению
//! на строку). Один инструмент `calculate`: выражение в виде текста, ответ — число.
//!
//! Нарочно без зависимостей кроме serde_json: его удобно читать как образец своего сервера.

use std::io::{BufRead as _, Write as _};

use serde_json::{Value, json};

mod expr;

const TOOL: &str = "calculate";

fn tools() -> Value {
    json!({ "tools": [{
        "name": TOOL,
        "description": "Вычисляет арифметическое выражение. Операции: + - * / % ^, скобки. \
            Функции: sqrt, abs, round, floor, ceil, sin, cos, tan, ln, log10, exp, min, max. \
            Константы: pi, e. Дробная часть через точку.",
        "inputSchema": {
            "type": "object",
            "properties": { "expression": { "type": "string", "description": "Например: (2 + 3) * 4 ^ 2" } },
            "required": ["expression"]
        }
    }]})
}

fn call(params: &Value) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name != TOOL {
        return json!({ "content": [{ "type": "text", "text": format!("Нет инструмента «{name}».") }], "isError": true });
    }
    let input = params
        .pointer("/arguments/expression")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match expr::eval(input) {
        Ok(v) => {
            json!({ "content": [{ "type": "text", "text": expr::format(v) }], "isError": false })
        }
        Err(e) => {
            json!({ "content": [{ "type": "text", "text": format!("Ошибка: {e}") }], "isError": true })
        }
    }
}

fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "snapmatch-calc", "version": env!("CARGO_PKG_VERSION") }
        }),
        "ping" => json!({}),
        "tools/list" => tools(),
        "tools/call" => call(&params),
        _ => {
            return Some(json!({ "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": format!("unknown method {method}") } }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            // Уведомления (без id) ответа не требуют.
            Ok(msg) => handle(&msg),
            Err(e) => Some(
                json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }),
            ),
        };
        if let Some(r) = reply
            && (writeln!(out, "{r}").is_err() || out.flush().is_err())
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_roundtrip() {
        let init = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "snapmatch-calc");
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let list = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], TOOL);
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":TOOL,"arguments":{"expression":"(2+3)*4^2"}}})).unwrap();
        assert_eq!(r["result"]["content"][0]["text"], "80");
        let bad = handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":TOOL,"arguments":{"expression":"1/0"}}})).unwrap();
        assert_eq!(bad["result"]["isError"], true);
    }
}
