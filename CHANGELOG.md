## Unreleased

* New: `set_hub_token` gives a token to downloads of an assigned version from another Hub, for example for a private repository. The token is sent to that Hub only. Rust only for now.

## 1.11.0

An app can pin the exact model version it runs, and choose the Hub it downloads from.

* New: `load_assigned_model` runs a pinned version. It downloads the assigned file from its own Hub, at the assigned commit, and loads it only if its SHA-256 matches. Offline, or when a new version fails its download, check or load, it keeps the last version that worked. An app can now use a model hosted outside Hugging Face, and a public model needs no app secret.
* The app secret is sent in a header instead of the URL.
* New: `load_assigned_model_or` takes the model to load when an app has none assigned, in place of the platform default.
* A pinned version that the Hugging Face cache already holds is not downloaded again.
* New: `set_hub_endpoint` downloads models from another Hub that serves the Hugging Face API, on native and web. The address must be https, or http on localhost. A Hugging Face token found on the device is sent with downloads, so only name a Hub you trust with it. Native builds already honoured `HF_ENDPOINT`. The `@ondeinference/web` npm package does not have this yet.

## 1.10.0

* Fixed: a tool call that a small Qwen model wrote with a wrong closing tag reached the reply as text, and the model could go on writing until the token limit. `complete` and `complete_streaming` now read it as a tool call, and `complete_streaming` stops the turn there.
* New: `ChatEngine::complete_streaming` runs a turn with tools like `complete`, and hands each piece of thinking and reply text to a callback as the model writes it. It returns the same `CompletionResult`. The new `CompletionDelta` enum says which of the two a piece is. Dropping the future stops the turn. The web (wasm) engine does not have it yet. Its `StreamOptions` argument can turn a Qwen3 model's thinking on or off, and can stop a turn after a number of thinking tokens, with the finish reason `reasoning_limit`.

## 1.9.0

The inference engine is synced with upstream mistral.rs (`onde-mistralrs` 0.10.0). The public API is unchanged.

* New projects build again with Rust older than 1.100. Without a lockfile, 1.8.0 now pulls in `smallvec` 2.0.0, which needs 1.100. The minimum is now Rust 1.95.
* On macOS, Windows and Linux, GGUF models follow `HF_HOME` and `HF_HUB_CACHE`. Earlier releases ignored both and always used `~/.cache/huggingface/hub`. An app that sets either one downloads its GGUF models once more, into that folder. The old copy is not removed.
* On macOS, the memory a loaded model takes can differ from 1.8.0 in either direction, because the cache is sized from free memory. In our runs Qwen 3 0.6B took 6.9 to 9.1 GB (4.1 GB before) and Qwen 2.5 Coder 3B took 7.7 GB (10 GB before).
* A partly downloaded file in the model cache is no longer linked as if it were the finished model.
* Known issue, in earlier releases too: a new Rust project without a lockfile does not compile for iOS and the other Apple targets except macOS, because `sysinfo` 0.36 needs items that `libc` 0.2.190 removed there. Until that is fixed, run `cargo update -p tokio --precise 1.54.1`, then the same for `mio` 1.2.4 and `libc` 0.2.189. The Swift, Kotlin, Dart and React Native packages are not affected.

## 1.8.0

Onde Pulse is rebuilt to work offline. Read this before upgrading: **it reports by default**, including from builds of your own from crates.io, which earlier releases did not.

