#!/usr/bin/env python3
"""SELF_MODEL genesis / engine-restart / tamper gate.

Six steps:
  1. fresh ledger
  2. append three events
  3. restart the engine (a fresh Python process)
  4. append a fourth event
  5. verify the whole chain from genesis
  6. alter the second event and verify validation fails

Each append runs in its own process, so "restart" is real rather than simulated
by re-importing a module inside one interpreter.
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import self_model as sm  # noqa: E402


def append_in_new_process(path: str, event: dict) -> None:
    code = (
        "import json, sys\n"
        f"sys.path.insert(0, {ROOT!r})\n"
        "from engine import self_model as sm\n"
        f"ev = json.loads({json.dumps(event)!r})\n"
        f"sm.append_event({path!r}, ev)\n"
    )
    subprocess.run([sys.executable, "-c", code], check=True)


def main() -> int:
    results = []

    with tempfile.TemporaryDirectory(prefix="templerust-chain-") as tmp:
        path = os.path.join(tmp, "events.jsonl")

        # Step 1: fresh ledger (no file yet).
        assert not os.path.exists(path)
        results.append(("step_1_fresh_ledger", True))

        # Step 2: three events, each from a new process.
        for i in range(1, 4):
            append_in_new_process(path, {"kind": "experiment", "step": i, "event_id": f"e{i}"})
        with open(path) as f:
            lines = f.readlines()
        assert len(lines) == 3, f"step2: expected 3 lines, got {len(lines)}"
        results.append(("step_2_three_events", True))

        # Step 3: engine restart is implicit: every append used a new process.
        # Verify the chain from a fresh process before appending anything else.
        code = (
            "import sys\n"
            f"sys.path.insert(0, {ROOT!r})\n"
            "from engine import self_model as sm\n"
            f"assert sm.chain_ok({path!r}), 'chain broken after restart'\n"
        )
        subprocess.run([sys.executable, "-c", code], check=True)
        results.append(("step_3_restart_chain_intact", True))

        # Step 4: fourth event after the restart.
        append_in_new_process(path, {"kind": "decision", "step": 4, "event_id": "e4"})
        with open(path) as f:
            lines = f.readlines()
        assert len(lines) == 4, f"step4: expected 4 lines, got {len(lines)}"
        results.append(("step_4_fourth_event", True))

        # Step 5: full-chain verification from genesis.
        assert sm.chain_ok(path), "step5: chain invalid from genesis"
        events = [json.loads(l) for l in lines]
        assert events[0].get("previous_event_hash") is None, "genesis must have no parent"
        assert events[1]["previous_event_hash"] == events[0]["event_hash"]
        assert events[2]["previous_event_hash"] == events[1]["event_hash"]
        assert events[3]["previous_event_hash"] == events[2]["event_hash"]
        results.append(("step_5_genesis_to_tip_valid", True))

        # Step 6: tamper with the second event's payload, keep its stored hash.
        tampered = [dict(e) for e in events]
        tampered[1]["step"] = 999
        with open(path, "w") as f:
            for ev in tampered:
                f.write(json.dumps(ev, sort_keys=True, separators=(",", ":")) + "\n")
        assert not sm.chain_ok(path), "step6: tampered event was accepted"
        results.append(("step_6_tamper_rejected", True))

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    print("SELF_MODEL_CHAIN:", "ALL_PASS" if all(ok for _, ok in results) else "FAILURES_PRESENT")
    return 0 if all(ok for _, ok in results) else 1


if __name__ == "__main__":
    sys.exit(main())
