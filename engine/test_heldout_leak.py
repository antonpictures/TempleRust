#!/usr/bin/env python3
"""Gate: held-out input schedule never enters proposer context."""
import importlib.util
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import heldout as ho  # noqa: E402
from engine import llm_loop as loop  # noqa: E402

LEDGERS = [
    "data/varoom-receipt-m5.jsonl",
    "data/llm-receipt-m4.jsonl",
]


def load_live_goal():
    path = os.path.join(ROOT, "tools", "run_llm_loop.py")
    spec = importlib.util.spec_from_file_location("temple_live_m5", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.DEFAULT_GOAL


def main() -> int:
    results = []
    contexts = [loop.SYSTEM_PROMPT, load_live_goal()]

    for rel in LEDGERS:
        path = os.path.join(ROOT, rel)
        with open(path, "r", encoding="utf-8") as f:
            for line in f:
                ev = json.loads(line)
                if ev.get("kind") == "llm_attempt":
                    contexts.append(str(ev.get("goal", "")))
                    contexts.append(str(ev.get("feedback", "")))

    leaked = False
    try:
        ho.assert_no_leak(contexts)
    except ValueError as e:
        leaked = True
        print("LEAK:", e)
    results.append(("heldout_schedule_absent_from_proposer_context", not leaked))
    results.append(("no_explicit_heldout_values_in_receipt_goals", str(ho.HELDOUT_INPUTS) not in " ".join(contexts)))

    # Negative control: the guard must fire on an explicit disclosure.
    caught = False
    try:
        ho.assert_no_leak(contexts + [f"heldout_inputs={ho.HELDOUT_INPUTS}"])
    except ValueError:
        caught = True
    results.append(("leak_guard_catches_explicit_disclosure", caught))

    # Runtime guard must be wired into the proposer loop before each LLM call.
    src = open(os.path.join(ROOT, "engine", "llm_loop.py"), encoding="utf-8").read()
    results.append(("runtime_guard_wired_into_run_loop", "ho.assert_no_leak([goal, feedback])" in src))

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("HELDOUT_LEAK_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
