#!/usr/bin/env python3
"""voiceprint_vec.py — quantized host-side voice descriptor for Ring-0 stigmergy.

Uses tools/voiceprint.py frame_stats (26 dims: 20 MFCC + F0 + centroid +
bandwidth + rolloff + zcr + rms) and emits a stable i16[26] vector.

Usage:
  voiceprint_vec.py <wav>              -> {"vec":[...]}
  voiceprint_vec.py --chunks <wav>     -> one {"vec":[...]} line per 3 s chunk
  voiceprint_vec.py --selftest         -> deterministic fixture gate

r20 fix: the old code z-scored the enrollment clip against a profile built
from that SAME clip, so every stored template was exactly [0;26]. Ring-0's
distance then measured only the query vector's own magnitude (533-1502 live),
and VOICE_THRESHOLD=500 rejected 100% of samples. The descriptor is now the
raw quantized mean, scaled by the ROC-calibrated factor (default 2.5, or the
`scale` in ~/.sifta-logs/voice_calibration.json). That maps the data-derived
decision boundary (~200 raw L1) onto Ring-0's unchanged 500 threshold:
owner chunks score 402-485, room/news negatives 595-2462.

Audio stays on the host; only 26 integers cross COM1 into the guest.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

OFFSETS = [0.0] * 20 + [200.0, 0.0, 0.0, 0.0, 0.0, 0.0]
SCALES = [1.0] * 20 + [2.0, 0.05, 0.05, 0.05, 512.0, 2048.0]
DEFAULT_SCALE = 2.5
CHUNK_SEC = 3
MAX_CHUNKS = 3
DIM = 26


def calibration_path():
    return os.environ.get("TEMPLE_VOICE_CALIBRATION") or os.path.expanduser(
        "~/.sifta-logs/voice_calibration.json")


def scale():
    if os.environ.get("TEMPLE_VOICE_SCALE"):
        try:
            return float(os.environ["TEMPLE_VOICE_SCALE"])
        except ValueError:
            pass
    try:
        with open(calibration_path(), "r", encoding="utf-8") as f:
            s = float(json.load(f).get("scale"))
            if 0 < s < 20:
                return s
    except (OSError, ValueError, KeyError, TypeError):
        pass
    return DEFAULT_SCALE


def quantize_raw(mean):
    """Raw quantized mean — NON-ZERO. Pure, no file I/O."""
    out = []
    for i in range(DIM):
        v = float(mean[i]) if i < len(mean) else 0.0
        q = int(round((v - OFFSETS[i]) * SCALES[i]))
        out.append(max(-511, min(511, q)))
    return out


def apply_scale(vec, s):
    return [max(-511, min(511, int(round(v * s)))) for v in vec]


def scaled_vec(mean, s=None):
    return apply_scale(quantize_raw(mean), scale() if s is None else s)


def split_chunks(y, sr, sec=CHUNK_SEC, limit=MAX_CHUNKS):
    n = sec * sr
    out = [y[i:i + n] for i in range(0, len(y), n) if len(y[i:i + n]) >= sr]
    return out[:limit]


def raw_vec(wav_path):
    from voiceprint import frame_stats
    mean, _std, _meta = frame_stats(wav_path)
    return scaled_vec(mean)


def selftest():
    import numpy as np
    mean = [0.0] * DIM
    mean[0] = -120.0
    mean[20] = 300.0
    raw = quantize_raw(mean)
    ok = raw[0] == -120 and raw[20] == 200 and raw[1] == 0
    scaled = apply_scale(raw, 2.5)
    ok = ok and scaled[0] == -300 and scaled[20] == 500
    ok = ok and max(abs(v) for v in scaled) <= 511
    clamp = apply_scale([511] * DIM, 2.5)
    ok = ok and clamp == [511] * DIM
    y = np.arange(16000 * 7, dtype=np.float32)
    chunks = split_chunks(y, 16000)
    ok = ok and len(chunks) == MAX_CHUNKS and len(chunks[0]) == 16000 * CHUNK_SEC
    ok = ok and DEFAULT_SCALE == 2.5
    print(json.dumps({"ok": ok, "dim": DIM, "default_scale": DEFAULT_SCALE}))
    return 0 if ok else 1


def main():
    if len(sys.argv) < 2:
        print(json.dumps({"error": "usage: voiceprint_vec.py [--chunks] <wav> | --selftest"}))
        return 2
    if sys.argv[1] == "--selftest":
        return selftest()
    chunks_mode = sys.argv[1] == "--chunks"
    wav = sys.argv[2] if chunks_mode and len(sys.argv) > 2 else sys.argv[1]
    try:
        from voiceprint import frame_stats
        import librosa
        if chunks_mode:
            y, sr = librosa.load(wav, sr=16000, mono=True)
            for part in split_chunks(y, sr):
                from voiceprint import NAMES
                import numpy as np
                mfcc = librosa.feature.mfcc(y=part, sr=sr, n_mfcc=20)
                f0 = librosa.yin(part, fmin=60, fmax=400, sr=sr)[None, :]
                M = np.vstack([mfcc, f0,
                               librosa.feature.spectral_centroid(y=part, sr=sr),
                               librosa.feature.spectral_bandwidth(y=part, sr=sr),
                               librosa.feature.spectral_rolloff(y=part, sr=sr),
                               librosa.feature.zero_crossing_rate(part),
                               librosa.feature.rms(y=part)])
                print(json.dumps({"vec": scaled_vec(M.mean(axis=1))}, separators=(",", ":")))
            return 0
        print(json.dumps({"vec": raw_vec(wav)}, separators=(",", ":")))
        return 0
    except Exception as exc:
        print(json.dumps({"error": str(exc)}))
        return 1


if __name__ == "__main__":
    sys.exit(main())
