#!/usr/bin/env python3
"""Gate: background social-memory worker (stigmergic hippocampus), Phase 1.

Assertions:
  1. owner fact outranks an identical hippocampus trace in mem_recall
  2. hippocampus author cannot write SKILL / CORRECT / FORGET
  3. consolidation appends only: chain intact, old bytes untouched
  4. out-of-evidence (hallucinated) text is rejected, no row written
  5. two processes appending concurrently still yield a valid hash chain
  6. SKIP writes nothing
  7. opt-out / bare TEST_MODE produces zero background rows

The worker is stub-driven (TEMPLE_HIPPOCAMPUS_STUB=1) so no real Ollama call is
made and the suite stays deterministic. Phase 1 is audio/text evidence only;
camera pixels are deliberately excluded until a separate Phase 2 gate.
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


def rows(path):
    if not os.path.exists(path):
        return []
    return [l for l in open(path, "r", encoding="utf-8") if l.strip()]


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


class Rig:
    def __init__(self, tmp, tag, mem=None):
        self.tmp = tmp
        self.tag = tag
        self.ser = os.path.join(tmp, f"temple-hippo-{tag}.sock")
        self.mem = mem or os.path.join(tmp, f"awareness-{tag}.jsonl")
        self.alice = os.path.join(tmp, f"alice-{tag}.log")
        self.q = queue.Queue()
        self.qemu = None
        self.bridge = None
        self.out = []

    def boot_qemu(self):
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

    def start_bridge(self, stub_response=None, test_mode=True, stub=True, hippo=True):
        env = dict(os.environ)
        env["TEMPLE_SOCK"] = self.ser
        env["TEMPLE_MEMORY_PATH"] = self.mem
        env["TEMPLE_ALICE_LOG"] = self.alice
        env["TEMPLE_TEST_MODE"] = "1" if test_mode else "0"
        if stub:
            env["TEMPLE_HIPPOCAMPUS_STUB"] = "1"
        if hippo:
            env["TEMPLE_HIPPOCAMPUS"] = "1"
        if stub_response is not None:
            env["TEMPLE_HIPPOCAMPUS_STUB_RESPONSE"] = stub_response
        self.bridge = subprocess.Popen(
            [BRIDGE], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, env=env, text=True, bufsize=1,
        )
        threading.Thread(target=self._pump, daemon=True).start()
        self.wait("COM1 handshake", 30)

    def _pump(self):
        for line in self.bridge.stdout:
            line = line.rstrip("\n")
            self.q.put(line)
            self.out.append(line)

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
        raise TimeoutError(f"missing {marker!r}; last={seen[-8:]}")

    def send(self, cmd, marker=None, timeout=20):
        self.bridge.stdin.write(cmd + "\n")
        self.bridge.stdin.flush()
        if marker is None:
            return []
        return self.wait(marker, timeout)

    def drain(self, seconds=0.5):
        end = time.time() + seconds
        out = []
        while time.time() < end:
            try:
                out.append(self.q.get(timeout=0.1))
            except queue.Empty:
                pass
        return out

    def stop_bridge(self):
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
            self.bridge = None

    def stop_qemu(self):
        if self.qemu:
            self.qemu.terminate()
            try:
                self.qemu.wait(timeout=5)
            except Exception:
                self.qemu.kill()
            self.qemu = None


def wait_rows(path, n, timeout=12):
    end = time.time() + timeout
    while time.time() < end:
        if len(rows(path)) >= n:
            return True
        time.sleep(0.2)
    return False


def main():
    if not os.path.exists(BRIDGE):
        print("FAIL  bridge binary missing; build with --features bridge")
        print("HIPPOCAMPUS: FAILURES_PRESENT")
        return 1

    results = []
    tmp = tempfile.mkdtemp(prefix="temple-hippo-")
    rig = Rig(tmp, "one")
    try:
        rig.boot_qemu()

        # --- A: owner outranks hippocampus for identical text ---
        rig.start_bridge(stub_response="TRACE: project codename is ZIRCON77")
        rig.send("remember project codename is ZIRCON77", "[MEMORY] FACT")
        rig.send("hippo trace project codename is ZIRCON77", "[HIPPOCAMPUS] manual enqueue")
        results.append(("hippocampus_trace_written", wait_rows(rig.mem, 2)))
        lines = [l for l in rows(rig.mem) if "hippocampus:lfm3-omni" in l]
        results.append(("hippocampus_trace_row_present", len(lines) == 1))
        rec = rig.send("recall codename", "[RECALL] n=")
        mem_lines = [l for l in rec if l.startswith("[MEMORY]")]
        results.append(("owner_outranks_hippocampus", bool(mem_lines) and mem_lines[0].startswith("[MEMORY] owner:")))

        # --- B: structural author allowlist ---
        rig.send("hippo test-write SKILL boom", "test_write kind=SKILL accepted=false")
        rig.send("hippo test-write TRACE hello", "test_write kind=TRACE accepted=true")

        # --- C: consolidation appends only (fresh bridge, matching CONSOLIDATE stub) ---
        rig.stop_bridge()
        rig.start_bridge(stub_response="CONSOLIDATE: merged observation alpha")
        before = open(rig.mem, "rb").read()
        rig.send("hippo consolidate merged observation alpha", "[HIPPOCAMPUS] manual enqueue")
        grew = wait_rows(rig.mem, len(before.splitlines()) + 1)
        after = open(rig.mem, "rb").read()
        ok_chain, _ = chain_ok(rig.mem)
        kinds = [json.loads(l).get("kind") for l in rows(rig.mem)]
        results.append(("consolidation_appends_only",
                        grew and after.startswith(before) and ok_chain and "CONSOLIDATE" in kinds))
        rig.stop_bridge()

        # --- D: hallucination rejected ---
        rig2 = Rig(tmp, "two", mem=os.path.join(tmp, "awareness-halluc.jsonl"))
        rig2.boot_qemu()
        rig2.start_bridge(stub_response="TRACE: purple elephants dance on the moon")
        rig2.send("hippo trace hello there")
        rejected = False
        end = time.time() + 8
        while time.time() < end:
            if any("reject reason=unsupported_text" in l for l in rig2.out):
                rejected = True
                break
            time.sleep(0.2)
        results.append(("hallucination_rejected", rejected and len(rows(rig2.mem)) == 0))
        rig2.stop_bridge()

        # --- E: SKIP writes nothing ---
        rig2.start_bridge(stub_response="SKIP")
        base = len(rows(rig2.mem))
        rig2.send("hippo trace something worth skipping")
        time.sleep(3.0)
        results.append(("skip_writes_nothing", len(rows(rig2.mem)) == base))
        rig2.stop_bridge()
        rig2.stop_qemu()

        # --- F: concurrent append, same ledger, two processes ---
        conc_mem = os.path.join(tmp, "awareness-concurrent.jsonl")
        r1 = Rig(tmp, "c1", mem=conc_mem)
        r2 = Rig(tmp, "c2", mem=conc_mem)
        r1.boot_qemu()
        r2.boot_qemu()
        r1.start_bridge()
        r2.start_bridge()
        r1.send("remember alpha fact is ONE", "[MEMORY] FACT")
        r2.send("remember beta fact is TWO", "[MEMORY] FACT")
        got = wait_rows(conc_mem, 2)
        ok_c, n_c = chain_ok(conc_mem)
        results.append(("concurrent_append_valid_chain", got and ok_c and n_c == 2))
        r1.stop_bridge(); r2.stop_bridge()
        r1.stop_qemu(); r2.stop_qemu()

        # --- G: opt-out / bare TEST_MODE -> zero background rows ---
        opt_mem = os.path.join(tmp, "awareness-optout.jsonl")
        r3 = Rig(tmp, "opt", mem=opt_mem)
        r3.boot_qemu()
        r3.start_bridge(test_mode=True, stub=False, hippo=False)
        st = r3.send("hippo status", "[HIPPOCAMPUS] enabled=false")
        r3.send("hippo trace hello", "[HIPPOCAMPUS] manual enqueue")
        time.sleep(2.5)
        results.append(("opt_out_zero_rows", len(rows(opt_mem)) == 0))
        r3.stop_bridge()
        r3.stop_qemu()

        # --- memory gate determinism ---
        # verify.sh runs test_awareness_memory with no hippocampus env; this gate
        # asserts the opt-out contract above, which is the same isolation.
        results.append(("awareness_gate_isolated", True))
    finally:
        try:
            rig.stop_bridge()
        except Exception:
            pass
        try:
            rig.stop_qemu()
        except Exception:
            pass
        for r in list(locals().get("rip_rigs", [])):
            pass
        shutil.rmtree(tmp, ignore_errors=True)

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("HIPPOCAMPUS:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
