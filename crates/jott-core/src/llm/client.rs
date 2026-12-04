//! The three calls Jott makes to a self-hosted server: list its models, stream a chat reply, and rerank documents.
//!
//! Cancelling is dropping: the chat loop runs in a task, and Stop aborts that task, which drops the response and
//! closes the connection. Nothing here needs a cancellation flag.

use super::endpoint::{refusal, Endpoint, LlmError};
use super::stream::{Assembler, SseDecoder, Step};
use super::types::{Message, Ranked, Reply, ToolSpec};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;

/// How long to wait for a server to accept the connection.
const CONNECT: Duration = Duration::from_secs(10);
/// How long a stream may go quiet. A local model on a CPU can take a long time over its first token after a long
/// prompt, so this is generous; a server that has really gone stops being waited on eventually.
const QUIET: Duration = Duration::from_secs(180);

#[derive(Clone)]
pub struct LlmClient {
    http: reqwest::Client,
}

impl Default for LlmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmClient {
    pub fn new() -> Self {
        // Certificates come from the operating system's store (`rustls-tls-native-roots`), so a server behind a
        // company's inspecting proxy is trusted when Windows trusts it.
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT)
            .read_timeout(QUIET)
            .user_agent(concat!("Jott/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("an HTTP client with these settings always builds");
        Self { http }
    }

    fn request(&self, method: reqwest::Method, url: &str, token: Option<&str>) -> reqwest::RequestBuilder {
        let request = self.http.request(method, url);
        match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    /// The model ids the server lists, sorted. Also the connection test: it is the cheapest authenticated call.
    pub async fn models(&self, endpoint: &Endpoint, token: Option<&str>) -> Result<Vec<String>, LlmError> {
        let url = endpoint.url("models");
        let response = self.request(reqwest::Method::GET, &url, token).send().await.map_err(unreachable)?;
        let body = read_ok(response, &url, false).await?;
        let value: Value = serde_json::from_str(&body).map_err(|e| LlmError::Malformed(e.to_string()))?;
        // OpenAI's shape is `{data: [{id}]}`; some servers answer a bare list.
        let list = value.get("data").unwrap_or(&value).as_array().ok_or_else(|| LlmError::Malformed("no list of models".into()))?;
        let mut ids: Vec<String> = list.iter().filter_map(|m| m.get("id").and_then(Value::as_str)).map(str::to_string).collect();
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    /// One assistant turn, streamed. `on_text` sees each piece of text as it arrives; the finished turn, with any tool
    /// calls, is returned at the end.
    pub async fn chat(
        &self,
        endpoint: &Endpoint,
        token: Option<&str>,
        messages: &[Message],
        tools: &[ToolSpec],
        mut on_text: impl FnMut(&str),
    ) -> Result<Reply, LlmError> {
        let url = endpoint.url("chat/completions");
        let mut body = json!({ "model": endpoint.model, "messages": messages, "stream": true });
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools.iter().map(ToolSpec::wire).collect());
        }
        let response = self.request(reqwest::Method::POST, &url, token).json(&body).send().await.map_err(unreachable)?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(refusal(status.as_u16(), &url, &text, !tools.is_empty()));
        }

        let mut decoder = SseDecoder::default();
        let mut assembler = Assembler::default();
        let mut stream = response.bytes_stream();
        let mut apply = |events: Vec<String>, assembler: &mut Assembler| -> Result<bool, LlmError> {
            for event in events {
                match assembler.apply(&event).map_err(|message| in_stream_refusal(&url, &message, !tools.is_empty()))? {
                    Step::Text(text) => on_text(&text),
                    Step::Done => return Ok(true),
                    Step::Quiet => {}
                }
            }
            Ok(false)
        };
        let mut done = false;
        while let Some(piece) = stream.next().await {
            let piece = piece.map_err(|e| if e.is_timeout() { LlmError::Cut } else { unreachable(e) })?;
            if apply(decoder.push(&piece), &mut assembler)? {
                done = true;
                break;
            }
        }
        if !done {
            apply(decoder.finish(), &mut assembler)?;
        }
        if !assembler.complete() {
            return Err(LlmError::Cut);
        }
        let finish_reason = assembler.finish_reason().map(str::to_string);
        let (text, tool_calls) = assembler.into_reply();
        Ok(Reply { text, tool_calls, finish_reason })
    }

