#!/usr/bin/env python3
"""Gate: multi-model stigmergic handoff and pheromone evaporation/GC."""
import os
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import multi_model_handoff as mmh  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402


def fail_propose(state):
    return "save pulse " + "host(0,0,0,0);" * 30 + "0"


def heal_propose(state):
    return "save pulse host(4,0,0,0);host(0,40,40,14);0"


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        sp = os.path.join(tmp, "scars.jsonl")
        h = mmh.run_handoff(sp, "bonsai-2-uncensored:9b", "gemini-3.5-flash-lite",
                            fail_propose, heal_propose, "a" * 16, "b" * 16, seq=7)
        print("HANDOFF:", {k: v for k, v in h.items() if k != "proof"})
        results.append(("cross_model_proof_verified", h["proof_verified"]))
        results.append(("zero_chat_history_passed", h["chat_history_bytes_passed"] == 0))
        results.append(("terrain_prompt_is_small", h["prompt_tokens_est"] < 200))
        results.append(("different_model_names", h["failing_model"] != h["healing_model"]))

        eco = ss.ScarEcology(path=sp)
        results.append(("scar_healed_by_second_model",
                        eco.all_scars()[0]["stigmergy"]["status"] == "HEALED"
                        and eco.all_scars()[0]["agent_id"] == "bonsai-2-uncensored:9b"))

        # Evaporation: a fresh BLEEDING scar should decay below 0.001 after ~400h
        eco2 = ss.ScarEcology(path=os.path.join(tmp, "evap.jsonl"))
        sc = eco2.drop_scar("x", "save x 0", "[JIT_ERR] overflow", "c" * 16)
        now = sc["ts"] + 400 * 3600
        extinct = eco2.evaporate(now=now)
        results.append(("evaporation_reports_extinct", extinct == 1))

        # GC: healed scars older than 1h are removed; fresh ones survive
        eco3 = ss.ScarEcology(path=os.path.join(tmp, "gc.jsonl"))
        sc2 = eco3.drop_scar("y", "save y 0", "[JIT_ERR] overflow", "d" * 16)
        eco3.heal_scar(sc2["scar_id"], "save y ok", "d" * 16, "e" * 16, 1)
        kept = eco3.garbage_collect(now=sc2["ts"] + 30 * 60)
        results.append(("gc_keeps_fresh_healed", kept == 0 and len(eco3.all_scars()) == 1))
        removed = eco3.garbage_collect(now=sc2["ts"] + 48 * 3600)
        results.append(("gc_removes_old_healed", removed == 1 and len(eco3.all_scars()) == 0))

    results.append(("kernel_image_unchanged",
                    au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("HANDOFF_EVAPORATION_MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
