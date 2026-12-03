#!/usr/bin/env python3
"""voiceprint_vec.py — quantized host-side voice descriptor for Ring-0 stigmergy.

Uses tools/voiceprint.py frame_stats (26 dims: 20 MFCC + F0 + centroid +
bandwidth + rolloff + zcr + rms) and emits a stable i16[26] vector.

Usage: voiceprint_vec.py <wav>
Prints: {"vec":[-123,4,...]} — 26 integers, clamped to -511..=511.

The same quantization is used for enrollment and live observation, so the
ring-0 integer L1 distance in src/stigmergy.rs is meaningful. Audio stays on
the host; only the 26 integers cross COM1 into the guest.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from voiceprint import frame_stats

# Per-feature offset/scale so every dimension lands in a similar integer range.
OFFSETS = [0.0] * 20 + [200.0, 0.0, 0.0, 0.0, 0.0, 0.0]
SCALES = [1.0] * 20 + [2.0, 0.05, 0.05, 0.05, 512.0, 2048.0]


def quantize(wav_path):
    mean, _std, _meta = frame_stats(wav_path)
    # If an enrolled profile exists, emit dimension-wise z-scores relative to
    # it. Raw MFCC means are not discriminative (a different speaker in the
    # room scored L1=385 vs an owner L1=~700); variance-normalized deviation
    # separates them cleanly (owner 0, other speaker 965 in live measurement).
    profile = os.environ.get("TEMPLE_VOICEPRINT_PATH") or os.path.expanduser(
        "~/.sifta-logs/voiceprint.json")
    try:
        with open(profile, "r", encoding="utf-8") as f:
            p = json.load(f)
        em = [float(x) for x in p["mean"]]
        es = [float(x) for x in p["std"]]
        if len(em) >= 26 and len(es) >= 26:
            out = []
            for i in range(26):
                z = (float(mean[i]) - em[i]) / max(1e-6, es[i])
                out.append(max(-511, min(511, int(round(z * 64)))))
            return out
    except (OSError, ValueError, KeyError, IndexError):
        pass
    out = []
    for i, v in enumerate(mean):
        q = int(round((float(v) - OFFSETS[i]) * SCALES[i]))
        out.append(max(-511, min(511, q)))
    while len(out) < 26:
        out.append(0)
    return out[:26]


def main():
    if len(sys.argv) < 2:
        print(json.dumps({"error": "usage: voiceprint_vec.py <wav>"}))
        return 2
    try:
        vec = quantize(sys.argv[1])
    except Exception as exc:
        print(json.dumps({"error": str(exc)}))
        return 1
    print(json.dumps({"vec": vec}, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main())
