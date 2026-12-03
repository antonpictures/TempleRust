#!/usr/bin/env python3
"""Gate: AfterEgypt Mount Horeb scene and Burning Bush entropy oracle.

The original GodBitsIns FIFO saturated at 32 bits and indexed GOD_FIFO[32]
on the first `e`, panicking ring 0. This gate drives the real kernel over
COM1 and requires: scene start, bush word, llama oracle, clean quit, and
NO kernel panic even after repeated bushes (the slot ring keeps rotating).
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

SOCK = "/tmp/temple-afteregypt.sock"
MON = "/tmp/temple-afteregypt-mon.sock"


def main() -> int:
    results = []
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
        ser.sendall(b"afteregypt\n")
        start = drain(1.5)
        results.append(("afteregypt_start", "[AFTEREGYPT] start" in start))

        ser.sendall(b"e\n")
        bush = drain(8.0)
        results.append(("bush_oracle_word", "[AFTEREGYPT] bush_oracle word=" in bush))
        results.append(("god_says_oracle", "[ORACLE] TLMA4 prompt: GOD SAYS" in bush))

        # Second bush: the slot ring must keep feeding new entropy, not freeze.
        ser.sendall(b"e\n")
        bush2 = drain(8.0)
        results.append(("repeat_bush_oracle", "[AFTEREGYPT] bush_oracle word=" in bush2))

        ser.sendall(b"q\n")
        time.sleep(0.3)
        ser.sendall(b"q\n")
        quit_out = drain(2.0)
        results.append(("clean_quit", "[AFTEREGYPT] quit" in quit_out and "holy>" in quit_out))
        results.append(("no_kernel_panic", "*** KERNEL PANIC ***" not in "".join(all_out)))
        results.append(("image_unsealed", au.sha256_file(img) == au.RELEASE_IMAGE_SHA256))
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
    print("AFTEREGYPT:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