* Replies and model loads are counted on the device in five-minute totals per model, queued on disk, and sent when there is a network. Nothing on the inference path waits for it. A device that stays offline keeps 30 days or 1 MB.
* A report holds the model's Hugging Face id (a local model is sent as `local`), reply and load counts, timing histograms, token counts, the country from the OS locale, the SDK version, the operating system and two random ids. It holds no text, paths or account data.
* Turn it off with `ONDE_DISABLE_PULSE=1` or `onde::pulse::set_sending(false)`; both delete the queue. The choice made with `set_sending` is not saved, so call it on every start before loading a model. `ONDE_DISABLE_PULSE_GEOGRAPHY=1` leaves out only the country.
* New in `onde::pulse`: `set_key`, `set_data_dir` and `flush`. Android keeps the queue in memory until `set_data_dir` is called.
* The GresIQ credentials and `GRESIQ_ENVIRONMENT` are no longer used. An app id given to `ChatEngine::with_app_id`, `ONDE_APP_ID` or `set_app_id` no longer files anything under that app: reports are anonymous unless a publishable key is set.
* `PulseClient` and `set_app_id` are deprecated. `PulseClient` now records into the same queue.
* On iPhone and iPad, loading a model leaves more memory for the rest of the app: the KV cache is sized from what iOS will still give the process, and Qwen 3 processes long prompts with less scratch memory (`onde-mistralrs-core` 0.9.7).
* Swift, Kotlin, Dart and React Native gain `setPulseSending`, `setPulseKey`, `setPulseDataDir` and `flushPulse`. The Kotlin and React Native Android wrappers, and Dart's `configureCacheDir` on Android, set the queue directory themselves. The Flutter and React Native iOS packages ship a privacy manifest.

## 1.7.0

New `speech` feature: speech-to-text on Apple Silicon Macs, in the Rust crate.

* `onde::speech::SpeechTranscriber` runs NVIDIA Parakeet TDT 0.6B v3 through FluidAudio on Core ML. It takes 16 kHz mono `f32` samples and returns text. Transcription is batch only, with no streaming yet. The model (about 460 MB) downloads on first load.
* On an M-series Mac, loading takes 21 to 24 s, and a 7 to 16 s Swedish clip transcribes in 0.13 to 0.18 s. English and Swedish were checked.
* Building the feature needs Xcode. An app that depends on `onde` with `speech` must set `MACOSX_DEPLOYMENT_TARGET` to 14.0 or later, or add `cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift` in its own `build.rs`. Without one of them the binary aborts at start.
* Parakeet is licensed CC BY 4.0. The README credits NVIDIA in the model license table.
* Rust only for now. The Swift, Kotlin, Dart, React Native and web SDKs do not expose it, and the feature is off by default, so existing builds are unchanged.

## 1.6.1

Documentation and release-workflow changes only. The `onde` crate's code and API are unchanged.

* The README is shorter and follows the layout of the other Onde repos. The UQFF and image-generation sections moved to `docs/model-formats.md` and `docs/image-generation.md`; the model license table stays in the README.
* The Kotlin README, KDoc and example named the Android default "Qwen 2.5 1.5B" and showed install version 0.1.3. They now say Qwen 2.5 Coder 1.5B (Qwen 2.5 Coder 3B on desktop) and the current version. `make verify` now fails if either Kotlin README's install line disagrees with `Cargo.toml`.
* The Swift release workflow builds the nine staticlib slices in parallel jobs instead of one after another, and assembles them in a final job. The 1.6.0 Swift job ran 3h27m in one job. 1.6.1 is the first release published this way.

## 1.6.0

The browser engine in the `onde` crate now runs on vectoron instead of candle, and `@ondeinference/web` is on npm.

### Browser engine

