#!/usr/bin/env python3
"""Gate: MutationLog.wait_prompt must not drop frames or return on stale prompts."""
import os, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import autonomous as au  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import replay_log as rl  # noqa: E402

IMG = os.path.join(ROOT, "target", "temple-rust.img")
CYCLES = 20


def boot(tmp):
    ser = os.path.join(tmp, "ser.sock")
    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={IMG},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{ser},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(150):
        if os.path.exists(ser):
            break
        time.sleep(0.1)
    time.sleep(2.5)
    return qemu, proto.TempleClient(ser, timeout=8.0)


def main():
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        qemu, client = boot(tmp)
        try:
            log = rl.MutationLog(client)
            anchor = log.anchor()
            results.append(("anchor_ok", len(anchor) == 16))
            for i in range(CYCLES):
                r = log.record(f"jit 1+{i}")
                if r["seq"] != i + 1:
                    break
            results.append(("cycles_completed", len(log.receipts) == CYCLES))
            results.append(("chain_verifies", log.verify()))
            # A framed state query immediately after the last prompt must work.
            crc = log.state_crc()
            results.append(("post_cycle_state", len(crc) == 16))
            results.append(("no_invalid_frames", client.invalid_frames == 0))
        finally:
            try: client.sock.close()
            except Exception: pass
            qemu.terminate()
            try: qemu.wait(timeout=10)
            except Exception: qemu.kill()
    results.append(("image_hash_recorded", au.sha256_file(IMG) == au.RELEASE_IMAGE_SHA256))
    print(f"[WAIT_PROMPT] image_sha256={au.sha256_file(IMG)} cycles={CYCLES}")
    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("WAIT_PROMPT_RACE:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
