#!/usr/bin/env python3
"""Score speech-bench jsonl against the manifest.

    uv run score/wer.py --manifest clips/manifest.json results/*.jsonl

Prints a markdown table per (backend, lang): WER normalized and raw, WER of the
cleaned text, stop-to-text latency p50/p95, peak memory.
"""
import argparse, json, re, statistics, sys
from collections import defaultdict
from pathlib import Path

import jiwer


def normalize(s: str) -> str:
    s = s.lower()
    s = re.sub(r"[^\w\s]", " ", s)  # strip punctuation, keep letters/digits incl. å ä ö
    return re.sub(r"\s+", " ", s).strip()


def pct(xs, q):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(round(q * (len(xs) - 1))))]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", required=True)
    ap.add_argument("files", nargs="+")
    a = ap.parse_args()

    refs = {c["id"]: c["reference"] for c in json.loads(Path(a.manifest).read_text())["clips"]}
    groups = defaultdict(list)
    for f in a.files:
        for line in Path(f).read_text().splitlines():
            r = json.loads(line)
            if r["id"] in refs:
                groups[(r["backend"], r["lang"])].append(r)

    print("| backend | lang | clips | WER norm % | WER raw % | WER cleaned % | stop→text p50 s | p95 s | peak MB |")
    print("|---|---|---|---|---|---|---|---|---|")
    for (backend, lang), rows in sorted(groups.items()):
        ref = [refs[r["id"]] for r in rows]
        w_norm = jiwer.wer([normalize(x) for x in ref], [normalize(r["raw"]) for r in rows]) * 100
        w_raw = jiwer.wer(ref, [r["raw"] for r in rows]) * 100
        w_clean = jiwer.wer([normalize(x) for x in ref], [normalize(r["clean"]) for r in rows]) * 100
        lat = [r["stop_to_text_s"] for r in rows]
        peak = max(r["peak_mb"] for r in rows)
        print(f"| {backend} | {lang} | {len(rows)} | {w_norm:.1f} | {w_raw:.1f} | {w_clean:.1f} "
              f"| {statistics.median(lat):.2f} | {pct(lat, .95):.2f} | {peak:.0f} |")


if __name__ == "__main__":
    sys.exit(main())
