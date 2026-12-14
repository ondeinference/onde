#!/usr/bin/env bash
# Convert KBLab/kb-whisper-{base,small} to the Core ML layout WhisperKit loads.
# Output: convert/out/kbwhisper-{base,small}/ ; prints sizes and SHA-256 of each .mlmodelc weight file.
set -euo pipefail
cd "$(dirname "$0")"
for size in base small; do
  out="out/kbwhisper-$size"
  [ -d "$out" ] && { echo "skip $size (exists)"; continue; }
  uv run whisperkit-generate-model \
    --model-version "KBLab/kb-whisper-$size" \
    --output-dir "out/_tmp-$size"
  mv "out/_tmp-$size"/* "$out" 2>/dev/null || mv "out/_tmp-$size" "$out"
  du -sh "$out"
  find "$out" -name 'weight.bin' -exec shasum -a 256 {} \;
done
