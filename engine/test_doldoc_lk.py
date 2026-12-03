#!/usr/bin/env python3
"""Gate: DolDoc LK hitbox recording and click dispatch."""
import os, socket, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import autonomous as au  # noqa: E402

IMG = os.path.join(ROOT, "target", "temple-rust.img")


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
    tmp = tempfile.mkdtemp(prefix="temple-lk-")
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

        r = send_wait(s, "doldoclk", "[DOLDOC] lk_hits=", 20)
        results.append(("lk_hits_one", "lk_hits=0x0000000000000001" in r))

        r = send_wait(s, "lkclick 20 20", "[DOLDOC] lk_click", 15)
        results.append(("lk_click_hit", "hit=1" in r and "tag=Demo" in r and "aux=FI:Demo" in r))

        r = send_wait(s, "lkclick 500 500", "[DOLDOC] lk_click", 15)
        results.append(("lk_click_miss", "hit=0" in r))

        # shell alive
        r = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 15)
        results.append(("shell_alive", "energy=" in r))
    finally:
        if s:
            try: s.close()
            except Exception: pass
        if qemu:
            qemu.terminate()
            try: qemu.wait(timeout=5)
            except Exception: qemu.kill()

    results.append(("image_hash_recorded", True))
    print(f"[DOLDOC_LK] image_sha256={au.sha256_file(IMG)}")
    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("DOLDOC_LK:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
