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
