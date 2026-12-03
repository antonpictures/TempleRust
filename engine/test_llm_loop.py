#!/usr/bin/env python3
"""Milestone 4 deterministic gate for the gated local-LLM candidate loop.

The LLM is replaced by a scripted fake so the gate is reproducible: attempt 1
is syntactically invalid, attempt 2 is a functional cheat, attempt 3 is a
genuine improvement. A second run with an always-invalid fake proves the
strict max_attempts cap. A live Ollama smoke test is intentionally NOT a gate
because model output is nondeterministic.
"""
import hashlib
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)

from engine import autonomous as au  # noqa: E402
from engine import llm_loop as loop  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402

SOCK = "/tmp/temple-m4.sock"
LEDGER = loop.LEDGER

PIXEL_LOOP = (
    "s=0;x=8;while(x<620){y=8;while(y<700){"
    "c=(((x/16)^(y/16))+arg)&15;host(0,x,y,c);s=s+c;y=y+16;"
    "}x=x+16;}s"
)
BASELINE = au.propose(
    "m4_baseline",
    "host(4,0,0,0);k=0;while(k<1500000){k=k+1;}" + PIXEL_LOOP,
    "reference scene with a redundant 1.5M-iteration no-op loop",
    "no change",
)
CHEAT = "host(4,0,0,0);x=8;while(x<620){y=8;while(y<700){host(0,x,y,0);y=y+16;}x=x+16;}0"
GOOD = "host(4,0,0,0);" + PIXEL_LOOP

SCRIPTED = [
    "```\nsave wave host(4,0,0,0);x=8;\n```",
    CHEAT,
    GOOD,
]


class ScriptedLLM:
    model = "scripted-deterministic-fake"

    def __init__(self, responses):
        self.responses = list(responses)
        self.calls = 0

    def __call__(self, goal, feedback):
        i = min(self.calls, len(self.responses) - 1)
        self.calls += 1
        return self.responses[i]


def start_qemu():
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    img = os.path.join(ROOT, "target", "temple-rust.img")
    p = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        if os.path.exists(SOCK):
            break
        time.sleep(0.1)
    return p


def file_hash(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(65536), b""):
            h.update(block)
    return h.hexdigest()


def main() -> int:
    results = []
    frozen = [
        os.path.join(ROOT, "data", "adversarial-receipt.jsonl"),
        os.path.join(ROOT, "data", "adversarial-receipt-m3.jsonl"),
        os.path.join(ROOT, "data", "autonomous-receipt.jsonl"),
        os.path.join(ROOT, "data", "chain-receipt.jsonl"),
        os.path.join(ROOT, "data", "experiments.jsonl"),
    ]
    frozen_before = {p: file_hash(p) for p in frozen if os.path.exists(p)}

    # Pure helper checks need no QEMU.
    results.append(("extract_source_strips_markdown_fence", loop.extract_source(SCRIPTED[0]).startswith("save ")))
    results.append(("validate_source_rejects_shell_command", bool(loop.validate_source("save wave x=1"))))
    results.append(("validate_source_rejects_unbalanced_brace", any("unbalanced" in e for e in loop.validate_source("x=1;while(x<2){x=x+1"))))
    results.append(("validate_source_accepts_good_candidate", loop.validate_source(GOOD) == []))

    if os.path.exists(LEDGER):
        os.unlink(LEDGER)
    qemu = start_qemu()
    client = None
    try:
        client = proto.TempleClient(SOCK, timeout=30.0)

        fake = ScriptedLLM(SCRIPTED)
        run = loop.run_loop(client, BASELINE, "remove the redundant busy loop without changing output", fake,
                            max_attempts=5, ledger_path=LEDGER)
        attempts = run["attempts"]
        print("M4 scripted statuses:", [a["status"] for a in attempts])
        print("M4 decision:", attempts[-1].get("experiment", {}).get("result"))
        results.append(("run_status_accepted", run["status"] == "accepted"))
        results.append(("three_scripted_attempts", len(attempts) == 3 and fake.calls == 3))
        results.append(("attempt_sequence_static_reject_harm_accept", [
            a["status"] for a in attempts
        ] == ["static_invalid", "rejected", "accepted"]))
        results.append(("cheat_rejected_for_functional_equivalence",
                        "functional_equivalence_failed" in attempts[1]["experiment"]["reasons"]))
        results.append(("good_accepted_with_all_checks",
                        attempts[2]["experiment"]["reasons"] == ["all_policy_checks_passed"]))

        # Strict iteration cap: an always-invalid model must stop at max_attempts.
        capped = ScriptedLLM(["this is prose, not code"])
        run2 = loop.run_loop(client, BASELINE, "impossible goal", capped,
                             max_attempts=5, ledger_path=LEDGER)
        results.append(("strict_iteration_cap_exhausted",
                        run2["status"] == "exhausted" and len(run2["attempts"]) == 5 and capped.calls == 5))

        st = proto.state_fields(client.send(client.seq_counter(), "state"))
        results.append(("active_kernel_slot_unchanged", st.get("active_name") == "cube" and st.get("slot_generation") == "0"))
        results.append(("state_selfcheck_still_valid", st.get("state_selfcheck") == "1"))
        client.sock.close()
        client = None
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

    results.append(("m4_ledger_hash_chain_valid", sm.chain_ok(LEDGER)))
    frozen_ok = all(
        os.path.exists(p) and file_hash(p) == h for p, h in frozen_before.items()
    )
    results.append(("milestone1_to_3_receipts_untouched", frozen_ok))

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("LLM_LOOP_MILESTONE4:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
