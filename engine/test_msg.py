#!/usr/bin/env python3
"""Gate: minimal GetMsg/ScanMsg queue - MSG_KEY_DOWN, MSG_MS_MOVE, MSG_MS_L_DOWN/UP."""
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
    tmp = tempfile.mkdtemp(prefix="temple-msg-")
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
        if "holy>" not in boot: boot += send_wait(s, "help", "holy>", 10)
        results.append(("boot_prompt", "holy>" in boot))

        # drain monitor greeting
        end=time.time()+1
        while time.time()<end:
            try: m.recv(4096)
            except Exception: pass

        # KEY_DOWN: inject char, then erase it so we can run msgscan cleanly
        send_wait(s, "msgclear", "[MSG] clear", 10)
        s.sendall(b'k')
        time.sleep(0.3)
        s.sendall(b'\x08\n')  # backspace + enter (empty line)
        time.sleep(0.3)
        drain(s, 1)
        r = send_wait(s, "msgscan", "[MSG] scan_done", 15)
        results.append(("msg_key_down", "code=0x0000000000000001" in r))

        # Mouse move + button
        send_wait(s, "msgclear", "[MSG] clear", 10)
        m.sendall(b"mouse_move 30 15\n")
        time.sleep(0.5)
        m.sendall(b"mouse_button 1\n")
        time.sleep(0.3)
        m.sendall(b"mouse_button 0\n")
        time.sleep(0.5)
        r = send_wait(s, "msgscan", "[MSG] scan_done", 15)
        results.append(("msg_ms_move", "code=0x0000000000000002" in r))
        results.append(("msg_ms_l_down", "code=0x0000000000000003" in r))
        results.append(("msg_ms_l_up", "code=0x0000000000000004" in r))

        # ScanMsg(mask) non-blocking: pop matching, skip non-matching
        send_wait(s, "msgclear", "[MSG] clear", 10)
        m.sendall(b"mouse_move 10 10\n")
        time.sleep(0.5)
        m.sendall(b"mouse_button 1\n")
        time.sleep(0.3)
        r = send_wait(s, "scanmsg 3", "[MSG] scanmsg=", 15)  # MSG_MS_L_DOWN
        results.append(("scanmsg_l_down", "scanmsg=1" in r and "code=0x0000000000000003" in r))
        r = send_wait(s, "scanmsg 4", "[MSG] scanmsg=0", 15)  # not present
        results.append(("scanmsg_empty", "scanmsg=0" in r))

        # GetMsg(mask, timeout) blocking
        send_wait(s, "msgclear", "[MSG] clear", 10)
        s.sendall(b"getmsg 2 2000\n")
        time.sleep(0.3)
        m.sendall(b"mouse_move 5 5\n")
        time.sleep(0.5)
        r = drain(s, 3)
        results.append(("getmsg_move", "getmsg=1" in r and "code=0x0000000000000002" in r))
        r = send_wait(s, "getmsg 3 200", "[MSG] getmsg=0", 15)
        results.append(("getmsg_timeout", "timeout_ms=" in r))

        # shell alive
        r = send_wait(s, "drives", "[HOMEOSTASIS] reason=status", 15)
        results.append(("shell_alive", "energy=" in r))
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
    print(f"[MSG] image_sha256={au.sha256_file(IMG)}")
    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("MSG_QUEUE:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
