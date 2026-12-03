#!/usr/bin/env python3
"""Owner voiceprint: 26-dim frame statistics + standardized (diagonal Mahalanobis) distance.

Host-side only. Never touches Ring-0.
  voiceprint.py enroll <wav> [--path P] [--threshold D]
  voiceprint.py compare <wav> [--path P] [--threshold D]

Features (per frame): 20 MFCCs, F0 (yin), spectral centroid, bandwidth,
rolloff, zero-crossing rate, RMS -> 26 dims.
Enroll stores mean and std across frames.
Compare: d = RMS((mean_q - mean_e) / (std_e + eps)); similarity = exp(-d/6);
         owner = d <= threshold (default 3.0).
Storage: JSON at ~/.sifta-logs/voiceprint.json, mode 0600.
"""
import argparse
import json
import os
import sys
import time

import numpy as np

DEFAULT_PATH = os.path.expanduser("~/.sifta-logs/voiceprint.json")
DEFAULT_THRESHOLD = 3.0
N_MFCC = 20
SR = 16000
NAMES = ([f"mfcc{i}" for i in range(N_MFCC)]
         + ["f0", "centroid", "bandwidth", "rolloff", "zcr", "rms"])


def frame_stats(wav_path):
    import librosa

    y, sr = librosa.load(wav_path, sr=SR, mono=True)
    if y.size < SR // 4:
        raise ValueError("audio too short (<0.25s)")
    mfcc = librosa.feature.mfcc(y=y, sr=sr, n_mfcc=N_MFCC)
    f0 = librosa.yin(y, fmin=60, fmax=400, sr=sr)[None, :]
    cen = librosa.feature.spectral_centroid(y=y, sr=sr)
    bw = librosa.feature.spectral_bandwidth(y=y, sr=sr)
    ro = librosa.feature.spectral_rolloff(y=y, sr=sr)
    zcr = librosa.feature.zero_crossing_rate(y)
    rms = librosa.feature.rms(y=y)
    M = np.vstack([mfcc, f0, cen, bw, ro, zcr, rms])
    mean = M.mean(axis=1).astype(np.float64)
    std = (M.std(axis=1) + 1e-6).astype(np.float64)
    return mean, std, {"sr": sr, "samples": int(y.size), "frames": int(M.shape[1])}


def load_profile(path):
    with open(path, "r", encoding="utf-8") as f:
        prof = json.load(f)
    mean = np.asarray(prof["mean"], dtype=np.float64)
    std = np.asarray(prof["std"], dtype=np.float64)
    if mean.size != len(NAMES) or std.size != len(NAMES):
        raise ValueError("bad voiceprint dim")
    return prof, mean, std


def cmd_enroll(args):
    mean, std, meta = frame_stats(args.wav)
    prof = {
        "version": 2,
        "dim": len(NAMES),
        "names": NAMES,
        "mean": mean.tolist(),
        "std": std.tolist(),
        "threshold": (args.threshold if args.threshold is not None else DEFAULT_THRESHOLD),
        "ts": int(time.time()),
        **meta,
        "wav": os.path.abspath(args.wav),
    }
    os.makedirs(os.path.dirname(args.path), exist_ok=True)
    tmp = args.path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(prof, f)
    os.chmod(tmp, 0o600)
    os.replace(tmp, args.path)
    os.chmod(args.path, 0o600)
    print(json.dumps({"ok": True, "action": "enroll", "dim": len(NAMES),
                      "path": args.path, "mode": oct(os.stat(args.path).st_mode & 0o777)}))
    return 0


def cmd_compare(args):
    prof, mean_e, std_e = load_profile(args.path)
    mean_q, _, _ = frame_stats(args.wav)
    z = (mean_q - mean_e) / (std_e + 1e-6)
    dist = float(np.sqrt(np.mean(z * z)))
    stored = prof.get("threshold")
    thr = args.threshold if args.threshold is not None else (stored if stored is not None else DEFAULT_THRESHOLD)
    sim = float(np.exp(-dist / 6.0))
    print(json.dumps({"ok": True, "action": "compare", "distance": round(dist, 6),
                      "similarity": round(sim, 6), "threshold": thr,
                      "owner": bool(dist <= thr)}))
    return 0


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("enroll", "compare"):
        p = sub.add_parser(name)
        p.add_argument("wav")
        p.add_argument("--path", default=DEFAULT_PATH)
        p.add_argument("--threshold", type=float, default=None)
    args = ap.parse_args()
    try:
        if args.cmd == "enroll":
            return cmd_enroll(args)
        return cmd_compare(args)
    except Exception as e:
        print(json.dumps({"ok": False, "error": str(e)}))
        return 1


if __name__ == "__main__":
    sys.exit(main())
