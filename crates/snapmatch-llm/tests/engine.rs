//! Сценарии движка запроса на mock-сервере.

#![allow(clippy::unwrap_used, reason = "тесты: паника и есть провал")]

use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use serde_json::{Value, json};
use snapmatch_core::secret::Secret;
use snapmatch_core::settings::{ApiType, ModelConfig, ReasoningMode, Settings};
use snapmatch_llm::client::http_client;
use snapmatch_llm::engine::{
    AnswerError, BoxFuture, Engine, NoTools, RequestContext, ToolCall, ToolHost, ToolOutput,
    UsageSink,
};
use snapmatch_llm::pool::{ModelPool, Requirements};
use snapmatch_llm::tokens::Heuristic;
use wiremock::matchers::{body_string_contains, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

#[derive(Default)]
struct Recorder(Mutex<Vec<(String, u64, u64)>>);

impl UsageSink for Recorder {
    fn record(&self, model_id: &str, input: u64, output: u64) {
        self.0
            .lock()
            .unwrap()
            .push((model_id.into(), input, output));
    }
}

/// Инструмент `weather__now` отвечает «+5»; всё остальное запрещено.
struct FakeTools {
    calls: Mutex<Vec<ToolCall>>,
}

impl ToolHost for FakeTools {
    fn openai_tools(&self, _: &RequestContext) -> Vec<Value> {
        vec![
            json!({"type": "function", "function": {"name": "weather__now", "parameters": {"type": "object"}}}),
        ]
    }
    fn anthropic_tools(&self, _: &RequestContext) -> Vec<Value> {
        vec![json!({"name": "weather__now", "input_schema": {"type": "object"}})]
    }
    fn max_calls_per_request(&self) -> usize {
        2
    }
    fn execute<'a>(
        &'a self,
        calls: Vec<ToolCall>,
        _: &'a RequestContext,
    ) -> BoxFuture<'a, Vec<ToolOutput>> {
        Box::pin(async move {
            self.calls.lock().unwrap().extend(calls.clone());
            calls
                .into_iter()
                .filter(|c| c.name == "weather__now")
                .map(|c| ToolOutput {
                    call_id: c.id,
                    name: c.name,
                    content: "+5".into(),
                })
                .collect()
        })
    }
}

fn setup(
    server: &MockServer,
    api_type: ApiType,
    tweak: impl FnOnce(&mut ModelConfig),
) -> (Settings, ModelPool) {
    let base = if api_type == ApiType::Openai {
        format!("{}/v1", server.uri())
    } else {
        server.uri()
    };
    let mut model = ModelConfig {
        id: "m".into(),
        api_key: Secret::new("k"),
        base_url: base,
        api_type,
        ..ModelConfig::default()
    };
    tweak(&mut model);
    let settings = Settings {
        models: vec![model],
        ..Settings::default()
    };
    let (pool, errors) = ModelPool::from_settings(&settings, &http_client().unwrap());
    assert!(errors.is_empty());
    (settings, pool)
}

fn openai(text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"choices": [{"message": {"content": text}}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}))
}

fn user(text: &str) -> Vec<Value> {
    vec![json!({"role": "user", "content": text})]
}

fn engine(tools: Arc<dyn ToolHost>, usage: Arc<Recorder>) -> Engine {
    Engine::new(tools, usage, Arc::new(Heuristic)).without_pauses()
}

#[tokio::test]
async fn cleans_answer_and_records_api_usage() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(openai("<think>план</think>Ответ"))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let usage = Arc::new(Recorder::default());
    let e = engine(Arc::new(NoTools), usage.clone());
    let lease = pool.select(&Requirements::default()).unwrap();
    assert_eq!(
        e.respond(&lease, user("hi"), &settings, None)
            .await
            .unwrap(),
        "Ответ"
    );
    assert_eq!(*usage.0.lock().unwrap(), vec![("m".to_owned(), 10, 2)]);
}

