// Copyright 2026 Seto Elkahfi (Onde Inference). All rights reserved.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! On-device LLM chat inference engine powered by [mistral.rs](https://github.com/EricLBuehler/mistral.rs).
//!
//! `ChatEngine` provides a high-level, framework-agnostic API for:
//!
//! - Loading GGUF-quantized models (the primary format for mobile/desktop)
//! - Multi-turn chat with conversation history management
//! - Both blocking (non-streaming) and streaming inference
//! - Model lifecycle management (load / unload / status)
//!
//! # Architecture
//!
//! ```text
//! ┌──────────────────────────────────────────┐
//! │  App / UniFFI binding / test             │
//! └──────────────┬───────────────────────────┘
//!                │  (framework-agnostic API)
//!                ▼
//! ┌──────────────────────────────────────────┐
//! │            ChatEngine                    │
//! │  ┌────────────────────────────────────┐  │
//! │  │ Mutex<Option<LoadedModel>>         │  │
//! │  │  · Arc<mistralrs::Model>           │  │
//! │  │  · config (GgufModelConfig)        │  │
//! │  │  · history (Vec<ChatMessage>)      │  │
//! │  │  · sampling (SamplingConfig)       │  │
//! │  └────────────────────────────────────┘  │
//! └──────────────┬───────────────────────────┘
//!                │  (delegates to)
//!                ▼
//! ┌──────────────────────────────────────────┐
//! │  mistralrs::Model                        │
//! │  (wraps Arc<MistralRs> engine thread)    │
//! └──────────────────────────────────────────┘
//! ```
//!
//! # Example
//!
//! ```rust,ignore
//! use onde::inference::engine::ChatEngine;
//! use onde::inference::types::*;
//!
//! let engine = ChatEngine::new();
//!
//! let config = GgufModelConfig {
//!     model_id: "bartowski/Qwen2.5-1.5B-Instruct-GGUF".into(),
//!     files: vec!["Qwen2.5-1.5B-Instruct-Q4_K_M.gguf".into()],
//!     tok_model_id: None,
//!     display_name: "Qwen 2.5 1.5B".into(),
//!     approx_memory: "~941 MB".into(),
//!     chat_template: None,
//! };
//!
//! engine.load_gguf_model(config, None).await?;
//! engine.set_system_prompt("You are a helpful assistant.");
//!
//! let result = engine.send_message("Hello!").await?;
//! println!("{}", result.text);
//! ```

#[cfg(onde_native)]
use std::sync::Arc;

#[cfg(onde_native)]
use tokio::sync::Mutex;

#[cfg(onde_native)]
use super::streaming::{broken_call_stops, recover_tool_call, ReasoningBudget, StreamSplitter};
use super::types::*;

// ── Platform-gated mistralrs imports ─────────────────────────────────────────

#[cfg(onde_native)]
use mistralrs::{
    CalledFunction, Function, GgufModelBuilder, Model, RequestBuilder, TextMessageRole,
    Tool as MistralTool, ToolCallResponse, ToolCallType, ToolChoice, ToolType,
    UqffTextModelBuilder,
};

#[cfg(onde_native)]
use std::collections::{HashMap, HashSet};
#[cfg(onde_native)]
use std::path::PathBuf;

// ISQ types are only used by load_isq_model, which is macOS-only.
#[cfg(target_os = "macos")]
use mistralrs::{IsqBits, TextModelBuilder};

// ── Internals ────────────────────────────────────────────────────────────────

/// How a model was loaded — carries the data needed for status reporting.
#[cfg(onde_native)]
enum LoadedModelConfig {
    Gguf(GgufModelConfig),
    Uqff(UqffModelConfig),
    #[cfg(target_os = "macos")]
    Isq(IsqModelConfig),
}

#[cfg(onde_native)]
impl LoadedModelConfig {
    fn display_name(&self) -> &str {
        match self {
            LoadedModelConfig::Gguf(c) => &c.display_name,
            LoadedModelConfig::Uqff(c) => &c.display_name,
            #[cfg(target_os = "macos")]
            LoadedModelConfig::Isq(c) => &c.display_name,
        }
    }

    fn approx_memory(&self) -> &str {
        match self {
            LoadedModelConfig::Gguf(c) => &c.approx_memory,
            LoadedModelConfig::Uqff(c) => &c.approx_memory,
            #[cfg(target_os = "macos")]
            LoadedModelConfig::Isq(c) => &c.approx_memory,
        }
    }
}

/// State of a loaded model held inside the engine's mutex.
#[cfg(onde_native)]
struct LoadedModel {
    /// The mistral.rs model handle. `Model` wraps `Arc<MistralRs>` so
    /// cloning is a cheap pointer copy — safe to snapshot before inference
    /// while releasing the mutex.
    model: Arc<Model>,
    /// Configuration used to load this model (kept for status reporting).
    config: LoadedModelConfig,
    /// Conversation history (system prompt is stored separately).
    history: Vec<HistoryEntry>,
    /// System prompt prepended to every request.
    system_prompt: Option<String>,
    /// Sampling parameters for generation.
    sampling: SamplingConfig,
}

/// What it takes to report one reply to Pulse.
#[cfg(onde_native)]
struct ReplyReport {
    model_id: String,
    country: Option<String>,
}

#[cfg(onde_native)]
impl ReplyReport {
    /// Count the reply. `tokens` is the completion tokens and the milliseconds
    /// spent generating them, where the model reported them.
    fn finish(
        self,
        elapsed: std::time::Duration,
        ttft_ms: Option<u64>,
        status: crate::pulse::Status,
        tokens: Option<(u64, u64)>,
    ) {
        let (completion_tokens, generation_ms) = tokens.unwrap_or_default();
        crate::pulse::record_reply(
            &self.model_id,
            self.country.as_deref(),
            crate::pulse::Reply {
                status,
                duration_ms: elapsed.as_millis() as u64,
                ttft_ms,
                completion_tokens,
                generation_ms,
            },
        );
    }
}

/// Completion tokens and generation time, as Pulse counts them.
#[cfg(onde_native)]
fn generated(usage: &mistralrs::Usage) -> (u64, u64) {
    (
        usage.completion_tokens as u64,
        (f64::from(usage.total_completion_time_sec) * 1000.0) as u64,
    )
}

/// Report a reply that arrives all at once, so it has no time to first token.
/// Counts a streamed reply once. Dropping it before [`done`](Self::done) means
/// the caller gave up on the turn, which counts as cancelled.
#[cfg(onde_native)]
struct StreamedReport {
    report: Option<ReplyReport>,
    started: std::time::Instant,
    ttft_ms: Option<u64>,
}

#[cfg(onde_native)]
impl StreamedReport {
    fn new(report: ReplyReport) -> Self {
        Self {
            report: Some(report),
            started: std::time::Instant::now(),
            ttft_ms: None,
        }
    }

    fn first_token(&mut self) {
        let started = self.started;
        self.ttft_ms
            .get_or_insert_with(|| started.elapsed().as_millis() as u64);
    }

    fn done(&mut self, status: crate::pulse::Status, tokens: Option<(u64, u64)>) {
        if let Some(report) = self.report.take() {
            report.finish(self.started.elapsed(), self.ttft_ms, status, tokens);
        }
    }
}

#[cfg(onde_native)]
impl Drop for StreamedReport {
    fn drop(&mut self) {
        self.done(crate::pulse::Status::Cancelled, None);
    }
}

#[cfg(onde_native)]
fn finish_blocking<E>(
    report: ReplyReport,
    response: &Result<mistralrs::ChatCompletionResponse, E>,
    elapsed: std::time::Duration,
) {
    let answered = response
        .as_ref()
        .ok()
        .filter(|response| !response.choices.is_empty());
    let status = match answered {
        Some(_) => crate::pulse::Status::Success,
        None => crate::pulse::Status::Error,
    };
    report.finish(
        elapsed,
        None,
        status,
        answered.map(|response| generated(&response.usage)),
    );
}

/// An entry in the conversation history (internal only).
/// Supports tool-related messages alongside regular text.
#[cfg(onde_native)]
#[derive(Debug, Clone)]
enum HistoryEntry {
    /// A regular text message (user, assistant, system).
    Text(ChatMessage),
    /// An assistant response that includes tool calls.
    AssistantToolCall {
        content: String,
        tool_calls: Vec<ToolCallRequest>,
    },
    /// A tool execution result.
    ToolResult {
        tool_call_id: String,
        content: String,
    },
}

// ═════════════════════════════════════════════════════════════════════════════
// ChatEngine — the public API
// ═════════════════════════════════════════════════════════════════════════════

/// A reusable on-device LLM chat inference engine.
///
/// Thread-safe (`Send + Sync`) — safe to store in a `once_cell::sync::Lazy`,
/// `tokio::sync::OnceCell`, or shared application state.
///
/// All mutating operations acquire an internal `tokio::sync::Mutex`.  The
/// mutex is released *before* the actual (potentially slow) model inference
/// runs, so other tasks can still query status or history while generation
/// is in progress.
#[cfg(onde_native)]
pub struct ChatEngine {
    inner: Mutex<Option<LoadedModel>>,
    /// Device-declared ISO 3166-1 alpha-2 country for the public Pulse globe
    /// (spec 0008). `None` writes no geography.
    pulse_country: Option<String>,
}

/// The configuration of a model named by the server.
#[cfg(onde_native)]
fn assigned_config(
    repo: &str,
    file: &str,
    name: Option<String>,
    size_bytes: Option<i64>,
) -> GgufModelConfig {
    #[cfg(target_os = "android")]
    let tok_model_id = super::models::tok_model_id_for_repo(repo).map(|s| s.to_string());
    #[cfg(not(target_os = "android"))]
    let tok_model_id: Option<String> = None;

    let approx_memory = size_bytes
        .map(|b| {
            let gb = b as f64 / 1_073_741_824.0;
            if gb >= 1.0 {
                format!("~{:.2} GB", gb)
            } else {
                format!("~{} MB", b / 1_048_576)
            }
        })
        .unwrap_or_else(|| "—".to_string());

    GgufModelConfig {
        model_id: repo.to_string(),
        files: vec![file.to_string()],
        tok_model_id,
        display_name: name.unwrap_or_else(|| repo.to_string()),
        approx_memory,
        chat_template: None,
    }
}

#[cfg(onde_native)]
impl ChatEngine {
    // ── Construction ─────────────────────────────────────────────────────

    /// Create a new engine with no model loaded.
    pub fn new() -> Self {
        crate::install_panic_hook_once();
        Self {
            inner: Mutex::new(None),
            pulse_country: None,
        }
    }

    /// The same as [`new`](Self::new). Since 1.8.0 Pulse reports are filed by
    /// publishable key (`onde::pulse::set_key`), so the app id is not used.
    pub fn with_app_id(_onde_app_id: Option<String>) -> Self {
        Self::new()
    }

    /// Declare the device's country for Pulse. Pass the ISO 3166-1 alpha-2
    /// region (for example `"SE"`), never a full locale string or anything
    /// derived from the network. Without it the OS locale's region is used.
    ///
    /// UniFFI hosts can set `ONDE_PULSE_COUNTRY` instead, and
    /// `ONDE_DISABLE_PULSE_GEOGRAPHY=1` leaves the country out.
    pub fn with_pulse_country(mut self, country_code: Option<String>) -> Self {
        self.pulse_country = country_code;
        self
    }

    fn reply_report(&self, config: &LoadedModelConfig) -> ReplyReport {
        let model_id = match config {
            LoadedModelConfig::Gguf(c) => &c.model_id,
            LoadedModelConfig::Uqff(c) => &c.model_id,
            #[cfg(target_os = "macos")]
            LoadedModelConfig::Isq(c) => &c.model_id,
        };
        ReplyReport {
            model_id: model_id.clone(),
            country: self.pulse_country.clone(),
        }
    }

    // ── Model lifecycle ──────────────────────────────────────────────────

    /// Load a GGUF model into the engine.
    ///
    /// If a model is already loaded it will be unloaded first (the previous
    /// `Model` is dropped, which terminates its engine thread).
    ///
    /// # Arguments
    ///
    /// * `config`         — Which model to load (repo ID, filename, etc.).
    /// * `system_prompt`  — Optional system prompt to prepend to every request.
    /// * `sampling`       — Sampling parameters; pass `None` for platform-aware
    ///   defaults (mobile gets [`SamplingConfig::mobile`],
    ///   desktop gets [`SamplingConfig::default`]).
    ///
    /// # Errors
    ///
    /// Returns [`InferenceError::ModelBuild`] if the model fails to download
    /// or load.
    pub async fn load_gguf_model(
        &self,
        config: GgufModelConfig,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        self.load_gguf_from(config, None, system_prompt, sampling)
            .await
    }

