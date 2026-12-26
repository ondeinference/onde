// Copyright 2026 Seto Elkahfi (Onde Inference). All rights reserved.
// SPDX-License-Identifier: MIT OR Apache-2.0

// ignore_for_file: prefer_const_constructors

import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;

import 'frb_generated.dart/frb_generated.dart' as frb;
import 'frb_generated.dart/api.dart' as api;
import 'types.dart';

export 'frb_generated.dart/frb_generated.dart' show RustLib;
export 'frb_generated.dart/api.dart'
    show
        OndeChatEngine,
        OndeError,
        OndeError_NoModelLoaded,
        OndeError_AlreadyLoaded,
        OndeError_ModelBuild,
        OndeError_Inference,
        OndeError_Cancelled,
        OndeError_Other,
        configureCacheDir,
        flushPulse,
        setPulseDataDir,
        setPulseKey,
        setPulseSending;

// ---------------------------------------------------------------------------
// OndeChatEngine convenience wrapper
// ---------------------------------------------------------------------------

/// High-level wrapper around the FRB-generated [api.OndeChatEngine] opaque type.
///
/// Provides:
/// - [OndeChatEngineX.loadDefaultModel]: convenience method not present in generated code
/// - [OndeChatEngineX.clearHistoryCount]: returns `int` instead of `BigInt`
/// - [OndeInference]: static initialisation plus config and sampling helpers
///
/// ## Lifecycle
///
/// ```dart
/// // 1. Initialise once at app startup (idempotent).
/// await OndeInference.init();
///
/// // 2. Create a native engine instance (sync, no Future).
/// final engine = OndeChatEngine();
///
/// // 3a. Load your assigned model (recommended for production).
/// await engine.loadAssignedModel(
///   appId: 'your-app-id',       // from ondeinference.com
///   appSecret: 'your-app-secret',
///   systemPrompt: 'You are a helpful assistant.',
/// );
///
/// // 3b. Or load the platform default (for prototyping).
/// // await engine.loadDefaultModel(
/// //   systemPrompt: 'You are a helpful assistant.',
/// // );
///
/// // 4. Chat.
/// final result = await engine.sendMessage(message: 'Hello!');
/// print(result.text);
///
/// // 5. Streaming.
/// await for (final chunk in engine.streamMessage(message: 'Tell me a story.')) {
///   stdout.write(chunk.delta);
///   if (chunk.done) break;
/// }
///
/// // 6. Clean up.
/// await engine.unloadModel();
/// ```
///
/// ## Thread safety
///
/// [OndeChatEngine] is backed by an `Arc`-wrapped Rust object and is safe to
/// reference from multiple Dart isolates. Concurrent inference calls are
/// serialised internally.
extension OndeChatEngineX on api.OndeChatEngine {
  // -------------------------------------------------------------------------
  // loadDefaultModel: implemented in Dart, not in the generated bridge.
  // -------------------------------------------------------------------------

  /// Loads the platform-appropriate default model.
  ///
  /// On iOS, tvOS, and Android the Qwen 2.5 1.5B (Q4_K_M, ~941 MB) model is
  /// used.  On macOS, Windows, and Linux the Qwen 2.5 3B (Q4_K_M, ~1.93 GB)
  /// model is used.
  ///
  /// Delegates to [loadGgufModel] with [OndeInference.defaultModelConfig].
  ///
  /// [systemPrompt] replaces the engine's system prompt before loading.
  /// [sampling] overrides the default sampling parameters.
  ///
  /// Returns the wall-clock seconds taken to load the model.
  ///
  /// Throws [OndeError] if the model cannot be downloaded or loaded.
  Future<double> loadDefaultModel({
    String? systemPrompt,
    SamplingConfig? sampling,
  }) => loadGgufModel(
    config: api.defaultModelConfig(),
    systemPrompt: systemPrompt,
    sampling: sampling,
  );

  // -------------------------------------------------------------------------
  // clearHistoryCount: int-typed convenience over clearHistory() -> BigInt.
  // -------------------------------------------------------------------------

  /// Clears the conversation history and returns the count as a plain [int].
  ///
  /// The generated [clearHistory] returns `Future<BigInt>`; this helper
  /// downcasts it so callers never need to handle [BigInt] directly.
  Future<int> clearHistoryCount() async => (await clearHistory()).toInt();
}

// ---------------------------------------------------------------------------
// OndeInference static SDK helpers
// ---------------------------------------------------------------------------

