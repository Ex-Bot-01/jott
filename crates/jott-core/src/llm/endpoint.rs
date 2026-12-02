//! Where a self-hosted model server lives, and what went wrong talking to it, in words a person can act on.

use std::fmt;

/// A server's base address and the model to ask for. The token is not here: it lives in the secret store and is
/// handed to each call, so nothing that prints or saves an `Endpoint` can carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    base: String,
    pub model: String,
}

impl Endpoint {
    /// Accepts `http://` and `https://` addresses. A trailing `/` is dropped, and nothing is added: servers differ on
    /// whether the API sits under `/v1`, so the address is used as the person wrote it.
    pub fn new(base: &str, model: &str) -> Result<Self, LlmError> {
        let base = base.trim().trim_end_matches('/');
        let lower = base.to_ascii_lowercase();
        let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
        match rest {
            Some(host) if !host.is_empty() && !host.starts_with('/') => {}
            _ => return Err(LlmError::BadAddress),
        }
        Ok(Self { base: base.to_string(), model: model.trim().to_string() })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base, path.trim_start_matches('/'))
    }

    /// The host and port alone, for the sentence that says where note text is going.
    pub fn host(&self) -> &str {
        let rest = self.base.split_once("://").map(|(_, r)| r).unwrap_or(&self.base);
        let authority = rest.split('/').next().unwrap_or(rest);
        authority.rsplit('@').next().unwrap_or(authority)
    }
}

/// Every way a call can fail, each with the sentence the window shows.
#[derive(Clone, Debug, PartialEq)]
pub enum LlmError {
    BadAddress,
    /// Nothing answered: refused connection, unknown host, TLS failure, timeout. Carries the transport's words.
    Unreachable(String),
    /// 401 or 403.
    Unauthorized,
    /// 404: the address is a server, but not this API.
    NotFound(String),
    /// The server will not take the `tools` field: the model or the server has no tool calling.
    ToolsRefused(String),
    /// Any other refusal, with the status and the server's own message.
    Refused { status: u16, message: String },
    /// The answer could not be read.
    Malformed(String),
    /// The stream ended before the server said the reply was complete.
    Cut,
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadAddress => write!(f, "The address must start with http:// or https://"),
            Self::Unreachable(why) => write!(f, "No server answered at this address ({why})"),
            Self::Unauthorized => write!(f, "The server refused the token"),
            Self::NotFound(url) => write!(f, "The server has nothing at {url} (check whether the address needs /v1)"),
            Self::ToolsRefused(why) => write!(f, "This model or server cannot call tools ({why})"),
            Self::Refused { status, message } => write!(f, "The server said no ({status}): {message}"),
            Self::Malformed(why) => write!(f, "The server's answer could not be read ({why})"),
            Self::Cut => write!(f, "The answer stopped before the server finished it"),
        }
    }
}

impl std::error::Error for LlmError {}

/// At most this much of a server's error body is kept, so one bad answer cannot fill the window.
const MESSAGE_CAP: usize = 300;

/// Turns a refusal into an [`LlmError`]. `tools_sent` says whether the request carried tools, because only then can
/// a complaint about them mean "no tool calling".
pub(crate) fn refusal(status: u16, url: &str, body: &str, tools_sent: bool) -> LlmError {
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").map(super::stream::error_message).or_else(|| v.get("detail").map(|d| d.to_string())))
        .unwrap_or_else(|| body.trim().to_string());
    let message = cap(&message);
    match status {
        401 | 403 => LlmError::Unauthorized,
        404 if !message.to_ascii_lowercase().contains("model") => LlmError::NotFound(url.to_string()),
        _ if tools_sent && message.to_ascii_lowercase().contains("tool") => LlmError::ToolsRefused(message),
        _ => LlmError::Refused { status, message },
    }
}

fn cap(text: &str) -> String {
    if text.chars().count() <= MESSAGE_CAP {
        return text.to_string();
    }
    let mut out: String = text.chars().take(MESSAGE_CAP).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_used_as_written_less_a_trailing_slash() {
        let e = Endpoint::new(" http://box.lan:8080/v1/ ", "qwen").unwrap();
        assert_eq!(e.url("chat/completions"), "http://box.lan:8080/v1/chat/completions");
        assert_eq!(e.url("/models"), "http://box.lan:8080/v1/models");
        assert_eq!(e.host(), "box.lan:8080");
    }

    #[test]
    fn only_http_addresses_with_a_host_are_accepted() {
        for bad in ["", "box.lan:8080", "ftp://box", "http://", "https:///v1"] {
            assert_eq!(Endpoint::new(bad, "m"), Err(LlmError::BadAddress), "{bad:?}");
        }
        assert!(Endpoint::new("HTTPS://Box", "m").is_ok());
    }

    #[test]
    fn credentials_in_the_address_never_reach_the_host_sentence() {
        assert_eq!(Endpoint::new("http://me:secret@box:1/v1", "m").unwrap().host(), "box:1");
    }

    #[test]
    fn refusals_are_sorted_by_what_a_person_can_do_about_them() {
        assert_eq!(refusal(401, "u", "", false), LlmError::Unauthorized);
        assert_eq!(refusal(404, "http://x/models", "Not Found", false), LlmError::NotFound("http://x/models".into()));
        assert!(matches!(refusal(404, "u", r#"{"error":{"message":"model 'q' not found"}}"#, false), LlmError::Refused { status: 404, .. }));
        assert_eq!(
            refusal(400, "u", r#"{"error":"registry.ollama.ai/library/gemma does not support tools"}"#, true),
            LlmError::ToolsRefused("registry.ollama.ai/library/gemma does not support tools".into())
        );
        assert!(matches!(refusal(400, "u", r#"{"error":{"message":"bad tool"}}"#, false), LlmError::Refused { .. }));
        let LlmError::Refused { message, .. } = refusal(500, "u", &"x".repeat(1000), false) else { panic!() };
        assert_eq!(message.chars().count(), MESSAGE_CAP + 1);
    }
}