    /// [`Self::load_gguf_model`], reading the files from `folder` when given.
    /// `config.model_id` still names the model.
    async fn load_gguf_from(
        &self,
        config: GgufModelConfig,
        folder: Option<std::path::PathBuf>,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        use log::info;
        use std::time::Instant;

        info!(
            "ChatEngine: loading GGUF model {} (files: {:?})",
            config.model_id, config.files
        );

        // ── Sandboxed platforms: seed GLOBAL_HF_CACHE ────────────────────
        //
        // On sandboxed platforms the default `~/.cache/huggingface/hub` path
        // is either inaccessible or non-existent:
        //   - Android: `dirs::home_dir()` returns `None` → `Cache::default()` panics.
        //   - iOS/tvOS: `~/.cache` is outside the app container → os error 1.
        //
        // The `get_paths_gguf!` macro in mistralrs falls back to
        // `Cache::default()` when `GLOBAL_HF_CACHE` (a OnceLock) is empty.
        //
        // `HF_HOME` must be set by the host app (via `configure_cache_dir`
        // or `download_model(app_data_dir:)`) before any model load.
        // `get_or_init` is a no-op if already seeded — safe to call repeatedly.
        #[cfg(any(
            target_os = "android",
            target_os = "ios",
            target_os = "tvos",
            target_os = "visionos",
            target_os = "watchos"
        ))]
        {
            let hf_home = std::env::var("HF_HOME")
                .map(std::path::PathBuf::from)
                .map_err(|_| InferenceError::ModelBuild {
                    reason: "HF_HOME is not set — cannot initialise HF cache. \
                             On iOS/tvOS/Android, call configure_cache_dir() or \
                             download_model(app_data_dir:) before load_gguf_model()."
                        .to_string(),
                })?;
            let hf_hub_cache = hf_home.join("hub");
            if let Err(e) = std::fs::create_dir_all(&hf_hub_cache) {
                log::warn!(
                    "ChatEngine: could not create HF hub cache dir {}: {}",
                    hf_hub_cache.display(),
                    e
                );
            }
            mistralrs_core::GLOBAL_HF_CACHE
                .get_or_init(|| hf_hub::Cache::new(hf_hub_cache.clone()));
            std::env::set_var("HF_HUB_CACHE", &hf_hub_cache);
            log::debug!(
                "ChatEngine: GLOBAL_HF_CACHE seeded at {}",
                hf_hub_cache.display()
            );
        }

        if folder.is_none() {
            // Clean up stale HF cache artefacts before loading.
            crate::hf_cache::clean_stale_lock_files(&config.model_id);
            crate::hf_cache::repair_hf_cache_symlinks(&config.model_id);

            // If the blob was downloaded but the process was killed before hf-hub
            // created the snapshot entry, hf-hub will re-download. Create the
            // missing snapshot hard links so the cache hit succeeds.
            let file_refs: Vec<&str> = config.files.iter().map(|s| s.as_str()).collect();
            crate::hf_cache::ensure_snapshot_entries(&config.model_id, &file_refs);
        }

        let start = Instant::now();

        // mistral.rs takes a folder where it takes a repository id.
        let source = folder.map_or_else(
            || config.model_id.clone(),
            |folder| folder.to_string_lossy().into_owned(),
        );
        let mut builder = GgufModelBuilder::new(source, config.files.clone())
            .with_token_source(super::token::hf_token_source())
            .with_logging();

        // tvOS: Apple TV 4K has only 4 GB RAM. Reduce memory footprint by
        // limiting concurrent sequences, disabling the prefix cache,
        // disabling the KV cache, and capping context length at 512 tokens
        // so the auto device mapper allocates far less memory.
        #[cfg(target_os = "tvos")]
        {
            builder = builder
                .with_max_num_seqs(1)
                .with_prefix_cache_n(mistralrs::PrefixCacheCapacity::DISABLED)
                .with_no_kv_cache()
                .with_max_model_len(512);
        }

        // Upstream #2493 made Metal paged attention the default; its KV block
        // pool is too large for the memory budget of Apple's mobile targets.
        #[cfg(any(
            target_os = "ios",
            target_os = "tvos",
            target_os = "visionos",
            target_os = "watchos"
        ))]
        {
            builder = builder.without_paged_attn();
        }

        // On Android the GGUF embedded tokenizer is not supported by the
        // candle backend — an explicit tok_model_id is required.
        if let Some(ref tok_id) = config.tok_model_id {
            builder = builder.with_tok_model_id(tok_id);
        }

        // Some older GGUF files (e.g. TheBloke) do not embed a chat template.
        if let Some(ref template) = config.chat_template {
            builder = builder.with_chat_template(template);
        }

        let model = builder
            .build()
            .await
            .map_err(|e| InferenceError::ModelBuild {
                reason: format!("Failed to build {} model: {}", config.display_name, e),
            })?;

        let elapsed = start.elapsed();

        let sampling = sampling.unwrap_or_else(|| {
            if config.uses_extended_thinking() {
                SamplingConfig::reasoning()
            } else if cfg!(any(
                target_os = "ios",
                target_os = "tvos",
                target_os = "visionos",
                target_os = "watchos",
                target_os = "android"
            )) {
                SamplingConfig::mobile()
            } else {
                SamplingConfig::default()
            }
        });

        info!(
            "ChatEngine: model {} loaded in {} (sampling: temp={:?}, max_tokens={:?})",
            config.display_name,
            format_duration(elapsed),
            sampling.temperature,
            sampling.max_tokens,
        );

        // Capture before config is moved into LoadedModel.
        let pulse_model_id = config.model_id.clone();

        // Swap the new model in and take the old one out — all under the lock
        // so the engine is never seen as None by a concurrent prompt.  Then
        // drop the old weights *outside* the lock so we don't block inference
        // while the allocator frees potentially several GB of tensors.
        let old_model = {
            let mut guard = self.inner.lock().await;
            guard.replace(LoadedModel {
                model: Arc::new(model),
                config: LoadedModelConfig::Gguf(config),
                history: Vec::new(),
                system_prompt,
                sampling,
            })
        };
        drop(old_model); // free old weights outside the lock

        crate::pulse::record_load(
            &pulse_model_id,
            self.pulse_country.as_deref(),
            elapsed.as_millis() as u64,
        );

        Ok(elapsed)
    }

    /// Load a UQFF model into the engine.
    ///
    /// UQFF stores pre-quantised weights and loads directly
    /// without runtime conversion.  `config.model_id` is still required for
    /// tokenizer and base model config resolution; `config.files` contains the
    /// first shard or explicit UQFF shard filenames.
    ///
    /// If a model is already loaded it will be unloaded first.
    ///
    /// # Errors
    ///
    /// Returns [`InferenceError::ModelBuild`] if the model fails to download
    /// or load.
    pub async fn load_uqff_model(
        &self,
        config: UqffModelConfig,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        use log::info;
        use std::time::Instant;

        if config.files.is_empty() {
            return Err(InferenceError::ModelBuild {
                reason: "UQFF model config must include at least one UQFF file or shorthand."
                    .to_string(),
            });
        }

        info!(
            "ChatEngine: loading UQFF model {} (files: {:?})",
            config.model_id, config.files
        );

        #[cfg(any(
            target_os = "android",
            target_os = "ios",
            target_os = "tvos",
            target_os = "visionos",
            target_os = "watchos"
        ))]
        {
            let hf_home = std::env::var("HF_HOME")
                .map(std::path::PathBuf::from)
                .map_err(|_| InferenceError::ModelBuild {
                    reason: "HF_HOME is not set — cannot initialise HF cache. \
                             On iOS/tvOS/Android, call configure_cache_dir() or \
                             download_model(app_data_dir:) before load_uqff_model()."
                        .to_string(),
                })?;
            let hf_hub_cache = hf_home.join("hub");
            if let Err(e) = std::fs::create_dir_all(&hf_hub_cache) {
                log::warn!(
                    "ChatEngine: could not create HF hub cache dir {}: {}",
                    hf_hub_cache.display(),
                    e
                );
            }
            mistralrs_core::GLOBAL_HF_CACHE
                .get_or_init(|| hf_hub::Cache::new(hf_hub_cache.clone()));
            std::env::set_var("HF_HUB_CACHE", &hf_hub_cache);
            log::debug!(
                "ChatEngine: GLOBAL_HF_CACHE seeded at {}",
                hf_hub_cache.display()
            );
        }

        crate::hf_cache::clean_stale_lock_files(&config.model_id);
        crate::hf_cache::repair_hf_cache_symlinks(&config.model_id);

        let start = Instant::now();
        let uqff_files: Vec<PathBuf> = config.files.iter().map(PathBuf::from).collect();

        let mut builder = UqffTextModelBuilder::new(&config.model_id, uqff_files)
            .into_inner()
            .with_token_source(super::token::hf_token_source())
            .with_logging();

        #[cfg(target_os = "tvos")]
        {
            builder = builder
                .with_max_num_seqs(1)
                .with_prefix_cache_n(mistralrs::PrefixCacheCapacity::DISABLED)
                .with_no_kv_cache()
                .with_max_model_len(512);
        }

        // Upstream #2493 made Metal paged attention the default; its KV block
        // pool is too large for the memory budget of Apple's mobile targets.
        #[cfg(any(
            target_os = "ios",
            target_os = "tvos",
            target_os = "visionos",
            target_os = "watchos"
        ))]
        {
            builder = builder.without_paged_attn();
        }

        if let Some(ref template) = config.chat_template {
            builder = builder.with_chat_template(template);
        }

        let model = builder
            .build()
            .await
            .map_err(|e| InferenceError::ModelBuild {
                reason: format!("Failed to build UQFF model {}: {}", config.display_name, e),
            })?;

        let elapsed = start.elapsed();

        let sampling = sampling.unwrap_or_else(|| {
            if cfg!(any(
                target_os = "ios",
                target_os = "tvos",
                target_os = "visionos",
                target_os = "watchos",
                target_os = "android"
            )) {
                SamplingConfig::mobile()
            } else {
                SamplingConfig::default()
            }
        });

        info!(
            "ChatEngine: UQFF model {} loaded in {} (sampling: temp={:?}, max_tokens={:?})",
            config.display_name,
            format_duration(elapsed),
            sampling.temperature,
            sampling.max_tokens,
        );

        let pulse_model_id = config.model_id.clone();

        let old_model = {
            let mut guard = self.inner.lock().await;
            guard.replace(LoadedModel {
                model: Arc::new(model),
                config: LoadedModelConfig::Uqff(config),
                history: Vec::new(),
                system_prompt,
                sampling,
            })
        };
        drop(old_model);

        crate::pulse::record_load(
            &pulse_model_id,
            self.pulse_country.as_deref(),
            elapsed.as_millis() as u64,
        );

        Ok(elapsed)
    }

    /// Fetch the model assigned to this Onde app from the SDK model-config
    /// endpoint and load it.
    ///
    /// Authenticates using the app's own `onde_app_id` + `onde_app_secret`
    /// (the SDK credentials shown in the ondeinference.com dashboard).
    /// No end-user JWT is required — model assignment is an operator-level
    /// configuration that is independent of which user is currently signed in.
    /// The secret may be empty for a public model.
    ///
    /// When the assignment names a version, exactly that file is downloaded
    /// from its Hub, and it is loaded only if its SHA-256 matches. If the
    /// server or the download cannot be used, the last version that passed
    /// that check is loaded instead. A Hugging Face token is sent to
    /// huggingface.co only.
    ///
    /// **Fallback behaviour:**
    /// - HTTP 404 (no model assigned) → loads [`GgufModelConfig::platform_default()`].
    /// - Missing `hf_repo_id` or `gguf_file` in response → loads platform default.
    /// - No network or a server error → the last checked version, if there is one.
    /// - An assigned version that fails its download, its hash check or the load
    ///   → the last checked version, if there is one.
    /// - Anything else → returns [`InferenceError::ModelBuild`] so the caller
    ///   can apply its own fallback.
    pub async fn load_assigned_model(
        &self,
        environment: smbcloud_gresiq_sdk::Environment,
        onde_app_id: &str,
        onde_app_secret: &str,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        self.load_assigned_model_or(
            environment,
            onde_app_id,
            onde_app_secret,
            GgufModelConfig::platform_default(),
            system_prompt,
            sampling,
        )
        .await
    }

    /// [`Self::load_assigned_model`] with your own model for an app that has
    /// none assigned, in place of [`GgufModelConfig::platform_default()`].
    /// Use it when your app needs a model that can do something the default
    /// cannot, such as calling your tools.
    pub async fn load_assigned_model_or(
        &self,
        environment: smbcloud_gresiq_sdk::Environment,
        onde_app_id: &str,
        onde_app_secret: &str,
        unassigned: GgufModelConfig,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        use crate::assigned::{self, Answer, Store};
        use log::{error, info, warn};

        let base = format!(
            "{}://{}",
            environment.api_protocol(),
            environment.api_host()
        );
        let answer = assigned::ask(&base, onde_app_id, onde_app_secret).await;
        // On Apple mobile and Android this is inside `HF_HOME`, which the app sets.
        let store =
            crate::hf_cache::hf_cache_dir().map(|cache| Store::new(cache.join("onde-assigned")));
        let last_checked = || {
            let store = store.as_ref()?;
            let pinned = store.recall(onde_app_id)?;
            let folder = store.folder_of(&pinned);
            Some((pinned, folder))
        };
        let failed = |reason: String| InferenceError::ModelBuild { reason };

        let assignment = match answer {
            Answer::Assigned(assignment) => assignment,
            Answer::Nothing => {
                warn!(
                    "ChatEngine: no model assigned to Onde app {onde_app_id}; loading {}.",
                    unassigned.display_name
                );
                if let Some(store) = &store {
                    store.forget(onde_app_id);
                }
                return self
                    .load_gguf_model(unassigned, system_prompt, sampling)
                    .await;
            }
            Answer::Unreachable(reason) => {
                let Some((pinned, folder)) = last_checked() else {
                    return Err(failed(reason));
                };
                warn!("ChatEngine: {reason}; loading the last checked version.");
                return self
                    .load_pinned(pinned, folder, system_prompt, sampling)
                    .await;
            }
            Answer::Failed(reason) => return Err(failed(reason)),
        };

        let hf_repo_id = assignment.hf_repo_id.as_deref().unwrap_or_default();
        let gguf_file = assignment.gguf_file.as_deref().unwrap_or_default();

        if hf_repo_id.is_empty() || gguf_file.is_empty() {
            warn!(
                "ChatEngine: model_config response missing hf_repo_id or gguf_file; \
                 loading {}.",
                unassigned.display_name
            );
            return self
                .load_gguf_model(unassigned, system_prompt, sampling)
                .await;
        }

        if let Some(pinned) = assignment.pinned() {
            let store = store
                .as_ref()
                .ok_or_else(|| failed("There is no folder to keep models in.".to_string()))?;
            info!(
                "ChatEngine: assigned {} / {} at {}",
                pinned.repo, pinned.file, pinned.revision
            );
            let token = super::token::hf_token();
            // A version that cannot be fetched, or does not load once fetched,
            // must not leave the app without the one that was working.
            let failure = match store.fetch(&pinned, token.as_deref()).await {
                Ok(folder) => match self
                    .load_pinned(
                        pinned.clone(),
                        folder,
                        system_prompt.clone(),
                        sampling.clone(),
                    )
                    .await
                {
                    Ok(elapsed) => {
                        store.remember(onde_app_id, &pinned);
                        return Ok(elapsed);
                    }
                    Err(error) => error,
                },
                Err(reason) => failed(reason),
            };
            let Some((previous, folder)) = last_checked().filter(|(last, _)| *last != pinned)
            else {
                return Err(failure);
            };
            error!("ChatEngine: {failure} Loading the last checked version.");
            return self
                .load_pinned(previous, folder, system_prompt, sampling)
                .await;
        }

        // Without a version there is no hash to check another Hub's file against.
        if assignment.is_on_another_hub() {
            return Err(failed(format!(
                "{hf_repo_id} is on another Hub and its assignment names no version."
            )));
        }

        let config = assigned_config(
            hf_repo_id,
            gguf_file,
            assignment.name.clone(),
            assignment.approx_size_bytes,
        );
        info!(
            "ChatEngine: resolved SDK model assignment → {} / {} ({})",
            hf_repo_id, gguf_file, config.approx_memory
        );
        let elapsed = self
            .load_gguf_model(config, system_prompt, sampling)
            .await?;
        // The app has moved on from any version it had.
        if let Some(store) = &store {
            store.forget(onde_app_id);
        }
        Ok(elapsed)
    }

    async fn load_pinned(
        &self,
        pinned: crate::assigned::PinnedFile,
        folder: std::path::PathBuf,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        let config = assigned_config(&pinned.repo, &pinned.file, pinned.name, pinned.size_bytes);
        self.load_gguf_from(config, Some(folder), system_prompt, sampling)
            .await
    }

    /// Load an ISQ (in-situ quantised) model into the engine.
    ///
    /// Unlike [`load_gguf_model`], this downloads the full-precision safetensors
    /// from HuggingFace and quantises the weights in-situ on Metal (macOS only).
    /// The quantisation happens once at load time; subsequent inference uses the
    /// compressed weights.
    ///
    /// # macOS only
    ///
    /// ISQ with Metal requires the `metal` feature on mistral.rs and is therefore
    /// restricted to macOS at the Rust level.  Other platforms should continue to
    /// use [`load_gguf_model`] with pre-quantised GGUF files.
    ///
    /// # Arguments
    ///
    /// * `config`        — Which model to load and with how many ISQ bits.
    /// * `system_prompt` — Optional system prompt prepended to every request.
    /// * `sampling`      — Sampling parameters; `None` uses [`SamplingConfig::default`].
    ///
    /// # Errors
    ///
    /// Returns [`InferenceError::ModelBuild`] if the model fails to download
    /// or quantise.
    #[cfg(target_os = "macos")]
    pub async fn load_isq_model(
        &self,
        config: IsqModelConfig,
        system_prompt: Option<String>,
        sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        use log::info;
        use std::time::Instant;

        info!(
            "ChatEngine: loading ISQ model {} (bits={})",
            config.model_id, config.isq_bits
        );

        // Clean up stale HF cache artefacts before loading.
        crate::hf_cache::clean_stale_lock_files(&config.model_id);
        crate::hf_cache::repair_hf_cache_symlinks(&config.model_id);

        let start = Instant::now();

        // Choose ISQ bit width.
        let isq_bits = match config.isq_bits {
            8 => IsqBits::Eight,
            _ => IsqBits::Four, // default to 4-bit
        };

        let model = TextModelBuilder::new(&config.model_id)
            .with_token_source(super::token::hf_token_source())
            .with_auto_isq(isq_bits)
            .with_logging()
            .build()
            .await
            .map_err(|e| InferenceError::ModelBuild {
                reason: format!("Failed to build ISQ model {}: {}", config.display_name, e),
            })?;

        let elapsed = start.elapsed();

        let sampling = sampling.unwrap_or_default();

        info!(
            "ChatEngine: ISQ model {} loaded in {} (sampling: temp={:?}, max_tokens={:?})",
            config.display_name,
            format_duration(elapsed),
            sampling.temperature,
            sampling.max_tokens,
        );

        crate::pulse::record_load(
            &config.model_id,
            self.pulse_country.as_deref(),
            elapsed.as_millis() as u64,
        );

        let mut guard = self.inner.lock().await;
        *guard = Some(LoadedModel {
            model: Arc::new(model),
            config: LoadedModelConfig::Isq(config),
            history: Vec::new(),
            system_prompt,
            sampling,
        });

        Ok(elapsed)
    }

    /// Unload the current model, freeing all memory.
    ///
    /// Dropping the `Model` sends a `Terminate` message to the mistral.rs
    /// engine thread, which tears down the KV cache, activations, and model
    /// weights.
    ///
    /// Returns the display name of the model that was unloaded, or `None`
    /// if no model was loaded.
    pub async fn unload_model(&self) -> Option<String> {
        let mut guard = self.inner.lock().await;
        if let Some(loaded) = guard.take() {
            let name = loaded.config.display_name().to_string();
            log::info!("ChatEngine: unloading model {}", name);
            // `loaded` is dropped here → Model → Arc<MistralRs> (last ref)
            // → MistralRs::drop() → engine thread termination.
            Some(name)
        } else {
            log::debug!("ChatEngine: unload_model called but no model was loaded.");
            None
        }
    }

    /// Check whether a model is currently loaded.
    pub async fn is_loaded(&self) -> bool {
        self.inner.lock().await.is_some()
    }

    /// Get a snapshot of the engine's current state.
    pub async fn info(&self) -> EngineInfo {
        let guard = self.inner.lock().await;
        match guard.as_ref() {
            Some(loaded) => EngineInfo {
                status: EngineStatus::Ready,
                model_name: Some(loaded.config.display_name().to_string()),
                approx_memory: Some(loaded.config.approx_memory().to_string()),
                history_length: loaded.history.len() as u64,
            },
            None => EngineInfo {
                status: EngineStatus::Unloaded,
                model_name: None,
                approx_memory: None,
                history_length: 0u64,
            },
        }
    }

    // ── System prompt ────────────────────────────────────────────────────

    /// Set or replace the system prompt.
    ///
    /// The system prompt is prepended to every inference request (it is NOT
    /// stored in the conversation history).
    pub async fn set_system_prompt(&self, prompt: impl Into<String>) {
        if let Some(loaded) = self.inner.lock().await.as_mut() {
            loaded.system_prompt = Some(prompt.into());
        }
    }

    /// Clear the system prompt.
    pub async fn clear_system_prompt(&self) {
        if let Some(loaded) = self.inner.lock().await.as_mut() {
            loaded.system_prompt = None;
        }
    }

    // ── Sampling configuration ───────────────────────────────────────────

    /// Replace the sampling configuration.
    pub async fn set_sampling(&self, sampling: SamplingConfig) {
        if let Some(loaded) = self.inner.lock().await.as_mut() {
            loaded.sampling = sampling;
        }
    }

    // ── Conversation history ─────────────────────────────────────────────

    /// Get a clone of the full conversation history.
    ///
    /// Tool-related history entries are converted back to plain
    /// [`ChatMessage`] values (assistant tool-call entries become assistant
    /// messages with just their text content; tool results are omitted).
    pub async fn history(&self) -> Vec<ChatMessage> {
        let guard = self.inner.lock().await;
        match guard.as_ref() {
            Some(loaded) => loaded
                .history
                .iter()
                .filter_map(|entry| match entry {
                    HistoryEntry::Text(msg) => Some(msg.clone()),
                    HistoryEntry::AssistantToolCall { content, .. } => {
                        Some(ChatMessage::assistant(content))
                    }
                    HistoryEntry::ToolResult { .. } => None,
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// Clear the conversation history but keep the model loaded.
    ///
    /// Returns the number of turns that were removed.
    pub async fn clear_history(&self) -> usize {
        let mut guard = self.inner.lock().await;
        match guard.as_mut() {
            Some(loaded) => {
                let count = loaded.history.len();
                loaded.history.clear();
                log::info!("ChatEngine: cleared {} history turns.", count);
                count
            }
            None => 0,
        }
    }

    /// Append a message to history without running inference.
    ///
    /// Useful for restoring a saved conversation or injecting context.
    pub async fn push_history(&self, message: ChatMessage) {
        if let Some(loaded) = self.inner.lock().await.as_mut() {
            loaded.history.push(HistoryEntry::Text(message));
        }
    }

    // ── Non-streaming inference ──────────────────────────────────────────

    /// Send a user message and receive a complete assistant reply.
    ///
    /// The user message and assistant reply are automatically appended to
    /// the conversation history on success.
    ///
    /// # Errors
    ///
    /// - [`InferenceError::NoModelLoaded`] if no model is loaded.
    /// - [`InferenceError::Inference`] if the model fails to generate.
    pub async fn send_message(
        &self,
        user_message: impl Into<String>,
    ) -> Result<InferenceResult, InferenceError> {
        let user_message = user_message.into();

        // ── 1. Snapshot model handle + build request, then release lock ──
        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let request = self::build_request(loaded, &user_message);
            let report = self.reply_report(&loaded.config);
            (loaded.model.clone(), request, report)
        }; // ← mutex released before inference

        log::info!(
            "ChatEngine: inference START — message: \"{}\"",
            truncate_for_log(&user_message, 100)
        );

        // ── 2. Run inference (potentially slow — mutex is NOT held) ──────
        let start = std::time::Instant::now();
        let response = model.send_chat_request(request).await;
        let elapsed = start.elapsed();
        finish_blocking(report, &response, elapsed);
        let response = response.map_err(|e| InferenceError::Inference {
            reason: e.to_string(),
        })?;

        let reply = response.choices[0]
            .message
            .content
            .as_ref()
            .map(|c| c.trim().to_string())
            .unwrap_or_else(|| "(empty response)".to_string());

        let finish_reason = response.choices[0].finish_reason.clone();

        log::info!(
            "ChatEngine: inference END — {} — reply: \"{}\"",
            format_duration(elapsed),
            truncate_for_log(&reply, 100)
        );

        // ── 3. Persist turns to history (brief lock re-acquisition) ──────
        {
            let mut guard = self.inner.lock().await;
            if let Some(loaded) = guard.as_mut() {
                loaded
                    .history
                    .push(HistoryEntry::Text(ChatMessage::user(user_message)));
                loaded
                    .history
                    .push(HistoryEntry::Text(ChatMessage::assistant(reply.clone())));
            }
        }

        Ok(InferenceResult {
            text: reply,
            duration_secs: elapsed.as_secs_f64(),
            duration_display: format_duration(elapsed),
            finish_reason,
            tool_calls: vec![],
        })
    }

    /// Run inference on an explicit list of messages WITHOUT modifying the
    /// engine's internal history.
    ///
    /// This is useful for one-shot prompts (e.g. prompt enhancement) where
    /// you don't want side-effects on the main conversation.
    ///
    /// The system prompt set on the engine is still prepended.
    pub async fn generate(
        &self,
        messages: Vec<ChatMessage>,
        sampling: Option<SamplingConfig>,
    ) -> Result<InferenceResult, InferenceError> {
        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;

            let sampling = sampling.as_ref().unwrap_or(&loaded.sampling);
            let mut req = RequestBuilder::new();

            // Apply sampling parameters.
            req = apply_sampling(req, sampling);

            // System prompt.
            if let Some(ref sp) = loaded.system_prompt {
                req = req.add_message(TextMessageRole::System, sp);
            }

            // Provided messages.
            for msg in &messages {
                req = req.add_message(chat_role_to_mistral(&msg.role), &msg.content);
            }

            let report = self.reply_report(&loaded.config);
            (loaded.model.clone(), req, report)
        };

        let start = std::time::Instant::now();
        let response = model.send_chat_request(request).await;
        let elapsed = start.elapsed();
        finish_blocking(report, &response, elapsed);
        let response = response.map_err(|e| InferenceError::Inference {
            reason: e.to_string(),
        })?;

        let reply = response.choices[0]
            .message
            .content
            .as_ref()
            .map(|c| c.trim().to_string())
            .unwrap_or_else(|| "(empty response)".to_string());

        let finish_reason = response.choices[0].finish_reason.clone();

        Ok(InferenceResult {
            text: reply,
            duration_secs: elapsed.as_secs_f64(),
            duration_display: format_duration(elapsed),
            finish_reason,
            tool_calls: vec![],
        })
    }

    // ── Streaming inference ──────────────────────────────────────────────

    /// Send a user message and receive an async stream of token chunks.
    ///
    /// The user message and full assembled reply are automatically appended
    /// to the conversation history once the stream finishes.
    ///
    /// # Returns
    ///
    /// A `tokio::sync::mpsc::Receiver<StreamChunk>`.  The caller should
    /// receive from it until `chunk.done == true` or the channel closes.
    ///
    /// # Errors
    ///
    /// Returns immediately with [`InferenceError::NoModelLoaded`] if no
    /// model is loaded.  Inference errors are delivered as the final chunk
    /// with `done = true` and an empty delta.
    pub async fn stream_message(
        &self,
        user_message: impl Into<String>,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, InferenceError> {
        let user_message = user_message.into();

        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let request = self::build_request(loaded, &user_message);
            let report = self.reply_report(&loaded.config);
            (loaded.model.clone(), request, report)
        };

        let (tx, rx) = tokio::sync::mpsc::channel::<StreamChunk>(64);

        // We need a reference to `self` inside the spawned task so we can
        // update history when the stream completes.  Since ChatEngine is
        // behind a shared reference (callers hold &self or Arc<ChatEngine>),
        // we borrow the inner Mutex via a raw pointer.  This is safe because
        // ChatEngine's lifetime exceeds the spawned task (it's typically in
        // a Lazy static or shared application state).
        //
        // Alternative: require ChatEngine to always be wrapped in Arc and
        // accept `self: Arc<Self>`.  We avoid that to keep the API simple.
        let inner_ptr = &self.inner as *const Mutex<Option<LoadedModel>>;
        // SAFETY: ChatEngine is stored in a Lazy static or equivalent with
        // 'static lifetime.  The spawned task cannot outlive the engine.
        let inner_ref: &'static Mutex<Option<LoadedModel>> = unsafe { &*inner_ptr };

        let user_msg_clone = user_message.clone();

        tokio::task::spawn(async move {
            // `model` is an `Arc<Model>` moved into this task, so it's owned.
            // `stream_chat_request` borrows `&Model` — the borrow is scoped
            // to this async block and does NOT need to be `'static`.
            let started = std::time::Instant::now();
            let stream_result = model.stream_chat_request(request).await;

            match stream_result {
                Ok(mut stream) => {
                    let mut assembled = String::new();
                    let mut last_finish_reason = None;
                    let mut ttft_ms = None;
                    let mut status = crate::pulse::Status::Success;
                    let mut tokens = None;

                    // `Stream::next()` is an inherent async method on
                    // mistralrs::Stream that returns `Option<Response>`.
                    // No `futures::StreamExt` import needed.
                    while let Some(response) = stream.next().await {
                        match response {
                            mistralrs::Response::Chunk(chunk) => {
                                if let Some(ref usage) = chunk.usage {
                                    tokens = Some(generated(usage));
                                }
                                if let Some(choice) = chunk.choices.first() {
                                    if let Some(ref text) = choice.delta.content {
                                        ttft_ms.get_or_insert_with(|| {
                                            started.elapsed().as_millis() as u64
                                        });
                                        assembled.push_str(text);
                                        let sent = tx
                                            .send(StreamChunk {
                                                delta: text.clone(),
                                                done: false,
                                                finish_reason: None,
                                            })
                                            .await;
                                        // The receiver is gone, so nobody is
                                        // reading the rest. Stop generating and
                                        // keep only what the caller received.
                                        if sent.is_err() {
                                            status = crate::pulse::Status::Cancelled;
                                            break;
                                        }
                                    }
                                    if let Some(ref reason) = choice.finish_reason {
                                        last_finish_reason = Some(reason.clone());
                                    }
                                }
                            }
                            mistralrs::Response::Done(_) => {
                                // Non-streaming response arrived on a streaming
                                // channel — should not happen, but handle gracefully.
                                break;
                            }
                            mistralrs::Response::InternalError(e) => {
                                log::error!("ChatEngine stream internal error: {}", e);
                                status = crate::pulse::Status::Error;
                                break;
                            }
                            mistralrs::Response::ValidationError(e) => {
                                log::error!("ChatEngine stream validation error: {}", e);
                                status = crate::pulse::Status::Error;
                                break;
                            }
                            mistralrs::Response::ModelError(msg, _) => {
                                log::error!("ChatEngine stream model error: {}", msg);
                                status = crate::pulse::Status::Error;
                                break;
                            }
                            _ => {
                                // Completion / Image / Speech variants — not expected
                                // for chat streaming.
                                break;
                            }
                        }
                    }

                    // Persist turns to history.
                    {
                        let mut guard = inner_ref.lock().await;
                        if let Some(loaded) = guard.as_mut() {
                            loaded
                                .history
                                .push(HistoryEntry::Text(ChatMessage::user(user_msg_clone)));
                            loaded
                                .history
                                .push(HistoryEntry::Text(ChatMessage::assistant(assembled.trim())));
                        }
                    }

                    // Streaming is where a real TTFT can be measured.
                    report.finish(started.elapsed(), ttft_ms, status, tokens);

                    // Send the final "done" chunk.
                    let _ = tx
                        .send(StreamChunk {
                            delta: String::new(),
                            done: true,
                            finish_reason: last_finish_reason,
                        })
                        .await;
                }
                Err(e) => {
                    log::error!("ChatEngine: stream_chat_request failed: {}", e);
                    report.finish(started.elapsed(), None, crate::pulse::Status::Error, None);
                    let _ = tx
                        .send(StreamChunk {
                            delta: String::new(),
                            done: true,
                            finish_reason: Some(format!("error: {}", e)),
                        })
                        .await;
                }
            }
        });

        Ok(rx)
    }

    // ── Tool-aware inference (Rust-only) ─────────────────────────────────

    /// Whether the currently loaded model is verified for structured tool calls.
    ///
    /// Returns [`Unsupported`](super::types::ToolCallingSupport::Unsupported) when no model
    /// is loaded: an engine with nothing in it cannot produce tool calls, and
    /// reporting `Unknown` there would conflate an empty engine with a model
    /// repository Onde has not catalogued.
    pub async fn tool_calling_support(&self) -> super::types::ToolCallingSupport {
        use super::types::ToolCallingSupport;

        let guard = self.inner.lock().await;
        let Some(loaded) = guard.as_ref() else {
            return ToolCallingSupport::Unsupported;
        };
        let model_id = match &loaded.config {
            LoadedModelConfig::Gguf(config) => &config.model_id,
            LoadedModelConfig::Uqff(config) => &config.model_id,
            #[cfg(target_os = "macos")]
            LoadedModelConfig::Isq(config) => &config.model_id,
        };
        super::models::tool_calling_support(model_id)
    }

    /// Send a user message with tool definitions available. Non-streaming.
    ///
    /// If the model decides to call tools, [`ToolAwareResult::tool_calls`]
    /// will be non-empty and `finish_reason` will typically be `"tool_calls"`.
    ///
    /// The user message and response (including any tool calls) are
    /// automatically added to conversation history.
    pub async fn send_message_with_tools(
        &self,
        user_message: impl Into<String>,
        tools: &[ToolDefinition],
    ) -> Result<ToolAwareResult, InferenceError> {
        let user_message = user_message.into();

        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let request = build_request_with_tools(loaded, &user_message, tools);
            let report = self.reply_report(&loaded.config);
            (loaded.model.clone(), request, report)
        };

        log::info!(
            "ChatEngine: tool inference START — message: \"{}\"",
            truncate_for_log(&user_message, 100)
        );

        let start = std::time::Instant::now();
        let response = model.send_chat_request(request).await;
        let elapsed = start.elapsed();
        finish_blocking(report, &response, elapsed);
        let response = response.map_err(|e| InferenceError::Inference {
            reason: e.to_string(),
        })?;

        let choice = &response.choices[0];
        let reply = choice
            .message
            .content
            .as_ref()
            .map(|c| c.trim().to_string())
            .unwrap_or_default();
        let finish_reason = choice.finish_reason.clone();
        let tool_calls = parse_tool_calls(choice);

        log::info!(
            "ChatEngine: tool inference END — {} — tool_calls: {} — reply: \"{}\"",
            format_duration(elapsed),
            tool_calls.len(),
            truncate_for_log(&reply, 100)
        );

        // Persist to history.
        {
            let mut guard = self.inner.lock().await;
            if let Some(loaded) = guard.as_mut() {
                loaded
                    .history
                    .push(HistoryEntry::Text(ChatMessage::user(&user_message)));
                if tool_calls.is_empty() {
                    loaded
                        .history
                        .push(HistoryEntry::Text(ChatMessage::assistant(&reply)));
                } else {
                    loaded.history.push(HistoryEntry::AssistantToolCall {
                        content: reply.clone(),
                        tool_calls: tool_calls.clone(),
                    });
                }
            }
        }

        Ok(ToolAwareResult {
            text: reply,
            tool_calls,
            duration_secs: elapsed.as_secs_f64(),
            duration_display: format_duration(elapsed),
            finish_reason,
        })
    }

    /// Send tool execution results back to the model. Non-streaming.
    ///
    /// Call this after executing the tools from a previous
    /// [`send_message_with_tools`](Self::send_message_with_tools) response.
    /// Pass the same (or updated) tool definitions if the model should be
    /// allowed to make further tool calls.
    pub async fn send_tool_results(
        &self,
        results: Vec<ToolResult>,
        tools: Option<&[ToolDefinition]>,
    ) -> Result<ToolAwareResult, InferenceError> {
        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let request = build_tool_results_request(loaded, &results, tools);
            let report = self.reply_report(&loaded.config);
            (loaded.model.clone(), request, report)
        };

        log::info!(
            "ChatEngine: tool results inference START — {} results",
            results.len()
        );

        let start = std::time::Instant::now();
        let response = model.send_chat_request(request).await;
        let elapsed = start.elapsed();
        finish_blocking(report, &response, elapsed);
        let response = response.map_err(|e| InferenceError::Inference {
            reason: e.to_string(),
        })?;

        let choice = &response.choices[0];
        let reply = choice
            .message
            .content
            .as_ref()
            .map(|c| c.trim().to_string())
            .unwrap_or_default();
        let finish_reason = choice.finish_reason.clone();
        let tool_calls = parse_tool_calls(choice);

        log::info!(
            "ChatEngine: tool results inference END — {} — tool_calls: {} — reply: \"{}\"",
            format_duration(elapsed),
            tool_calls.len(),
            truncate_for_log(&reply, 100)
        );

        // Persist to history.
        {
            let mut guard = self.inner.lock().await;
            if let Some(loaded) = guard.as_mut() {
                for result in &results {
                    loaded.history.push(HistoryEntry::ToolResult {
                        tool_call_id: result.tool_call_id.clone(),
                        content: result.content.clone(),
                    });
                }
                if tool_calls.is_empty() {
                    loaded
                        .history
                        .push(HistoryEntry::Text(ChatMessage::assistant(&reply)));
                } else {
                    loaded.history.push(HistoryEntry::AssistantToolCall {
                        content: reply.clone(),
                        tool_calls: tool_calls.clone(),
                    });
                }
            }
        }

        Ok(ToolAwareResult {
            text: reply,
            tool_calls,
            duration_secs: elapsed.as_secs_f64(),
            duration_display: format_duration(elapsed),
            finish_reason,
        })
    }

    /// Run the loaded model on the caller's conversation, with `tools` offered.
    /// Non-streaming.
    ///
    /// Unlike [`send_message_with_tools`](Self::send_message_with_tools), this
    /// neither reads nor changes the engine's history, and the engine's system
    /// prompt is not added: `turns` is the whole conversation, system message
    /// included. Hosts that keep their own conversation (an ACP agent persisting
    /// sessions, for example) call this every turn with the full list, assistant
    /// tool calls and tool results included.
    ///
    /// `sampling` overrides the engine's sampling for this call only.
    pub async fn complete(
        &self,
        turns: Vec<ChatTurn>,
        tools: &[ToolDefinition],
        sampling: Option<SamplingConfig>,
    ) -> Result<CompletionResult, InferenceError> {
        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let sampling = sampling.as_ref().unwrap_or(&loaded.sampling);
            let report = self.reply_report(&loaded.config);
            (
                loaded.model.clone(),
                build_turns_request(&turns, tools, sampling),
                report,
            )
        };

        log::info!(
            "ChatEngine: complete START — {} turns, {} tools",
            turns.len(),
            tools.len()
        );
        let start = std::time::Instant::now();
        let response = model.send_chat_request(request).await;
        let elapsed = start.elapsed();

        finish_blocking(report, &response, elapsed);

        let response = response.map_err(|e| InferenceError::Inference {
            reason: e.to_string(),
        })?;
        let choice = response
            .choices
            .first()
            .ok_or_else(|| InferenceError::Inference {
                reason: "the model returned no choices".into(),
            })?;
        let content = choice.message.content.clone().unwrap_or_default();
        let (text, inline_reasoning) = split_think(&content);
        let reasoning = choice
            .message
            .reasoning_content
            .clone()
            .filter(|r| !r.trim().is_empty())
            .or(inline_reasoning);
        let mut tool_calls = parse_tool_calls(choice);
        let mut text = text;
        let mut finish_reason = choice.finish_reason.clone();
        let recovered = (tool_calls.is_empty() && finish_reason != "length")
            .then(|| recover_tool_call(&text, tools));
        if let Some(call) = recovered.flatten() {
            tool_calls.push(recovered_request(call));
            text.clear();
            finish_reason = "tool_calls".into();
        }

        log::info!(
            "ChatEngine: complete END — {} — tool_calls: {} — reply: \"{}\"",
            format_duration(elapsed),
            tool_calls.len(),
            truncate_for_log(&text, 100)
        );

        Ok(CompletionResult {
            text,
            reasoning,
            tool_calls,
            finish_reason,
            prompt_tokens: response.usage.prompt_tokens,
            completion_tokens: response.usage.completion_tokens,
            duration_secs: elapsed.as_secs_f64(),
        })
    }

    /// Like [`complete`](Self::complete), but hands the reasoning and the reply
    /// to `on_delta` while the model writes them.
    ///
    /// The result is the same as `complete`'s, and the deltas of each kind add up
    /// to its [`reasoning`](CompletionResult::reasoning) and
    /// [`text`](CompletionResult::text). Tool calls arrive only in the result.
    /// With tools offered, the model's output is held back while it could still
    /// be the start of a tool call.
    ///
    /// Drop the future to stop the turn.
    pub async fn complete_streaming(
        &self,
        turns: Vec<ChatTurn>,
        tools: &[ToolDefinition],
        sampling: Option<SamplingConfig>,
        options: StreamOptions,
        mut on_delta: impl FnMut(CompletionDelta<'_>),
    ) -> Result<CompletionResult, InferenceError> {
        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let sampling = sampling.as_ref().unwrap_or(&loaded.sampling);
            let report = self.reply_report(&loaded.config);
            let mut request = build_turns_request(&turns, tools, sampling);
            if let Some(thinking) = options.thinking {
                request = request.enable_thinking(thinking);
            }
            (loaded.model.clone(), request, report)
        };

        log::info!(
            "ChatEngine: complete_streaming START — {} turns, {} tools",
            turns.len(),
            tools.len()
        );
        let failed = |reason: String| InferenceError::Inference { reason };
        let mut report = StreamedReport::new(report);
        let mut stream = match model.stream_chat_request(request).await {
            Ok(stream) => stream,
            Err(e) => {
                report.done(crate::pulse::Status::Error, None);
                return Err(failed(e.to_string()));
            }
        };

        let mut splitter = StreamSplitter::new(tools);
        let mut written = 0;
        let mut calls = Vec::new();
        let mut finish_reason = None;
        let mut usage = None;
        let mut error = None;
        let mut budget = ReasoningBudget::new(options.max_reasoning_tokens);
        while let Some(response) = stream.next().await {
            match response {
                mistralrs::Response::Chunk(chunk) => {
                    usage = chunk.usage.or(usage);
                    let Some(choice) = chunk.choices.into_iter().next() else {
                        continue;
                    };
                    let delta = choice.delta;
                    written += 1;
                    let mut thought = false;
                    if let Some(piece) = delta.reasoning_content.filter(|p| !p.is_empty()) {
                        report.first_token();
                        splitter.reasoning(&piece, &mut on_delta);
                        thought = true;
                    }
                    if let Some(piece) = delta.content.filter(|p| !p.is_empty()) {
                        report.first_token();
                        splitter.content(&piece, &mut on_delta);
                        thought |= splitter.inside_think();
                    }
                    if let Some(new_calls) = delta.tool_calls {
                        report.first_token();
                        calls.extend(new_calls);
                    }
                    finish_reason = choice.finish_reason.or(finish_reason);
                    // Dropping the stream below stops the model.
                    if thought && finish_reason.is_none() && budget.spend() {
                        finish_reason = Some(StreamOptions::REASONING_LIMIT.to_string());
                        break;
                    }
                }
                mistralrs::Response::InternalError(e) | mistralrs::Response::ValidationError(e) => {
                    error = Some(e.to_string());
                    break;
                }
                mistralrs::Response::ModelError(message, _) => {
                    error = Some(message);
                    break;
                }
                _ => {
                    error = Some("the model sent an unexpected response".into());
                    break;
                }
            }
        }

        drop(stream);
        let tokens = usage.as_ref().map(generated);
        // Without a finish reason the stream was cut off.
        let finish_reason = match (error, finish_reason) {
            (None, Some(reason)) => reason,
            (error, _) => {
                report.done(crate::pulse::Status::Error, tokens);
                let reason = error.unwrap_or_else(|| "the model stopped early".into());
                return Err(failed(reason));
            }
        };
        report.done(crate::pulse::Status::Success, tokens);

        let (text, reasoning, recovered) =
            splitter.finish(finish_reason == "length", &mut on_delta);
        let mut tool_calls = tool_call_requests(&calls);
        let mut finish_reason = finish_reason;
        if let Some(call) = recovered.filter(|_| tool_calls.is_empty()) {
            tool_calls.push(recovered_request(call));
            finish_reason = "tool_calls".into();
        }
        let elapsed = report.started.elapsed();
        log::info!(
            "ChatEngine: complete_streaming END — {} — tool_calls: {} — reply: \"{}\"",
            format_duration(elapsed),
            tool_calls.len(),
            truncate_for_log(&text, 100)
        );

        Ok(CompletionResult {
            text,
            reasoning,
            tool_calls,
            finish_reason,
            prompt_tokens: usage.as_ref().map_or(0, |u| u.prompt_tokens),
            completion_tokens: usage.as_ref().map_or(written, |u| u.completion_tokens),
            duration_secs: elapsed.as_secs_f64(),
        })
    }

    /// Append tool results to history without starting another inference round.
    ///
    /// Agent hosts use this when a turn is cancelled after the assistant has
    /// requested tools. Recording a result for every request keeps the history
    /// structurally valid for the next turn.
    ///
    /// Only results answering a call the assistant actually requested, and not
    /// already recorded, are appended. Anything else is dropped with a warning:
    /// a `ToolResult` with no matching `AssistantToolCall` ahead of it builds a
    /// message sequence the model cannot interpret, and silently writing one
    /// corrupts every subsequent turn rather than the current one. Returns how
    /// many results were appended.
    pub async fn record_tool_results(&self, results: Vec<ToolResult>) -> usize {
        let mut guard = self.inner.lock().await;
        let Some(loaded) = guard.as_mut() else {
            return 0;
        };

        // Walk back over results already recorded for this round to find the
        // assistant turn they answer. A `Text` entry means the round is closed.
        let mut requested: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for entry in loaded.history.iter().rev() {
            match entry {
                HistoryEntry::ToolResult { tool_call_id, .. } => {
                    seen.insert(tool_call_id.clone());
                }
                HistoryEntry::AssistantToolCall { tool_calls, .. } => {
                    requested = tool_calls.iter().map(|call| call.id.clone()).collect();
                    break;
                }
                HistoryEntry::Text(_) => break,
            }
        }

        if requested.is_empty() {
            log::warn!(
                "ChatEngine: record_tool_results found no assistant tool call to answer — dropping {} result(s)",
                results.len()
            );
            return 0;
        }

        let mut appended = 0;
        for result in results {
            if !requested.contains(&result.tool_call_id) {
                log::warn!(
                    "ChatEngine: dropping tool result for unrequested call {:?}",
                    result.tool_call_id
                );
                continue;
            }
            if !seen.insert(result.tool_call_id.clone()) {
                log::warn!(
                    "ChatEngine: dropping duplicate tool result for call {:?}",
                    result.tool_call_id
                );
                continue;
            }
            loaded.history.push(HistoryEntry::ToolResult {
                tool_call_id: result.tool_call_id,
                content: result.content,
            });
            appended += 1;
        }
        appended
    }

    /// Stream tool execution results back to the model.
    ///
    /// Similar to [`send_tool_results`](Self::send_tool_results) but returns
    /// a streaming receiver.  Tool calls in the streaming response are NOT
    /// parsed — this is intended for the final text response after all tool
    /// rounds complete.
    pub async fn stream_tool_results(
        &self,
        results: Vec<ToolResult>,
        tools: Option<Vec<ToolDefinition>>,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, InferenceError> {
        let (model, request, report) = {
            let guard = self.inner.lock().await;
            let loaded = guard.as_ref().ok_or(InferenceError::NoModelLoaded)?;
            let request = build_tool_results_request(loaded, &results, tools.as_deref());
            let report = self.reply_report(&loaded.config);
            (loaded.model.clone(), request, report)
        };

        let (tx, rx) = tokio::sync::mpsc::channel::<StreamChunk>(64);

        let inner_ptr = &self.inner as *const Mutex<Option<LoadedModel>>;
        // SAFETY: ChatEngine is stored in a Lazy static or equivalent with
        // 'static lifetime.  The spawned task cannot outlive the engine.
        let inner_ref: &'static Mutex<Option<LoadedModel>> = unsafe { &*inner_ptr };

        let results_clone = results;

        tokio::task::spawn(async move {
            let started = std::time::Instant::now();
            let stream_result = model.stream_chat_request(request).await;

            match stream_result {
                Ok(mut stream) => {
                    let mut assembled = String::new();
                    let mut last_finish_reason = None;
                    let mut ttft_ms = None;
                    let mut status = crate::pulse::Status::Success;
                    let mut tokens = None;

                    while let Some(response) = stream.next().await {
                        match response {
                            mistralrs::Response::Chunk(chunk) => {
                                if let Some(ref usage) = chunk.usage {
                                    tokens = Some(generated(usage));
                                }
                                if let Some(choice) = chunk.choices.first() {
                                    if let Some(ref text) = choice.delta.content {
                                        ttft_ms.get_or_insert_with(|| {
                                            started.elapsed().as_millis() as u64
                                        });
                                        assembled.push_str(text);
                                        let sent = tx
                                            .send(StreamChunk {
                                                delta: text.clone(),
                                                done: false,
                                                finish_reason: None,
                                            })
                                            .await;
                                        if sent.is_err() {
                                            status = crate::pulse::Status::Cancelled;
                                        }
                                    }
                                    if let Some(ref reason) = choice.finish_reason {
                                        last_finish_reason = Some(reason.clone());
                                    }
                                }
                            }
                            mistralrs::Response::Done(_) => break,
                            mistralrs::Response::InternalError(e) => {
                                log::error!("stream_tool_results internal error: {}", e);
                                status = crate::pulse::Status::Error;
                                break;
                            }
                            mistralrs::Response::ValidationError(e) => {
                                log::error!("stream_tool_results validation error: {}", e);
                                status = crate::pulse::Status::Error;
                                break;
                            }
                            mistralrs::Response::ModelError(msg, _) => {
                                log::error!("stream_tool_results model error: {}", msg);
                                status = crate::pulse::Status::Error;
                                break;
                            }
                            _ => break,
                        }
                    }

                    report.finish(started.elapsed(), ttft_ms, status, tokens);

                    // Persist to history.
                    {
                        let mut guard = inner_ref.lock().await;
                        if let Some(loaded) = guard.as_mut() {
                            for result in &results_clone {
                                loaded.history.push(HistoryEntry::ToolResult {
                                    tool_call_id: result.tool_call_id.clone(),
                                    content: result.content.clone(),
                                });
                            }
                            loaded
                                .history
                                .push(HistoryEntry::Text(ChatMessage::assistant(assembled.trim())));
                        }
                    }

                    let _ = tx
                        .send(StreamChunk {
                            delta: String::new(),
                            done: true,
                            finish_reason: last_finish_reason,
                        })
                        .await;
                }
                Err(e) => {
                    log::error!("stream_tool_results failed: {}", e);
                    report.finish(started.elapsed(), None, crate::pulse::Status::Error, None);
                    let _ = tx
                        .send(StreamChunk {
                            delta: String::new(),
                            done: true,
                            finish_reason: Some(format!("error: {}", e)),
                        })
                        .await;
                }
            }
        });

        Ok(rx)
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Default impl
// ═════════════════════════════════════════════════════════════════════════════

#[cfg(onde_native)]
impl Default for ChatEngine {
    fn default() -> Self {
        Self::new()
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Internal helpers (platform-gated)
// ═════════════════════════════════════════════════════════════════════════════

/// Build a `RequestBuilder` from the current engine state and a new user message.
#[cfg(onde_native)]
fn build_request(loaded: &LoadedModel, user_message: &str) -> RequestBuilder {
    let mut req = RequestBuilder::new();

    // Apply sampling.
    req = apply_sampling(req, &loaded.sampling);

    // System prompt.
    if let Some(ref sp) = loaded.system_prompt {
        req = req.add_message(TextMessageRole::System, sp);
    }

    // Replay conversation history for multi-turn context.
    for entry in &loaded.history {
        match entry {
            HistoryEntry::Text(msg) => {
                req = req.add_message(chat_role_to_mistral(&msg.role), &msg.content);
            }
            HistoryEntry::AssistantToolCall { content, .. } => {
                // When replaying without tools, just use the text content.
                req = req.add_message(TextMessageRole::Assistant, content);
            }
            HistoryEntry::ToolResult { .. } => {
                // Skip tool results when not in tool mode.
            }
        }
    }

    // Append the current user message.
    req = req.add_message(TextMessageRole::User, user_message);

    req
}

/// Build a request with tool support, properly replaying tool-related history.
#[cfg(onde_native)]
fn build_request_with_tools(
    loaded: &LoadedModel,
    user_message: &str,
    tools: &[ToolDefinition],
) -> RequestBuilder {
    let mut req = RequestBuilder::new();
    req = apply_sampling(req, &loaded.sampling);

    if let Some(ref sp) = loaded.system_prompt {
        req = req.add_message(TextMessageRole::System, sp);
    }

    req = replay_history_with_tools(req, &loaded.history);

    req = req.add_message(TextMessageRole::User, user_message);

    // Add tool definitions.
    req = attach_tools(req, tools);

    req
}

/// Build a request for sending tool results back to the model.
#[cfg(onde_native)]
fn build_tool_results_request(
    loaded: &LoadedModel,
    results: &[ToolResult],
    tools: Option<&[ToolDefinition]>,
) -> RequestBuilder {
    let mut req = RequestBuilder::new();
    req = apply_sampling(req, &loaded.sampling);

    if let Some(ref sp) = loaded.system_prompt {
        req = req.add_message(TextMessageRole::System, sp);
    }

    // Replay full history (including tool call entries).
    req = replay_history_with_tools(req, &loaded.history);

    // Add new tool results.
    for result in results {
        req = req.add_tool_message(&result.content, &result.tool_call_id);
    }

    // Optionally add tools for further rounds.
    if let Some(tool_defs) = tools {
        req = attach_tools(req, tool_defs);
    }

    req
}

/// Replay conversation history entries onto a [`RequestBuilder`], preserving
/// tool call and tool result messages.
#[cfg(onde_native)]
fn replay_history_with_tools(mut req: RequestBuilder, history: &[HistoryEntry]) -> RequestBuilder {
    for entry in history {
        match entry {
            HistoryEntry::Text(msg) => {
                req = req.add_message(chat_role_to_mistral(&msg.role), &msg.content);
            }
            HistoryEntry::AssistantToolCall {
                content,
                tool_calls,
            } => {
                let mistral_tcs: Vec<ToolCallResponse> = tool_calls
                    .iter()
                    .enumerate()
                    .map(|(i, tc)| ToolCallResponse {
                        index: i,
                        id: tc.id.clone(),
                        tp: ToolCallType::Function,
                        function: CalledFunction {
                            name: tc.function_name.clone(),
                            arguments: tc.arguments.clone(),
                        },
                    })
                    .collect();
                req = req.add_message_with_tool_call(
                    TextMessageRole::Assistant,
                    content.clone(),
                    mistral_tcs,
                );
            }
            HistoryEntry::ToolResult {
                tool_call_id,
                content,
            } => {
                req = req.add_tool_message(content, tool_call_id);
            }
        }
    }
    req
}

#[cfg(onde_native)]
/// Build a request from a caller-supplied conversation for [`ChatEngine::complete`].
fn build_turns_request(
    turns: &[ChatTurn],
    tools: &[ToolDefinition],
    sampling: &SamplingConfig,
) -> RequestBuilder {
    let req = apply_sampling(RequestBuilder::new(), sampling);
    let history: Vec<HistoryEntry> = turns.iter().cloned().map(HistoryEntry::from).collect();
    let mut req = replay_history_with_tools(req, &history);
    let stops = broken_call_stops(tools);
    if !stops.is_empty() {
        req = req.set_sampler_stop_toks(mistralrs::StopTokens::Seqs(stops));
    }
    attach_tools(req, tools)
}

#[cfg(onde_native)]
impl From<ChatTurn> for HistoryEntry {
    fn from(turn: ChatTurn) -> Self {
        match turn {
            ChatTurn::System(content) => HistoryEntry::Text(ChatMessage::system(content)),
            ChatTurn::User(content) => HistoryEntry::Text(ChatMessage::user(content)),
            ChatTurn::Assistant {
                content,
                tool_calls,
            } if tool_calls.is_empty() => HistoryEntry::Text(ChatMessage::assistant(content)),
            ChatTurn::Assistant {
                content,
                tool_calls,
            } => HistoryEntry::AssistantToolCall {
                content,
                tool_calls,
            },
            ChatTurn::Tool {
                tool_call_id,
                content,
            } => HistoryEntry::ToolResult {
                tool_call_id,
                content,
            },
        }
    }
}

/// Split a leading `<think>…</think>` block (Qwen3 thinking models) off a
/// reply: `(reply, reasoning)`. A reply without one comes back trimmed, with
/// no reasoning. An unclosed block is all reasoning: the model ran out of
/// tokens while thinking.
#[cfg_attr(not(any(onde_native, onde_web)), allow(dead_code))]
pub(crate) fn split_think(content: &str) -> (String, Option<String>) {
    let trimmed = content.trim_start();
    let Some(rest) = trimmed.strip_prefix("<think>") else {
        return (content.trim().to_string(), None);
    };
    let (reasoning, reply) = match rest.split_once("</think>") {
        Some((reasoning, reply)) => (reasoning, reply),
        None => (rest, ""),
    };
    let reasoning = reasoning.trim();
    (
        reply.trim().to_string(),
        (!reasoning.is_empty()).then(|| reasoning.to_string()),
    )
}

/// Attach [`ToolDefinition`] slices as mistralrs [`Tool`] values and set
/// [`ToolChoice::Auto`].
#[cfg(onde_native)]
fn attach_tools(mut req: RequestBuilder, tools: &[ToolDefinition]) -> RequestBuilder {
    if !tools.is_empty() {
        let mistral_tools: Vec<MistralTool> = tools
            .iter()
            .map(|td| {
                let params: HashMap<String, serde_json::Value> =
                    match serde_json::from_str(&td.parameters_schema) {
                        Ok(p) => p,
                        Err(err) => {
                            log::warn!(
                            "tool '{}': malformed parameters_schema JSON ({}), using empty params",
                            td.name,
                            err
                        );
                            HashMap::new()
                        }
                    };
                MistralTool {
                    tp: ToolType::Function,
                    function: Function {
                        description: Some(td.description.clone()),
                        name: td.name.clone(),
                        parameters: Some(params),
                        strict: Some(true),
                    },
                }
            })
            .collect();
        req = req.set_tools(mistral_tools);
        req = req.set_tool_choice(ToolChoice::Auto);
    }
    req
}

/// Parse tool calls from a mistralrs response choice.
#[cfg(onde_native)]
fn parse_tool_calls(choice: &mistralrs::Choice) -> Vec<ToolCallRequest> {
    choice
        .message
        .tool_calls
        .as_deref()
        .map(tool_call_requests)
        .unwrap_or_default()
}

/// A call read out of the reply text, with an id of its own.
#[cfg(onde_native)]
fn recovered_request((function_name, arguments): (String, String)) -> ToolCallRequest {
    log::warn!("tool call '{function_name}' arrived as reply text");
    ToolCallRequest {
        id: format!("call_{}", uuid::Uuid::new_v4().simple()),
        function_name,
        arguments,
    }
}

/// The tool calls the model asked for, each with an id.
#[cfg(onde_native)]
fn tool_call_requests(calls: &[ToolCallResponse]) -> Vec<ToolCallRequest> {
    calls
        .iter()
        .enumerate()
        .map(|(i, tc)| {
            let id = if tc.id.is_empty() {
                log::warn!("tool call at index {i} has empty id — generating fallback");
                format!("call_{i}")
            } else {
                tc.id.clone()
            };
            if serde_json::from_str::<serde_json::Value>(&tc.function.arguments).is_err() {
                log::warn!(
                    "tool call '{}' has malformed arguments JSON: {}",
                    tc.function.name,
                    tc.function.arguments.chars().take(200).collect::<String>()
                );
            }
            ToolCallRequest {
                id,
                function_name: tc.function.name.clone(),
                arguments: tc.function.arguments.clone(),
            }
        })
        .collect()
}

/// Apply a [`SamplingConfig`] to a [`RequestBuilder`].
#[cfg(onde_native)]
fn apply_sampling(mut req: RequestBuilder, sampling: &SamplingConfig) -> RequestBuilder {
    if let Some(temp) = sampling.temperature {
        req = req.set_sampler_temperature(temp);
    }
    if let Some(top_p) = sampling.top_p {
        req = req.set_sampler_topp(top_p);
    }
    if let Some(top_k) = sampling.top_k {
        req = req.set_sampler_topk(top_k as usize);
    }
    if let Some(min_p) = sampling.min_p {
        req = req.set_sampler_minp(min_p);
    }
    if let Some(max_tokens) = sampling.max_tokens {
        req = req.set_sampler_max_len(max_tokens as usize);
    }
    if let Some(freq) = sampling.frequency_penalty {
        req = req.set_sampler_frequency_penalty(freq);
    }
    if let Some(pres) = sampling.presence_penalty {
        req = req.set_sampler_presence_penalty(pres);
    }
    req
}

/// Convert a [`ChatRole`] to a [`TextMessageRole`].
#[cfg(onde_native)]
fn chat_role_to_mistral(role: &ChatRole) -> TextMessageRole {
    match role {
        ChatRole::System => TextMessageRole::System,
        ChatRole::User => TextMessageRole::User,
        ChatRole::Assistant => TextMessageRole::Assistant,
    }
}

/// Truncate a string for log output, appending `"..."` if truncated.
#[cfg_attr(not(onde_native), allow(dead_code))]
fn truncate_for_log(s: &str, max_len: usize) -> String {
    if s.len() > max_len {
        format!("{}...", &s[..s.floor_char_boundary(max_len)])
    } else {
        s.to_string()
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Browser engine (wasm32-unknown-unknown)
// ═════════════════════════════════════════════════════════════════════════════

#[cfg(onde_web)]
pub use super::web::ChatEngine;

// ═════════════════════════════════════════════════════════════════════════════
// Unsupported-platform stub
// ═════════════════════════════════════════════════════════════════════════════

#[cfg(not(any(onde_native, onde_web)))]
fn unsupported() -> InferenceError {
    InferenceError::Other {
        reason: "LLM inference is not supported on this platform.".into(),
    }
}

/// Stub `ChatEngine` for platforms where mistral.rs is not available.
///
/// All methods return errors or empty values so that code using the engine
/// can compile on any target without `#[cfg]` at every call site.
#[cfg(not(any(onde_native, onde_web)))]
pub struct ChatEngine;

#[cfg(not(any(onde_native, onde_web)))]
impl ChatEngine {
    pub fn new() -> Self {
        Self
    }

    /// Stub mirror of the real `with_app_id`. The unsupported-platform engine
    /// ignores telemetry, so the app id is dropped.
    pub fn with_app_id(_onde_app_id: Option<String>) -> Self {
        Self
    }

    /// Stub mirror of the real `with_pulse_country`; no telemetry is sent.
    pub fn with_pulse_country(self, _country_code: Option<String>) -> Self {
        self
    }

    pub async fn load_gguf_model(
        &self,
        _config: GgufModelConfig,
        _system_prompt: Option<String>,
        _sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        Err(unsupported())
    }

    pub async fn load_uqff_model(
        &self,
        _config: UqffModelConfig,
        _system_prompt: Option<String>,
        _sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        Err(unsupported())
    }

    pub async fn unload_model(&self) -> Option<String> {
        None
    }

    pub async fn is_loaded(&self) -> bool {
        false
    }

    pub async fn info(&self) -> EngineInfo {
        EngineInfo {
            status: EngineStatus::Unloaded,
            model_name: None,
            approx_memory: None,
            history_length: 0u64,
        }
    }

    pub async fn set_system_prompt(&self, _prompt: impl Into<String>) {}

    pub async fn clear_system_prompt(&self) {}

    pub async fn set_sampling(&self, _sampling: SamplingConfig) {}

    pub async fn history(&self) -> Vec<ChatMessage> {
        Vec::new()
    }

    pub async fn clear_history(&self) -> usize {
        0
    }

    pub async fn push_history(&self, _message: ChatMessage) {}

    pub async fn tool_calling_support(&self) -> super::types::ToolCallingSupport {
        // Inference cannot run on this platform at all, so tool calling is not
        // merely unverified — it is unavailable.
        super::types::ToolCallingSupport::Unsupported
    }

    pub async fn record_tool_results(&self, _results: Vec<ToolResult>) -> usize {
        0
    }

    pub async fn send_message(
        &self,
        _user_message: impl Into<String>,
    ) -> Result<InferenceResult, InferenceError> {
        Err(unsupported())
    }

    pub async fn generate(
        &self,
        _messages: Vec<ChatMessage>,
        _sampling: Option<SamplingConfig>,
    ) -> Result<InferenceResult, InferenceError> {
        Err(unsupported())
    }

    pub async fn stream_message(
        &self,
        _user_message: impl Into<String>,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, InferenceError> {
        Err(unsupported())
    }

    pub async fn send_message_with_tools(
        &self,
        _user_message: impl Into<String>,
        _tools: &[ToolDefinition],
    ) -> Result<ToolAwareResult, InferenceError> {
        Err(unsupported())
    }

    pub async fn send_tool_results(
        &self,
        _results: Vec<ToolResult>,
        _next_tools: Option<&[ToolDefinition]>,
    ) -> Result<ToolAwareResult, InferenceError> {
        Err(unsupported())
    }

    pub async fn stream_tool_results(
        &self,
        _results: Vec<ToolResult>,
        _tools: Option<Vec<ToolDefinition>>,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, InferenceError> {
        Err(unsupported())
    }

    /// Mirror of the real `load_assigned_model`. Not available on wasm32: the
    /// browser engine will take a publishable key instead of an app secret.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn load_assigned_model(
        &self,
        _environment: smbcloud_gresiq_sdk::Environment,
        _onde_app_id: &str,
        _onde_app_secret: &str,
        _system_prompt: Option<String>,
        _sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        Err(unsupported())
    }

    /// Mirror of the real `load_assigned_model_or`.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn load_assigned_model_or(
        &self,
        _environment: smbcloud_gresiq_sdk::Environment,
        _onde_app_id: &str,
        _onde_app_secret: &str,
        _unassigned: super::GgufModelConfig,
        _system_prompt: Option<String>,
        _sampling: Option<SamplingConfig>,
    ) -> Result<std::time::Duration, InferenceError> {
        Err(unsupported())
    }

    pub async fn complete(
        &self,
        _turns: Vec<ChatTurn>,
        _tools: &[ToolDefinition],
        _sampling: Option<SamplingConfig>,
    ) -> Result<CompletionResult, InferenceError> {
        Err(unsupported())
    }

    pub async fn complete_streaming(
        &self,
        _turns: Vec<ChatTurn>,
        _tools: &[ToolDefinition],
        _sampling: Option<SamplingConfig>,
        _options: StreamOptions,
        _on_delta: impl FnMut(CompletionDelta<'_>),
    ) -> Result<CompletionResult, InferenceError> {
        Err(unsupported())
    }
}

#[cfg(not(any(onde_native, onde_web)))]
impl Default for ChatEngine {
    fn default() -> Self {
        Self::new()
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Prebuilt model configs (convenience constructors)
// ═════════════════════════════════════════════════════════════════════════════

/// DeepSeek Coder v1 Jinja chat template.
///
/// TheBloke's GGUF files do not embed a chat template — without an explicit
/// template, mistral.rs rejects chat requests with "model does not have a
/// chat template". This template reproduces the official DeepSeek Coder v1
/// `### Instruction: / ### Response:` format.
const DEEPSEEK_CODER_CHAT_TEMPLATE: &str = include_str!("deepseek_coder_chat_template.txt");

/// Convenience constructors for common GGUF model configurations.
///
/// These mirror the constants in [`super::models`] but return a ready-to-use
/// [`GgufModelConfig`].
impl GgufModelConfig {
    /// Whether the model's default chat template emits an extended reasoning
    /// block that needs a larger output budget than the general presets.
    #[cfg_attr(not(any(onde_native, onde_web)), allow(dead_code))]
    pub(crate) fn uses_extended_thinking(&self) -> bool {
        matches!(
            self.model_id.as_str(),
            super::models::BARTOWSKI_QWEN3_0_6B_GGUF
                | super::models::BARTOWSKI_QWEN3_1_7B_GGUF
                | super::models::BARTOWSKI_QWEN3_4B_GGUF
                | super::models::BARTOWSKI_QWEN3_8B_GGUF
                | super::models::BARTOWSKI_QWEN3_14B_GGUF
                | super::models::BARTOWSKI_QWEN3_32B_GGUF
                | super::models::BARTOWSKI_QWEN3_4B_THINKING_2507_GGUF
        )
    }

    /// Resolve a model-management ID (a Hugging Face repository from
    /// [`SUPPORTED_MODELS`](super::models::SUPPORTED_MODELS), such as
    /// `bartowski/Qwen_Qwen3-4B-Instruct-2507-GGUF`) to the same configuration
    /// used by the inference engine. Keeping this mapping in one place prevents
    /// download and load support from drifting apart. `None` for an ID Onde
    /// doesn't support.
    pub fn from_supported_model_id(model_id: &str) -> Option<Self> {
        match model_id {
            super::models::BARTOWSKI_QWEN25_0_5B_INSTRUCT_GGUF => Some(Self::qwen25_0_5b()),
            super::models::BARTOWSKI_QWEN25_1_5B_INSTRUCT_GGUF => Some(Self::qwen25_1_5b()),
            super::models::BARTOWSKI_QWEN25_3B_INSTRUCT_GGUF => Some(Self::qwen25_3b()),
            super::models::BARTOWSKI_QWEN3_0_6B_GGUF => Some(Self::qwen3_0_6b()),
            super::models::BARTOWSKI_QWEN3_1_7B_GGUF => Some(Self::qwen3_1_7b()),
            super::models::BARTOWSKI_QWEN3_4B_GGUF => Some(Self::qwen3_4b()),
            super::models::BARTOWSKI_QWEN3_8B_GGUF => Some(Self::qwen3_8b()),
            super::models::BARTOWSKI_QWEN3_14B_GGUF => Some(Self::qwen3_14b()),
            super::models::BARTOWSKI_QWEN3_32B_GGUF => Some(Self::qwen3_32b()),
            super::models::BARTOWSKI_QWEN3_4B_INSTRUCT_2507_GGUF => {
                Some(Self::qwen3_4b_instruct_2507())
            }
            super::models::BARTOWSKI_QWEN3_4B_THINKING_2507_GGUF => {
                Some(Self::qwen3_4b_thinking_2507())
            }
            super::models::BARTOWSKI_QWEN3_30B_A3B_INSTRUCT_2507_GGUF => {
                Some(Self::qwen3_30b_a3b_instruct_2507())
            }
            super::models::BARTOWSKI_QWEN25_CODER_7B_INSTRUCT_GGUF => Some(Self::qwen25_coder_7b()),
            super::models::THEBLOKE_DEEPSEEK_CODER_6_7B_INSTRUCT_GGUF => {
                Some(Self::deepseek_coder_6_7b())
            }
            _ => None,
        }
    }

    /// Qwen 2.5 0.5B Instruct (GGUF Q4_K_M), ~380 MB.
    ///
    /// Smallest option. Used on tvOS (Apple TV) where the memory limit is 2 GB.
    pub fn qwen25_0_5b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN25_0_5B_INSTRUCT_GGUF.into(),
            files: vec![super::models::QWEN25_0_5B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN25_0_5B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 2.5 0.5B".into(),
            approx_memory: "~380 MB (GGUF Q4_K_M)".into(),
            chat_template: None,
        }
    }

    /// Qwen 2.5 1.5B Instruct (GGUF Q4_K_M) — ~941 MB.
    ///
    /// Lightest option, ideal for iOS and memory-constrained Android devices.
    pub fn qwen25_1_5b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN25_1_5B_INSTRUCT_GGUF.into(),
            files: vec![super::models::QWEN25_1_5B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN25_1_5B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 2.5 1.5B".into(),
            approx_memory: "~941 MB (GGUF Q4_K_M)".into(),
            chat_template: None,
        }
    }

    /// Qwen 2.5 3B Instruct (GGUF Q4_K_M) — ~1.93 GB.
    ///
    /// Balanced quality/size for macOS desktops and high-RAM Android devices.
    /// Not recommended for iOS (OOM on 8 GB devices).
    pub fn qwen25_3b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN25_3B_INSTRUCT_GGUF.into(),
            files: vec![super::models::QWEN25_3B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN25_3B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 2.5 3B".into(),
            approx_memory: "~1.93 GB (GGUF Q4_K_M)".into(),
            chat_template: None,
        }
    }

    /// Qwen 2.5 Coder 1.5B Instruct (GGUF Q4_K_M) — ~941 MB.
    ///
    /// Dedicated coding model fine-tuned on 5.5T tokens of code and math data.
    /// Same `qwen2` GGUF architecture as the general 1.5B — loads via the
    /// existing `quantized_qwen.rs` path without any mistral.rs changes.
    /// Same memory footprint as the general 1.5B but dramatically better at
    /// code generation, explanation, and debugging.
    ///
    /// Preferred default for iOS, Android, and any coding-focused deployment.
    pub fn qwen25_coder_1_5b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN25_CODER_1_5B_INSTRUCT_GGUF.into(),
            files: vec![super::models::QWEN25_CODER_1_5B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN25_CODER_1_5B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 2.5 Coder 1.5B".into(),
            approx_memory: "~941 MB (GGUF Q4_K_M)".into(),
            chat_template: None,
        }
    }

    /// Qwen 2.5 Coder 3B Instruct (GGUF Q4_K_M) — ~1.93 GB.
    ///
    /// Best on-device coding quality for macOS desktop. Fine-tuned on 5.5T
    /// tokens of code and math. Same `qwen2` architecture as the general 3B.
    /// Not recommended for iOS due to memory constraints.
    pub fn qwen25_coder_3b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN25_CODER_3B_INSTRUCT_GGUF.into(),
            files: vec![super::models::QWEN25_CODER_3B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN25_CODER_3B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 2.5 Coder 3B".into(),
            approx_memory: "~1.93 GB (GGUF Q4_K_M)".into(),
            chat_template: None,
        }
    }

    /// Qwen 2.5 Coder 7B Instruct (GGUF Q4_K_M) — ~4.4 GB.
    ///
    /// Strong coding model with tool/function calling support via the Qwen2.5
    /// chat template. Uses the `qwen2` architecture. Requires 8+ GB RAM.
    pub fn qwen25_coder_7b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN25_CODER_7B_INSTRUCT_GGUF.into(),
            files: vec![super::models::QWEN25_CODER_7B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN25_CODER_7B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 2.5 Coder 7B (Q4_K_M)".into(),
            approx_memory: "~4.4 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 0.6B (GGUF Q4_K_M) — smallest Qwen 3 variant, ~0.5 GB.
    ///
    /// Lightest tool-capable Qwen 3 model; fits tvOS and the most
    /// memory-constrained mobile devices. Extended thinking mode — load with
    /// `max_tokens ≥ 4096`.
    pub fn qwen3_0_6b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_0_6B_GGUF.into(),
            files: vec![super::models::QWEN3_0_6B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_0_6B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 0.6B (Q4_K_M)".into(),
            approx_memory: "~0.5 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 1.7B (GGUF Q4_K_M) — lightweight tool-calling, ~1.3 GB.
    pub fn qwen3_1_7b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_1_7B_GGUF.into(),
            files: vec![super::models::QWEN3_1_7B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_1_7B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 1.7B (Q4_K_M)".into(),
            approx_memory: "~1.3 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 4B (GGUF Q4_K_M) — ~2.7 GB.
    ///
    /// Full OpenAI-compatible tool calling with extended thinking mode.
    /// Always load with `max_tokens ≥ 4096`; the `<think>…</think>` block can
    /// consume 300–400 tokens before the real response begins.
    pub fn qwen3_4b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_4B_GGUF.into(),
            files: vec![super::models::QWEN3_4B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_4B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 4B (Q4_K_M)".into(),
            approx_memory: "~2.7 GB".into(),
            chat_template: None,
        }
    }

    /// Strong tool-calling model with extended thinking. Best balance of
    /// quality and memory for macOS with 24+ GB RAM.
    pub fn qwen3_8b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_8B_GGUF.into(),
            files: vec![super::models::QWEN3_8B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_8B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 8B (Q4_K_M)".into(),
            approx_memory: "~5 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 14B (GGUF Q4_K_M) — ~8.4 GB.
    ///
    /// Strong reasoning and tool-calling model with extended thinking.
    /// Best all-around model for macOS with 16+ GB RAM.
    pub fn qwen3_14b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_14B_GGUF.into(),
            files: vec![super::models::QWEN3_14B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_14B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 14B (Q4_K_M)".into(),
            approx_memory: "~8.4 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 32B (GGUF Q4_K_M) — largest dense Qwen 3, ~19.8 GB.
    ///
    /// Highest-quality dense Qwen 3 variant. Requires a high-memory desktop
    /// (32+ GB RAM / unified memory). Extended thinking and full tool calling.
    pub fn qwen3_32b() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_32B_GGUF.into(),
            files: vec![super::models::QWEN3_32B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_32B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 32B (Q4_K_M)".into(),
            approx_memory: "~19.8 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 4B Instruct 2507 (GGUF Q4_K_M) — latest non-thinking 4B, ~2.5 GB.
    ///
    /// Updated instruction-tuned checkpoint that does *not* emit a `<think>`
    /// block, making it faster and more predictable for chat and tool use.
    /// Recommended general-purpose Qwen 3 model.
    pub fn qwen3_4b_instruct_2507() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_4B_INSTRUCT_2507_GGUF.into(),
            files: vec![super::models::QWEN3_4B_INSTRUCT_2507_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_4B_INSTRUCT_2507_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 4B Instruct 2507 (Q4_K_M)".into(),
            approx_memory: "~2.5 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 4B Thinking 2507 (GGUF Q4_K_M) — latest reasoning 4B, ~2.5 GB.
    ///
    /// Updated thinking-only checkpoint with stronger reasoning and tool-use
    /// accuracy. Always emits a `<think>` block — load with `max_tokens ≥ 4096`.
    pub fn qwen3_4b_thinking_2507() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_4B_THINKING_2507_GGUF.into(),
            files: vec![super::models::QWEN3_4B_THINKING_2507_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_4B_THINKING_2507_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 4B Thinking 2507 (Q4_K_M)".into(),
            approx_memory: "~2.5 GB".into(),
            chat_template: None,
        }
    }

    /// Qwen 3 30B-A3B Instruct 2507 (GGUF Q4_K_M) — flagship MoE, ~18.6 GB.
    ///
    /// Mixture-of-experts model: 30B total parameters, ~3B active per token, so
    /// inference is far cheaper than a 30B dense model while quality rivals it.
    /// Loads via the `qwen3moe` GGUF architecture. Requires 32+ GB RAM.
    pub fn qwen3_30b_a3b_instruct_2507() -> Self {
        Self {
            model_id: super::models::BARTOWSKI_QWEN3_30B_A3B_INSTRUCT_2507_GGUF.into(),
            files: vec![super::models::QWEN3_30B_A3B_INSTRUCT_2507_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::QWEN3_30B_A3B_INSTRUCT_2507_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "Qwen 3 30B-A3B Instruct 2507 (Q4_K_M)".into(),
            approx_memory: "~18.6 GB".into(),
            chat_template: None,
        }
    }

    /// DeepSeek Coder v1 6.7B Instruct (GGUF Q4_K_M) — ~3.8 GB.
    ///
    /// Strong code generation model using the `llama` GGUF architecture.
    /// Requires 8+ GB RAM; recommended for macOS desktops and Linux.
    pub fn deepseek_coder_6_7b() -> Self {
        Self {
            model_id: super::models::THEBLOKE_DEEPSEEK_CODER_6_7B_INSTRUCT_GGUF.into(),
            files: vec![super::models::DEEPSEEK_CODER_6_7B_GGUF_FILE.into()],
            tok_model_id: if cfg!(any(target_os = "android", onde_web)) {
                Some(super::models::DEEPSEEK_CODER_6_7B_TOK_MODEL_ID.into())
            } else {
                None
            },
            display_name: "DeepSeek Coder 6.7B (Q4_K_M)".into(),
            approx_memory: "~3.8 GB".into(),
            chat_template: Some(DEEPSEEK_CODER_CHAT_TEMPLATE.into()),
        }
    }

    /// Return the platform-appropriate default **coding** model config.
    ///
    /// - iOS / Android → Qwen 2.5 Coder 1.5B (~941 MB, fits mobile memory budgets)
    /// - macOS / Windows / Linux → Qwen 2.5 Coder 3B (~1.93 GB, best desktop quality)
    ///
    /// Both are dedicated coding models (trained on 5.5T code + math tokens)
    /// and use the `qwen2` GGUF architecture supported by mistral.rs.
    pub fn platform_default() -> Self {
        if cfg!(target_os = "tvos") {
            Self::qwen25_0_5b()
        } else if cfg!(any(
            target_os = "ios",
            target_os = "visionos",
            target_os = "watchos",
            target_os = "android"
        )) {
            Self::qwen25_coder_1_5b()
        } else {
            Self::qwen25_coder_3b()
        }
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Tests
// ═════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_for_log_short() {
        assert_eq!(truncate_for_log("hello", 10), "hello");
    }

    #[test]
    fn truncate_for_log_long() {
        let long = "a".repeat(200);
        let result = truncate_for_log(&long, 50);
        assert!(result.ends_with("..."));
        assert_eq!(result.len(), 53); // 50 chars + "..."
    }

    #[test]
    fn truncate_for_log_unicode_boundaries() {
        for character in ['é', '—', '界', '🦀'] {
            let input = format!("{}{}tail", "a".repeat(99), character);
            for limit in 99..99 + character.len_utf8() {
                assert_eq!(
                    truncate_for_log(&input, limit),
                    format!("{}...", "a".repeat(99))
                );
            }
            let boundary = 99 + character.len_utf8();
            assert_eq!(
                truncate_for_log(&input, boundary),
                format!("{}{}...", "a".repeat(99), character)
            );
        }
    }

    #[test]
    fn truncate_for_log_empty_and_zero_limit() {
        assert_eq!(truncate_for_log("", 0), "");
        assert_eq!(truncate_for_log("—", 0), "...");
        assert_eq!(truncate_for_log("—", 1), "...");
        assert_eq!(truncate_for_log("—", 3), "—");
        assert_eq!(truncate_for_log("hello", 5), "hello");
    }

    #[test]
    fn gguf_model_config_qwen25_1_5b() {
        let cfg = GgufModelConfig::qwen25_1_5b();
        assert!(cfg.model_id.contains("1.5B"));
        assert_eq!(cfg.files.len(), 1);
    }

    #[test]
    fn gguf_model_config_qwen25_3b() {
        let cfg = GgufModelConfig::qwen25_3b();
        assert!(cfg.model_id.contains("3B"));
        assert_eq!(cfg.files.len(), 1);
    }

    #[test]
    fn gguf_model_config_qwen3_variants() {
        // Every Qwen 3 constructor must produce a valid, single-file config
        // whose repo ID is registered in the supported-models list.
        let configs = [
            GgufModelConfig::qwen3_0_6b(),
            GgufModelConfig::qwen3_1_7b(),
            GgufModelConfig::qwen3_4b(),
            GgufModelConfig::qwen3_8b(),
            GgufModelConfig::qwen3_14b(),
            GgufModelConfig::qwen3_32b(),
            GgufModelConfig::qwen3_4b_instruct_2507(),
            GgufModelConfig::qwen3_4b_thinking_2507(),
            GgufModelConfig::qwen3_30b_a3b_instruct_2507(),
        ];
        for cfg in &configs {
            assert!(
                cfg.model_id.contains("Qwen3"),
                "unexpected id: {}",
                cfg.model_id
            );
            assert_eq!(cfg.files.len(), 1);
            assert!(cfg.files[0].ends_with("-Q4_K_M.gguf"));
            assert!(
                super::super::models::SUPPORTED_MODELS.contains(&cfg.model_id.as_str()),
                "{} missing from SUPPORTED_MODELS",
                cfg.model_id
            );
        }
    }

    #[test]
    fn every_supported_model_resolves_to_download_config() {
        for model_id in super::super::models::SUPPORTED_MODELS {
            // Diffusion models are built by DiffusionModelBuilder, not from GGUF files.
            #[cfg(all(feature = "diffusion", onde_native))]
            if super::super::models::diffusion_loader(model_id).is_some() {
                continue;
            }
            let config = GgufModelConfig::from_supported_model_id(model_id)
                .unwrap_or_else(|| panic!("missing config for {model_id}"));
            assert_eq!(config.model_id, *model_id);
            assert_eq!(config.files.len(), 1);
        }
    }

    #[test]
    fn qwen3_thinking_models_request_extended_sampling() {
        assert!(GgufModelConfig::qwen3_4b_thinking_2507().uses_extended_thinking());
        assert!(!GgufModelConfig::qwen3_4b_instruct_2507().uses_extended_thinking());
    }

    #[test]
    fn gguf_model_config_platform_default() {
        let cfg = GgufModelConfig::platform_default();
        // On the test host (macOS or Linux), this should be the 3B model.
        // On iOS/Android CI it would be 1.5B.  We just check it's valid.
        assert!(!cfg.model_id.is_empty());
        assert!(!cfg.files.is_empty());
    }

    #[tokio::test]
    async fn engine_new_is_unloaded() {
        let engine = ChatEngine::new();
        assert!(!engine.is_loaded().await);
        let info = engine.info().await;
        assert_eq!(info.status, EngineStatus::Unloaded);
        assert_eq!(info.history_length, 0);
    }

    #[tokio::test]
    async fn engine_send_without_model_errors() {
        let engine = ChatEngine::new();
        let result = engine.send_message("hello").await;
        assert!(result.is_err());
        match result.unwrap_err() {
            InferenceError::NoModelLoaded => {} // expected
            other => panic!("Expected NoModelLoaded, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn engine_load_uqff_without_files_errors() {
        let engine = ChatEngine::new();
        let result = engine
            .load_uqff_model(
                UqffModelConfig {
                    model_id: "mistralrs-community/gemma-4-E4B-it-UQFF".into(),
                    files: Vec::new(),
                    display_name: "Gemma 4 E4B (UQFF Q4K)".into(),
                    approx_memory: "~2.5 GB (UQFF Q4K)".into(),
                    chat_template: None,
                },
                None,
                None,
            )
            .await;

        match result.unwrap_err() {
            InferenceError::ModelBuild { reason } => {
                assert!(reason.contains("at least one UQFF file"));
            }
            other => panic!("Expected ModelBuild, got: {:?}", other),
        }
    }

    #[tokio::test]
    async fn engine_history_empty_when_no_model() {
        let engine = ChatEngine::new();
        assert!(engine.history().await.is_empty());
        assert_eq!(engine.clear_history().await, 0);
    }

    #[tokio::test]
    async fn engine_unload_when_none() {
        let engine = ChatEngine::new();
        assert!(engine.unload_model().await.is_none());
    }

    #[tokio::test]
    async fn complete_without_a_model() {
        let engine = ChatEngine::new();
        let err = engine
            .complete(vec![ChatTurn::User("hi".into())], &[], None)
            .await
            .unwrap_err();
        assert!(matches!(err, InferenceError::NoModelLoaded), "{err:?}");
    }

    #[test]
    fn split_think_separates_reasoning() {
        assert_eq!(
            split_think("<think>\nC major has no sharps.\n</think>\n\nIt has none."),
            (
                "It has none.".to_string(),
                Some("C major has no sharps.".to_string())
            )
        );
        assert_eq!(
            split_think("  Plain reply.  "),
            ("Plain reply.".to_string(), None)
        );
        assert_eq!(
            split_think("<think>\n\n</think>Reply"),
            ("Reply".to_string(), None)
        );
        // Out of tokens mid-thought: no reply yet.
        assert_eq!(
            split_think("<think>still going"),
            (String::new(), Some("still going".to_string()))
        );
        // Only a leading block counts.
        assert_eq!(
            split_think("Use <think> tags."),
            ("Use <think> tags.".to_string(), None)
        );
    }

    #[cfg(onde_native)]
    #[test]
    fn chat_turns_become_history_entries() {
        let call = ToolCallRequest {
            id: "call_1".into(),
            function_name: "theory_chord".into(),
            arguments: r#"{"symbol":"Cmaj7"}"#.into(),
        };
        let entries: Vec<HistoryEntry> = vec![
            ChatTurn::System("You are helpful.".into()),
            ChatTurn::User("Spell Cmaj7".into()),
            ChatTurn::Assistant {
                content: String::new(),
                tool_calls: vec![call.clone()],
            },
            ChatTurn::Tool {
                tool_call_id: "call_1".into(),
                content: "C E G B".into(),
            },
            ChatTurn::Assistant {
                content: "C, E, G, B.".into(),
                tool_calls: vec![],
            },
        ]
        .into_iter()
        .map(HistoryEntry::from)
        .collect();

        assert!(
            matches!(&entries[0], HistoryEntry::Text(m) if m.role == ChatRole::System && m.content == "You are helpful.")
        );
        assert!(matches!(&entries[1], HistoryEntry::Text(m) if m.role == ChatRole::User));
        assert!(
            matches!(&entries[2], HistoryEntry::AssistantToolCall { tool_calls, .. } if tool_calls == &vec![call])
        );
        assert!(
            matches!(&entries[3], HistoryEntry::ToolResult { tool_call_id, content } if tool_call_id == "call_1" && content == "C E G B")
        );
        // A plain assistant reply stays a text message, as the engine records it.
        assert!(
            matches!(&entries[4], HistoryEntry::Text(m) if m.role == ChatRole::Assistant && m.content == "C, E, G, B.")
        );
    }
}

#[cfg(all(test, onde_native))]
mod reply_report_tests {
    use super::*;

    #[tokio::test]
    async fn a_reply_is_counted_under_its_model_and_declared_country() {
        let _lock = crate::pulse::SETTINGS_TEST_LOCK.lock().await;
        crate::pulse::reset_settings();
        crate::pulse::set_sending(true);
        let mut config = GgufModelConfig::qwen25_1_5b();
        config.model_id = "test/engine-hook".to_string();
        let engine = ChatEngine::new().with_pulse_country(Some("IS".to_string()));

        engine
            .reply_report(&LoadedModelConfig::Gguf(config))
            .finish(
                std::time::Duration::from_millis(40),
                Some(7),
                crate::pulse::Status::Cancelled,
                Some((12, 30)),
            );

        let bucket = crate::pulse::recorded("test/engine-hook").expect("counted");
        assert_eq!(bucket.replies.cancelled, 1);
        assert_eq!(bucket.completion_tokens, 12);
        assert_eq!(bucket.generation_ms, 30);
        assert_eq!(bucket.country.as_deref(), Some("IS"));
        crate::pulse::reset_settings();
    }
}
