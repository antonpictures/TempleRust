#!/usr/bin/env python3
"""Standalone verifier: audit replay receipts + .scar ecology end-to-end.

Usage:
  python3 -m engine.verify_chain
  python3 -m engine.verify_chain --replay data/replay.jsonl --scars data/scars.jsonl
  python3 -m engine.verify_chain --strict      # fail if any BLEEDING scar is unhealed
  python3 -m engine.verify_chain --json

Pure stdlib. No kernel calls, no network, no LLM. Exit 0 = verified, 1 = tamper/mismatch.
"""
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import replay_log as rl  # noqa: E402

DEFAULT_REPLAY = os.path.join(ROOT, "data", "auto-swarm-receipt.jsonl")
DEFAULT_SCARS = os.path.join(ROOT, "data", "scars.jsonl")


def load_jsonl(path, label):
    """Return (rows, errors). Errors carry exact line numbers."""
    rows, errors = [], []
    if not os.path.exists(path):
        return rows, errors
    with open(path, "r", encoding="utf-8") as f:
        for lineno, line in enumerate(f, 1):
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError as e:
                errors.append(f"{label} line {lineno}: malformed JSON ({e.msg})")
    return rows, errors


def verify_replay(rows, errors):
    """Recompute every Merkle link from genesis. Returns (ok, frames, details)."""
    if not rows:
        return True, 0, errors
    for i, r in enumerate(rows):
        if r.get("hash") != rl.receipt_hash(r):
            errors.append(f"replay line {i+1}: bad hash link seq={r.get('seq')}")
        if i > 0:
            prev = rows[i - 1]
            if r.get("prev") != prev.get("hash"):
                errors.append(f"replay line {i+1}: broken prev link seq={r.get('seq')}")
            if r.get("pre") != prev.get("post"):
                errors.append(f"replay line {i+1}: pre/post mismatch seq={r.get('seq')}")
            if r.get("seq") != prev.get("seq", 0) + 1:
                errors.append(f"replay line {i+1}: seq discontinuity")
    return len(errors) == 0, len(rows), errors


def verify_scars(rows, errors, replay_rows, strict=False):
    """Cross-verify PoS signatures, causality, potency, duplicates. Returns counts."""
    seen = set()
    healed = bleeding = 0
    digest_order = {}
    for r in replay_rows:
        for key in ("pre", "post"):
            if r.get(key):
                digest_order.setdefault(r[key], r.get("seq", 0))
    for i, s in enumerate(rows):
        sid = s.get("scar_id")
        if sid in seen:
            errors.append(f"scars line {i+1}: duplicate scar_id {sid}")
        seen.add(sid)
        scent = s.get("scent", {})
        pot = scent.get("potency", 0.0)
        if not (0.0 <= pot <= 0.999):
            errors.append(f"scars line {i+1}: invalid potency {pot}")
        st = s.get("stigmergy", {})
        status = st.get("status")
        if status == "BLEEDING":
            bleeding += 1
            continue
        if status != "HEALED":
            errors.append(f"scars line {i+1}: unknown status {status}")
            continue
        healed += 1
        sig = st.get("sig")
        sid, pre, post = s.get("scar_id", ""), st.get("pre_crc", ""), st.get("post_crc", "")
        cmd = st.get("healed_cmd", "")
        if sig is None:
            errors.append(f"scars line {i+1}: HEALED scar missing ::SIG")
            continue
        expect = hashlib.sha256(f"{sid}|{pre}|{cmd}|{post}".encode()).hexdigest()[:16]
        if sig != expect:
            errors.append(f"scars line {i+1}: forged ::SIG for {sid}")
        # Causal order: pre and post must exist in replay, with pre_seq <= post_seq
        if pre in digest_order and post in digest_order:
            if digest_order[pre] > digest_order[post]:
                errors.append(f"scars line {i+1}: out-of-order pre_crc/post_crc for {sid}")
        elif pre and post:
            errors.append(f"scars line {i+1}: pre/post digest not in replay log for {sid}")
    if strict and bleeding:
        errors.append(f"strict: {bleeding} BLEEDING scar(s) remain unhealed")
    return healed, bleeding, errors


def main(argv=None):
    argv = argv if argv is not None else sys.argv[1:]
    replay_path, scars_path = DEFAULT_REPLAY, DEFAULT_SCARS
    strict = "--strict" in argv
    as_json = "--json" in argv
    i = 0
    while i < len(argv):
        if argv[i] == "--replay" and i + 1 < len(argv):
            replay_path = argv[i + 1]; i += 2
        elif argv[i] == "--scars" and i + 1 < len(argv):
            scars_path = argv[i + 1]; i += 2
        else:
            i += 1

    errors = []
    rrows, e1 = load_jsonl(replay_path, "replay")
    srows, e2 = load_jsonl(scars_path, "scars")
    errors += e1 + e2
    r_ok, frames, errors = verify_replay(rrows, errors)
    healed, bleeding, errors = verify_scars(srows, errors, rrows, strict)
    ok = not errors

    report = {
        "replay": replay_path,
        "scars": scars_path,
        "frames": frames,
        "scars_healed": healed,
        "scars_bleeding": bleeding,
        "strict": strict,
        "errors": errors,
        "status": "VERIFIED" if ok else "FAILED",
    }
    if as_json:
        print(json.dumps(report, sort_keys=True))
    else:
        for e in errors:
            print(f"[VERIFY] ERROR {e}")
        print(f"CHAIN_VERIFIED: frames={frames} scars_healed={healed} scars_bleeding={bleeding}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
