## 1.11.0

- `loadAssignedModel` runs the version pinned in the assignment. It loads the downloaded file only if its SHA-256 matches, and the model can be hosted outside Hugging Face.
- When the device is offline, or a new version fails to download, verify or load, it loads the last version that worked.
- The app secret is sent in a header instead of the URL. A public model needs no secret, so you can pass an empty string.

## 1.10.0

- Version aligned with the Rust core. No API change.

## 1.9.0

- The inference engine is synced with upstream mistral.rs. No API change.
- On macOS, GGUF models follow `HF_HOME` and `HF_HUB_CACHE` when they are set. Earlier releases always used `~/.cache/huggingface/hub`, so an app that sets either one downloads its GGUF models once more.

## 1.8.0

- New: `setPulseSending`, `setPulseKey`, `setPulseDataDir` and `flushPulse`. Onde Pulse reports anonymous usage counts by default. `setPulseSending(false)` turns it off and the choice is not saved, so call it on every start before loading a model. See the root changelog for what a report holds.
- On iPhone and iPad, loading a model leaves more memory for the rest of the app.

## 1.7.0

- No changes to this SDK. The release adds the Rust-only `speech` feature, which the Swift package does not expose.

## 1.6.1

- No change to the Swift API. The XCFramework is now built with its nine slices in parallel CI jobs. 1.6.1 is the first release published this way.

## 1.6.0

- No changes to this SDK. The release moves the Rust crate's browser engine to vectoron and adds `@ondeinference/web`, neither of which these bindings use.

## 1.5.0

- No changes to this SDK. The release adds the Rust crate's browser engine for wasm32, which these bindings don't use.

## 1.4.0

- No changes to this SDK. The release carries the Rust crate's new opt-in `diffusion` feature, which the XCFramework is built without.

## 1.3.5

- Fixes the XCFramework build. `build-swift-xcframework.sh` looked for `uniffi-bindgen` in `uniffi-bindgen/target/release/`, but since onde became a Cargo workspace the binary lands in the root `target/release/`, so the script failed at the first `generate` call.
- First release on `onde-swift` since `1.3.2`. `1.3.3` and `1.3.4` were tagged but never published there.

## 1.3.4

- The core now builds on `onde-mistralrs` `0.9.5`, which restores Metal builds for tvOS, visionOS and watchOS.
- Paged attention is turned off on iOS, tvOS, visionOS and watchOS, where its KV block pool does not fit in memory. macOS is unchanged.
- On tvOS the auto device map override is replaced by a 512-token maximum model length.
- Not published to `onde-swift`. These changes first shipped in `1.3.5`.

## 1.3.3

- No Swift API changes. `onde` became a Cargo workspace, which moved the `uniffi-bindgen` binary to the root `target/` directory.
- Not published to `onde-swift`. The XCFramework script still used the old path and failed.
