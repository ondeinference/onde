//! On-device LLM inference powered by [mistral.rs](https://github.com/EricLBuehler/mistral.rs).
//!
//! This module provides a high-level, framework-agnostic API for running
//! LLM chat inference on-device across macOS, iOS, Windows, Linux, and Android.
//!
//! # Modules
//!
//! - [`engine`] — The main [`ChatEngine`](engine::ChatEngine) that wraps mistral.rs
//!   with conversation history, sampling config, and model lifecycle management.
//! - [`types`] — Shared types ([`ChatMessage`](types::ChatMessage),
//!   [`SamplingConfig`](types::SamplingConfig), [`InferenceResult`](types::InferenceResult), etc.)
//!   used by the engine and any UI layer.
//! - [`models`] — Model ID constants and rich metadata for all supported models.
//! - [`token`] — HuggingFace token resolution (build-time literal or on-disk cache).
//!
//! # Quick Start
//!
//! ```rust,ignore
//! use onde::inference::engine::ChatEngine;
//! use onde::inference::types::*;
//!
//! // Create engine and load the platform-appropriate default model.
//! let engine = ChatEngine::new();
//! engine.load_gguf_model(
//!     GgufModelConfig::platform_default(),
//!     Some("You are a helpful assistant.".into()),
//!     None, // platform-aware sampling defaults
//! ).await?;
//!
//! // Multi-turn chat (history is managed automatically).
//! let reply = engine.send_message("What is Rust's ownership model?").await?;
//! println!("{}", reply.text);
//!
//! let follow_up = engine.send_message("Can you give me an example?").await?;
//! println!("{}", follow_up.text);
//!
//! // One-shot generation (does NOT modify conversation history).
//! let enhanced = engine.generate(
//!     vec![ChatMessage::user("Expand this into a detailed prompt: a cat in space")],
//!     Some(SamplingConfig::deterministic()),
//! ).await?;
//! println!("{}", enhanced.text);
//!
//! // Streaming inference.
//! let mut rx = engine.stream_message("Tell me a story.").await?;
//! while let Some(chunk) = rx.recv().await {
//!     if !chunk.delta.is_empty() {
//!         print!("{}", chunk.delta);
//!     }
//!     if chunk.done {
//!         break;
//!     }
//! }
//!
//! // Cleanup.
//! engine.unload_model().await;
//! ```

pub mod engine;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffi;
pub mod models;
#[cfg(onde_native)]
mod streaming;
#[cfg(any(onde_web, test))]
#[cfg_attr(not(onde_web), allow(dead_code))]
pub(crate) mod text;
pub mod token;
pub mod types;
#[cfg(onde_web)]
mod web;

// Re-export the most commonly used items at the `inference::` level for
// ergonomic imports like `use onde::inference::{ChatEngine, ChatMessage, ...}`.
pub use engine::ChatEngine;
#[cfg(not(target_arch = "wasm32"))]
pub use ffi::{OndeChatEngine, StreamChunkListener};
pub use types::{
    ChatMessage,
    ChatRole,
    // Tool calling
    ChatTurn,
    CompletionDelta,
    CompletionResult,
    EngineInfo,
    EngineStatus,
    GgufModelConfig,
    InferenceError,
    InferenceResult,
    IsqModelConfig,
    SamplingConfig,
    StreamChunk,
    StreamOptions,
    ToolAwareResult,
    ToolCallInfo,
    ToolCallRequest,
    ToolCallingSupport,
    ToolDefinition,
    ToolResult,
    UqffModelConfig,
};
