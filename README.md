<p align="center">
  <img src="./assets/onde-inference-logo.svg" alt="Onde Inference" width="96">
</p>

<h1 align="center">Onde Inference</h1>

<p align="center">
  <strong>Run LLMs and image models on-device with <a href="https://ondeinference.com/">Onde Inference</a>, with first-class support for <a href="https://en.wikipedia.org/wiki/Apple_silicon">Apple silicon</a>.</strong>
</p>

<p align="center">
  <a href="https://crates.io/crates/onde"><img src="https://img.shields.io/crates/v/onde?style=flat-square&color=235843&labelColor=17211D&label=crates.io" alt="crates.io"></a>
  <a href="https://central.sonatype.com/artifact/com.ondeinference/onde-inference"><img src="https://img.shields.io/maven-central/v/com.ondeinference/onde-inference?style=flat-square&color=235843&labelColor=17211D&label=maven" alt="Maven Central"></a>
  <a href="https://swiftpackageindex.com/ondeinference/onde-swift"><img src="https://img.shields.io/badge/Swift%20Package%20Index-onde--swift-235843?style=flat-square&labelColor=17211D" alt="Swift Package Index"></a>
  <a href="https://pub.dev/packages/onde_inference"><img src="https://img.shields.io/pub/v/onde_inference?style=flat-square&color=235843&labelColor=17211D&label=pub.dev" alt="pub.dev"></a>
  <a href="https://www.npmjs.com/package/@ondeinference/react-native"><img src="https://img.shields.io/npm/v/@ondeinference/react-native?style=flat-square&color=235843&labelColor=17211D&label=npm" alt="npm"></a>
  <a href="https://ondeinference.com"><img src="https://img.shields.io/badge/ondeinference.com-235843?style=flat-square&labelColor=17211D" alt="Website"></a>
  <a href="https://apps.apple.com/se/developer/splitfire-ab/id1831430993"><img src="https://img.shields.io/badge/App%20Store-live-235843?style=flat-square&labelColor=17211D" alt="App Store"></a>
</p>

<p align="center">
  <a href="https://github.com/ondeinference/onde-swift">Swift SDK</a> · <a href="https://central.sonatype.com/artifact/com.ondeinference/onde-inference">Kotlin Multiplatform SDK</a> · <a href="https://pub.dev/packages/onde_inference">Flutter SDK</a> · <a href="https://www.npmjs.com/package/@ondeinference/react-native">React Native SDK</a> · <a href="https://www.npmjs.com/package/@ondeinference/web">Web SDK</a> · <a href="https://ondeinference.com">Website</a>
</p>

Onde runs LLMs and image models on the device: chat, streaming and tool calling over GGUF and
UQFF models, with Metal on Apple platforms and CPU everywhere else. No cloud, no per-call cost, no
user data leaving the device. Text works in the Swift, Kotlin, Flutter, React Native and web SDKs;
image generation (FLUX.1 Schnell, desktop-class memory) is Rust only for now.

