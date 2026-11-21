//! Пример-калькулятор (крейт snapmatch-calc-mcp) работает с нашим клиентом MCP.
//! Нужна собранная программа: `cargo build -p snapmatch-calc-mcp`; без неё тест пропускается.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use serde_json::json;
use snapmatch_core::settings::Settings;
use snapmatch_llm::engine::{RequestContext, ToolCall, ToolHost as _};
use snapmatch_mcp::{Audit, AuditEvent, McpHost};

struct Quiet;
impl Audit for Quiet {
    fn record(&self, _: AuditEvent) {}
}

#[tokio::test]
async fn calculator_example_works() {
    let exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug")
        .join(format!(
            "snapmatch-calc-mcp{}",
            std::env::consts::EXE_SUFFIX
        ));
    if !exe.exists() {
        return;
    }
    let mut s = Settings::default();
    s.mcp.enabled = true;
    s.mcp.servers = vec![
        json!({"name": "calc", "enabled": true, "command": exe.to_string_lossy(), "args": [], "tools": []}),
    ];
    let host = Arc::new(McpHost::new(
        &s,
        snapmatch_llm::client::http_client().unwrap(),
        Arc::new(Quiet),
        std::env::temp_dir(),
    ));
    let d = host.discover("calc").await.unwrap();
    assert_eq!(
        d.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["calculate"]
    );
    assert!(snapmatch_mcp::runtime::store_tools(
        &mut s.mcp.servers,
        "calc",
        &d.tools
    ));
    host.reload(&s);
    let ctx = RequestContext {
        is_admin: true,
        source_mode: "normal".into(),
        chat_type: Some("private".into()),
        allowed_mcp: vec!["calc".into()],
        actor_telegram_id: Some(1),
        ..Default::default()
    };
    let out = host
        .execute(
            vec![ToolCall {
                id: "1".into(),
                name: "calc__calculate".into(),
                arguments: json!({"expression": "12*7"}).to_string(),
            }],
            &ctx,
        )
        .await;
    assert_eq!(out[0].content, "84");
    host.stop_all().await;
}
