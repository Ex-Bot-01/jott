//! Jott's core: the vault on disk and the `np` child process.
//!
//! Nothing in here knows a window exists. The webview asks for things through the
//! shell's commands; every decision about files, hashes and the protocol lives here
//! so it can be tested without a display server.

pub mod about;
pub mod app_config;
pub mod app_paths;
pub mod chat;
pub mod daily;
pub mod diagnostics;
pub mod embed_server;
pub mod hashes;
pub mod history;
pub mod ipc;
pub mod llm;
pub mod ingest;
pub mod np;
pub mod okf;
pub mod render;
pub mod sync;
pub mod vault;
