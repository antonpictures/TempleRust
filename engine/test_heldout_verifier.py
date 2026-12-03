#!/usr/bin/env python3
"""Gate: standalone receipt verifier + held-out input evaluation."""
import hashlib
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import heldout as ho  # noqa: E402
from engine import llm_loop as loop  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402

SOCK = "/tmp/temple-heldout.sock"
VERIFIER = os.path.join(ROOT, "tools", "verify_receipt.py")

FROZEN = [
    "data/varoom-receipt-m5.jsonl",
    "data/llm-receipt-m4.jsonl",
    "data/adversarial-receipt.jsonl",
    "data/vlm-agent-receipt.jsonl",
]


def main() -> int:
    results = []

    # Gate 1: standalone verifier accepts every frozen receipt without importing engine/.
    paths = [os.path.join(ROOT, p) for p in FROZEN]
    r = subprocess.run([sys.executable, VERIFIER, *paths], capture_output=True, text=True)
    print(r.stdout.strip())
    results.append(("standalone_verifier_accepts_frozen_receipts", r.returncode == 0))

    # Gate 2: tampering any payload field breaks the re-derived chain.
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as tf:
        rows = [json.loads(x) for x in open(paths[0], encoding="utf-8") if x.strip()]
        rows[0]["goal"] = "TAMPERED"
        for row in rows:
            tf.write(json.dumps(row, sort_keys=True, separators=(",", ":")) + "\n")
        tampered = tf.name
    try:
        r2 = subprocess.run([sys.executable, VERIFIER, tampered], capture_output=True, text=True)
        results.append(("standalone_verifier_rejects_tampered_ledger", r2.returncode != 0))
    finally:
        os.unlink(tampered)

    # Gate 3: split is disjoint, hidden inputs run only in the final verdict.
    results.append(("search_and_heldout_inputs_disjoint", set(ho.SEARCH_INPUTS).isdisjoint(ho.HELDOUT_INPUTS)))

    # Gate 4: real held-out verdict on the accepted hoisted shader.
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={os.path.join(ROOT, 'target', 'temple-rust.img')},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    client = None
    with tempfile.TemporaryDirectory() as tmp:
        ledger = os.path.join(tmp, "heldout.jsonl")
        try:
            for _ in range(100):
                if os.path.exists(SOCK):
                    break
                import time
                time.sleep(0.1)
            import time
            time.sleep(3.0)
            client = proto.TempleClient(SOCK, timeout=30.0)
            baseline = au.propose("varoom_v0", loop.VAROOM_V0_SOURCE, "naive road shader", "no change")
            verdict = ho.heldout_verdict(client, baseline, loop.VAROOM_HOIST_SOURCE, ledger)
            print("heldout verdict:", json.dumps(verdict["decision"], sort_keys=True))
            results.append((
                "heldout_verdict_accepts_real_optimization",
                verdict["decision"]["result"] == "accept"
                and verdict["decision"]["reasons"] == ["all_policy_checks_passed"],
            ))
            results.append(("heldout_inputs_recorded", verdict["heldout_inputs"] == ho.HELDOUT_INPUTS and verdict["inputs_disjoint"]))
            results.append(("heldout_image_sealed", verdict["image_unchanged"] and verdict["image_sha256"] == au.RELEASE_IMAGE_SHA256))
            results.append(("heldout_ledger_chain_ok", sm.chain_ok(ledger)))

            r3 = subprocess.run([sys.executable, VERIFIER, ledger], capture_output=True, text=True)
            results.append(("standalone_verifier_accepts_heldout", r3.returncode == 0))
        finally:
            if client is not None:
                try:
                    client.sock.close()
                except Exception:
                    pass
            qemu.terminate()
            try:
                qemu.wait(timeout=10)
            except Exception:
                qemu.kill()

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("HELDOUT_VERIFIER_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
