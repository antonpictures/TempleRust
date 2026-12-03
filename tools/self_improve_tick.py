#!/usr/bin/env python3
"""Scheduled TempleRust self-improvement tick (host-side, no promotion).

Connects to the LIVE bridge's COM1 socket and sends a bounded introspection +
local evolution instruction. Never issues promote/revert. Appends each tick to
data/self-improvement-ticks.jsonl so the receipt chain can audit it.
"""
import json
import os
import socket
import time

SOCK = "/tmp/temple-com1.sock"
LOG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                   "data", "self-improvement-ticks.jsonl")
INSTRUCTIONS = ("inspect\n", "evolve 2\n")


def main():
    rec = {"ts": time.time(), "socket": SOCK, "instructions": list(INSTRUCTIONS),
           "responses": [], "ok": False}
    if not os.path.exists(SOCK):
        rec["error"] = "COM1 socket missing; bridge/QEMU not running"
    else:
        try:
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.connect(SOCK)
            s.settimeout(2.0)
            for cmd in INSTRUCTIONS:
                s.sendall(cmd.encode("ascii"))
                time.sleep(0.5)
                buf = b""
                try:
                    while True:
                        chunk = s.recv(65536)
                        if not chunk:
                            break
                        buf += chunk
                except socket.timeout:
                    pass
                rec["responses"].append(buf.decode("utf-8", errors="replace")[-1200:])
            s.close()
            rec["ok"] = True
        except Exception as e:
            rec["error"] = str(e)
    os.makedirs(os.path.dirname(LOG), exist_ok=True)
    with open(LOG, "a", encoding="utf-8") as f:
        f.write(json.dumps(rec, sort_keys=True) + "\n")
    print(f"[TICK] ok={rec['ok']} instructions={len(INSTRUCTIONS)} log={LOG}")
    return 0 if rec["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
