#!/usr/bin/env python3
"""Gate: authentic TempleOS CSprite plotter (GrSpritePlot.HC / Gr.HH).

Verifies:
  - sprite demo renders an authentic CSprite binary stream (SPT_* elements) on the 640x480 canvas
  - sprite src reads GrSpritePlot.HC.Z from the mounted TempleOS.ISO RedSea and reports clus/size
  - no kernel panic
"""
import os
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import test_utils  # noqa: E402

from engine import autonomous as au  # noqa: E402

ISO = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO"
IMG = os.path.join(ROOT, "target", "temple-rust.img")
SOCK = "/tmp/temple-sprite.sock"
MON = "/tmp/temple-sprite-mon.sock"


def main() -> int:
    results = []
    for p in (SOCK, MON):
        if os.path.exists(p):
            os.unlink(p)
    qemu = subprocess.Popen([
        "qemu-system-x86_64",
        "-drive", f"format=raw,file={IMG},snapshot=on",
        "-drive", f"file={ISO},format=raw,if=ide,index=1,snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
        "-monitor", f"unix:{MON},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ser = None
    all_out = []
    try:
        for p in (SOCK, MON):
            for _ in range(120):
                if os.path.exists(p):
                    break
                time.sleep(0.1)
        time.sleep(3.0)
        ser = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        ser.connect(SOCK)
        ser.settimeout(0.5)

        def drain(seconds=0.8):
            out = b""
            end = time.time() + seconds
            while time.time() < end:
                try:
                    c = ser.recv(65536)
                    if not c:
                        break
                    out += c
                except Exception:
                    pass
            text = out.decode("utf-8", errors="replace")
            all_out.append(text)
            return text

        drain(0.5)
        ser.sendall(b"sprite demo\n")
        demo = drain(2.5)
        results.append(("demo_receipt", "[SPRITE] demo ok elements=" in demo))
        results.append(("demo_unsupported_zero_or_small", "unsupported=0x0" in demo or "unsupported=0x1" in demo))
        results.append(("demo_plotted", "[SPRITE] plotted elements=" in demo))

        ser.sendall(b"sprite src\n")
        src = drain(3.0)
        results.append(("src_reads_iso", "[SPRITE] src_iso path=/Adam/Gr/GrSpritePlot.HC.Z clus=" in src))
        results.append(("src_has_size", "size=" in src))
        results.append(("no_kernel_panic", "*** KERNEL PANIC ***" not in "".join(all_out)))
        results.append(("image_unsealed", au.sha256_file(IMG) == au.RELEASE_IMAGE_SHA256))
    finally:
        if ser:
            try:
                ser.close()
            except Exception:
                pass
        qemu.terminate()
        try:
            qemu.wait(timeout=5)
        except Exception:
            qemu.kill()
        for p in (SOCK, MON):
            try:
                os.unlink(p)
            except FileNotFoundError:
                pass

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("GR_SPRITE:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
