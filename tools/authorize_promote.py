#!/usr/bin/env python3
"""Explicit human key-turn CLI to promote an accepted candidate or O(1) revert.

Usage:
  python3 tools/authorize_promote.py --sock /tmp/temple-com1.sock [--ledger data/llm-receipt.jsonl] [--slot varoom_opt]
  python3 tools/authorize_promote.py --sock /tmp/temple-com1.sock --revert <active_sha256> [<prev_sha256>]
"""
import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import authorize as auth  # noqa: E402
from engine import protocol as proto  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser(description="Human-authorized Ring-0 slot promote / O(1) revert")
    ap.add_argument("--sock", default="/tmp/temple-com1.sock", help="QEMU COM1 unix socket")
    ap.add_argument("--ledger", default=auth.DEFAULT_LLM_LEDGER, help="LLM receipt ledger to verify")
    ap.add_argument("--run-id", default=None, help="Specific run_id (defaults to latest accepted)")
    ap.add_argument("--attempt", type=int, default=None, help="Specific attempt number")
    ap.add_argument("--slot", default="varoom_opt", help="1..16 char slot name for promotion")
    ap.add_argument("--revert", nargs="+", metavar="SHA256", help="Revert: <active_sha256> [prev_sha256]")
    args = ap.parse_args()

    client = proto.TempleClient(args.sock, timeout=20.0)
    try:
        if args.revert:
            act_sha = args.revert[0]
            prev_sha = args.revert[1] if len(args.revert) > 1 else None
            ev = auth.authorize_revert(client, act_sha, prev_sha)
            print("[HUMAN-REVERT]", json.dumps(ev, sort_keys=True))
        else:
            ev = auth.authorize_promote(
                client,
                ledger_path=args.ledger,
                run_id=args.run_id,
                attempt=args.attempt,
                slot_name=args.slot,
            )
            print("[HUMAN-PROMOTE]", json.dumps(ev, sort_keys=True))
        return 0
    finally:
        client.sock.close()


if __name__ == "__main__":
    sys.exit(main())
