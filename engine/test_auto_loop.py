#!/usr/bin/env python3
"""Gate: bounded auto loop receipts chain, replay, and reject malformed LLM output.

LLM is stubbed offline: no network, no live model, no kernel changes.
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
from engine import auto_loop as al  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import replay_log as rl  # noqa: E402

S1 = "save a1 host(4,0,0,0);host(0,40,40,14);0"
S2 = "save a2 host(4,0,0,0);host(0,80,80,11);0"
S3 = "save a3 host(4,0,0,0);host(0,120,120,12);0"
EXEC = "exec a2"
OVERFLOW = "save boom " + "host(0,0,0,0);" * 30 + "0"


_calls = [0]


def stub(state, history):
    i = _calls[0]
    _calls[0] += 1
    if state.get("error"):
        return S1
    if i == 0:
        return "not a command"          # malformed proposal -> rejected
    if i == 1:
        return OVERFLOW                 # JIT_ERR -> one repair
    return (S2, EXEC, S3)[(i - 2) % 3]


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
    return qemu, proto.TempleClient(ser, timeout=8.0)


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
        qemu, client = boot(tmp, "auto")
        try:
            log = os.path.join(tmp, "receipts.jsonl")
            runner = al.AutoLoop(client, stub, log_path=log)
            summary = runner.run(5)
            print("SUMMARY:", summary)
            results.append(("clamp_and_counts", summary["cycles"] == 5
                            and summary["accepted"] == 4 and summary["rejected"] == 1))
            results.append(("chain_ok", summary["chain_ok"] is True))
            results.append(("receipts_written", os.path.exists(log)
                            and len(open(log, encoding="utf-8").read().splitlines()) == 4))
            saved = copy.deepcopy(runner.records)
            cmds = [r["command"] for r in saved]
            results.append(("jit_err_repaired", any(c.startswith("save a1") for c in cmds)
                            and not any("save boom" in c for c in cmds)))
            full_chain = copy.deepcopy(runner.chain.receipts)
            genesis = runner.chain.genesis
            final = summary["final_state_crc"]
        finally:
            close(qemu, client)

        verifier = rl.MutationLog(None)
        verifier.genesis = genesis
        verifier.receipts = full_chain
        results.append(("receipt_chain_verifies", verifier.verify()))
        bad = copy.deepcopy(full_chain)
        bad[1]["command"] = bad[1]["command"].replace("inspect", "nspect")
        results.append(("tamper_rejected", not verifier.verify(bad)))

    results.append(("kernel_image_unchanged", au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("AUTO_LOOP_MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
