#!/usr/bin/env python3
"""Gate: conversational `say` renders a frame + speaks over COM1; JIT host(10) draws glyphs."""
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

from engine import autonomous as au  # noqa: E402

SOCK = "/tmp/temple-say.sock"
MON = "/tmp/temple-say-mon.sock"


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        for p in (SOCK, MON):
            if os.path.exists(p):
                os.unlink(p)
        img = os.path.join(ROOT, "target", "temple-rust.img")
        qemu = subprocess.Popen([
            "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{SOCK},server,nowait",
            "-monitor", f"unix:{MON},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ser = None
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

            def drain() -> str:
                out = b""
                try:
                    while True:
                        c = ser.recv(65536)
                        if not c:
                            break
                        out += c
                except Exception:
                    pass
                return out.decode("utf-8", errors="replace")

            drain()
            ser.sendall(b"say NO. PIGS CANNOT FLY.\n")
            time.sleep(0.6)
            say_out = drain()
            results.append(("say_com1_receipt", "[SAY] NO. PIGS CANNOT FLY." in say_out))

            mon = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            mon.connect(MON)
            mon.settimeout(3.0)
            ppm = os.path.join(tmp, "say.ppm")
            mon.sendall(f"screendump {ppm}\n".encode())
            time.sleep(1.0)
            results.append(("say_real_frame", os.path.exists(ppm) and os.path.getsize(ppm) > 1000))
            # A rotating frame hook (cube) would change the frame; a static
            # `say` banner must stay identical across captures.
            time.sleep(0.6)
            ppm2 = os.path.join(tmp, "say2.ppm")
            mon.sendall(f"screendump {ppm2}\n".encode())
            time.sleep(1.0)
            stable = (os.path.exists(ppm) and os.path.exists(ppm2)
                      and open(ppm, "rb").read() == open(ppm2, "rb").read())
            results.append(("say_frame_is_static", stable))

            ser.sendall(b"jit host(10,78,40,40,14);host(10,79,56,40,14);0\n")
            time.sleep(0.6)
            jit_out = drain()
            results.append(("host10_jit_success", "JIT error" not in jit_out and "ret=0" in jit_out))

            ser.sendall(b"inspect\n")
            time.sleep(0.8)
            stats_out = drain()
            results.append(("host_table_11_entries", "host_table_entries=11" in stats_out))
            mon.close()
        finally:
            if ser is not None:
                ser.close()
            qemu.terminate()
            try:
                qemu.wait(timeout=10)
            except Exception:
                qemu.kill()

    results.append(("kernel_image_new_anchor", au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("SAY_JIT_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
