# Speech spike: findings

Status: **smoke runs only.** Nothing here answers the spike's pass/fail question yet. The 100 recorded
clips and the backgrounded iPhone test are still to do.

## Pinned versions

| thing | version |
|---|---|
| FluidAudio | 0.18.7 (Parakeet TDT 0.6B v3, Silero VAD) |
| WhisperKit (argmax-oss-swift) | 1.1.1 |
| whisperkittools | commit 84f77a83c8f530022ae55fbb1a64b3351ef63c7a (whisperkit 0.4.2) |
| KB-Whisper | KBLab/kb-whisper-base, -small, converted locally, default settings |
| Host | MacBook M4, macOS 27.0.1, Xcode 27.2, release build |

## Mac smoke (2026-12-14)

First 10 FLEURS test clips per language (5.9 to 29.9 s, unique sentences). **Not** the 100-clip set:
10 clips is about 250 words, so differences of a few points are noise. Rules cleanup only.
Normalization: lowercase, punctuation stripped. Files: `results/m4-2026-12-14-*.jsonl`.

| backend | lang | clips | WER norm % | WER raw % | stop→text p50 s | p95 s |
|---|---|---|---|---|---|---|
| parakeet | en | 10 | 5.1 | 14.8 | 0.06 | 0.12 |
| apple | en | 10 | 12.1 | 21.5 | 0.19 | 0.38 |
| parakeet | sv | 10 | 11.5 | 17.3 | 0.07 | 0.16 |
| kbwhisper-small | sv | 10 | 11.2 | 17.3 | 0.79 | 1.44 |
| kbwhisper-base | sv | 10 | 15.0 | 21.9 | 0.24 | 0.52 |

- Apple SpeechTranscriber on macOS 27.0.1 lists no Swedish (`sv_SE` absent), so the Swedish Apple row
  does not exist. English works.
- On this sample Parakeet matches KB-Whisper small on Swedish, unlike the publisher gap (15.1 vs 9.1 base).
  Too few clips to say anything. Needs the real set.
- KB-Whisper small is the only row over 1 s at p95 (1.44 s), on an M4. Expect worse on an older iPhone.
- Latency is whole-clip batch time on a Mac. It says nothing about iPhone.

## iPhone 16e smoke (2026-12-17)

iOS 27.0, release build, six FLEURS clips (three `sv`, three `en`; KB-Whisper only does `sv`).
Files: `results/iphone16e-2026-12-17-*.jsonl`. Same Swedish clips for both backends:

| clip length | parakeet stop→text | kbwhisper-small stop→text |
|---|---|---|
| 16.3 s | 0.12 s | 1.31 s |
| 14.6 s | 0.09 s | 0.99 s |
| 7.8 s | 0.06 s | 0.45 s |

| backend | load | peak footprint |
|---|---|---|
| parakeet | 25 s | 523 MB |
| kbwhisper-small | 37 s | 642 MB |

- Parakeet's English clips took 0.08 to 0.09 s.
- Both loads are the first after installing or copying the model, with the files already on disk, so
  they exclude the download. Later loads were not measured properly.
- The phone footprint is about eight times the Mac's for Parakeet, so the Mac memory numbers can't be
  used to judge jetsam risk.
- Three Swedish clips say nothing about accuracy.
- Not measured: an older iPhone, backgrounded runs, and whether the ANE was used.

## Linking Swift from Cargo (2026-12-16)

Tried in a scratch crate, not committed. A `build.rs` runs `swift build` on a small static library that
wraps FluidAudio with `@_cdecl` functions, and Cargo links it.

- Works on macOS, and on the iOS simulator together with `onde` 1.6.1 in one binary. Not tried: a
  physical iPhone, a release build, a real app bundle, or running an `onde` model next to Parakeet.
- Depend on FluidAudio with `traits: []`. The default trait ships a prebuilt Rust library with its own
  copy of std, which gives a duplicate `_rust_eh_personality` symbol.
- Both macOS and iOS need `-Wl,-rpath,/usr/lib/swift`.
- For the simulator, pass `--sdk` and `--triple arm64-apple-ios26.0-simulator`. The library lands in
  `out/Products/Release-iphonesimulator/`.
- A fresh resolve of `onde` 1.6.1 did not compile for the simulator: `sysinfo` 0.36.1 failed against
  `libc` 0.2.191. It built with the repo's `Cargo.lock` (`libc` 0.2.189).

## Known problems in these numbers

- **Peak memory is correct but narrow.** Checked on 2026-12-16 by sampling `footprint <pid>` once a
  second during a Parakeet run: it topped out at 65 MB, matching `peak_mb` (64.7). So the counter is
  right. It is also a single process-lifetime value, so it repeats on every row. It misses the
  mapped Core ML weights: resident size is 120 MB for Parakeet and 209 MB for KB-Whisper small, against
  65 and 153 MB of footprint (`resident_mb` in `results/m4-2026-12-16-*-mem.jsonl`). The iPhone
  footprint above is far higher.
- "Cleaned" WER equals normalized WER everywhere: FLEURS has no fillers, so this tests nothing about cleanup.
- Cleanup (Apple Foundation Models) is not implemented in the harness yet, only the rules pass.
- Compute units were requested as CPU+ANE for KB-Whisper. Not verified that the ANE was used.
  FluidAudio uses its own defaults.

## Checklist

- [~] Parakeet v3 on a current and an older iPhone (iPhone 16e smoke done, older one not)
- [~] KB-Whisper base and small converted (140 MB base); Mac and iPhone 16e speed measured for small
- [ ] 50 Swedish + 50 English recorded clips, WER
- [ ] Clean text within 1 s of stopping: Parakeet yes on Mac and iPhone 16e, KB-Whisper small no on long clips
- [ ] Peak memory with speech + cleanup loaded: speech measured on iPhone 16e, cleanup not built
- [ ] Transcription and cleanup while backgrounded (iOS app has the toggle; device only)
