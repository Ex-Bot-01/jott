//! The model-server client against a fake server on a local port: what Jott sends, and what it makes of each answer.
//! The fake is a few lines of tokio rather than a script, so the suite needs nothing installed.

mod llm_fake;

use jott_core::llm::{Endpoint, LlmClient, LlmError, Message, ToolSpec};
use llm_fake::{fake, json_answer, sse_answer};
use serde_json::json;
use tokio::net::TcpListener;

fn search_tool() -> ToolSpec {
    ToolSpec {
        name: "search_notes",
        description: "Search the notes.",
        parameters: json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]}),
    }
}

#[tokio::test]
async fn the_model_list_is_asked_with_the_token_and_comes_back_sorted() {
    let (base, mut seen) = fake(vec![
        json_answer("200 OK", r#"{"object":"list","data":[{"id":"qwen3"},{"id":"gemma3"},{"id":"qwen3"}]}"#),
        json_answer("200 OK", r#"[{"id":"solo"}]"#),
    ])
    .await;
    let endpoint = Endpoint::new(&base, "").unwrap();
    let client = LlmClient::new();

    assert_eq!(client.models(&endpoint, Some(" sk-test ")).await.unwrap(), vec!["gemma3", "qwen3"]);
    let first = seen.recv().await.unwrap();
    assert_eq!(first.line, "GET /v1/models HTTP/1.1");
    assert_eq!(first.header("authorization"), Some("Bearer sk-test"));

    // A server with no token configured gets no Authorization header at all, not an empty bearer.
    assert_eq!(client.models(&endpoint, Some("")).await.unwrap(), vec!["solo"]);
    assert_eq!(seen.recv().await.unwrap().header("authorization"), None);
}

#[tokio::test]
async fn refusals_and_silence_each_say_what_to_fix() {
    let (base, _seen) = fake(vec![
        json_answer("401 Unauthorized", r#"{"error":{"message":"invalid api key"}}"#),
        json_answer("404 Not Found", "Not Found"),
    ])
    .await;
    let endpoint = Endpoint::new(&base, "m").unwrap();
    let client = LlmClient::new();
    assert_eq!(client.models(&endpoint, Some("wrong")).await, Err(LlmError::Unauthorized));
    assert_eq!(client.models(&endpoint, None).await, Err(LlmError::NotFound(format!("{base}/models"))));

    // A port nobody listens on: bind one, learn its number, and let it go.
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let nobody = Endpoint::new(&format!("http://127.0.0.1:{port}/v1"), "m").unwrap();
    assert!(matches!(client.models(&nobody, None).await, Err(LlmError::Unreachable(_))));
}

#[tokio::test]
async fn a_chat_reply_streams_its_text_and_hands_back_its_tool_calls() {
    let (base, mut seen) = fake(vec![sse_answer(&[
        r#"{"choices":[{"delta":{"role":"assistant","content":"Looking"}}]}"#,
        r#"{"choices":[{"delta":{"content":" it up."}}]}"#,
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"search_notes","arguments":"{\"query\":"}}]}}]}"#,
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"buzzards\"}"}}]}}]}"#,
        r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        "[DONE]",
    ])])
    .await;
    let endpoint = Endpoint::new(&base, "qwen3").unwrap();
    let mut pieces = Vec::new();
    let reply = LlmClient::new()
        .chat(&endpoint, None, &[Message::system("Answer from the notes."), Message::user("Buzzards?")], &[search_tool()], |t| {
            pieces.push(t.to_string())
        })
        .await
        .unwrap();

    assert_eq!(pieces, vec!["Looking", " it up."]);
    assert_eq!(reply.text, "Looking it up.");
    assert_eq!(reply.finish_reason.as_deref(), Some("tool_calls"));
    assert_eq!(reply.tool_calls.len(), 1);
    assert_eq!(reply.tool_calls[0].function.arguments, r#"{"query":"buzzards"}"#);

    let request = seen.recv().await.unwrap();
    assert_eq!(request.line, "POST /v1/chat/completions HTTP/1.1");
    let body = request.json();
    assert_eq!(body["model"], "qwen3");
    assert_eq!(body["stream"], true);
    assert_eq!(body["messages"][1], json!({"role": "user", "content": "Buzzards?"}));
    assert_eq!(body["tools"][0]["function"]["name"], "search_notes");
}