/// Static helper namespace for Onde SDK initialisation and configuration.
///
/// ```dart
/// // Initialise before creating any OndeChatEngine.
/// await OndeInference.init();
///
/// // Obtain a model config.
/// final config = OndeInference.defaultModelConfig();
///
/// // Obtain sampling parameters.
/// final sampling = OndeInference.deterministicSamplingConfig();
/// ```
abstract final class OndeInference {
  // -------------------------------------------------------------------------
  // Initialisation
  // -------------------------------------------------------------------------

  /// Initialises the Rust shared library.
  ///
  /// Must be called before creating any [OndeChatEngine]. Subsequent calls
  /// are safe no-ops. The library is only initialised once per process.
  ///
  /// Call this in `main()` or in a Flutter `initState` override before any
  /// user interaction that could trigger model loading.
  ///
  /// On macOS the Rust static library is force-loaded into the
  /// `onde_inference.framework` CocoaPods dynamic framework, so we must
  /// `dlopen` that framework by name.
  ///
  /// On iOS the pod is statically linked into the Runner executable
  /// (no separate `.framework` file exists at runtime), so we use
  /// `DynamicLibrary.process()` (`RTLD_DEFAULT`) which searches the
  /// main executable and all loaded images.
  ///
  /// On Android, Linux, and Windows, the default FRB stem-based loader
  /// finds the `.so` or `.dll` automatically. No override needed.
  static Future<void> init() async {
    ExternalLibrary? lib;
    if (Platform.isMacOS) {
      // With CocoaPods + use_frameworks!, the pod is a dynamic framework.
      // DynamicLibrary.process() cannot resolve symbols inside it.
      lib = ExternalLibrary.open('onde_inference.framework/onde_inference');
    } else if (Platform.isIOS) {
      // On iOS, CocoaPods statically links the pod into the Runner binary
      // through -force_load, so the symbols live in the main executable.
      lib = ExternalLibrary.process(iKnowHowToUseIt: true);
    }
    await frb.RustLib.init(externalLibrary: lib);
  }

  // -------------------------------------------------------------------------
  // Sandbox / cache setup
  // -------------------------------------------------------------------------

  /// Method channel shared with the native iOS/macOS plugin.
  static const _channel = MethodChannel('com.ondeinference.onde_inference');

  /// Configures the HuggingFace model cache for sandboxed platforms.
  ///
  /// On **iOS and macOS** this first tries to resolve the App Group shared
  /// container (`group.com.ondeinference.apps`) via a native method channel
  /// so all Onde-powered apps share downloaded models.  If the App Group is
  /// unavailable (entitlement missing, group not registered), it falls back
  /// to [fallbackDir] if provided.
  ///
  /// On **Android** there is no App Group equivalent. Pass [fallbackDir]
  /// (e.g. from `getApplicationSupportDirectory().path`).
  ///
  /// On **desktop Linux / Windows** this is a no-op. The default
  /// `~/.cache/huggingface` works without intervention.
  ///
  /// Call **once** at startup, after [init] and before any model load:
  ///
  /// ```dart
  /// await OndeInference.init();
  /// await OndeInference.setupCacheDir();
  /// // or with explicit fallback:
  /// final dir = await getApplicationSupportDirectory();
  /// await OndeInference.setupCacheDir(fallbackDir: dir.path);
  /// ```
  static Future<void> setupCacheDir({String? fallbackDir}) async {
    // 1. On Apple platforms, try the shared App Group container first.
    if (Platform.isIOS || Platform.isMacOS) {
      try {
        final String? groupPath = await _channel.invokeMethod<String>(
          'getAppGroupContainerPath',
        );
        if (groupPath != null && groupPath.isNotEmpty) {
          api.configureCacheDir(appDataDir: groupPath);
          return;
        }
      } catch (_) {
        // Method channel not available (e.g. plugin not registered).
        // Fall through to fallbackDir.
      }
    }

    // 2. Otherwise use the caller-provided directory in the app sandbox.
    if (fallbackDir != null && fallbackDir.isNotEmpty) {
      api.configureCacheDir(appDataDir: fallbackDir);
    }
  }

  // -------------------------------------------------------------------------
  // Model config factories
  // -------------------------------------------------------------------------

  /// Platform-appropriate default model config.
  ///
  /// Selects Qwen 2.5 1.5B on iOS / tvOS / Android and Qwen 2.5 3B on
  /// macOS / Windows / Linux.  Delegates to the Rust `default_model_config`
  /// free function so the platform check runs natively.
  static GgufModelConfig defaultModelConfig() => api.defaultModelConfig();

  /// Builds a configuration for a pre-quantised UQFF model.
  ///
  /// [modelId] identifies the base repository or local model directory used
  /// for tokenizer and configuration resolution. For sharded models, pass the
  /// first shard in [files]; mistral.rs discovers sibling shards.
  static UqffModelConfig uqffModelConfig({
    required String modelId,
    required List<String> files,
    required String displayName,
    required String approxMemory,
    String? chatTemplate,
  }) => api.uqffModelConfig(
    modelId: modelId,
    files: files,
    displayName: displayName,
    approxMemory: approxMemory,
    chatTemplate: chatTemplate,
  );

