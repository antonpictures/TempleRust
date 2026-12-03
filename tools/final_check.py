#!/usr/bin/env python3
"""Milestone 0 gate: JIT arithmetic + a CRC-valid STATE frame over raw COM1."""
import os
import socket
import subprocess
import sys
import threading
import time
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
IMG = os.path.join(ROOT, "target", "temple-rust.img")
SOCK = "/tmp/temple-final.sock"

if os.path.exists(SOCK):
    os.unlink(SOCK)
p = subprocess.Popen(
    ["qemu-system-x86_64", "-drive", f"format=raw,file={IMG},snapshot=on",
     "-m", "256M", "-display", "none", "-no-reboot",
     "-serial", f"unix:{SOCK},server,nowait"],
    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
)
for _ in range(100):
    if os.path.exists(SOCK):
        break
    time.sleep(0.1)
time.sleep(1.0)

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(SOCK)
s.settimeout(0.2)

buf = ""
lock = threading.Lock()
stop = threading.Event()


def reader():
    global buf
    while not stop.is_set():
        try:
            data = s.recv(65536)
        except socket.timeout:
            continue
        except OSError:
            break
        if not data:
            break
        with lock:
            buf += data.decode("utf-8", "replace")


t = threading.Thread(target=reader, daemon=True)
t.start()


def wait_for(marker, seconds=20.0):
    deadline = time.time() + seconds
    while time.time() < deadline:
        with lock:
            if marker in buf:
                return True
        time.sleep(0.05)
    return False


def snapshot():
    with lock:
        return buf


time.sleep(2.0)  # drain boot logs

s.sendall(b"jit 1+2*3\n")
jit_ok = wait_for("jit ret=7", 20.0)
print("MILESTONE0_JIT:", "PASS" if jit_ok else "FAIL")

s.sendall(b"@TH1 1 state\n")
state_ok = wait_for("@TR1 1 ", 20.0)
frame = None
if state_ok:
    for line in snapshot().split("\n"):
        line = line.strip().lstrip("holy> ")
        if line.startswith("@TR1 1 "):
            frame = line
            break

crc_ok = False
if frame:
    body, crc = frame.rsplit(" ", 1)
    calc = f"{zlib.crc32(body.encode()) & 0xffffffff:08x}"
    crc_ok = calc == crc
    print("FRAME:", frame)
    print("CRC:", crc, "calc:", calc, "ok:", crc_ok)
print("MILESTONE0_STATE_FRAME:", "PASS" if crc_ok else "FAIL")

stop.set()
s.close()
p.terminate()
try:
    p.wait(timeout=10)
except Exception:
    p.kill()
print("FINAL_MILESTONE0:", "ALL_PASS" if jit_ok and crc_ok else "FAIL")
sys.exit(0 if jit_ok and crc_ok else 1)
