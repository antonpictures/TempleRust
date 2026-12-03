#!/usr/bin/env python3
"""Live Milestone 4/5 demo: pluggable local/frontier LLM -> COM1 -> gated verifier.

Defaults to optimizing the real Milestone 5 `varoom` 3D road shader (zero fake
sleep loops). Nothing here can promote or revert: NoPromotionClient is enforced
inside run_loop(). To deploy an accepted shader live into `holy> varoom`, run
`tools/authorize_promote.py` explicitly afterwards.
"""
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import llm_loop as loop  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402

SOCK = "/tmp/temple-m5-live.sock"

BASELINE = au.propose(
    "varoom_v0",
    loop.VAROOM_V0_SOURCE,
    "naive per-pixel 3D road shader for holy> varoom (recomputes perspective, sin_q8 curve, and curb color inside inner x loop)",
    "no change",
)

DEFAULT_GOAL = (
    "Optimize this real HolyRust 3D road shader (`varoom_v0`) so it runs at least "
    "10% faster while keeping EVERY pixel (`framebuffer_crc`) and the final return "
    "sum `s` 100% identical across `arg = 0, 1, 2, 3`. Hint: `w`, `m`, `l`, `r`, "
    "`l-16`, `r+16`, and the alternating curb color `4+((y/16+arg)&1)*10` depend "
    "ONLY on `y` and `arg`, so hoist them out of the inner `while(x<600)` loop "
    "(or draw exact horizontal spans `[40,l-16)`, `[l-16,l)`, `[l,r)`, `[r,r+16)`, "
    "`[r+16,600)` with `host(3,x0,y,x1,color)` and add the exact row sum to `s`). "
    "Source: " + BASELINE["source"]
)


def main() -> int:
    goal = " ".join(sys.argv[1:]) or DEFAULT_GOAL
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    img = os.path.join(ROOT, "target", "temple-rust.img")
    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    client = None
    try:
        for _ in range(100):
            if os.path.exists(SOCK):
                break
            time.sleep(0.1)
        time.sleep(1.5)
        client = proto.TempleClient(SOCK, timeout=30.0)
        model = loop.LLMClient()
        print(
            f"[M5] model={model.model} endpoint={model.endpoint_kind} "
            f"key_redacted={model.api_key_redacted} max_attempts={loop.MAX_ATTEMPTS}"
        )
        run = loop.run_loop(client, BASELINE, goal, model, max_attempts=loop.MAX_ATTEMPTS)
        for a in run["attempts"]:
            exp = a.get("experiment", {})
            imp = exp.get("improvement_fraction")
            imp_str = f"{imp * 100:.1f}%" if isinstance(imp, (int, float)) else "-"
            print(
                f"[M5] attempt={a['attempt']} status={a['status']} "
                f"validation_errors={a.get('static_validation', {}).get('errors')} "
                f"decision={exp.get('result')} speedup={imp_str} reasons={exp.get('reasons')}"
            )
            if a.get("source"):
                print(f"[M5] source={a['source'][:260]}")
        print(f"[M5] status={run['status']} attempts={len(run['attempts'])}")
        print(f"[M5] ledger_chain_ok={sm.chain_ok(loop.LEDGER)}")
        print(f"[M5] promotion_authorized={run['summary']['promotion_boundary']['promotion_authorized']}")
        return 0 if run["status"] in ("accepted", "exhausted") else 1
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


if __name__ == "__main__":
    sys.exit(main())