    /// Scores `documents` against `query` through the `/rerank` shape vLLM, llama.cpp, TEI and Infinity share.
    /// Returns every document that came back, best first.
    pub async fn rerank(
        &self,
        endpoint: &Endpoint,
        token: Option<&str>,
        query: &str,
        documents: &[String],
    ) -> Result<Vec<Ranked>, LlmError> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let url = endpoint.url("rerank");
        let body = json!({ "model": endpoint.model, "query": query, "documents": documents, "top_n": documents.len() });
        let response = self.request(reqwest::Method::POST, &url, token).json(&body).send().await.map_err(unreachable)?;
        let text = read_ok(response, &url, false).await?;
        parse_rerank(&text, documents.len())
    }

    /// The width of the vectors an embedding server answers with, found by embedding the fixed word `test`. This is
    /// the embedding row's connection test, so no note text is ever in it.
    pub async fn embedding_width(&self, endpoint: &Endpoint, token: Option<&str>) -> Result<usize, LlmError> {
        let url = endpoint.url("embeddings");
        let body = json!({ "model": endpoint.model, "input": ["test"] });
        let response = self.request(reqwest::Method::POST, &url, token).json(&body).send().await.map_err(unreachable)?;
        let text = read_ok(response, &url, false).await?;
        parse_width(&text)
    }
}

/// Reads `{data: [{embedding: [...]}]}`, the OpenAI shape np itself expects, and answers the first vector's width.
pub(crate) fn parse_width(body: &str) -> Result<usize, LlmError> {
    let value: Value = serde_json::from_str(body).map_err(|e| LlmError::Malformed(e.to_string()))?;
    let vector = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|data| data.first())
        .and_then(|first| first.get("embedding"))
        .and_then(Value::as_array)
        .ok_or_else(|| LlmError::Malformed("no data[0].embedding in the answer".into()))?;
    if vector.is_empty() || !vector.iter().all(Value::is_number) {
        return Err(LlmError::Malformed("data[0].embedding is not a list of numbers".into()));
    }
    Ok(vector.len())
}

/// Reads `{results: [{index, relevance_score}]}`. TEI answers a bare list with `score`. Indexes outside what was sent
/// are dropped rather than trusted.
pub(crate) fn parse_rerank(body: &str, sent: usize) -> Result<Vec<Ranked>, LlmError> {
    let value: Value = serde_json::from_str(body).map_err(|e| LlmError::Malformed(e.to_string()))?;
    let list = value.get("results").unwrap_or(&value).as_array().ok_or_else(|| LlmError::Malformed("no list of results".into()))?;
    let mut ranked: Vec<Ranked> = list
        .iter()
        .filter_map(|r| {
            let index = r.get("index")?.as_u64()? as usize;
            let score = r.get("relevance_score").or_else(|| r.get("score"))?.as_f64()?;
            (index < sent).then_some(Ranked { index, score })
        })
        .collect();
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.index.cmp(&b.index)));
    ranked.dedup_by_key(|r| r.index);
    Ok(ranked)
}

/// An error the server sent after the stream had started, when its status line already said 200. Sorted the same way
/// as a refused request, as a server error.
fn in_stream_refusal(url: &str, message: &str, tools_sent: bool) -> LlmError {
    refusal(500, url, &json!({ "error": { "message": message } }).to_string(), tools_sent)
}

async fn read_ok(response: reqwest::Response, url: &str, tools_sent: bool) -> Result<String, LlmError> {
    let status = response.status();
    let body = response.text().await.map_err(unreachable)?;
    if status.is_success() {
        Ok(body)
    } else {
        Err(refusal(status.as_u16(), url, &body, tools_sent))
    }
}

fn unreachable(e: reqwest::Error) -> LlmError {
    // The innermost cause says what happened (connection refused, unknown host, certificate); the outer layers only
    // repeat the URL, which the person already knows.
    let mut cause: &dyn std::error::Error = &e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    let why = if e.is_timeout() { "it did not answer in time".to_string() } else { cause.to_string() };
    LlmError::Unreachable(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rerank_answers_in_either_shape_are_ordered_best_first_and_kept_inside_what_was_sent() {
        let vllm = r#"{"results":[{"index":0,"relevance_score":0.1},{"index":2,"relevance_score":0.9},{"index":7,"relevance_score":1.0}]}"#;
        assert_eq!(parse_rerank(vllm, 3).unwrap(), vec![Ranked { index: 2, score: 0.9 }, Ranked { index: 0, score: 0.1 }]);
        let tei = r#"[{"index":1,"score":0.4},{"index":0,"score":0.6}]"#;
        assert_eq!(parse_rerank(tei, 2).unwrap().iter().map(|r| r.index).collect::<Vec<_>>(), vec![0, 1]);
        assert!(parse_rerank(r#"{"nope":1}"#, 2).is_err());
    }

    #[test]
    fn the_width_is_the_first_vectors_length_and_anything_else_is_malformed() {
        assert_eq!(parse_width(r#"{"data":[{"index":0,"embedding":[0.1,-0.2,0.3]}]}"#).unwrap(), 3);
        for bad in [r#"{"data":[]}"#, r#"{"data":[{"embedding":[]}]}"#, r#"{"data":[{"embedding":["a"]}]}"#, "nope"] {
            assert!(matches!(parse_width(bad), Err(LlmError::Malformed(_))), "{bad}");
        }
    }
}
