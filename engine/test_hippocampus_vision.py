#!/usr/bin/env python3
"""Gate: Hippocampus Phase 2 — camera vision grounding.

Assertions:
  1. valid tag line is accepted and a VISION row lands in the ledger
  2. unknown / out-of-vocabulary tag is rejected (no row)
  3. DARK tag with high luma is rejected (numeric grounding)
  4. MOTION tag with low motion is rejected (numeric grounding)
  5. VISION: NONE writes nothing
  6. opt-out (no TEMPLE_HIPPOCAMPUS_VISION) writes nothing
  7. the VISION row is recalled across a fresh bridge (same ledger)
  8. hash chain stays valid

Stub-driven so no camera device or real Ollama call is needed; the stub also
proves the camera path is skipped when stubbed.
"""
import hashlib
import json
import os
import queue
import shutil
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
            h = row.pop("row_sha256", "")
            c = json.dumps(row, sort_keys=True, separators=(",", ":")).encode()
            want = hashlib.sha256((prev + c.decode()).encode()).hexdigest()
            if h != want:
                return False, n
            prev = h
            n += 1
    return n > 0, n


class Rig:
    def __init__(self, tmp, mem):
        self.tmp = tmp
        self.ser = os.path.join(tmp, "temple-vision.sock")
        self.mem = mem
        self.alice = os.path.join(tmp, "alice-vision.log")
        self.q = queue.Queue()
        self.bridge = None
        self.out = []
        self.qemu = None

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

    def start_bridge(self, stub_response, vision=True):
        env = dict(os.environ)
        env["TEMPLE_SOCK"] = self.ser
        env["TEMPLE_MEMORY_PATH"] = self.mem
        env["TEMPLE_ALICE_LOG"] = self.alice
        env["TEMPLE_TEST_MODE"] = "1"
        env["TEMPLE_HIPPOCAMPUS_STUB"] = "1"
        env["TEMPLE_HIPPOCAMPUS"] = "1"
        env["TEMPLE_HIPPOCAMPUS_VISION_COOLDOWN_MS"] = "0"
        env.pop("TEMPLE_HIPPOCAMPUS_VISION", None)
        if vision:
            env["TEMPLE_HIPPOCAMPUS_VISION"] = "1"
        env["TEMPLE_HIPPOCAMPUS_VISION_STUB_RESPONSE"] = stub_response
        self.bridge = subprocess.Popen(
            [BRIDGE], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, env=env, text=True, bufsize=1,
        )
        self.q = queue.Queue()
        self.out = []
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


def wait_count(path, n, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        if len(rows(path)) >= n:
            return True
        time.sleep(0.2)
    return False


def main():
    if not os.path.exists(BRIDGE):
        print("FAIL  bridge binary missing; build with --features bridge")
        print("HIPPOCAMPUS_VISION: FAILURES_PRESENT")
        return 1

    tmp = tempfile.mkdtemp(prefix="temple-hippo-vision-")
    mem = os.path.join(tmp, "awareness-vision.jsonl")
    rig = Rig(tmp, mem)
    results = []
    try:
        rig.boot_qemu()

        # --- 1: valid tags accepted ---
        rig.start_bridge("VISION: ROOM,DESK")
        rig.send("hippo vision 23 61 210", "[HIPPOCAMPUS] vision enqueued")
        ok = wait_count(mem, 1)
        r = [json.loads(x) for x in rows(mem)]
        valid = ok and len(r) == 1 and r[0].get("kind") == "VISION" \
            and "ROOM,DESK" in r[0].get("text", "") and "motion=23" in r[0].get("text", "")
        results.append(("valid_tags_accepted", valid))
        rig.stop_bridge()

        # --- 2: unknown tag rejected ---
        base = len(rows(mem))
        rig.start_bridge("VISION: PURPLE_ELEPHANT")
        rig.send("hippo vision 23 61 210", "[HIPPOCAMPUS] vision enqueued")
        time.sleep(3.0)
        results.append(("unknown_tag_rejected", len(rows(mem)) == base
                        and any("reason=unknown_tag" in l for l in rig.out)))
        rig.stop_bridge()

        # --- 3: DARK with high luma rejected ---
        base = len(rows(mem))
        rig.start_bridge("VISION: DARK")
        rig.send("hippo vision 23 80 210", "[HIPPOCAMPUS] vision enqueued")
        time.sleep(3.0)
        results.append(("dark_high_luma_rejected", len(rows(mem)) == base
                        and any("reason=dark_tag_but_luma_high" in l for l in rig.out)))
        rig.stop_bridge()

        # --- 4: MOTION with low motion rejected ---
        base = len(rows(mem))
        rig.start_bridge("VISION: MOTION")
        rig.send("hippo vision 2 61 210", "[HIPPOCAMPUS] vision enqueued")
        time.sleep(3.0)
        results.append(("motion_but_static_rejected", len(rows(mem)) == base
                        and any("reason=motion_tag_but_static" in l for l in rig.out)))
        rig.stop_bridge()

        # --- 5: NONE writes nothing ---
        base = len(rows(mem))
        rig.start_bridge("VISION: NONE")
        rig.send("hippo vision 23 61 210", "[HIPPOCAMPUS] vision enqueued")
        time.sleep(3.0)
        results.append(("none_writes_nothing", len(rows(mem)) == base))
        rig.stop_bridge()

        # --- 6: opt-out writes nothing ---
        base = len(rows(mem))
        rig.start_bridge("VISION: ROOM,DESK", vision=False)
        out = rig.send("hippo vision 23 61 210", "[HIPPOCAMPUS] vision disabled")
        time.sleep(2.5)
        results.append(("opt_out_writes_nothing", len(rows(mem)) == base))
        rig.stop_bridge()

        # --- 7: recalled across a fresh bridge (same ledger) ---
        rig.start_bridge("VISION: ROOM,DESK")
        rec = rig.send("recall VISION", "[RECALL] n=")
        found = [l for l in rec if "VISION" in l and "hippocampus:lfm3-omni" in l]
        results.append(("vision_recalled_across_reboot", len(found) >= 1))
        rig.stop_bridge()

        # --- 8: chain valid ---
        ok_chain, n = chain_ok(mem)
        results.append(("hash_chain_valid", ok_chain and n == len(rows(mem))))
    finally:
        try:
            rig.stop_bridge()
        except Exception:
            pass
        try:
            rig.stop_qemu()
        except Exception:
            pass
        shutil.rmtree(tmp, ignore_errors=True)

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("HIPPOCAMPUS_VISION:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
