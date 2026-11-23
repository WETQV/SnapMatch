//! Живой stdio-сервер (tests/fixtures/echo_server.py, нужен python3).
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use serde_json::json;
use snapmatch_core::settings::Settings;
use snapmatch_llm::engine::{RequestContext, ToolCall, ToolHost as _};
use snapmatch_mcp::{Audit, AuditEvent, McpHost};

const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

#[derive(Default)]
struct Log(Mutex<Vec<AuditEvent>>);

impl Audit for Log {
    fn record(&self, e: AuditEvent) {
        self.0.lock().unwrap().push(e);
    }
}

fn settings(tools: serde_json::Value) -> Settings {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/echo_server.py");
    let mut s = Settings::default();
    s.mcp.enabled = true;
    s.mcp.limits.tool_timeout_seconds = 2;
    s.mcp.limits.max_tool_calls_per_request = 3;
    s.mcp.limits.max_tool_result_chars = 30;
    s.mcp.servers = vec![
        json!({"name": "echo", "enabled": true, "command": PYTHON, "args": [script], "tools": tools}),
    ];
    s
}

fn call(id: &str, name: &str, args: serde_json::Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: args.to_string(),
    }
}

fn have_python() -> bool {
    std::process::Command::new(PYTHON)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[tokio::test]
async fn discover_call_and_audit() {
    if !have_python() {
        return;
    }
    let log = Arc::new(Log::default());
    let s = settings(json!([]));
    let host = Arc::new(McpHost::new(
        &s,
        snapmatch_llm::client::http_client().unwrap(),
        log.clone(),
        std::env::temp_dir(),
    ));

    let d = host.discover("echo").await.unwrap();
    assert_eq!(d.server_name.as_deref(), Some("echo-test"));
    let names: Vec<_> = d.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["echo", "delete_all", "fail", "slow"]);
    assert_eq!(
        d.tools[1].requires_confirmation,
        Some(true),
        "destructiveHint от сервера"
    );
    assert!(host.is_connected("echo").await);
    let catalog = host.discover_catalog("echo").await.unwrap();
    assert_eq!(catalog.resources[0]["mime_type"], "text/plain");
    assert_eq!(catalog.resources[0]["uri"], "test://readme");
    assert_eq!(
        catalog.resource_templates[0]["uri_template"],
        "test://entries/{id}"
    );
    assert_eq!(catalog.prompts[0]["arguments"][0]["required"], true);

    // Инструменты попадают в настройки, как в 1.0.x.
    let mut s = s;
    assert!(snapmatch_mcp::runtime::store_tools(
        &mut s.mcp.servers,
        "echo",
        &d.tools
    ));
    host.reload(&s);

    let ctx = RequestContext {
        is_admin: true,
        source_mode: "normal".into(),
        chat_type: Some("private".into()),
        allowed_mcp: vec!["echo".into()],
        actor_telegram_id: Some(1),
        ..Default::default()
    };
    assert_eq!(host.openai_tools(&ctx).len(), 4);
    let out = host
        .execute(
            vec![
                call("1", "echo__echo", json!({"text": "привет"})),
                call("2", "echo__delete_all", json!({})),
                call("3", "echo__fail", json!({})),
                call("4", "echo__echo", json!({"text": "лишний"})),
            ],
            &ctx,
        )
        .await;
    let texts: Vec<_> = out.iter().map(|o| o.content.as_str()).collect();
    assert_eq!(texts[0], "эхо: привет");
    assert!(texts[1].contains("подтверждения"));
    assert_eq!(texts[2], "Error: сломалось");
    assert!(texts[3].contains("Лимит"));
    assert_eq!(
        out.iter().map(|o| o.call_id.as_str()).collect::<Vec<_>>(),
        ["1", "2", "3", "4"],
        "ответ на каждый вызов"
    );

    let long = host
        .execute(
            vec![call("5", "echo__echo", json!({"text": "x".repeat(100)}))],
            &ctx,
        )
        .await;
    assert!(long[0].content.ends_with("...[truncated]"));

    let slow = host
        .execute(vec![call("6", "echo__slow", json!({}))], &ctx)
        .await;
    assert!(slow[0].content.contains("не ответ"), "{}", slow[0].content);

    let events = log.0.lock().unwrap().clone();
    let statuses: Vec<&str> = events
        .iter()
        .filter_map(|e| {
            if let AuditEvent::Call { status, .. } = e {
                Some(*status)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        statuses,
        ["completed", "rejected", "failed", "completed", "failed"]
    );
    assert!(events.iter().any(
        |e| matches!(e, AuditEvent::Denied { reason, .. } if reason.contains("max_tool_calls"))
    ));

    assert!(host.stop("echo").await);
    assert!(!host.is_connected("echo").await);
}

#[tokio::test]
async fn broken_command_reports_status() {
    let log = Arc::new(Log::default());
    let mut s = settings(json!([]));
    s.mcp.servers =
        vec![json!({"name": "bad", "enabled": true, "command": "definitely-not-a-command-xyz"})];
    let host = Arc::new(McpHost::new(
        &s,
        snapmatch_llm::client::http_client().unwrap(),
        log.clone(),
        std::env::temp_dir(),
    ));
    let e = host.discover("bad").await.unwrap_err();
    assert!(e.0.contains("не удалось запустить"), "{e}");
    assert!(log.0.lock().unwrap().iter().any(|e| matches!(
        e,
        AuditEvent::Status {
            status: "failed",
            ..
        }
    )));
}