#[tokio::test]
async fn rejected_reasoning_is_dropped_and_remembered() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .and(body_string_contains("reasoning_effort"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_string("Unrecognized request argument supplied: reasoning_effort"),
        )
        .mount(&server)
        .await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(openai("ok"))
        .mount(&server)
        .await;
    // provider=openai_compatible явно, иначе для localhost reasoning не включается
    let (settings, pool) = setup(&server, ApiType::Openai, |m| {
        m.reasoning_mode = ReasoningMode::High;
        m.reasoning_provider = snapmatch_core::settings::ReasoningProvider::OpenaiCompatible;
    });
    let e = engine(Arc::new(NoTools), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    assert_eq!(
        e.respond(&lease, user("a"), &settings, None).await.unwrap(),
        "ok"
    );
    assert_eq!(
        e.respond(&lease, user("b"), &settings, None).await.unwrap(),
        "ok"
    );
    let bodies: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert_eq!(
        bodies.len(),
        3,
        "первый запрос с reasoning, повтор без него, второй сразу без него"
    );
    assert!(
        bodies[0].contains("reasoning_effort")
            && !bodies[1].contains("reasoning_effort")
            && !bodies[2].contains("reasoning_effort")
    );
    assert!(
        !bodies[0].contains("temperature"),
        "при reasoning температура убрана"
    );
}

#[tokio::test]
async fn openai_tool_loop() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(openai("На улице +5"))
        .mount(&server)
        .await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices": [{"message": {"content": null, "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "weather__now", "arguments": "{\"city\":\"Мск\"}"}}
        ]}}]})))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let tools = Arc::new(FakeTools {
        calls: Mutex::new(Vec::new()),
    });
    let e = engine(tools.clone(), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    let answer = e
        .respond(
            &lease,
            user("погода?"),
            &settings,
            Some(&RequestContext::default()),
        )
        .await
        .unwrap();
    assert_eq!(answer, "На улице +5");
    assert_eq!(
        tools.calls.lock().unwrap()[0].arguments,
        "{\"city\":\"Мск\"}"
    );

    let reqs = server.received_requests().await.unwrap();
    let first: Value = reqs[0].body_json().unwrap();
    assert_eq!(first["tool_choice"], "auto");
    let second: Value = reqs[1].body_json().unwrap();
    let msgs = second["messages"].as_array().unwrap();
    assert_eq!(msgs[1]["tool_calls"][0]["id"], "c1");
    assert_eq!(
        msgs[2],
        json!({"role": "tool", "tool_call_id": "c1", "name": "weather__now", "content": "+5"})
    );
}

#[tokio::test]
async fn anthropic_tool_loop_keeps_thinking_blocks() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/messages"))
        .and(body_string_contains("tool_result"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": [{"type": "text", "text": "Тепло"}], "usage": {"input_tokens": 1, "output_tokens": 1}})))
        .mount(&server)
        .await;
    Mock::given(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": [
            {"type": "thinking", "thinking": "…", "signature": "sig"},
            {"type": "tool_use", "id": "tu1", "name": "weather__now", "input": {"city": "Мск"}}
        ]})))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Anthropic, |_| {});
    let tools = Arc::new(FakeTools {
        calls: Mutex::new(Vec::new()),
    });
    let e = engine(tools.clone(), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    assert_eq!(
        e.respond(
            &lease,
            user("погода?"),
            &settings,
            Some(&RequestContext::default())
        )
        .await
        .unwrap(),
        "Тепло"
    );
    assert_eq!(
        tools.calls.lock().unwrap()[0].arguments,
        "{\"city\": \"Мск\"}",
        "json.dumps как в Python"
    );

    let second: Value = server.received_requests().await.unwrap()[1]
        .body_json()
        .unwrap();
    let msgs = second["messages"].as_array().unwrap();
    assert_eq!(
        msgs[1]["content"][0]["type"], "thinking",
        "блок мышления с подписью возвращается модели"
    );
    assert_eq!(
        msgs[2]["content"][0],
        json!({"type": "tool_result", "tool_use_id": "tu1", "content": [{"type": "text", "text": "+5"}]})
    );
}