  /// Qwen 2.5 1.5B Instruct (GGUF Q4_K_M, ~941 MB).
  ///
  /// Suitable for iOS, tvOS, and Android where available memory is limited.
  static GgufModelConfig qwen2515bConfig() => api.qwen2515BConfig();

  /// Qwen 2.5 3B Instruct (GGUF Q4_K_M, ~1.93 GB).
  ///
  /// Suitable for macOS, Windows, and Linux desktop deployments.
  static GgufModelConfig qwen253bConfig() => api.qwen253BConfig();

  /// Qwen 2.5 Coder 1.5B Instruct (GGUF Q4_K_M, ~941 MB).
  ///
  /// Optimised for code-generation tasks on memory-constrained devices.
  static GgufModelConfig qwen25Coder15bConfig() => api.qwen25Coder15BConfig();

  /// Qwen 2.5 Coder 3B Instruct (GGUF Q4_K_M, ~1.93 GB).
  ///
  /// Optimised for code-generation tasks on macOS and Linux desktop.
  static GgufModelConfig qwen25Coder3bConfig() => api.qwen25Coder3BConfig();

  /// Qwen 3 0.6B (GGUF Q4_K_M, ~0.5 GB).
  static GgufModelConfig qwen306bConfig() => api.qwen306BConfig();

  /// Qwen 3 1.7B (GGUF Q4_K_M, ~1.3 GB).
  static GgufModelConfig qwen317bConfig() => api.qwen317BConfig();

  /// Qwen 3 4B (GGUF Q4_K_M, ~2.5 GB).
  static GgufModelConfig qwen34bConfig() => api.qwen34BConfig();

  /// Qwen 3 8B (GGUF Q4_K_M, ~5 GB).
  static GgufModelConfig qwen38bConfig() => api.qwen38BConfig();

  /// Qwen 3 14B (GGUF Q4_K_M, ~8.4 GB).
  static GgufModelConfig qwen314bConfig() => api.qwen314BConfig();

  /// Qwen 3 32B (GGUF Q4_K_M, ~19.8 GB).
  static GgufModelConfig qwen332bConfig() => api.qwen332BConfig();

  /// Qwen 3 4B Instruct 2507, the non-thinking checkpoint (~2.5 GB).
  static GgufModelConfig qwen34bInstruct2507Config() =>
      api.qwen34BInstruct2507Config();

  /// Qwen 3 4B Thinking 2507 (~2.5 GB).
  static GgufModelConfig qwen34bThinking2507Config() =>
      api.qwen34BThinking2507Config();

  /// Qwen 3 30B-A3B Instruct 2507 mixture-of-experts (~18.6 GB).
  static GgufModelConfig qwen330bA3bInstruct2507Config() =>
      api.qwen330BA3BInstruct2507Config();

  // -------------------------------------------------------------------------
  // Sampling config factories
  // -------------------------------------------------------------------------

  /// Balanced defaults: `temperature=0.7`, `topP=0.95`, `maxTokens=512`.
  ///
  /// Good for general-purpose conversational chat.
  static SamplingConfig defaultSamplingConfig() => api.defaultSamplingConfig();

  /// Greedy / fully deterministic decoding: `temperature=0.0`, `maxTokens=512`.
  ///
  /// Use for coding, fact-retrieval, or reproducibility-sensitive tasks.
  static SamplingConfig deterministicSamplingConfig() =>
      api.deterministicSamplingConfig();

  /// Low-latency preset for memory-constrained mobile:
  /// `temperature=0.7`, `topP=0.95`, `maxTokens=128`.
  static SamplingConfig mobileSamplingConfig() => api.mobileSamplingConfig();

  // ── Onde Pulse ───────────────────────────────────────────────────────

  /// Turn Pulse on or off from now on; off deletes what is queued. The choice
  /// is not saved, so call this with `false` on every start, after [init] and
  /// before anything else.
  static void setPulseSending(bool sending) =>
      api.setPulseSending(sending: sending);

  /// File reports under the app that owns this publishable key (`onde_pk_…`).
  /// Anything else is ignored; never pass an inference API key.
  static void setPulseKey(String? key) => api.setPulseKey(key: key);

  /// Keep the Pulse queue in [path]. [setupCacheDir] already does on Android.
  static void setPulseDataDir(String path) => api.setPulseDataDir(path: path);

  /// Write the Pulse queue to disk, without using the network.
  static void flushPulse() => api.flushPulse();
}
