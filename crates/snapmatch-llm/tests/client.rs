//! HTTP-клиент против локального mock-сервера (wiremock): настоящие запросы, без внешней сети.

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use snapmatch_core::secret::Secret;
use snapmatch_core::settings::{ApiType, ModelConfig};
use snapmatch_llm::client::{LlmError, ModelClient, StreamEvent, http_client};
use snapmatch_llm::usage::Usage;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn model(base_url: &str, api_type: ApiType) -> ModelConfig {
    ModelConfig {
        id: "m".into(),
        api_key: Secret::new("sk-test"),
        base_url: base_url.into(),
        api_type,
        ..ModelConfig::default()
    }
}

fn params(extra: Value) -> Map<String, Value> {
    let mut p = json!({"model": "m", "messages": [{"role": "system", "content": "S"}, {"role": "user", "content": "hi"}]});
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    p.as_object().unwrap().clone()
}

#[tokio::test]
async fn openai_complete_with_auth_and_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer sk-test"))
        .and(body_partial_json(json!({"model": "m", "temperature": 0.5})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": "  Привет  ", "tool_calls": [{"id": "1", "type": "function", "function": {"name": "a__b", "arguments": "{}"}}]}}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 3}
        })))
        .expect(1)
        .mount(&server)
        .await;

    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&format!("{}/v1", server.uri()), ApiType::Openai),
    )
    .unwrap();
    let r = c
        .complete(&params(json!({"temperature": 0.5})))
        .await
        .unwrap();
    assert_eq!(r.text, "Привет");
    assert_eq!(r.tool_calls.len(), 1);
    assert_eq!(
        r.usage,
        Usage {
            input: Some(12),
            output: Some(3),
            total: Some(15)
        }
    );
}

#[tokio::test]
async fn anthropic_body_has_no_temperature_when_builder_removed_it() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "sk-test"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{"type": "thinking", "thinking": "..."}, {"type": "text", "text": "A"}, {"type": "text", "text": "B"}],
            "usage": {"input_tokens": 10, "output_tokens": 2, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 5}
        })))
        .mount(&server)
        .await;

    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&server.uri(), ApiType::Anthropic),
    )
    .unwrap();
    let r = c
        .complete(&params(json!({"thinking": {"type": "adaptive"}})))
        .await
        .unwrap();
    assert_eq!(r.text, "A\nB");
    assert_eq!(r.usage.input, Some(115), "кэш-токены учтены");

    let sent: Value = server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    assert!(sent.get("temperature").is_none(), "{sent}");
    assert_eq!(sent["system"], "S");
    assert_eq!(sent["max_tokens"], 4096);
    assert_eq!(sent["messages"], json!([{"role": "user", "content": "hi"}]));
}

#[tokio::test]
async fn retries_5xx_but_not_4xx() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"choices": [{"message": {"content": "ok"}}]})),
        )
        .mount(&server)
        .await;
    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&format!("{}/v1", server.uri()), ApiType::Openai),
    )
    .unwrap();
    assert_eq!(c.complete(&params(json!({}))).await.unwrap().text, "ok");

    let bad = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_string("Unrecognized request argument: reasoning_effort"),
        )
        .expect(1)
        .mount(&bad)
        .await;
    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&format!("{}/v1", bad.uri()), ApiType::Openai),
    )
    .unwrap();
    let err = c.complete(&params(json!({}))).await.unwrap_err();
    assert!(matches!(err, LlmError::Api { status: 400, .. }));
    assert!(err.is_unsupported_param());
}

#[tokio::test]
async fn openai_stream_text_and_usage() {
    let server = MockServer::start().await;
    let sse = concat!(
        ": keep-alive\n\n",
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"При\"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"вет\"}}],\"usage\":null}\n\n",
        "data: not json\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
        "data: [DONE]\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"после DONE\"}}]}\n\n",
    );
    Mock::given(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .mount(&server)
        .await;
    // localhost:<порт> не 1234, значит провайдер «локальный совместимый»: stream_options не шлём.
    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&format!("{}/v1", server.uri()), ApiType::Openai),
    )
    .unwrap();
    let events: Vec<StreamEvent> = c
        .stream(&params(json!({})))
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    assert_eq!(
        events,
        vec![
            StreamEvent::Delta("При".into()),
            StreamEvent::Delta("вет".into()),
            StreamEvent::Usage(Usage {
                input: Some(5),
                output: Some(2),
                total: Some(7)
            }),
        ]
    );
    let sent: Value = server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    assert_eq!(sent["stream"], true);
    assert!(sent.get("stream_options").is_none());
}

#[tokio::test]
async fn anthropic_stream() {
    let server = MockServer::start().await;
    let sse = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":9,\"cache_read_input_tokens\":1}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hm\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Да\"}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":4}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    Mock::given(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_string(sse))
        .mount(&server)
        .await;
    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&server.uri(), ApiType::Anthropic),
    )
    .unwrap();
    let events: Vec<StreamEvent> = c
        .stream(&params(json!({})))
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    assert_eq!(
        events,
        vec![
            StreamEvent::Delta("Да".into()),
            StreamEvent::Usage(Usage {
                input: Some(10),
                output: Some(4),
                total: Some(14)
            })
        ]
    );
}

#[test]
fn external_http_is_rejected() {
    let http = http_client().unwrap();
    let err = ModelClient::new(
        http.clone(),
        &model("http://api.example.com/v1", ApiType::Openai),
    )
    .unwrap_err();
    assert!(matches!(err, LlmError::InsecureExternal(_)));
    assert!(
        ModelClient::new(
            http.clone(),
            &model("http://192.168.1.10:1234/v1", ApiType::Openai)
        )
        .is_ok()
    );
    assert!(ModelClient::new(http, &model("ftp://x", ApiType::Openai)).is_err());
}

#[tokio::test]
async fn endpoint_appends_chat_completions() {
    // Только проверка адреса: сам сервер не нужен.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(|req: &Request| {
            ResponseTemplate::new(200)
                .set_body_json(json!({"choices": [{"message": {"content": req.url.path()}}]}))
        })
        .mount(&server)
        .await;
    let c = ModelClient::new(
        http_client().unwrap(),
        &model(&format!("{}/api/v1/", server.uri()), ApiType::Openai),
    )
    .unwrap();
    assert_eq!(
        c.complete(&params(json!({}))).await.unwrap().text,
        "/api/v1/chat/completions"
    );
}
