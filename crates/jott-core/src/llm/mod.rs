//! Talking to a self-hosted, OpenAI-compatible model server: chat completions, the model list, and the `/rerank`
//! shape for an external reranker.
//!
//! This lives in Jott rather than in np because np does not reach out over the network for a model, and Jott does
//! not change np. The webview never makes these calls and never holds a token: the shell asks the core, and the core
//! reads the token from the operating system's credential store for each call.

pub mod client;
pub mod endpoint;
pub mod secret;
pub mod stream;
pub mod tokens;
pub mod types;

pub use client::LlmClient;
pub use endpoint::{Endpoint, LlmError};
pub use secret::{MemorySecrets, SecretError, SecretStore, Slot, SystemSecrets};
pub use tokens::{Tokens, TokensStatus};
pub use types::{FunctionCall, Message, Ranked, Reply, Role, ToolCall, ToolSpec};
