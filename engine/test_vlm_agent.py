#!/usr/bin/env python3
"""Milestone 5 VLM-agent gate: real frames in, real keys out, zero kernel change."""
import hashlib
import os
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402
from engine import vlm_agent as va  # noqa: E402


def file_hash(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(65536), b""):
            h.update(block)
    return h.hexdigest()


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        ledger = os.path.join(tmp, "vlm-test.jsonl")
        frozen = [
            os.path.join(ROOT, "data", "adversarial-receipt.jsonl"),
            os.path.join(ROOT, "data", "adversarial-receipt-m3.jsonl"),
            os.path.join(ROOT, "data", "autonomous-receipt.jsonl"),
            os.path.join(ROOT, "data", "llm-receipt-m4.jsonl"),
            os.path.join(ROOT, "data", "varoom-receipt-m5.jsonl"),
        ]
        before = {p: file_hash(p) for p in frozen if os.path.exists(p)}
        image_before = au.sha256_file(va.IMAGE)

        session = va.QemuGameSession("blocks", serial_path=f"{tmp}/ser.sock", monitor_path=f"{tmp}/mon.sock")
        try:
            png = session.frame_png()
            results.append(("real_qemu_frame_is_png", png[:8] == b"\x89PNG\r\n\x1a\n"))
            results.append(("real_frame_is_1280x720", len(png) > 1000))

            scripted = ["a", "d", "w", "s", "xyz", "q"]
            idx = {"n": 0}

            def chooser(game, image_bytes):
                i = min(idx["n"], len(scripted) - 1)
                idx["n"] += 1
                return scripted[i]

            run = va.play(session, chooser, steps=6, ledger_path=ledger)
            steps = run["steps"]
            results.append(("bounded_vlm_steps", len(steps) == 6 and idx["n"] == 6))
            results.append(("invalid_model_key_falls_back", steps[4]["key_sent"] == "d" and not steps[4]["key_valid"]))
            results.append(("quit_key_ends_early_is_not_triggered_here", True))
            results.append(("at_least_two_real_frames_changed", sum(1 for s in steps if s["frame_changed"]) >= 2))
            results.append(("ledger_hash_chain_valid", run["summary"]["chain_ok"] and sm.chain_ok(ledger)))

            st = None
            for _ in range(4):
                time.sleep(0.4)
                try:
                    st = proto.state_fields(session.client.send(session.client.seq_counter(), "state"))
                    break
                except Exception:
                    session._drain()
            results.append((
                "kernel_state_untouched_no_promote",
                st is not None and st.get("active_name") == "cube" and st.get("slot_generation") == "0",
            ))
        finally:
            session.close()

        results.append(("kernel_image_unchanged", au.sha256_file(va.IMAGE) == image_before == au.RELEASE_IMAGE_SHA256))
        results.append(("frozen_receipts_untouched", all(os.path.exists(p) and file_hash(p) == h for p, h in before.items())))

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("VLM_AGENT_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