#[tokio::test]
async fn a_request_without_tools_sends_no_tools_field() {
    let (base, mut seen) = fake(vec![sse_answer(&[r#"{"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]}"#])]).await;
    let endpoint = Endpoint::new(&base, "m").unwrap();
    let reply = LlmClient::new().chat(&endpoint, None, &[Message::user("hi")], &[], |_| {}).await.unwrap();
    assert_eq!(reply.text, "ok");
    assert!(seen.recv().await.unwrap().json().get("tools").is_none());
}

#[tokio::test]
async fn a_server_without_tool_calling_is_told_apart_from_other_refusals() {
    let (base, _seen) = fake(vec![
        json_answer("400 Bad Request", r#"{"error":{"message":"registry.ollama.ai/library/gemma2:2b does not support tools"}}"#),
        json_answer("500 Internal Server Error", r#"{"error":{"code":500,"message":"tools param requires --jinja flag"}}"#),
        json_answer("400 Bad Request", r#"{"error":{"message":"context length exceeded"}}"#),
    ])
    .await;
    let endpoint = Endpoint::new(&base, "m").unwrap();
    let client = LlmClient::new();
    let messages = [Message::user("hi")];
    let tools = [search_tool()];
    let ask = || client.chat(&endpoint, None, &messages, &tools, |_| {});
    assert!(matches!(ask().await, Err(LlmError::ToolsRefused(_))));
    assert!(matches!(ask().await, Err(LlmError::ToolsRefused(m)) if m.contains("--jinja")));
    assert_eq!(ask().await, Err(LlmError::Refused { status: 400, message: "context length exceeded".into() }));
}

#[tokio::test]
async fn a_stream_that_stops_halfway_is_an_error_not_a_short_answer() {
    let (base, _seen) = fake(vec![sse_answer(&[r#"{"choices":[{"delta":{"content":"The kestrel"}}]}"#])]).await;
    let endpoint = Endpoint::new(&base, "m").unwrap();
    let mut shown = String::new();
    let result = LlmClient::new().chat(&endpoint, None, &[Message::user("hi")], &[], |t| shown.push_str(t)).await;
    assert_eq!(result, Err(LlmError::Cut));
    assert_eq!(shown, "The kestrel", "what arrived was still shown as it came");
}

#[tokio::test]
async fn an_error_sent_inside_the_stream_carries_the_servers_words() {
    let (base, _seen) = fake(vec![sse_answer(&[r#"{"error":{"message":"out of memory"}}"#])]).await;
    let endpoint = Endpoint::new(&base, "m").unwrap();
    let result = LlmClient::new().chat(&endpoint, None, &[Message::user("hi")], &[], |_| {}).await;
    assert!(matches!(result, Err(LlmError::Refused { message, .. }) if message == "out of memory"));
}

#[tokio::test]
async fn rerank_sends_the_query_and_every_document_and_answers_best_first() {
    let (base, mut seen) =
        fake(vec![json_answer("200 OK", r#"{"results":[{"index":1,"relevance_score":0.92},{"index":0,"relevance_score":0.05}]}"#)]).await;
    let endpoint = Endpoint::new(&base, "bge-reranker-v2-m3").unwrap();
    let docs = vec!["Gulls at the harbour.".to_string(), "Two buzzards over the plantation.".to_string()];
    let ranked = LlmClient::new().rerank(&endpoint, Some("t"), "buzzards", &docs).await.unwrap();
    assert_eq!(ranked.iter().map(|r| r.index).collect::<Vec<_>>(), vec![1, 0]);

    let request = seen.recv().await.unwrap();
    assert_eq!(request.line, "POST /v1/rerank HTTP/1.1");
    assert_eq!(request.json(), json!({"model": "bge-reranker-v2-m3", "query": "buzzards", "documents": docs, "top_n": 2}));
}
