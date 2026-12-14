# Clips

The 50 Swedish + 50 English clips for the WER item. Audio is gitignored (voices, size).

- 16 kHz mono WAV, 5 to 30 s each. `afconvert -f WAVE -d LEI16@16000 -c 1 in.m4a out.wav`.
- Record on the phone the app will run on. Quiet room for most, a few with background noise.
- Mix: names, numbers and times, product names (Onde, siGit, Ed), a few fillers ("eh", "um"),
  some code-switching between Swedish and English.
- `reference` is what was said, written out, not what a model should produce. Punctuation is
  ignored by the scorer; spell numbers the way you want them scored.
- Put files under `clips/sv/` and `clips/en/`, list them in `clips/manifest.json`
  (see `manifest.example.json`, validated by `manifest.schema.json`).
