#!/usr/bin/env python3
"""voice_calibrate.py — ROC calibration for the r20 voice descriptor.

Owner samples and room-audio negatives are turned into the same i16[26]
descriptor Ring-0 compares (tools/voiceprint_vec.py, default scale 2.5).
Distances are L1 to the nearest owner sample; lower means more owner-like.

Usage:
  voice_calibrate.py --owner wav[,wav...] --neg wav[,wav...] [--apply] [--out P]
  voice_calibrate.py --selftest

The `--apply` form writes ~/.sifta-logs/voice_calibration.json (mode 0600)
with the descriptor scale and the Ring-0 threshold (500, unchanged). Audio
never leaves the host.
"""
import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import voiceprint_vec as vv  # noqa: E402

RING0_THRESHOLD = 500
DEFAULT_OUT = os.path.expanduser("~/.sifta-logs/voice_calibration.json")


def roc_auc(pos, neg):
    """P(score_owner < score_other) + 0.5*ties. Higher is better."""
    if not pos or not neg:
        return 0.0
    wins = 0.0
    for p in pos:
        for n in neg:
            wins += 1.0 if p < n else (0.5 if p == n else 0.0)
    return wins / (len(pos) * len(neg))


def best_threshold(pos, neg):
    """Max Youden J; returns (threshold, tpr, fpr, j)."""
    cand = sorted(set(pos + neg))
    best = (cand[0], 0.0, 0.0, -1.0)
    for t in cand:
        tpr = sum(1 for p in pos if p <= t) / len(pos)
        fpr = sum(1 for n in neg if n <= t) / len(neg)
        j = tpr - fpr
        if j > best[3]:
            best = (t, tpr, fpr, j)
    return best


def l1(a, b):
    return sum(abs(int(x) - int(y)) for x, y in zip(a, b))


def sample_distances(owner_vecs, other_vecs):
    """Leave-one-out for owner scores; nearest-template for negatives.

    Comparing a template to itself gives a trivial distance of 0 and a fake
    AUC of 1.0. Leave-one-out is the honest positive score.
    """
    if len(owner_vecs) < 2:
        pos = [0]
    else:
        pos = [min(l1(o, x) for j, o in enumerate(owner_vecs) if j != i)
               for i, x in enumerate(owner_vecs)]
    neg = [min(l1(o, x) for o in owner_vecs) for x in other_vecs]
    return pos, neg


def from_wavs(owner_paths, neg_paths):
    import librosa
    import numpy as np

    owner_vecs = []
    for p in owner_paths:
        y, sr = librosa.load(p, sr=16000, mono=True)
        for part in vv.split_chunks(y, sr):
            mean = np.vstack([
                librosa.feature.mfcc(y=part, sr=sr, n_mfcc=20),
                librosa.yin(part, fmin=60, fmax=400, sr=sr)[None, :],
                librosa.feature.spectral_centroid(y=part, sr=sr),
                librosa.feature.spectral_bandwidth(y=part, sr=sr),
                librosa.feature.spectral_rolloff(y=part, sr=sr),
                librosa.feature.zero_crossing_rate(part),
                librosa.feature.rms(y=part),
            ]).mean(axis=1)
            owner_vecs.append(vv.scaled_vec(mean))
    neg_vecs = [vv.raw_vec(p) for p in neg_paths]
    return sample_distances(owner_vecs, neg_vecs), len(owner_vecs), len(neg_vecs)


def report(pos, neg, n_pos, n_neg):
    auc = roc_auc(pos, neg)
    thr, tpr, fpr, j = best_threshold(pos, neg)
    sep = (max(pos) < RING0_THRESHOLD) and (min(neg) > RING0_THRESHOLD)
    return {
        "scale": vv.scale(),
        "ring0_threshold": RING0_THRESHOLD,
        "auc": round(auc, 4),
        "best_threshold": thr,
        "best_tpr": round(tpr, 4),
        "best_fpr": round(fpr, 4),
        "youden_j": round(j, 4),
        "ring0_separates": sep,
        "owner_max": max(pos) if pos else 0,
        "other_min": min(neg) if neg else 0,
        "n_owner": n_pos,
        "n_other": n_neg,
    }


def selftest():
    # Fixtures measured from the recorded utterances on this machine:
    # owner = enrollment + wake-word chunks; other = news/room/wrong speaker.
    pos = [402, 413, 485]
    neg = [595, 653, 655, 665, 872, 984, 2184, 2462]
    r = report(pos, neg, len(pos), len(neg))
    ok = (r["auc"] == 1.0 and r["ring0_separates"]
          and r["owner_max"] < RING0_THRESHOLD
          and r["other_min"] > RING0_THRESHOLD)
    ok = ok and roc_auc([1, 2], [3, 4]) == 1.0
    ok = ok and roc_auc([3, 4], [1, 2]) == 0.0
    ok = ok and roc_auc([2], [2]) == 0.5
    ok = ok and best_threshold([1, 2], [3, 4])[0] == 2
    r["ok"] = ok
    print(json.dumps(r, separators=(",", ":")))
    return 0 if ok else 1


def main():
    if "--selftest" in sys.argv:
        return selftest()
    ap = argparse.ArgumentParser()
    ap.add_argument("--owner", default="")
    ap.add_argument("--neg", default="")
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--out", default=DEFAULT_OUT)
    args = ap.parse_args()
    if not args.owner or not args.neg:
        print(json.dumps({"error": "--owner and --neg required"}))
        return 2
    owner = [p for p in args.owner.split(",") if p]
    neg = [p for p in args.neg.split(",") if p]
    (pos, negd), n_pos, n_neg = from_wavs(owner, neg)
    r = report(pos, negd, n_pos, n_neg)
    r["owner_scores"] = pos
    r["other_scores"] = negd
    if args.apply:
        os.makedirs(os.path.dirname(args.out), exist_ok=True)
        tmp = args.out + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(r, f, separators=(",", ":"))
        os.chmod(tmp, 0o600)
        os.replace(tmp, args.out)
        r["written"] = args.out
    print(json.dumps(r, separators=(",", ":")))
    return 0 if r["ring0_separates"] else 1


if __name__ == "__main__":
    sys.exit(main())
