#!/usr/bin/env python3
"""Gate: COM1 mutation receipts chain, replay bit-for-bit, and reject tampering.

No kernel changes. Uses the existing `state_crc` (64-bit SHA-256 prefix over the
10,708-byte enumerated kernel state) as the pre/post fingerprint.
"""
import copy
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
from engine import protocol as proto  # noqa: E402
from engine import replay_log as rl  # noqa: E402

COMMANDS = (
    "save r1 host(4,0,0,0);host(0,40,40,14);0",
    "save r2 host(4,0,0,0);host(0,80,80,11);host(0,96,96,11);0",
    "jit 1+2*3",
    "exec r1",
)


def boot(tmp, tag):
    ser = os.path.join(tmp, f"ser-{tag}.sock")
    mon = os.path.join(tmp, f"mon-{tag}.sock")
    for p in (ser, mon):
        if os.path.exists(p):
            os.unlink(p)
    img = os.path.join(ROOT, "target", "temple-rust.img")
    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{ser},server,nowait",
        "-monitor", f"unix:{mon},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for p in (ser, mon):
        for _ in range(120):
            if os.path.exists(p):
                break
            time.sleep(0.1)
    client = proto.TempleClient(ser, timeout=8.0)
    return qemu, client


def close(qemu, client):
    try:
        client.sock.close()
    except Exception:
        pass
    qemu.terminate()
    try:
        qemu.wait(timeout=10)
    except Exception:
        qemu.kill()


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        # --- Phase 1: log a mutation sequence from a fresh reset anchor ---
        qemu, client = boot(tmp, "log")
        try:
            log = rl.MutationLog(client)
            genesis = log.anchor()
            results.append(("genesis_anchor_seq0", len(genesis) == 16))
            for cmd in COMMANDS:
                r = log.record(cmd)
                print(f"RECEIPT seq={r['seq']} pre={r['pre']} post={r['post']} cmd={r['command']}")
            results.append(("valid_chain", log.verify()))
            final = log.final_hash()
            saved = copy.deepcopy(log.receipts)
            saved_anchor = genesis
        finally:
            close(qemu, client)

        # --- Phase 2: replay the logged commands on a fresh kernel ---
        qemu, client = boot(tmp, "replay")
        try:
            replay = rl.MutationLog(client)
            replay.genesis = saved_anchor
            replay.client.sock.sendall(b"reset\n")
            replay.wait_prompt()
            replay_genesis = replay.state_crc()
            results.append(("replay_same_genesis", replay_genesis == saved_anchor))
            replay_final = None
            for cmd in COMMANDS:
                replay.client.sock.sendall((cmd + "\n").encode("ascii"))
                replay.wait_prompt()
                replay_final = replay.state_crc()
            results.append(("deterministic_replay", replay_final == final))
        finally:
            close(qemu, client)

        # --- Phase 3: tamper detection on each field ---
        verifier = rl.MutationLog(None)
        verifier.genesis = saved_anchor
        for field in ("seq", "command", "pre", "post"):
            bad = copy.deepcopy(saved)
            if field == "seq":
                bad[1]["seq"] += 1
            elif field == "command":
                bad[1]["command"] = bad[1]["command"].replace("r2", "rX")
            else:
                bad[1][field] = ("0" if bad[1][field][0] != "0" else "1") + bad[1][field][1:]
            try:
                accepted = verifier.verify(bad)
            except Exception:
                accepted = False
            results.append((f"tamper_{field}_rejected", not accepted))

    results.append(("kernel_image_new_anchor", au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("REPLAY_LOG_MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
