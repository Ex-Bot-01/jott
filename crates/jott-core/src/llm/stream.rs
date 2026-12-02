//! Reading a streamed chat completion: server-sent events in, one assistant reply out.
//!
//! Both halves are pure so they can be tested without a server. The decoder takes bytes in whatever pieces the
//! network delivers them, because a UTF-8 character or an event can be split across two reads. The assembler takes
//! the decoded chunks. Servers disagree on tool calls: vLLM streams the arguments in fragments keyed by `index`, while
//! llama.cpp and Ollama send each call whole, sometimes with no `index`. The assembler accepts both.

use super::types::{FunctionCall, ToolCall};
use serde_json::Value;

/// Splits a byte stream into the `data:` payloads of server-sent events.
#[derive(Default)]
pub struct SseDecoder {
    pending: Vec<u8>,
    data: Vec<String>,
}

impl SseDecoder {
    /// Feeds the next bytes and returns every event they complete, in order.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
            let raw: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\n', '\r']);
            self.line(line, &mut events);
        }
        events
    }

    /// Ends the stream: an event whose blank line never arrived still counts.
    pub fn finish(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        if !self.pending.is_empty() {
            let raw = std::mem::take(&mut self.pending);
            let line = String::from_utf8_lossy(&raw).trim_end_matches(['\n', '\r']).to_string();
            self.line(&line, &mut events);
        }
        if !self.data.is_empty() {
            events.push(std::mem::take(&mut self.data).join("\n"));
        }
        events
    }

    fn line(&mut self, line: &str, events: &mut Vec<String>) {
        if line.is_empty() {
            if !self.data.is_empty() {
                events.push(std::mem::take(&mut self.data).join("\n"));
            }
        } else if let Some(rest) = line.strip_prefix("data:") {
            self.data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
        // `event:`, `id:`, `retry:` and `:` comments carry nothing a chat completion needs.
    }
}

#[derive(Default, Debug)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
}

/// What one decoded chunk added.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Text to show as it arrives.
    Text(String),
    /// Nothing to show: a tool-call fragment, a role marker, a keep-alive.
    Quiet,
    /// The server's `[DONE]`.
    Done,
}

/// Builds the assistant's reply from streamed chunks.
#[derive(Default)]
pub struct Assembler {
    content: String,
    calls: Vec<PartialCall>,
    finish_reason: Option<String>,
    done: bool,
}

impl Assembler {
    /// Applies one event payload. An `{"error": …}` payload, which some servers send instead of a status code once
    /// the stream has started, comes back as `Err` with the server's own message.
    pub fn apply(&mut self, payload: &str) -> Result<Step, String> {
        let payload = payload.trim();
        if payload == "[DONE]" {
            self.done = true;
            return Ok(Step::Done);
        }
        if payload.is_empty() {
            return Ok(Step::Quiet);
        }
        let chunk: Value = serde_json::from_str(payload).map_err(|e| format!("the server sent something that is not JSON ({e})"))?;
        if let Some(error) = chunk.get("error") {
            return Err(error_message(error));
        }
        let Some(choice) = chunk.get("choices").and_then(|c| c.get(0)) else {
            return Ok(Step::Quiet);
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(reason.to_string());
        }
        // A server that ignores `stream` answers with one whole message; read it the same way.
        let delta = choice.get("delta").or_else(|| choice.get("message"));
        let Some(delta) = delta else { return Ok(Step::Quiet) };
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (position, call) in calls.iter().enumerate() {
                self.call_fragment(position, call);
            }
        }
        match delta.get("content").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => {
                self.content.push_str(text);
                Ok(Step::Text(text.to_string()))
            }
            _ => Ok(Step::Quiet),
        }
    }

    fn call_fragment(&mut self, position: usize, call: &Value) {
        let id = call.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
        let index = match call.get("index").and_then(Value::as_u64) {
            Some(i) => i as usize,
            // No index: a whole call. A new id is a new call; otherwise it extends the call at its position.
            None => match id {
                Some(id) => self.calls.iter().position(|c| c.id == id).unwrap_or(self.calls.len()),
                None => position,
            },
        };
        while self.calls.len() <= index {
            self.calls.push(PartialCall::default());
        }
        let slot = &mut self.calls[index];
        if let Some(id) = id {
            slot.id = id.to_string();
        }
        if let Some(function) = call.get("function") {
            if let Some(name) = function.get("name").and_then(Value::as_str) {
                slot.name.push_str(name);
            }
            match function.get("arguments") {
                Some(Value::String(fragment)) => slot.arguments.push_str(fragment),
                // Ollama sends the arguments as an object rather than as a JSON string.
                Some(other @ Value::Object(_)) => slot.arguments = other.to_string(),
                _ => {}
            }
        }
    }

    /// True once the server has said the reply is complete, by `[DONE]` or a finish reason.
    pub fn complete(&self) -> bool {
        self.done || self.finish_reason.is_some()
    }

    pub fn finish_reason(&self) -> Option<&str> {
        self.finish_reason.as_deref()
    }

    /// The reply: its text, and its tool calls with ids filled in where the server sent none.
    pub fn into_reply(self) -> (String, Vec<ToolCall>) {
        let calls = self
            .calls
            .into_iter()
            .enumerate()
            .filter(|(_, c)| !c.name.is_empty())
            .map(|(i, c)| ToolCall {
                id: if c.id.is_empty() { format!("call_{i}") } else { c.id },
                kind: "function".to_string(),
                function: FunctionCall {
                    name: c.name,
                    arguments: if c.arguments.trim().is_empty() { "{}".to_string() } else { c.arguments },
                },
            })
            .collect();
        (self.content, calls)
    }
}

