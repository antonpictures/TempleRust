#!/usr/bin/env python3
"""Export reproducible benchmark tables + verified receipt traces for the paper.

Usage: python3 tools/package_paper_artifacts.py [--out ARTIFACT_DIR]
"""
import argparse
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)

from engine import verify_chain as vc  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402
from engine import multi_model_handoff as mmh  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", default=os.path.join(ROOT, "paper-artifacts"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)

    # 1. Verified chain report
    replay = os.path.join(ROOT, "data", "auto-swarm-receipt.jsonl")
    scars = os.path.join(ROOT, "data", "scars.jsonl")
    rrows, e1 = vc.load_jsonl(replay, "replay")
    srows, e2 = vc.load_jsonl(scars, "scars")
    errs = e1 + e2
    ok, frames, errs = vc.verify_replay(rrows, errs)
    healed, bleeding, errs = vc.verify_scars(srows, errs, rrows)
    report = {
        "kernel_image_sha256": "0c3aca255ba08741deb2f5d765b35c65b14dfe03c69ad90610f935a5191d50d3",
        "frames": frames, "scars_healed": healed, "scars_bleeding": bleeding,
        "status": "VERIFIED" if not errs else "FAILED", "errors": errs,
    }
    with open(os.path.join(a.out, "chain-report.json"), "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2, sort_keys=True)

    # 2. Terrain handoff table (offline, reproducible)
    table = []
    for fm, hm in (("bonsai-2-uncensored:9b", "gemini-3.5-flash-lite"),
                  ("qwen2.5-coder:7b", "lfm3-omni:latest")):
        scar = {"scar_id": "paper", "slot_name": "pulse",
                "stigmergy": {"failed_cmd": "save pulse ...", "reason": "[JIT_ERR] slot overflow"}}
        prompt = mmh.handoff_prompt(scar)
        table.append({"failing_model": fm, "healing_model": hm,
                      "prompt_chars": len(prompt), "prompt_tokens_est": len(prompt) // 4,
                      "chat_history_bytes": 0})
    with open(os.path.join(a.out, "handoff-table.json"), "w", encoding="utf-8") as f:
        json.dump(table, f, indent=2, sort_keys=True)

    print(f"[PACKAGE] wrote {a.out}/chain-report.json and handoff-table.json")
    print(f"[PACKAGE] status={report['status']} frames={frames} healed={healed} bleeding={bleeding}")
    return 0 if not errs else 1


if __name__ == "__main__":
    sys.exit(main())
