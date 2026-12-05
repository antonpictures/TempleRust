#!/usr/init/env python3
#!/usr/bin/env python3
"""Gate: adversarial verifier testing.

Feeds the Rust tool_verify_receipt binary deliberately tampered ledgers and asserts rejection:
  1. Altered cycle sample (changes recomputed median/improvement)
  2. Reordered line / broken hash chain
  3. Edited decision reason
  4. Modified event_hash (payload tampering)
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

VERIFIER = os.path.join(ROOT, "target", "debug", "tool_verify_receipt")
SOURCE_RECEIPT = os.path.join(ROOT, "data", "varoom-receipt-m5.jsonl")


def run_verifier(ledger_path: str) -> tuple[int, str]:
    r = subprocess.run([VERIFIER, ledger_path], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


def main() -> int:
    results = []

    # Baseline: source receipt must pass cleanly.
    code, out = run_verifier(SOURCE_RECEIPT)
    results.append(("source_receipt_passes_verifier", code == 0))

    rows = [json.loads(line) for line in open(SOURCE_RECEIPT, encoding="utf-8") if line.strip()]

    # Test 1: Altered cycle sample (tampered measurements without re-chaining).
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as tf:
        bad_rows = [dict(r) for r in rows]
        for ev in bad_rows:
            if ev.get("kind") == "experiment":
                ev["measurements"]["candidate"]["cycles"] = [999999999] * len(ev["measurements"]["candidate"]["cycles"])
                break
        for r in bad_rows:
            tf.write(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n")
        bad_path = tf.name

    try:
        code, out = run_verifier(bad_path)
        results.append(("verifier_rejects_altered_cycles_via_chain_or_measurement", code != 0))
    finally:
        os.unlink(bad_path)

    # Test 2: Reordered lines (breaks previous_event_hash chain).
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as tf:
        if len(rows) >= 2:
            bad_rows = [rows[1], rows[0]] + rows[2:]
        else:
            bad_rows = rows
        for r in bad_rows:
            tf.write(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n")
        bad_path = tf.name

    try:
        code, out = run_verifier(bad_path)
        results.append(("verifier_rejects_reordered_ledger", code != 0 and "previous_event_hash" in out))
    finally:
        os.unlink(bad_path)

    # Test 3: Edited decision reason (reason mismatch).
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as tf:
        bad_rows = [dict(r) for r in rows]
        for ev in bad_rows:
            if ev.get("kind") == "experiment":
                ev["decision"]["reasons"] = ["fake_reason_injected"]
                e = {k: v for k, v in ev.items() if k != "event_hash"}
                import hashlib
                ev["event_hash"] = hashlib.sha256(json.dumps(e, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
                break
        for r in bad_rows:
            tf.write(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n")
        bad_path = tf.name

    try:
        code, out = run_verifier(bad_path)
        results.append(("verifier_rejects_edited_reasons", code != 0 and "decision reasons mismatch" in out))
    finally:
        os.unlink(bad_path)

    # Test 4: Modified payload without updating event_hash (tampered payload).
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as tf:
        bad_rows = [dict(r) for r in rows]
        for ev in bad_rows:
            if ev.get("kind") == "experiment":
                ev["decision"]["improvement_fraction"] = 0.9999
                # deliberately NOT re-computing event_hash
                break
        for r in bad_rows:
            tf.write(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n")
        bad_path = tf.name

    try:
        code, out = run_verifier(bad_path)
        results.append(("verifier_rejects_unhashed_payload_tamper", code != 0 and "event_hash mismatch" in out))
    finally:
        os.unlink(bad_path)

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("ADVERSARIAL_VERIFIER_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
