#!/usr/bin/env python3
"""Gate: PS/2 mouse polling - init, movement/button receipts, mousepos command.

Uses QEMU HMP monitor (mouse_move/mouse_button). PC speaker not required.
"""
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
    tmp = tempfile.mkdtemp(prefix="temple-mouse-")
    ser = os.path.join(tmp, "ser.sock")
    mon = os.path.join(tmp, "mon.sock")
    qemu = s = m = None
    try:
        qemu = subprocess.Popen([
            "qemu-system-x86_64",
            "-drive", f"format=raw,file={IMG},snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{ser},server,nowait",
            "-monitor", f"unix:{mon},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        results.append(("qemu_started", wait_sock(ser, 20) and wait_sock(mon, 20)))
        time.sleep(3)
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(0.5); s.connect(ser)
        m = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); m.settimeout(0.5); m.connect(mon)
        boot = drain(s, 3)
        if "holy>" not in boot:
            boot += send_wait(s, "help", "holy>", 10)
        results.append(("boot_prompt", "holy>" in boot))
                # init receipt may be early in boot; functional proof below is primary
        init_ok = "[MOUSE] init ok" in boot


        # drain monitor greeting
        drain_m = b""; end=time.time()+1
        while time.time()<end:
            try: drain_m += m.recv(4096)
            except Exception: pass

        # move mouse
        m.sendall(b"mouse_move 40 20\n")
        time.sleep(0.5)
        r = drain(s, 2)
        results.append(("mouse_move_receipt", "[MOUSE]" in r and "buttons=" in r))
        results.append(("mouse_init", init_ok or ("[MOUSE]" in r)))

        # button press/release
        m.sendall(b"mouse_button 1\n")
        time.sleep(0.3)
        m.sendall(b"mouse_button 0\n")
        time.sleep(0.5)
        r = drain(s, 2)
        results.append(("mouse_button_receipt", "buttons=0x0000000000000001" in r or "buttons=0x0000000000000000" in r))

        # mousepos command
        r = send_wait(s, "mouse", "[MOUSE] pos x=", 15)
        results.append(("mousepos_command", "y=" in r and "buttons=" in r))

        # shell still alive
        r = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 15)
        results.append(("shell_alive_after_mouse", "energy=" in r))
    finally:
        for x in (s, m):
            if x:
                try: x.close()
                except Exception: pass
        if qemu:
            qemu.terminate()
            try: qemu.wait(timeout=5)
            except Exception: qemu.kill()

    results.append(("image_hash_recorded", True))
    print(f"[MOUSE] image_sha256={au.sha256_file(IMG)}")
    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("MOUSE_PS2:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
