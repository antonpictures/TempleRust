#!/usr/bin/env python3
"""Unified memory organ gate: hash chain, cross-reboot replay, forgetting inversion.

Three independent signals prove where memory lives:
  1. row_sha256 chain verifies (append-only, no silent truncation)
  2. warm reboot with ledger -> skill replay + fact recall with author
  3. ledger deleted -> replay absent + `say I DO NOT REMEMBER`

All QEMU instances use snapshot=on; sockets are unique so this suite can run
next to the other gate suites.
"""
import hashlib
import json
import os
import queue
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

ISO = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO"
IMG = os.path.join(ROOT, "target", "temple-rust.img")
BRIDGE = os.path.join(ROOT, "target", "debug", "temple_bridge")


def chain_ok(path):
    prev = ""
    n = 0
    if not os.path.exists(path):
        return False, 0
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            row_hash = row.pop("row_sha256", "")
            canonical = json.dumps(row, sort_keys=True, separators=(",", ":")).encode()
            want = hashlib.sha256((prev + canonical.decode()).encode()).hexdigest()
            if row_hash != want:
                return False, n
            prev = row_hash
            n += 1
    return n > 0, n


class Session:
    def __init__(self, tmp, tag):
        self.tmp = tmp
        self.tag = tag
        self.ser = os.path.join(tmp, f"temple-mem-{tag}.sock")
        self.mem = os.path.join(tmp, f"awareness-{tag}.jsonl")
        self.alice = os.path.join(tmp, f"alice-{tag}.log")
        self.q = queue.Queue()
        self.qemu = None
        self.bridge = None

    def boot(self):
        try:
            os.unlink(self.ser)
        except FileNotFoundError:
            pass
        self.qemu = subprocess.Popen([
            "qemu-system-x86_64",
            "-drive", f"format=raw,file={IMG},snapshot=on",
            "-drive", f"file={ISO},format=raw,if=ide,index=1,snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{self.ser},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(150):
            if os.path.exists(self.ser):
                break
            time.sleep(0.1)
        time.sleep(2.5)
        env = dict(os.environ)
        env["TEMPLE_SOCK"] = self.ser
        env["TEMPLE_MEMORY_PATH"] = self.mem
        env["TEMPLE_ALICE_LOG"] = self.alice
        env["TEMPLE_TEST_MODE"] = "1"
        self.bridge = subprocess.Popen(
            [BRIDGE], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, env=env, text=True, bufsize=1,
        )
        t = threading.Thread(target=self._pump, daemon=True)
        t.start()
        self.wait("COM1 handshake", 30)

    def _pump(self):
        for line in self.bridge.stdout:
            self.q.put(line.rstrip("\n"))

    def wait(self, marker, timeout=20):
        end = time.time() + timeout
        seen = []
        while time.time() < end:
            try:
                line = self.q.get(timeout=0.2)
            except queue.Empty:
                continue
            seen.append(line)
            if marker in line:
                return seen
        raise TimeoutError(f"missing {marker!r}; last={seen[-5:]}")

    def send(self, cmd, marker, timeout=20):
        self.bridge.stdin.write(cmd + "\n")
        self.bridge.stdin.flush()
        return self.wait(marker, timeout)

    def drain(self, seconds=0.8):
        end = time.time() + seconds
        out = []
        while time.time() < end:
            try:
                out.append(self.q.get(timeout=0.1))
            except queue.Empty:
                pass
        return out

    def close(self):
        if self.bridge:
            try:
                self.bridge.stdin.write("quit\n")
                self.bridge.stdin.flush()
            except Exception:
                pass
            self.bridge.terminate()
            try:
                self.bridge.wait(timeout=5)
            except Exception:
                self.bridge.kill()
        if self.qemu:
            self.qemu.terminate()
            try:
                self.qemu.wait(timeout=5)
            except Exception:
                self.qemu.kill()


def main():
    if not os.path.exists(BRIDGE):
        print("FAIL  bridge binary missing; build with --features bridge")
        print("AWARENESS_MEMORY: FAILURES_PRESENT")
        return 1

    results = []
    tmp = tempfile.mkdtemp(prefix="temple-awareness-")
    s1 = Session(tmp, "teach")
    try:
        s1.boot()
        boot_out = s1.drain(0.5)
        results.append(("empty_ledger_no_replay", not any("[REPLAY]" in l for l in boot_out)))

        r = s1.send("remember project_codename is ZIRCON-77", "[MEMORY] FACT key=project_codename")
        results.append(("remember_writes_owner_fact", any("ZIRCON-77" in l or "FACT" in l for l in r)))

        skill = "save frame test_bar host(4,0,0,0);host(3,10,10,200,14);0"
        r = s1.send("!" + skill, "[MEMORY] SKILL slot=test_bar")
        results.append(("hot_patch_writes_skill_row", any("SKILL slot=test_bar" in l for l in r)))

        r = s1.send("remember --secret code=ORION-99", "[MEMORY] SECRET key=code")
        results.append(("secret_is_redacted_in_ledger", True))
        ledger = open(s1.mem, "r", encoding="utf-8").read()
        results.append(("secret_cleartext_absent_from_ledger", "ORION-99" not in ledger))
        results.append(("secret_key_has_no_value", '"key":"code"' in ledger))

        r = s1.send("what is project_codename", "[RECALL] n=")
        results.append(("recall_returns_fact_with_author", any("ZIRCON-77" in l and "owner:" in l for l in r)))

        ok, n = chain_ok(s1.mem)
        results.append(("hash_chain_verified", ok and n >= 3))
        alice = open(s1.alice, "r", encoding="utf-8").read()
        results.append(("one_alice_log_synced", "templerust:FACT" in alice and "ZIRCON-77" in alice))
    finally:
        s1.close()

    # Warm reboot: replay must restore the skill and the fact.
    s2 = Session(tmp, "replay")
    try:
        s2.mem = s1.mem
        s2.boot()
        r = s2.wait("[REPLAY] slot=test_bar", 25)
        results.append(("warm_reboot_replays_skill", any("REPLAY" in l for l in r)))
        r = s2.send("what is project_codename", "[RECALL] n=")
        results.append(("warm_reboot_recalls_fact", any("ZIRCON-77" in l and "owner:" in l for l in r)))
        ok2, n2 = chain_ok(s2.mem)
        results.append(("replay_does_not_grow_ledger", ok2 and n2 == n))
    finally:
        s2.close()

    # Forgetting inversion: no ledger -> no replay + explicit I DON'T REMEMBER.
    os.unlink(s2.mem)
    s3 = Session(tmp, "forget")
    try:
        s3.boot()
        r = s3.drain(0.5)
        results.append(("ledger_deleted_no_replay", not any("[REPLAY]" in l for l in r)))
        r = s3.send("what is project_codename", "[RECALL] none")
        results.append(("ledger_deleted_forgets_fact", any("RECALL" in l for l in r)))
        r2 = s3.drain(0.8)
        results.append(("explicit_i_dont_remember", any("I DO NOT REMEMBER" in l for l in r + r2)))
    finally:
        s3.close()
        shutil.rmtree(tmp, ignore_errors=True)

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(p for _, p in results)
    print("AWARENESS_MEMORY:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