#[tokio::test]
async fn tool_limit_forces_final_answer() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .and(body_string_contains("Лимит вызовов инструментов исчерпан"))
        .respond_with(openai("Итог без инструментов"))
        .mount(&server)
        .await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices": [{"message": {"content": "", "tool_calls": [
            {"id": "c", "type": "function", "function": {"name": "weather__now", "arguments": "{}"}}
        ]}}]})))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let tools = Arc::new(FakeTools {
        calls: Mutex::new(Vec::new()),
    });
    let e = engine(tools.clone(), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    assert_eq!(
        e.respond(
            &lease,
            user("?"),
            &settings,
            Some(&RequestContext::default())
        )
        .await
        .unwrap(),
        "Итог без инструментов"
    );
    assert_eq!(tools.calls.lock().unwrap().len(), 2, "лимит 2 вызова");
    let last: Value = server
        .received_requests()
        .await
        .unwrap()
        .last()
        .unwrap()
        .body_json()
        .unwrap();
    assert!(last.get("tools").is_none());
}

#[tokio::test]
async fn raw_text_tool_call_is_executed() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .and(body_string_contains("Результаты MCP-инструментов"))
        .respond_with(openai("Сейчас +5"))
        .mount(&server)
        .await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(openai(
            "Смотрю.<tool_call><function=weather__now><parameter=city>Мск</parameter></tool_call>",
        ))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let tools = Arc::new(FakeTools {
        calls: Mutex::new(Vec::new()),
    });
    let e = engine(tools.clone(), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    assert_eq!(
        e.respond(
            &lease,
            user("?"),
            &settings,
            Some(&RequestContext::default())
        )
        .await
        .unwrap(),
        "Сейчас +5"
    );
    assert_eq!(tools.calls.lock().unwrap()[0].id, "raw_tool_call_1");
}

#[tokio::test]
async fn placeholder_then_real_answer() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .and(body_string_contains("Прошлый ответ был пустым"))
        .respond_with(openai("Нормальный ответ"))
        .mount(&server)
        .await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(openai("…"))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let e = engine(Arc::new(NoTools), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    assert_eq!(
        e.respond(&lease, user("?"), &settings, None).await.unwrap(),
        "Нормальный ответ"
    );
}

#[tokio::test]
async fn empty_answer_and_errors_become_user_messages() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(openai("  "))
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let e = engine(Arc::new(NoTools), Arc::new(Recorder::default()));
    let lease = pool.select(&Requirements::default()).unwrap();
    let err = e
        .respond(&lease, user("?"), &settings, None)
        .await
        .unwrap_err();
    assert!(matches!(err, AnswerError::Empty));
    assert_eq!(
        err.to_string(),
        "Извините, модель вернула пустой ответ. Пожалуйста, повторите ваш запрос."
    );

    let down = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_string("bad key"))
        .mount(&down)
        .await;
    let (settings, pool) = setup(&down, ApiType::Openai, |_| {});
    let lease = pool.select(&Requirements::default()).unwrap();
    let err = e
        .respond(&lease, user("?"), &settings, None)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Извините, произошла ошибка при обращении к модели m. Попробуйте ещё раз позже."
    );
    drop(lease);
    assert_eq!(pool.stats()[0].1.errors, 1);
}

#[tokio::test]
async fn stream_counts_tokens_locally_when_api_is_silent() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/chat/completions"))
        .respond_with(|_: &Request| {
            ResponseTemplate::new(200).set_body_string(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Раз \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"два\"}}]}\n\ndata: [DONE]\n\n",
            )
        })
        .mount(&server)
        .await;
    let (settings, pool) = setup(&server, ApiType::Openai, |_| {});
    let usage = Arc::new(Recorder::default());
    let e = Arc::new(engine(Arc::new(NoTools), usage.clone()));
    let lease = Arc::new(pool.select(&Requirements::default()).unwrap());
    let parts: Vec<String> = e
        .stream(lease, user("считай"), &settings)
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    assert_eq!(parts.concat(), "Раз два");
    let rec = usage.0.lock().unwrap();
    assert_eq!(rec.len(), 1);
    assert!(rec[0].1 > 0 && rec[0].2 > 0, "{rec:?}");
    assert_eq!(
        pool.stats()[0].1.active,
        0,
        "бронь освобождена после стрима"
    );
}
