## 1.11.0

- `loadAssignedModel` runs the version pinned in the assignment. It loads the downloaded file only if its SHA-256 matches, and the model can be hosted outside Hugging Face.
- When the device is offline, or a new version fails to download, verify or load, it loads the last version that worked.
- The app secret is sent in a header instead of the URL. A public model needs no secret, so you can pass an empty string.

## 1.10.0

- Version aligned with the Rust core. No API change.

## 1.9.0

- The inference engine is synced with upstream mistral.rs. No API change.
- On desktop (JVM), GGUF models follow `HF_HOME` and `HF_HUB_CACHE` when they are set. Earlier releases always used `~/.cache/huggingface/hub`, so an app that sets either one downloads its GGUF models once more.

## 1.8.0

- New: `setPulseSending`, `setPulseKey`, `setPulseDataDir` and `flushPulse`. Onde Pulse reports anonymous usage counts by default. `setPulseSending(false)` turns it off and the choice is not saved, so call it on every start before loading a model. See the root changelog for what a report holds.
- The Android wrapper sets the Pulse queue directory itself.

## 1.7.0

- No changes to this SDK. The release adds the Rust-only `speech` feature, which the Kotlin bindings do not expose.

## 1.6.1

- No API change. The README, KDoc and example now name the correct default models (Qwen 2.5 Coder 1.5B on Android, Qwen 2.5 Coder 3B on desktop) and show the current install version.

## 1.6.0

- No changes to this SDK. The release moves the Rust crate's browser engine to vectoron and adds `@ondeinference/web`, neither of which these bindings use.

## 1.5.0

- No changes to this SDK. The release adds the Rust crate's browser engine for wasm32, which these bindings don't use.

## 1.4.0

- No changes to this SDK. The release carries the Rust crate's new opt-in `diffusion` feature, which these bindings do not enable.

## 1.3.5

- Fixes the 32-bit Android (`armv7`) build by moving to `onde-mistralrs-core` `0.9.6`. `0.9.5` overflowed a 32-bit `usize` in the memory plan and did not compile for `armv7-linux-androideabi`.
- Fixes `scripts/generate-bindings.sh`, which looked for `uniffi-bindgen` in `uniffi-bindgen/target/release/`. Since onde became a Cargo workspace the binary lands in the root `target/release/`.
- First release on Maven Central since `1.3.2`. `1.3.3` and `1.3.4` were tagged but never published there.

## 1.3.4

- The core now builds on `onde-mistralrs` `0.9.5`. Android and JVM behaviour is unchanged.
- Not published to Maven Central: the `armv7` build failed. These changes first shipped in `1.3.5`.

## 1.3.3

- No Kotlin API changes. `onde` became a Cargo workspace, which moved the `uniffi-bindgen` binary to the root `target/` directory.
- Not published to Maven Central.
