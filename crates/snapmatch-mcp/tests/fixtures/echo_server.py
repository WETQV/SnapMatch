"""Минимальный MCP-сервер для тестов: JSON-RPC по stdio, без SDK."""
import json
import sys

TOOLS = [
    {"name": "echo", "description": "Повторяет текст", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}},
    {"name": "delete_all", "description": "Опасный", "inputSchema": {"type": "object"}, "annotations": {"destructiveHint": True}},
    {"name": "fail", "description": "Всегда ошибка", "inputSchema": {"type": "object"}},
    {"name": "slow", "description": "Долго думает", "inputSchema": {"type": "object"}},
]

def reply(id_, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": id_, "result": result}) + "\n")
    sys.stdout.flush()

print("echo server started", file=sys.stderr, flush=True)
# JSON-RPC is UTF-8 even when Windows pipes default to the system code page.
for line in sys.stdin.buffer:
    msg = json.loads(line)
    method, id_ = msg.get("method"), msg.get("id")
    if id_ is None:
        continue
    if method == "initialize":
        reply(id_, {"protocolVersion": msg["params"]["protocolVersion"], "capabilities": {"tools": {}, "resources": {}, "prompts": {}}, "serverInfo": {"name": "echo-test", "version": "0.1"}})
    elif method == "tools/list":
        reply(id_, {"tools": TOOLS})
    elif method == "resources/list":
        reply(id_, {"resources": [{"name": "readme", "uri": "test://readme", "mimeType": "text/plain"}]})
    elif method == "resources/templates/list":
        reply(id_, {"resourceTemplates": [{"name": "entry", "uriTemplate": "test://entries/{id}"}]})
    elif method == "prompts/list":
        reply(id_, {"prompts": [{"name": "greeting", "arguments": [{"name": "name", "required": True}]}]})
    elif method == "tools/call":
        name, args = msg["params"]["name"], msg["params"].get("arguments") or {}
        if name == "echo":
            reply(id_, {"content": [{"type": "text", "text": "эхо: " + args.get("text", "")}]})
        elif name == "fail":
            reply(id_, {"content": [{"type": "text", "text": "Error: сломалось"}], "isError": True})
        elif name == "slow":
            import time; time.sleep(5)
            reply(id_, {"content": [{"type": "text", "text": "поздно"}]})
        else:
            reply(id_, {"content": [{"type": "text", "text": "удалено"}]})
    else:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": id_, "error": {"code": -32601, "message": "no method"}}) + "\n")
        sys.stdout.flush()
