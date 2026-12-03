#!/usr/bin/env python3
"""Gate: live-builder Exorcist retry loop + real 1-round playtest."""
import os
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import test_utils  # noqa: E402

sys.path.insert(0, os.path.join(ROOT, "tools"))

from engine import autonomous as au  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402
import llm_bridge as lb  # noqa: E402

CODE = ("patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;p=320+host(5,t*3,0,0);"
        "q=380+host(6,t*5,0,0);host(3,p-6,q,p+6,14);host(3,p-45,660,p+45,11);0")


def main() -> int:
    results = []
    # Exorcist + sanitize
    s = ss.sanitize_holyrust("```\nif(x<0||x>640){x=0;}\n```")
    results.append(("sanitize_strips_fences_and_c_operators", s.startswith("if(x<0|x>640){x=0;}")))
    for bad in ("patch frame host(4,0,0,0);while(1){host(3,0,0,10,9);}0",
                "patch frame host(4,0,0,0);if(x<0)x=0;0",
                "patch frame host(4,0,0,0);x=0||1;0"):
        ok, reason = ss.exorcist_validate(bad)
        results.append((f"exorcist_rejects_{reason[:12].replace(' ', '_')}", not ok))
    ok, _ = ss.exorcist_validate(CODE)
    results.append(("exorcist_accepts_valid_frame", ok))
    ok2, r2 = ss.exorcist_validate(lb.BREAKABLE_FALLBACK)
    results.append(("breakable_fallback_valid", ok2 and "host(9,k,1,0)" in lb.BREAKABLE_FALLBACK))

    # Deterministic fallback path: stub LLM always emits invalid code
    class FakeSock:
        def __init__(self):
            self.sent = []
        def sendall(self, data):
            self.sent.append(data.decode(errors="replace"))
    real_ask = lb.ask_llm
    real_drain = lb.drain
    try:
        lb.ask_llm = lambda *a, **k: "patch frame host(4,0,0,0);while(1){host(3,0,0,10,9);}0"
        lb.drain = lambda sock: "ok"
        f = FakeSock()
        good, fcmd, _, _ = lb.compile_stage_until_valid(f, "fallback", "build game", "", "stub", None, max_attempts=2)
        results.append(("fallback_after_exhaustion", good and "host(3,p-6,q+h,p+6,14)" in fcmd))
    finally:
        lb.ask_llm = real_ask
        lb.drain = real_drain

    # Live headless playtest
    with tempfile.TemporaryDirectory() as tmp:
        ser = os.path.join(tmp, "ser.sock")
        mon = os.path.join(tmp, "mon.sock")
        for p in (ser, mon):
            if os.path.exists(p):
                os.unlink(p)
        img = os.path.join(ROOT, "target", "temple-rust.img")
        qemu = subprocess.Popen([
            "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{ser},server,nowait",
            "-monitor", f"unix:{mon},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for p in (ser, mon):
                for _ in range(120):
                    if os.path.exists(p):
                        break
                    time.sleep(0.1)
            time.sleep(3.0)
            sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            sock.connect(ser)
            sock.settimeout(0.5)
            def drain():
                o = b""
                try:
                    while True:
                        c = sock.recv(65536)
                        if not c:
                            break
                        o += c
                except Exception:
                    pass
                return o.decode("utf-8", errors="replace")
            drain()
            sock.sendall((CODE + "\n").encode())
            time.sleep(0.7)
            out = drain()
            results.append(("frame_patched_live", "[JIT_ERR]" not in out and "unexpected token" not in out))
            played, info = lb.play_one_round(sock, "")
            results.append(("one_round_passes", played and info["distinct_frames"] >= 3))
            sock.close()
        finally:
            qemu.terminate()
            try:
                qemu.wait(timeout=10)
            except Exception:
                qemu.kill()

    results.append(("kernel_image_unchanged",
                    au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("LIVE_BUILDER_MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