[Ed](https://github.com/ondeinference/ed) is the agent layer on top. To try downloads, model
selection or GGUF export before writing app code, use [Onde CLI](https://github.com/ondeinference/onde-cli).

## Install

```sh
cargo add onde
```

A Rust app for iPhone, iPad or Apple TV also needs `fp16` turned on, or the build fails with
`instruction requires: fullfp16`. Add this to your project's `.cargo/config.toml`:

```toml
[target.aarch64-apple-ios]
rustflags = ["-C", "target-feature=+fp16"]

[target.aarch64-apple-ios-sim]
rustflags = ["-C", "target-feature=+fp16"]

[target.aarch64-apple-tvos]
rustflags = ["-C", "target-feature=+fp16"]

[target.aarch64-apple-tvos-sim]
rustflags = ["-C", "target-feature=+fp16"]

[target.x86_64-apple-tvos]
rustflags = ["-C", "target-feature=+fp16"]
```

For the other platforms use the package linked above: [Swift](https://github.com/ondeinference/onde-swift),
[Kotlin Multiplatform](https://central.sonatype.com/artifact/com.ondeinference/onde-inference),
[Flutter](https://pub.dev/packages/onde_inference),
[React Native](https://www.npmjs.com/package/@ondeinference/react-native),
[Web](https://www.npmjs.com/package/@ondeinference/web). SDK docs and setup are at
<https://ondeinference.com/sdk>.

## Use it

```rust
use onde::inference::{ChatEngine, GgufModelConfig};

let engine = ChatEngine::new();
engine
    .load_gguf_model(
        GgufModelConfig::platform_default(),
        Some("You are a helpful assistant.".into()),
        None,
    )
    .await?;

let result = engine.send_message("Hello!").await?;
println!("{}", result.text);
```

`GgufModelConfig::platform_default()` picks a model that fits the device. To load a specific one, fill in `GgufModelConfig` yourself (`model_id`, `files` and a display name), or use a UQFF export: see [model formats](docs/model-formats.md).

## Speech to text

On Apple Silicon Macs, the Rust crate can also transcribe speech with Parakeet TDT 0.6B v3. Turn on the `speech` feature, then pass 16 kHz mono `f32` samples:

```rust,ignore
let transcriber = onde::speech::SpeechTranscriber::load().await?;
let text = transcriber.transcribe(samples).await?;
```

Building it needs Xcode. Set `MACOSX_DEPLOYMENT_TARGET=14.0` or later when you build your app, or it won't launch; the [module docs](src/speech.rs) give the other way. The first load downloads about 460 MB.

## Docs

[Model formats (GGUF and UQFF)](docs/model-formats.md) · [Image generation](docs/image-generation.md) · [Model licenses](#model-licenses)

## Onde Pulse

The SDK reports anonymous counts to [Onde Pulse](https://pulse.ondeinference.com): which models run, how many replies and how long they take, and the country from the OS locale. No prompts, replies, file paths or account data. It works offline and never holds up inference. Turn it off with `ONDE_DISABLE_PULSE=1` or `onde::pulse::set_sending(false)`. What a report holds, and the other settings, are in the [`pulse` module docs](https://docs.rs/onde/latest/onde/pulse/).

## In production

[Siti AI](https://github.com/ondeinference/siti) is the open reference app: a private on-device
assistant built on Onde, Apache-2.0, running in a [Tauri](https://tauri.app) app on macOS, iOS and
Android. Get it on the [App Store](https://apps.apple.com/se/app/siti-ai/id6780047972) or
[Google Play](https://play.google.com/store/apps/details?id=ai.siti.Siti). Onde also ships in the
other apps by Seto Elkahfi, distributed by Splitfire AB: see the
[App Store](https://apps.apple.com/se/developer/splitfire-ab/id1831430993),
[Google Play](https://play.google.com/store/apps/dev?id=9116586035310009096),
[Microsoft Store](https://apps.microsoft.com/search/publisher?name=Splitfire%20AB%20Developer&hl=en-US&gl=SE) and
[Snap Store](https://snapcraft.io/publisher/setoelkahfi) listings.

## License

Onde is dual-licensed under [MIT](LICENSE-MIT) and [Apache 2.0](LICENSE-APACHE), at your option.
It builds on [mistral.rs](https://github.com/EricLBuehler/mistral.rs) (MIT),
[UniFFI](https://github.com/mozilla/uniffi-rs) (MPL-2.0) and [tokio](https://github.com/tokio-rs/tokio) (MIT).

## Model licenses

Models downloaded by Onde have their own licenses independent of this crate. By using Onde, you are also subject to the license of the model you load:

| Model | Size | License | Commercial use |
|---|---|---|---|
| Qwen 2.5 1.5B Instruct (GGUF Q4_K_M) | ~941 MB | [Qwen Community License](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct/blob/main/LICENSE) | ✅ with conditions¹ |
| Qwen 2.5 3B Instruct (GGUF Q4_K_M) | ~1.93 GB | [Qwen Community License](https://huggingface.co/Qwen/Qwen2.5-3B-Instruct/blob/main/LICENSE) | ✅ with conditions¹ |
| Qwen 2.5 Coder 7B Instruct (GGUF Q4_K_M) | ~4.4 GB | [Qwen Community License](https://huggingface.co/Qwen/Qwen2.5-Coder-7B-Instruct/blob/main/LICENSE) | ✅ with conditions¹ |
| Qwen 3 1.7B (GGUF Q4_K_M) | ~1.3 GB | [Apache 2.0](https://huggingface.co/Qwen/Qwen3-1.7B/blob/main/LICENSE) | ✅ |
| Qwen 3 4B (GGUF Q4_K_M) | ~2.7 GB | [Apache 2.0](https://huggingface.co/Qwen/Qwen3-4B/blob/main/LICENSE) | ✅ |
| Qwen 3 8B (GGUF Q4_K_M) | ~5 GB | [Apache 2.0](https://huggingface.co/Qwen/Qwen3-8B/blob/main/LICENSE) | ✅ |
| Qwen 3 14B (GGUF Q4_K_M) | ~8.4 GB | [Apache 2.0](https://huggingface.co/Qwen/Qwen3-14B/blob/main/LICENSE) | ✅ |
| DeepSeek Coder 6.7B Instruct (GGUF Q4_K_M) | ~3.8 GB | [DeepSeek License v1.0](https://huggingface.co/deepseek-ai/deepseek-coder-6.7b-instruct/blob/main/LICENSE) | ✅ with conditions² |
| Parakeet TDT 0.6B v3 (Core ML, `speech` feature) | ~460 MB | [CC BY 4.0](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) | ✅ with attribution³ |

¹ **Qwen Community License conditions:** no training of competing models, attribution required, no misrepresentation of origin. Organisations with more than 100 million monthly active users must obtain a separate commercial licence from Alibaba Cloud.

² **DeepSeek License v1.0 conditions:** use-based restrictions apply (see Attachment A of the license). Prohibits military use, generation of disinformation, and certain other uses. Governing law is PRC law.

³ **CC BY 4.0:** credit NVIDIA for the Parakeet model in your app or its documentation.

Onde's own license (MIT OR Apache-2.0) is independent of these model licenses. If you build an application on top of Onde, you are responsible for complying with the license of whichever model your users load.

## Copyright

© 2026 Seto Elkahfi ([Onde Inference](https://ondeinference.com)).