* On `wasm32-unknown-unknown`, `ChatEngine` loads GGUF files with [vectoron](https://crates.io/crates/vectoron) 0.3 and multiplies quantized weights in integers. candle is no longer a dependency there. The public API and the supported models (Qwen2.5 and Qwen3) are unchanged.
* In onde's engine benchmark on GitHub-hosted runners (Qwen2.5-0.5B, a 179-token prompt, headless Chrome and WebKit), reading the prompt went from 31 to 45 s to 7 to 10 s, and generating went from 3.6 to 4.6 tok/s to 7.4 to 12.2 tok/s. Peak Chrome memory fell from about 2.0 to 2.3 GB to 1.0 to 1.3 GB.
* The key/value cache now survives between turns. A follow-up message runs only the tokens after the prefix it shares with the previous prompt, where it used to reread the whole conversation.
* A reply that fills the model's context window now ends with `finish_reason` `"length"`.
* Replies can differ from earlier releases at near-ties, because activations are rounded to 8 bits.

### Web SDK

* `@ondeinference/web` runs Qwen 2.5 0.5B Instruct (Q4_K_M, about 380 MB) in a web page, on the CPU, in a Web Worker, on the same vectoron engine. The model is downloaded once into the same Cache Storage bucket (`onde-models-v1`) the crate's `web_store` uses.
* `createOnde()` returns an `Onde` with `download`, `load`, `send`, `stream`, `reset`, `cancel` and `dispose`. `load` takes sampling options, and a `temperature` of 0 is greedy.
* An experimental WebGPU engine (wllama 3.13.0, llama.cpp's WebGPU backend) lives at `@ondeinference/web/webgpu`. It is opt-in. `engine: "auto"` falls back to the CPU engine if it does not load. It stays experimental until its output is checked on real Apple Silicon.
* Version 1.5.1 of the package was published by hand ahead of this release. 1.6.0 is the first one published by the release workflow.

### Build and release

* `sdk-web.yml` builds and packs the package, then runs the packed tarball through a Vite app in headless Chrome on GitHub-hosted runners.
* `release-sdk-npm.yml` publishes `@ondeinference/web` alongside `@ondeinference/react-native`, and `make patch`/`make verify` cover its version files.
* `web-smoke.yml` runs the crate's `tests/web_smoke.rs` in headless Chrome, so the browser engine is exercised in CI.

### Packaging

* No native API or behaviour changes. The published `onde` crate surface is identical to `1.5.0` on every native target, and the dependency change is wasm-only.

## 1.5.0

Onde runs in the browser. On `wasm32-unknown-unknown`, `ChatEngine` is now a real engine instead of a stub, so a web app can run a GGUF model on the CPU with no native build and no server round-trip.

### Browser engine

* On `wasm32-unknown-unknown`, `ChatEngine` runs GGUF Qwen2.5 and Qwen3 on the CPU through candle, single-threaded, with no COOP/COEP headers needed. Other wasm targets (wasi, emscripten) and unknown targets keep the stub.
* The tokenizer is loaded from `tok_model_id`, and the qwen25 and qwen3 presets set it on web as they already do on Android.
* Generation builds a ChatML prompt, samples from `SamplingConfig`, and yields to the event loop between tokens, so a cancel or a dropped stream is seen promptly. `send_message` returns the reply with Qwen3's `<think>` block stripped.
* Tool calling reports `Unsupported`. The public signatures match the native engine, so `ed-agent` and the SDKs compile unchanged.

### Model store

* New `web_store` module. `download_model` fetches from Hugging Face with a progress callback, and `is_cached`, `delete_model` and `model_url` round it out. Files live in a Cache Storage bucket (`onde-models-v1`) that works from a window or from a worker.

### Build

* `build.rs` gains the `onde_web` cfg that gates the engine. Build web hosts with `+simd128`, and run the engine in a Web Worker.
* `tests/web_smoke.rs` downloads Qwen 2.5 0.5B in headless Chrome and checks a streamed reply. It runs only when `ONDE_WEB_SMOKE` is set, so CI compiles it without running it.

### Packaging

* No native API or behaviour changes. The published `onde` crate surface is identical to `1.4.0` on every native target, and the new dependencies are wasm-only.

## 1.4.0

Onde now generates images as well as text. FLUX.1 Schnell joins the catalogue behind an opt-in `diffusion` feature, and the crate, README and docs now describe Onde as on-device AI for text and images.

### Image generation

* New opt-in cargo feature `diffusion` (off by default). It adds FLUX.1 Schnell (`black-forest-labs/FLUX.1-schnell`, `BFL_FLUX_1_SCHNELL`) to `SUPPORTED_MODELS` and `SUPPORTED_MODEL_INFO`, and `hf_cache::download_model` builds it through mistral.rs' `DiffusionModelBuilder`, with the same progress callbacks as chat models.
* Generation stays plain mistral.rs (`onde::mistralrs::DiffusionModelBuilder` and `Model::generate_image`). Onde adds no engine, wrapper type or FFI for it.
* `inference::models::DIFFUSION_MODELS` maps a model id to its mistral.rs loader, and `diffusion_loader(id)` looks it up, so a future diffusion model is one table row.
* CI checks `--features diffusion` on macOS, Android and wasm32.

### Packaging

* No public API changes without the feature. Chat engine, FFI and every SDK build with default features and are unchanged.
* The Android-specific `download_model` stays GGUF-only and rejects diffusion ids.
* Swift and Kotlin now have changelogs (`sdk/swift/CHANGELOG.md`, `sdk/kotlin/CHANGELOG.md`). The GitHub Release body reads them instead of listing commit subjects, and `make verify` fails when either lacks a section for the release.

## 1.3.5

### Build fixes

* Moves `onde-mistralrs-core` to `0.9.6`. `0.9.5` did not compile for 32-bit targets: `MAX_UNIFIED_RESERVE` in `memory_plan.rs` is `16 * GIB`, which overflows a 32-bit `usize`, so `armv7-linux-androideabi` failed with E0080. `0.9.6` saturates the constant and parses the memory plan in `u64`.
* `.github/scripts/build-swift-xcframework.sh` and `sdk/kotlin/scripts/generate-bindings.sh` looked for `uniffi-bindgen` in `uniffi-bindgen/target/release/`. Since onde became a Cargo workspace the binary lands in the root `target/release/`, so the Swift script failed at the first `generate` call. Both now use the workspace path.
* CI now also runs `cargo check` for `armv7-linux-androideabi`, so 32-bit breakage shows up on pull requests.
* `sdk/react-native/scripts/build-rust.sh`, the Dart iOS and macOS podspec script phases, and the Dart Linux and Windows `CMakeLists.txt` assumed `rust/target/`. Since the SDK bridge crates became workspace members their output is in the root `target/`, so the copy and link steps missed it. Each now asks `cargo metadata` for `target_directory`. The two per-SDK `Cargo.lock` files were dead (cargo only reads the root lock) and are removed; `sync-release-version.py` and `make relock` now touch just the root lock.

### Packaging

* No public API changes.
* `1.3.3` and `1.3.4` never reached Maven Central or `onde-swift` (the `1.3.4` Kotlin build failed on armv7 and the Swift script failed on the bindgen path), so `onde-swift` is still on `1.3.2`. `1.3.5` is the first release since `1.3.2` to ship to every registry.

## 1.3.4

### Inference engine

* Moves `onde-mistralrs` and `onde-mistralrs-core` from `0.9.3` to `0.9.5` on every target. The new crates merge upstream mistral.rs `0.9.5` into the fork and add visionOS and watchOS arms to the Metal `embedded_library!` macro, so `--features metal` builds for tvOS, visionOS and watchOS again.
* Upstream made Metal paged attention the default. Its KV block pool does not fit in memory on iOS, tvOS, visionOS or watchOS, so model loading (and the validation load in `hf_cache`) now calls `without_paged_attn()` on those targets. Desktop and Android are unchanged.
* On tvOS the auto device map override is replaced by `with_max_model_len(512)`.

### Packaging

* No public API changes: the published `onde` crate surface is identical to `1.3.3`.
* All version sources (root, Kotlin, Dart, React Native, and the root and per-SDK lockfiles) are aligned on `1.3.4`.

## 1.3.3

### Cargo workspace

* `onde` is now a hybrid root-package Cargo workspace. Members are the root `onde` crate, the `uniffi-bindgen` helper, `sdk/dart/rust`, and `sdk/react-native/rust`; the React Native example app is excluded. No files moved, and the root package is still the publishable crate.
* Shared dependency versions (`log`, `serde`, `serde_json`, `thiserror`, `tokio`, `uniffi`, `smbcloud-gresiq-sdk`) are hoisted into `[workspace.dependencies]`. Each member opts in with `workspace = true` and keeps its own feature list, so only the version requirement is shared. Resolved versions are unchanged.

### Packaging

* No public API changes: the published `onde` crate surface is identical to `1.3.2`.
* Completes the `1.3.2` version propagation that release commit `f45253b` missed and that never reached the tagged commit — `sdk/react-native/rust/Cargo.toml`, the React Native changelog, and the `onde-react-native` entry in the root lockfile were still on `1.3.1` at tag `1.3.2`. All version sources are aligned on `1.3.3` here.

## 1.3.2

### Stateless tool calling (Rust-native only)

* Added `ChatEngine::complete(turns, tools, sampling)`, which runs the loaded model on a conversation the caller supplies instead of the engine's history. `turns` is a list of `ChatTurn`s (system, user, assistant with its tool calls, tool result) and is the whole conversation: the engine's history and system prompt are neither read nor changed. Hosts that keep their own conversation, such as an ACP agent that persists and reloads sessions, can now use on-device tool calling. Previously only the stateful `send_message_with_tools` and `send_tool_results` could, and `push_history` can't restore tool calls or tool results.
* `complete` returns a `CompletionResult` with the reply text, the tool calls, the finish reason, prompt and completion token counts, and the model's reasoning. Reasoning comes from the model's reasoning output or, for Qwen3 thinking models, from a leading `<think>…</think>` block, which is removed from the reply text.
* `GgufModelConfig::from_supported_model_id` is now public, so a host can load a model from `models::TOOL_CALLING_MODELS` or `models::SUPPORTED_MODELS` by its ID.
* `ToolCallRequest` now implements `PartialEq` and `Eq`.

## 1.3.1

### Fixes

* Fixed a panic when logging a chat message or reply longer than 100 bytes whose 100th byte fell inside a multi-byte UTF-8 character. The log preview sliced the string at a fixed byte index, so text with accented letters, CJK, or emoji at that position could abort `send_message` and the streaming paths. The preview now cuts at the nearest character boundary at or below the limit.

### Packaging

* Release metadata is aligned for Rust, Swift, Kotlin, Flutter/Dart, and React Native SDKs under version `1.3.1`.

## 1.3.0

### Pulse document telemetry

* Added opt-in dual-write to the GresIQ document gateway for attributed model-load and inference events. Documents are scoped by Onde app and edge identities so retries remain idempotent and separate installations cannot overwrite one another.
* Streaming inference now reports Pulse events, including measured time to first token. Setup and mid-stream failures report `error`, dropped receivers report `cancelled`, and unmeasured TTFT stays absent instead of becoming a misleading zero.
* Edge documents now carry a last-seen timestamp so readers can derive liveness from recency instead of a durable `online` value.

### Privacy-preserving geography

* Added `ChatEngine::with_pulse_country()` and the `ONDE_PULSE_COUNTRY` host setting for an optional, device-declared ISO 3166-1 alpha-2 country.
* Country observations are limited to one app-scoped edge document per UTC day. Invalid or user-assigned codes are ignored, no network-derived location is used, and `ONDE_DISABLE_PULSE_GEOGRAPHY` disables geography without stopping other telemetry.

### Packaging

* Release metadata is aligned for Rust, Swift, Kotlin, Flutter/Dart, and React Native SDKs under version `1.3.0`.

## 1.2.5

### Tool calling (Rust-native only)

* `ChatEngine::tool_calling_support()` reports whether the loaded model is one Onde has verified for structured tool calls. `Supported` means catalogued and tested. `Unsupported` means catalogued and not tested, which is a statement about Onde's coverage rather than the model's capability: some of those models ship tool-call templates and may well work. `Unknown` means the repository is not in the catalogue at all. An engine with nothing loaded answers `Unsupported`.
* `models::tool_calling_support()` and `models::TOOL_CALLING_MODELS` give the same answer without an engine. Matching is exact, so a custom repository whose name resembles a catalogued one stays `Unknown` rather than inheriting a verification it never had.
* `ChatEngine::record_tool_results()` appends tool results to history without starting another inference round. Agent hosts need it when a turn is cancelled after the assistant has already asked for tools. It records only results answering a call the assistant actually made and has not already been answered, and returns how many it kept, because a tool result with no matching request builds a message sequence the model cannot read.
* `ToolCallingSupport` is exported from `onde::inference`.

None of this reaches the UniFFI surface yet, so the Swift, Kotlin, Flutter/Dart, and React Native packages gain no new API in this release.

### Release automation

* The React Native package publishes through npm trusted publishing (OIDC) instead of a long-lived `NPM_TOKEN`. The publish job requests `id-token: write` and upgrades npm before publishing, since Node 22 still ships npm 10 and trusted publishing needs 11.5.1 or newer. The trusted publisher configured on npmjs.com has to keep matching what the job declares, or npm answers the publish with a 404.
* The npm workflow runs a preflight gate before the publish step.
* Fixed the crates.io publish guard. It asked `cargo info onde@$VERSION`, which resolves against the local workspace rather than the registry when run from inside the repo, so it reported every version as already published and skipped the upload while exiting green. That is why 1.2.3 and 1.2.4 were tagged, showed a passing release run, and never reached crates.io. The check now queries the sparse index through `scripts/crates-io-published.py`, and the workflow asserts the version is actually on the index after publishing.
* `sync-release-version.py --check` now gates on the root `CHANGELOG.md` as well as the Dart and React Native ones, so a release cannot be tagged without notes here.

### Packaging

* Release metadata is aligned for Rust, Swift, Kotlin, Flutter/Dart, and React Native SDKs under version `1.2.5`.

## 1.1.1

### Apple SDK compatibility

* Swift XCFramework and Kotlin macOS/JVM builds now honor explicit Apple deployment targets instead of inheriting the newest runner SDK defaults.
* This fixes downstream macOS app integration warnings caused by the macOS static library slice being built with a newer minimum OS than consumer apps target.

### Packaging

* Release metadata is aligned for Rust, Swift, Kotlin, Flutter/Dart, and React Native SDKs under version `1.1.1`.

## 1.1.0

### Swift / UniFFI runtime stability

* Added `#[uniffi::export(async_runtime = "tokio")]` to the Swift/Kotlin FFI export surface so async UniFFI calls consistently run on the Tokio runtime.
* Made pulse telemetry initialization lazy and panic-safe on Apple platforms. The GresIQ client is no longer created from the synchronous UniFFI constructor path, and telemetry now gracefully disables itself instead of crashing if a Tokio reactor is unavailable.
* Added a one-time Rust panic hook so panics are logged through the host logger instead of relying on stderr in iOS/tvOS simulator and device contexts.

### Telemetry

* Added `ONDE_DISABLE_PULSE=1` as an explicit runtime kill switch for pulse telemetry during local validation and host-app debugging.
* Hardened `model_loaded` and `inference_event` telemetry writes so they never require a current Tokio handle on the calling thread.

### Packaging

* Release metadata is aligned for Rust, Swift, Kotlin, Flutter/Dart, and React Native SDKs under version `1.1.0`.

## 1.0.0

Onde has already been running in real Splitfire AB apps on the App Store for months, so keeping it on `0.x` no longer felt accurate.

### Assigned model loading (FFI)

`load_assigned_model` is now exposed through the UniFFI layer. Swift and Kotlin consumers can call it directly. The method hardcodes `Environment::Production`, so SDK consumers do not need to know about the internal environment enum. Pass your `app_id` and `app_secret` from [ondeinference.com](https://ondeinference.com), and the SDK will fetch the model assigned in the dashboard. If nothing has been assigned yet, it falls back to the platform default.

### New models

* Qwen 3 1.7B, 4B, 8B, and 14B (GGUF Q4_K_M)
* Qwen 2.5 Coder 1.5B, 3B, and 7B (GGUF Q4_K_M)
* DeepSeek Coder 6.7B (GGUF Q4_K_M) — ships with a bundled chat template since the GGUF doesn't include one

### Type changes

* `GgufModelConfig` now has a `chat_template: Option<String>` field for models that need a custom template.
* `InferenceResult` now carries `tool_calls: Vec<ToolCallInfo>`. It will be empty for most responses, but when a model requests a tool call, you now get structured data instead of raw markup in `text`.
* New types: `ToolCallInfo`, `ToolDefinition`, and `ToolResult`. The last two are Rust-only for now. They will reach the FFI surface once `send_message_with_tools` is wired up.

### Engine

* Model weights are now dropped outside the write lock during model swaps, so status queries no longer block while the old model's memory is being freed.
* `platform_default()` now returns Coder variants, Qwen 2.5 Coder 1.5B on mobile and Coder 3B on desktop.

### Tool calling (Rust-native only)

* `send_message_with_tools`, `send_tool_results`, and `stream_tool_results` are now available on `ChatEngine`. These are available to direct Rust consumers, like [siGit](https://github.com/smbcloud/sigit), but are not exposed through UniFFI yet. The types already cross the FFI boundary on the output side through `InferenceResult.tool_calls`, just not on the input side yet.

### Dependencies

* Switched from the git-based `mistralrs` dependency to the published `onde-mistralrs 0.8.2` crates on crates.io. That means no more `[patch.crates-io]` gymnastics for `cargo publish`.

### Cross-platform

* Linux and Windows CPU builds now work properly too, thanks to a `TokenSource` fix for non-Darwin platforms.
* Added cross-compile CI for all supported targets.

## 0.1.8

* Published to crates.io with `onde-mistralrs 0.8.2` registry dependencies (replacing git refs that `cargo publish` strips).

## 0.1.7

* Qwen 3 4B GGUF model with OpenAI-compatible tool calling.
* `GgufModelConfig::qwen3_4b()` constructor.

## 0.1.6

* License fix: canonical MIT text so crates.io recognizes the license correctly.

## 0.1.5

* `ChatEngine::load_assigned_model()` — Rust-native API for fetching operator-assigned models from the GresIQ backend.
* GresIQ pulse telemetry client (build-time credential embedding via `dotenvy`).
* watchOS and visionOS platform support.

## 0.1.4

* Switched all `mistralrs` dependencies to the `fix/all-platform-fixes` fork for cross-platform stability.
* Dual-licensed MIT OR Apache-2.0.

## 0.1.3

* Added watchOS and visionOS targets.

## 0.1.2

* HF cache sandbox workaround for iOS and Android (`GLOBAL_HF_CACHE` seeding).
* `configure_cache_dir` free function for sandboxed platforms.

## 0.1.1

* CI/CD: `release-sdk-swift.yml` builds the XCFramework and auto-updates `onde-swift` on tag push.

## 0.1.0

* Initial release.
* Multi-turn chat with Qwen 2.5 1.5B and 3B GGUF models.
* Metal on iOS/macOS, CPU on Android/Linux/Windows.
* Streaming inference via `tokio::sync::mpsc`.
* Conversation history management.
* One-shot `generate()` API.
* Configurable sampling with presets.
* UniFFI bindings for Swift/Kotlin.
