#!/usr/bin/env python3
"""Gate: deterministic integer trig (Q24 sin/cos) receipts."""
import os, socket, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import autonomous as au  # noqa: E402

IMG = os.path.join(ROOT, "target", "temple-rust.img")
EXPECTED = [
    "[TRIG] name=0 angle_q16=0x0000000000000000 sin_q24=0x0000000000000000 cos_q24=0x0000000000fff5b8",
    "[TRIG] name=pi6 angle_q16=0x00000000000085e9 sin_q24=0x00000000007fe2ed cos_q24=0x0000000000dd3eab",
    "[TRIG] name=pi4 angle_q16=0x000000000000c90f sin_q24=0x0000000000b50454 cos_q24=0x0000000000b38591",
    "[TRIG] name=pi3 angle_q16=0x0000000000010c0d sin_q24=0x0000000000ddaf81 cos_q24=0x00000000007c32ff",
    "[TRIG] name=pi2 angle_q16=0x000000000001921f sin_q24=0x0000000000fff5b8 cos_q24=0xffffffffffecc00f",
]
EXPECTED_CRC = "[TRIG] done crc=0x00000000aceab7a9"


def wait_sock(path, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        if os.path.exists(path): return True
        time.sleep(0.1)
    return False


def drain(s, sec=1):
    out = b""; end = time.time() + sec
    while time.time() < end:
        try:
            d = s.recv(65536)
            if not d: break
            out += d
        except Exception: pass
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
        except Exception: pass
        if marker in buf:
            idx = buf.index(marker)
            while "\n" not in buf[idx + len(marker):] and time.time() < end:
                try:
                    d = s.recv(65536)
                    if not d: break
                    buf += d.decode("utf-8", "replace")
                except Exception: pass
            return buf
    raise TimeoutError(f"missing {marker!r}; tail={buf[-300:]!r}")


def main():
    results = []
    tmp = tempfile.mkdtemp(prefix="temple-trig-")
    ser = os.path.join(tmp, "ser.sock")
    qemu = s = None
    try:
        qemu = subprocess.Popen([
            "qemu-system-x86_64",
            "-drive", f"format=raw,file={IMG},snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{ser},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        results.append(("qemu_started", wait_sock(ser, 20)))
        time.sleep(3)
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(0.5); s.connect(ser)
        boot = drain(s, 3)
        if "holy>" not in boot: boot += send_wait(s, "help", "holy>", 10)
        results.append(("boot_prompt", "holy>" in boot))

        r = send_wait(s, "trigtest", "[TRIG] done", 20)
        for line in EXPECTED:
            name = line.split()[1].split('=')[1]
            results.append((f"trig_{name}", line in r))
        results.append(("trig_crc", EXPECTED_CRC in r))
        r2 = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 15)
        results.append(("shell_alive", "energy=" in r2))
    finally:
        if s:
            try: s.close()
            except Exception: pass
        if qemu:
            qemu.terminate()
            try: qemu.wait(timeout=5)
            except Exception: qemu.kill()

    results.append(("image_hash_recorded", True))
    print(f"[TRIG_TEST] image_sha256={au.sha256_file(IMG)}")
    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("TRIG_Q24:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
