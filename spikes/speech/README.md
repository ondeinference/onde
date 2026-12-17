# Onde Speech: on-device dictation spike

Plan as of 2026-12-14. Targets: iPhone and Apple Silicon first, Android second.
Results go in [`findings.md`](findings.md).

## Decision

Dictation lives in the Onde engine as `onde-speech`. Ed consumes it; Ed does not own it.
**Packaging (decided 2026-12-14): a `speech` feature flag on `onde`**, like `diffusion`, not a
separate crate. Text-only apps never enable it. The flag is written only if this spike passes.

| Layer | Owns |
| --- | --- |
| `onde-speech` | Audio in, transcription, cleanup, model loading and downloads |
| `ed-agent` | Thin voice input: clean text goes into `ed.send` |
| `ed-agent-tauri` | Mic button commands and UI events |

## Scope

- In-app dictation first: audio in, clean text out.
- No system-wide iOS keyboard yet (keyboard extensions get no normal mic access and tens of MB).
- Public API in the Rust core with UniFFI bindings; the Apple speech backend is Swift behind it.

## iOS constraints

- **Background GPU:** iOS blocks Metal from backgrounded apps. The Metal LLM path fails in a
  background recording flow. Speech and cleanup must not use the GPU.
- **Neural Engine:** run speech on Core ML / ANE. One report of broken background ANE in an early
  iOS 27 beta: verify on the shipping release.
- **Keyboard:** hidden web view recording is something Apple can close. Do not build on it.

## Pipeline

1. Capture audio. 2. VAD trims silence. 3. Speech model transcribes on the ANE.
4. Rules apply custom words and formatting. 5. Optional cleanup model (background: Apple
Foundation Models, Core ML or a tested CPU path; never Metal).

## Models

| Model | Use for | Streaming | License |
| --- | --- | --- | --- |
| Parakeet TDT 0.6B v3 | English + 24 other European languages | Chunked | CC-BY-4.0, attribution |
| KB-Whisper (base/small) | Swedish | No | Apache-2.0 |
| Nemotron 3.5 ASR streaming | Live text, 40 locales | Native | OpenMDW-1.1 |
| Moonshine | Small English streaming | Native | MIT (legacy non-English is non-commercial) |
| Apple Speech | Zero-download fallback | Native | Part of iOS |

Publisher Swedish WER on FLEURS (normalization may differ): KB-Whisper large 5.4, base 9.1,
Parakeet v3 15.1, Nemotron 3.5 (1.12 s chunks) 22.2. Apple's SpeechTranscriber launched without
Swedish: check `supportedLocales` at runtime (`speech-bench --locales`).

Cleanup order: rules, Apple Foundation Models, S1-mini (462 MB, English only, from a competitor),
own Qwen under 1B fine-tune only if the spike shows a gap.

## Runtimes

FluidAudio (iOS/Mac first choice), WhisperKit (KB-Whisper on Core ML, needs conversion),
transcribe.cpp (Mac, later Rust-native), sherpa-onnx (Android phase).

## API sketch

```rust
let speech = OndeSpeech::new(SpeechConfig::auto(locale));
speech.load().await?;                        // downloads per language, on demand
let raw = speech.transcribe(audio).await?;   // batch
let text = speech.clean(&raw, CleanMode::Light).await?;
ed.send(&text).await;
```

## Spike checklist (two weeks, targets are proposals)

See `findings.md` for status. If it passes: iOS + macOS beta with `transcribe` and `clean`, Ed
voice input, streaming, Android via sherpa-onnx, Flutter and React Native bridges.

## Risks

Background ANE on iOS 27; first-launch download size (download per language, on demand); mixed
model licenses (review before bundling weights); raw transcription is nearly free, so the value
is transcription + cleanup + good Swedish in one SDK.

## Competition

Apple dictation (free), FluidAudio and WhisperKit (free), Argmax Pro SDK ($1 to $1.33 per device
per month), Wispr Flow ($12/month yearly), Superwhisper ($84.99/year or $249.99 once).

## Open questions

- [ ] First customer: third-party developer or one of our own apps?
- [ ] Swedish a launch requirement?
- [ ] Dictation in the free SDK or a paid tier?
- [x] Separate crate or feature flag on `onde`? Feature flag.

## Layout of this directory

| Path | What |
| --- | --- |
| `harness/` | SwiftPM: `SpeechBench` library (backends, rules cleanup, metrics), `speech-bench` CLI, tests |
| `ios/` | XcodeGen SwiftUI app wrapping the harness for device runs and the background test |
| `convert/` | KB-Whisper to Core ML (`./kb-whisper.sh`, needs `uv`) |
| `score/` | `wer.py`: jsonl + manifest to a markdown table |
| `clips/` | Manifest schema and recording protocol; audio is gitignored |
| `results/` | jsonl from runs, see `results/README.md` |
