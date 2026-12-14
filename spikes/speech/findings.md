# Speech spike: findings

Status: **Mac smoke only.** Nothing here answers the spike's pass/fail question yet. The 100 recorded
clips and every iPhone run (including backgrounded) are still to do.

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

## Known problems in these numbers

- **Peak memory is not trustworthy.** `peak_mb` (ledger phys_footprint peak) reads 7 to 153 MB, far
  below the model sizes. Core ML/ANE weights are probably mapped outside that counter. Do not use it
  for the memory item until it is checked against Instruments or `footprint`.
- "Cleaned" WER equals normalized WER everywhere: FLEURS has no fillers, so this tests nothing about cleanup.
- Cleanup (Apple Foundation Models) is not implemented in the harness yet, only the rules pass.
- Compute units were requested as CPU+ANE for KB-Whisper. Not verified that the ANE was used.
  FluidAudio uses its own defaults.

## Checklist

- [ ] Parakeet v3 on a current and an older iPhone (app builds for simulator; device runs are yours)
- [~] KB-Whisper base and small converted (140 MB base); Mac speed measured, iPhone not
- [ ] 50 Swedish + 50 English recorded clips, WER
- [ ] Clean text within 1 s of stopping: Parakeet yes on Mac, KB-Whisper small no at p95
- [ ] Peak memory with speech + cleanup loaded: measurement needs fixing first
- [ ] Transcription and cleanup while backgrounded (iOS app has the toggle; device only)