/// The readable part of an OpenAI-style error object, or the object itself when it has no message.
pub fn error_message(error: &Value) -> String {
    error
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| error.as_str().map(str::to_string))
        .unwrap_or_else(|| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_split_across_reads_and_a_character_split_in_two_arrive_whole() {
        let mut d = SseDecoder::default();
        let text = "data: {\"a\":\"größe\"}\n\n";
        let bytes = text.as_bytes();
        let cut = text.find('ö').unwrap() + 1; // inside the two bytes of ö
        assert!(d.push(&bytes[..cut]).is_empty());
        assert_eq!(d.push(&bytes[cut..]), vec!["{\"a\":\"größe\"}".to_string()]);
    }

    #[test]
    fn crlf_comments_and_multiline_data_are_read_as_the_spec_says() {
        let mut d = SseDecoder::default();
        let events = d.push(b": keep-alive\r\nevent: x\r\ndata: one\r\ndata: two\r\n\r\ndata: [DONE]\r\n\r\n");
        assert_eq!(events, vec!["one\ntwo".to_string(), "[DONE]".to_string()]);
    }

    #[test]
    fn a_last_event_without_its_blank_line_still_counts() {
        let mut d = SseDecoder::default();
        assert!(d.push(b"data: [DONE]").is_empty());
        assert_eq!(d.finish(), vec!["[DONE]".to_string()]);
    }

    #[test]
    fn text_streams_and_fragmented_tool_calls_are_joined_by_index() {
        let mut a = Assembler::default();
        assert_eq!(a.apply(r#"{"choices":[{"delta":{"role":"assistant","content":"Let me "}}]}"#), Ok(Step::Text("Let me ".into())));
        a.apply(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"search_notes","arguments":"{\"qu"}}]}}]}"#).unwrap();
        a.apply(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"ery\":\"kestrel\"}"}}]}}]}"#).unwrap();
        a.apply(r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"c2","function":{"name":"list_folder","arguments":""}}]}}]}"#).unwrap();
        a.apply(r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#).unwrap();
        assert!(a.complete());
        let (text, calls) = a.into_reply();
        assert_eq!(text, "Let me ");
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "c1");
        assert_eq!(calls[0].function.arguments, r#"{"query":"kestrel"}"#);
        assert_eq!(calls[1].function.name, "list_folder");
        assert_eq!(calls[1].function.arguments, "{}");
    }

    #[test]
    fn whole_calls_without_index_or_id_and_object_arguments_are_accepted() {
        let mut a = Assembler::default();
        a.apply(r#"{"choices":[{"delta":{"tool_calls":[{"function":{"name":"read_note","arguments":{"path":"a.md"}}},{"function":{"name":"read_note","arguments":"{\"path\":\"b.md\"}"}}]}}]}"#).unwrap();
        let (_, calls) = a.into_reply();
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].id.as_str(), calls[1].id.as_str()), ("call_0", "call_1"));
        assert_eq!(calls[0].function.arguments, r#"{"path":"a.md"}"#);
    }

    #[test]
    fn a_whole_message_from_a_server_that_ignored_stream_is_read_too() {
        let mut a = Assembler::default();
        let step = a.apply(r#"{"choices":[{"message":{"role":"assistant","content":"Hi"},"finish_reason":"stop"}]}"#).unwrap();
        assert_eq!(step, Step::Text("Hi".into()));
        assert_eq!(a.finish_reason(), Some("stop"));
    }

    #[test]
    fn an_error_inside_the_stream_carries_the_servers_words() {
        let mut a = Assembler::default();
        assert_eq!(a.apply(r#"{"error":{"message":"context length exceeded"}}"#), Err("context length exceeded".into()));
        assert!(a.apply("not json").is_err());
        assert!(!a.complete());
    }
}
