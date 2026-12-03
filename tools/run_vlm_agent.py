#!/usr/bin/env python3
"""Live demo: local vision model plays a TempleRust game from REAL QEMU frames.

No kernel changes. Framebuffer captures come from QEMU monitor `screendump`;
keys go back over the existing COM1 socket. Every step is hash-chained.
"""
import argparse
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import self_model as sm  # noqa: E402
from engine import vlm_agent as va  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser(description="Local VLM plays a TempleRust game from real screen frames")
    ap.add_argument("--game", choices=("blocks", "varoom", "flapbat"), default="blocks")
    ap.add_argument("--steps", type=int, default=8)
    ap.add_argument("--model", default=os.environ.get("TEMPLE_VLM_MODEL", "lfm3-omni:latest"))
    args = ap.parse_args()

    session = va.QemuGameSession(args.game)
    try:
        vlm = va.VLMClient(model=args.model)
        print(f"[VLM] game={args.game} model={vlm.model} endpoint={vlm.endpoint_kind} steps={args.steps}")
        run = va.play(session, lambda game, png: vlm.choose_key(game, png), steps=args.steps, model=vlm.model)
        for s in run["steps"]:
            print(
                f"[VLM] step={s['step']} raw={s['raw_response']!r} key={s['key_sent']} "
                f"valid={s['key_valid']} frame_changed={s['frame_changed']} "
                f"latency_ms={s['latency_ms']}"
            )
        print("[VLM] summary:", run["summary"])
        return 0 if run["summary"]["chain_ok"] else 1
    finally:
        session.close()


if __name__ == "__main__":
    sys.exit(main())
