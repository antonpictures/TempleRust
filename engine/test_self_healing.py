#!/usr/bin/env python3
"""Gate: Ring-0 crash -> warm reboot -> boot recovery -> system OK."""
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


def main() -> int:
    results = []
    p = os.path.join(tempfile.gettempdir() if False else "/tmp", "temple-selfheal.sock")
    try:
        os.unlink(p)
    except OSError:
        pass
    img = os.path.join(ROOT, "target", "temple-rust.img")
    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-device", "ib700",
        "-serial", f"unix:{p},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(120):
            if os.path.exists(p):
                break
            time.sleep(0.1)
        time.sleep(3.0)
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(p)
        s.settimeout(0.3)

        def drain():
            out = b""
            try:
                while True:
                    c = s.recv(65536)
                    if not c:
                        break
                    out += c
            except Exception:
                pass
            return out.decode("utf-8", errors="replace")

        boot = drain()
        # Boot may need an extra drain if kernel is still starting
        if "[IDT]" not in boot:
            time.sleep(1.0)
            boot += drain()
        

        # Write marker persists without reboot
        s.sendall(b"faultmark\n")
        time.sleep(0.4)
        drain()
        s.sendall(b"faultprobe\n")
        time.sleep(0.4)
        probe = drain()
        results.append(("flight_recorder_writes", "state=0x0000000000000000" in probe
                        and "0x00000000000000a5" in probe))

        # Crash -> reboot -> recovery
        s.sendall(b"faulttest\n")
        seen = ""
        for _ in range(40):
            time.sleep(0.25)
            seen += drain()
            if "system OK" in seen:
                break
        results.append(("fault_reboots", "[FAULTTEST] triggering ud2" in seen))
        results.append(("boot_detects_recovery", "[RECOVERY] JIT fault" in seen))
        results.append(("system_ok_confirmed", "system OK" in seen))
        results.append(("rolled_back", "rolled back to known-good" in seen))
        results.append(("idt_installed", "[IDT] fault handlers installed" in (boot + seen)))
        s.close()
    finally:
        qemu.terminate()
        try:
            qemu.wait(timeout=10)
        except Exception:
            qemu.kill()

    results.append(("kernel_image_new_anchor",
                    au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("SELF_HEALING_MILESTONE7:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
