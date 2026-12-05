#!/usr/bin/env python3
"""Gate: r20 voice descriptor calibration (host-only, no QEMU, no kernel change).

Proves the descriptor is non-null, the ROC math is honest (leave-one-out), and
the bridge enrolls multiple chunks instead of one self-z-scored clip. When the
recorded utterances are present on this machine it also re-runs the real ROC and
requires Ring-0's threshold 500 to sit strictly between owner and negatives.
"""
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)


def run(*args, timeout=120):
    return subprocess.run([*args], capture_output=True,
                          text=True, timeout=timeout)


def main():
    results = []

    vv = os.path.join(ROOT, "target", "debug", "voiceprint_cli")
    vc = os.path.join(ROOT, "target", "debug", "voice_calibrate")
    for label, tool in [("descriptor_selftest", vv), ("roc_selftest", vc)]:
        try:
            r = run(tool, "--selftest")
            payload = json.loads(r.stdout.strip().splitlines()[-1])
            results.append((label, r.returncode == 0 and payload.get("ok") is True))
        except Exception:
            results.append((label, False))

    # The old bug: z-scoring an enrollment clip against its own profile.
    with open(os.path.join(ROOT, "src", "bin", "engine_voiceprint.rs"),
              encoding="utf-8") as f:
        vv_src = f.read()
    with open(os.path.join(ROOT, "src", "bin", "voice_calibrate.rs"),
              encoding="utf-8") as f:
        vc_src = f.read()
    results.append(("no_self_zscore",
                    "z = (float(mean[i])" not in vv_src
                    and "DEFAULT_SCALE: f64 = 2.5" in vv_src))
    results.append(("leave_one_out_roc", "j != i" in vc_src))

    with open(os.path.join(ROOT, "src", "bin", "temple_bridge.rs"),
              encoding="utf-8") as f:
        br = f.read()
    results.append(("multi_chunk_enrollment",
                    "split_chunks(&y" in br
                    and "for vec in &chunks" in br
                    and "vault_add(\"voice\", vec)" in br))

    # Functional ROC on the real recorded utterances, when available.
    owner = "/tmp/temple_voice_enroll.wav"
    negs = ["/tmp/room-voice-test.wav", "/tmp/vv.wav",
            "/tmp/temple-stigmergy.wav", "/tmp/temple_ear_gate.wav"]
    present = os.path.isfile(owner) and any(os.path.isfile(p) for p in negs)
    if present:
        try:
            r = run(vc, "--owner", owner, "--neg", ",".join(negs))
            payload = json.loads(r.stdout.strip().splitlines()[-1])
            results.append(("recorded_roc_separates",
                            r.returncode == 0
                            and payload.get("ring0_separates") is True
                            and payload.get("auc", 0) >= 0.99
                            and payload.get("owner_max", 9999) < 500
                            and payload.get("other_min", 0) > 500))
        except Exception:
            results.append(("recorded_roc_separates", False))
    else:
        print("  SKIP  recorded_roc_separates (no recorded utterances here)")

    ok = all(v for _, v in results)
    for name, passed in results:
        print(f"  {'PASS' if passed else 'FAIL'}  {name}")
    print("VOICE_CAL:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
