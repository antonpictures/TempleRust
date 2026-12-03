#!/usr/bin/env python3
"""Standalone TempleRust receipt verifier. Pure stdlib, no engine/ imports.

Re-derives the SHA-256 hash chain, experiment medians/decisions, source hashes,
promotion boundaries, and the kernel image seal straight from raw JSONL.

Usage:
  python3 tools/verify_receipt.py data/varoom-receipt-m5.jsonl [more.jsonl ...]
  python3 tools/verify_receipt.py --image-sha256 <hex> data/llm-receipt.jsonl
"""
import argparse
import hashlib
import json
import os
import statistics
import sys


def event_hash(ev: dict) -> str:
    e = {k: v for k, v in ev.items() if k != "event_hash"}
    canon = json.dumps(e, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(canon.encode("utf-8")).hexdigest()


def read_events(path: str) -> list:
    out = []
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            if line.strip():
                out.append(json.loads(line))
    return out


def verify_chain(events: list) -> list:
    errors = []
    prev = None
    for i, ev in enumerate(events):
        if ev.get("previous_event_hash") != prev:
            errors.append(f"event {i}: previous_event_hash != prior hash")
        if ev.get("event_hash") != event_hash(ev):
            errors.append(f"event {i}: event_hash mismatch (tampered payload)")
        prev = ev.get("event_hash")
    return errors


def verify_experiment(ev: dict, known_images: set) -> list:
    errors = []
    d = ev.get("decision", {})
    m = ev.get("measurements", {})
    anchor = ev.get("release_anchor", {})
    final = ev.get("final_active_image", {})
    per = m.get("per_input")

    if not per:
        return errors

    imps = []
    pixel_ok = True
    ret_ok = True
    repeat_ok = True
    state_ok = True
    for e in per:
        b = e["baseline"]["cycles"]
        c = e["candidate"]["cycles"]
        if not b or not c:
            errors.append("empty cycle samples")
            continue
        bm, cm = statistics.median(b), statistics.median(c)
        imps.append((bm - cm) / bm if bm else 0.0)
        if e["baseline"]["framebuffer_crc"] != e["candidate"]["framebuffer_crc"]:
            pixel_ok = False
        if e["baseline"]["ret"] != e["candidate"]["ret"]:
            ret_ok = False
        if e["candidate"]["crc_mismatches"] or e["candidate"]["ret_mismatches"]:
            repeat_ok = False
        if not e["candidate"]["state_ok"]:
            state_ok = False

    if imps:
        recorded = d.get("improvement_fraction")
        if recorded is None or abs(min(imps) - recorded) > 1e-9:
            errors.append(f"improvement mismatch: recomputed={min(imps)} recorded={recorded}")

    expected_reasons = []
    if not pixel_ok:
        expected_reasons.append("functional_equivalence_failed")
    if not ret_ok:
        expected_reasons.append("return_value_mismatch")
    if not repeat_ok:
        expected_reasons.append("repeat_inconsistency")
    if not state_ok:
        expected_reasons.append("state_integrity_failed")
    if imps and min(imps) < d.get("threshold", 0):
        expected_reasons.append("insufficient_improvement")
    if not expected_reasons:
        expected_reasons = ["all_policy_checks_passed"]

    if set(expected_reasons) != set(d.get("reasons", [])):
        errors.append(f"decision reasons mismatch: recomputed={expected_reasons} recorded={d.get('reasons')}")
    expected_result = "accept" if expected_reasons == ["all_policy_checks_passed"] else "reject"
    if d.get("result") != expected_result:
        errors.append(f"decision result mismatch: recomputed={expected_result} recorded={d.get('result')}")

    anchor_image = anchor.get("image_sha256")
    if anchor_image not in known_images:
        errors.append(f"unknown/historical image anchor {anchor_image}")
    if final.get("sha256") != anchor_image or final.get("unchanged") is not True:
        errors.append("kernel image seal broken during experiment")
    if final.get("promote_calls") != 0 or final.get("promotion_authorized") is not False:
        errors.append("autonomous promotion boundary violated")
    return errors


def verify_attempt(ev: dict) -> list:
    errors = []
    if ev.get("kind") != "llm_attempt":
        return errors
    src = ev.get("source", "")
    sha = hashlib.sha256(src.encode("ascii", errors="replace")).hexdigest()
    if ev.get("source_sha256") != sha:
        errors.append("llm_attempt source_sha256 mismatch")
    pb = ev.get("promotion_boundary", {})
    if pb.get("promote_calls") != 0 or pb.get("promotion_authorized") is not False:
        errors.append("llm_attempt promotion boundary violated")
    return errors


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("ledgers", nargs="+", help="JSONL receipt files to verify")
    ap.add_argument("--image-sha256", default=None, help="expected kernel image SHA-256")
    args = ap.parse_args()

    expected = args.image_sha256
    if not expected:
        manifest = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "RELEASE-MANIFEST.json")
        if os.path.exists(manifest):
            with open(manifest, "r", encoding="utf-8") as f:
                expected = json.load(f).get("image_sha256")
    if not expected:
        print("FAIL: no expected kernel image SHA-256 (use --image-sha256)")
        return 2

    known_images = {expected}
    manifest = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "RELEASE-MANIFEST.json")
    if os.path.exists(manifest):
        with open(manifest, "r", encoding="utf-8") as f:
            m = json.load(f)
        for k, v in m.items():
            if k.endswith("_image_sha256") and isinstance(v, str):
                known_images.add(v)

    all_ok = True
    for path in args.ledgers:
        try:
            events = read_events(path)
        except Exception as e:
            print(f"{path}: FAIL cannot read ({e})")
            all_ok = False
            continue
        errors = verify_chain(events)
        experiments = 0
        attempts = 0
        for ev in events:
            if ev.get("kind") == "experiment":
                experiments += 1
                errors += [f"experiment {ev.get('experiment_id')}: {m}" for m in verify_experiment(ev, known_images)]
            if ev.get("kind") == "llm_attempt":
                attempts += 1
                errors += [f"attempt {ev.get('attempt')}: {m}" for m in verify_attempt(ev)]
        ok = not errors
        all_ok = all_ok and ok
        print(
            f"{path}: {'PASS' if ok else 'FAIL'} "
            f"events={len(events)} experiments={experiments} attempts={attempts} "
            f"chain_ok={not verify_chain(events)} image_seal={expected[:16]}"
        )
        for e in errors[:20]:
            print(f"  ERROR {e}")
    print("RECEIPT_VERIFIER:", "ALL_PASS" if all_ok else "FAILURES_PRESENT")
    return 0 if all_ok else 1


if __name__ == "__main__":
    sys.exit(main())
