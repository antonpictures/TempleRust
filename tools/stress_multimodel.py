#!/usr/bin/env python3
"""Live multi-model stigmergic stress run + strict chain audit.

Usage:
  python3 tools/stress_multimodel.py --models qwen2.5-coder:7b gemini-3.5-flash-lite
  python3 tools/stress_multimodel.py --models bonsai-2-uncensored:9b lfm3-omni:latest --cycles 3

Uses the live bridge's ask_llm. Ends with verify_chain --strict.
"""
import argparse
import json
import os
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "tools"))

from engine import multi_model_handoff as mmh  # noqa: E402
from engine import verify_chain as vc  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402
import llm_bridge as bridge  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--models", nargs=2, required=True, help="failing model, healing model")
    ap.add_argument("--cycles", type=int, default=1)
    ap.add_argument("--out", default=os.path.join(ROOT, "data", "stress-runs.jsonl"))
    a = ap.parse_args()

    fail_model, heal_model = a.models
    scar_path = os.path.join(ROOT, "data", "scars.jsonl")
    rows = []
    for i in range(a.cycles):
        def fail_propose(state):
            return bridge.ask_llm(
                f"MODEL {fail_model}: emit an intentionally invalid save command with a nested if loop.",
                "", fail_model,
            )
        def heal_propose(state):
            return bridge.ask_llm(state["prompt"], "", heal_model)

        t0 = time.time()
        rec = mmh.run_handoff(scar_path, fail_model, heal_model,
                              fail_propose, heal_propose,
                              "a" * 16, "b" * 16, seq=i + 1)
        rec["wall_s"] = round(time.time() - t0, 2)
        rows.append(rec)
        print(f"[STRESS {i+1}/{a.cycles}] {fail_model} -> {heal_model} "
              f"proof={rec['proof_verified']} tokens={rec['prompt_tokens_est']} "
              f"wall={rec['wall_s']}s")

    os.makedirs(os.path.dirname(a.out), exist_ok=True)
    with open(a.out, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps(r, sort_keys=True) + "\n")

    rc = vc.main(["--scars", scar_path, "--json"])
    print(f"[STRESS] strict audit exit={rc}")
    return rc


if __name__ == "__main__":
    sys.exit(main())
