#!/usr/bin/env python3
"""Gate: live-builder Exorcist retry loop + real 1-round playtest (Rust bridge).

The bridge itself is now `target/debug/llm_bridge` (pure Rust). This suite keeps
the Python-side Exorcist reference checks, exercises the Rust bridge's
deterministic selftest (fallback constants, app naming, skill parsing and the
compile-until-valid retry loop with a stubbed LLM), then runs a real headless
QEMU playtest through `llm_bridge --playtest`.
"""
import os
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402

LB = os.path.join(ROOT, "target", "debug", "llm_bridge")

CODE = ("patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;p=320+host(5,t*3,0,0);"
        "q=380+host(6,t*5,0,0);host(3,p-6,q,p+6,14);host(3,p-45,660,p+45,11);0")


def main() -> int:
    results = []
    # Exorcist + sanitize (Python reference implementation)
    s = ss.sanitize_holyrust("```\nif(x<0||x>640){x=0;}\n```")
    results.append(("sanitize_strips_fences_and_c_operators", s.startswith("if(x<0|x>640){x=0;}")))
    for bad in ("patch frame host(4,0,0,0);while(1){host(3,0,0,10,9);}0",
                "patch frame host(4,0,0,0);if(x<0)x=0;0",
                "patch frame host(4,0,0,0);x=0||1;0"):
        ok, reason = ss.exorcist_validate(bad)
        results.append((f"exorcist_rejects_{reason[:12].replace(' ', '_')}", not ok))
    ok, _ = ss.exorcist_validate(CODE)
    results.append(("exorcist_accepts_valid_frame", ok))

    # Rust bridge pure-logic selftest: fallback frame validity, app naming,
    # skill parsing, and the deterministic fallback after retry exhaustion.
    if not os.path.isfile(LB):
        results.append(("rust_bridge_present", False))
    else:
        st = subprocess.run([LB, "--selftest"], capture_output=True, text=True, timeout=180)
        results.append(("rust_bridge_selftest",
                        st.returncode == 0 and "LLM_BRIDGE_SELFTEST: ALL_PASS" in st.stdout))

        # Live headless playtest
        with tempfile.TemporaryDirectory() as tmp:
            ser = os.path.join(tmp, "ser.sock")
            mon = os.path.join(tmp, "mon.sock")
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
                results.append(("frame_patched_live",
                                "[JIT_ERR]" not in out and "unexpected token" not in out))
                sock.close()
                # Single-connection playtest through the Rust bridge.
                pt = subprocess.run([LB, "--playtest", ser], capture_output=True,
                                    text=True, timeout=120)
                results.append(("one_round_passes",
                                pt.returncode == 0 and "status=PASS" in pt.stdout))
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
