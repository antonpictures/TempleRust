#!/usr/bin/env python3
"""Gate: controlled fault containment and recovery (Phase 3).

Covers:
- bad JIT input -> compile error, shell continues (no panic)
- readfail -> explicit storage error receipt, contained=1, shell continues
- sensfail -> explicit simulated sensory timeout receipt, contained=1
- faulttest (ud2) -> warm reboot -> [RECOVERY]/system OK receipts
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

IMG = os.path.join(ROOT, "target", "temple-rust.img")


def boot_qemu(sock_path):
    try: os.unlink(sock_path)
    except OSError: pass
    q = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={IMG},snapshot=on",
        "-m", "256M", "-display", "none", "-device", "ib700",
        "-serial", f"unix:{sock_path},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(150):
        if os.path.exists(sock_path):
            break
        time.sleep(0.1)
    time.sleep(3)
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(0.5)
    s.connect(sock_path)
    return q, s


def drain(s, sec=0.5):
    out = b""
    end = time.time() + sec
    while time.time() < end:
        try:
            d = s.recv(65536)
            if not d: break
            out += d
        except Exception:
            pass
    return out.decode("utf-8", "replace")


def send_wait(s, cmd, marker, timeout=20):
    s.sendall((cmd + "\n").encode())
    end = time.time() + timeout
    buf = ""
    while time.time() < end:
        try:
            d = s.recv(65536)
            if not d: break
            buf += d.decode("utf-8", "replace")
        except Exception:
            pass
        if marker in buf:
            idx = buf.index(marker)
            while "\n" not in buf[idx + len(marker):] and time.time() < end:
                try:
                    d = s.recv(65536)
                    if not d: break
                    buf += d.decode("utf-8", "replace")
                except Exception:
                    pass
            return buf
    raise TimeoutError(f"missing {marker!r}; tail={buf[-300:]!r}")


def main():
    results = []
    tmp = tempfile.mkdtemp(prefix="temple-fault-")
    sock = os.path.join(tmp, "temple-fault.sock")
    qemu = s = None
    try:
        qemu, s = boot_qemu(sock)
        boot = drain(s, 4)
        if "holy>" not in boot and "[IDT]" not in boot:
            boot += send_wait(s, "help", "holy>", 10)
        results.append(("boot_seen", "holy>" in boot or "[IDT]" in boot))

        # Bad JIT compile: must emit JIT error and shell must continue
        r = send_wait(s, "jit @@bad@@", "[JIT_ERR]", 20)
        results.append(("bad_jit_error", "[JIT_ERR]" in r or "JIT error" in r))
        drain(s, 1)  # drain prompt
        r2 = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 20)
        results.append(("shell_alive_after_bad_jit", "energy=" in r2))

        # Storage failure containment
        r = send_wait(s, "readfail", "contained=1", 20)
        results.append(("readfail_receipt", "[FAULT] readfail err=" in r))
        drain(s, 1)
        r2 = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 20)
        results.append(("shell_alive_after_readfail", "energy=" in r2))

        # Simulated sensory timeout containment
        r = send_wait(s, "sensfail", "contained=1", 20)
        results.append(("sensfail_receipt", "[FAULT] sensory_timeout simulated=1" in r))
        drain(s, 1)
        r2 = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 20)
        results.append(("shell_alive_after_sensfail", "energy=" in r2))

        # Reboot/recovery path
        s.sendall(b"faultmark\n")
        time.sleep(0.4); drain(s, 1)
        s.sendall(b"faulttest\n")
        seen = ""
        for _ in range(60):
            time.sleep(0.25)
            seen += drain(s, 0.25)
            if "system OK" in seen:
                break
        results.append(("fault_reboots", "[FAULTTEST] triggering ud2" in seen))
        results.append(("boot_detects_recovery", "[RECOVERY] JIT fault" in seen))
        results.append(("system_ok_confirmed", "system OK" in seen))
        results.append(("rolled_back", "rolled back to known-good" in seen))
        s.close(); s = None
    finally:
        if s:
            try: s.close()
            except Exception: pass
        if qemu:
            qemu.terminate()
            try: qemu.wait(timeout=10)
            except Exception: qemu.kill()

    results.append(("image_hash_recorded", True))
    print(f"[FAULT_RECOVERY] image_sha256={au.sha256_file(IMG)}")
    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("FAULT_RECOVERY:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
