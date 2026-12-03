#!/usr/bin/env python3
"""Gate: LLM decoupling — does the body survive without the host cortex?

Prediction under test:
  A. QEMU kernel with NO bridge still responds to COM1 commands (shell, ISO
     sprite, scrollback, RedSea).
  B. A bridge can connect, write memory, and disconnect; the body keeps running.
  C. Killing the bridge mid-session does not kill the kernel; a reconnect
     recovers identity/memory from the hash-chained ledger.

No kernel changes. This is a process-boundary test.
"""
import hashlib
import json
import os
import queue
import re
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

from engine import autonomous as au  # noqa: E402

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
            h = row.pop("row_sha256", "")
            c = json.dumps(row, sort_keys=True, separators=(",", ":")).encode()
            want = hashlib.sha256((prev + c.decode()).encode()).hexdigest()
            if h != want:
                return False, n
            prev = h
            n += 1
    return n > 0, n


class Rig:
    def __init__(self, tmp):
        self.tmp = tmp
        self.ser = os.path.join(tmp, "temple-decouple.sock")
        self.mem = os.path.join(tmp, "awareness-decouple.jsonl")
        self.alice = os.path.join(tmp, "alice-decouple.log")
        self.q = queue.Queue()
        self.out = []
        self.qemu = None
        self.bridge = None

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
        if not os.path.exists(self.ser):
            raise RuntimeError("qemu failed to create socket")
        time.sleep(2.5)

    def raw(self):
        last = None
        for _ in range(30):
            try:
                s = socket.socket(socket.AF_UNIX)
                s.settimeout(0.5)
                s.connect(self.ser)
                return s
            except Exception as e:
                last = e
                time.sleep(0.2)
        raise RuntimeError(f"raw connect failed: {last}")

    def raw_prompt(self, sock, timeout=5):
        """Sync to a fresh shell prompt before issuing a raw COM1 command.

        QEMU's Unix serial socket accepts bytes before the guest UART is ready;
        without this, leading command bytes can be dropped under load.
        """
        sock.settimeout(0.2)
        sock.sendall(b"\n")
        end = time.time() + timeout
        buf = b""
        while time.time() < end and b"holy>" not in buf:
            try:
                d = sock.recv(65536)
                if not d:
                    break
                buf += d
            except socket.timeout:
                pass
            except Exception:
                break
        # drain any trailing boot/echo bytes so the next read starts clean
        try:
            while sock.recv(65536):
                pass
        except Exception:
            pass
        sock.settimeout(0.5)

    def raw_send(self, sock, cmd, marker, timeout=25):
        self.raw_prompt(sock)
        sock.sendall((cmd + "\n").encode())
        end = time.time() + timeout
        buf = ""
        while time.time() < end:
            try:
                d = sock.recv(65536)
                if not d:
                    break
                buf += d.decode("utf-8", "replace")
            except socket.timeout:
                continue
            except Exception:
                break
            if marker in buf:
                # Wait for the current line to finish so the full receipt is present.
                idx = buf.index(marker)
                while "\n" not in buf[idx + len(marker):] and time.time() < end:
                    try:
                        d = sock.recv(65536)
                        if not d:
                            break
                        buf += d.decode("utf-8", "replace")
                    except socket.timeout:
                        continue
                    except Exception:
                        break
                return buf
        raise TimeoutError(f"raw missing {marker!r}; tail={buf[-300:]!r}")

    def start_bridge(self):
        env = dict(os.environ)
        env["TEMPLE_SOCK"] = self.ser
        env["TEMPLE_MEMORY_PATH"] = self.mem
        env["TEMPLE_ALICE_LOG"] = self.alice
        env["TEMPLE_TEST_MODE"] = "1"
        env.pop("TEMPLE_HIPPOCAMPUS", None)
        env.pop("TEMPLE_HIPPOCAMPUS_STUB", None)
        env.pop("TEMPLE_VOICE_ID", None)
        env.pop("TEMPLE_VOICE_STUB", None)
        env.pop("TEMPLE_EAR_GATE", None)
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
        return self.wait(marker, timeout) if marker else []

    def kill_bridge(self):
        if self.bridge:
            self.bridge.kill()
            try:
                self.bridge.wait(timeout=5)
            except Exception:
                pass
            self.bridge = None

    def stop(self):
        self.kill_bridge()
        if self.qemu:
            self.qemu.terminate()
            try:
                self.qemu.wait(timeout=5)
            except Exception:
                self.qemu.kill()
            self.qemu = None


def main():
    results = []
    tmp = tempfile.mkdtemp(prefix="temple-decouple-")
    rig = Rig(tmp)
    try:
        rig.boot_qemu()

        # --- A: body only, no bridge ---
        s = rig.raw()
        body = rig.raw_send(s, "sprite iso /Demo/Games/CastleFrankenstein.HC.Z 1", "[SPRITE] iso path=")
        results.append(("body_sprite_without_llm", "elements=0x000000000000006d" in body))
        body = rig.raw_send(s, "scrolltest 40", "[SCROLL] cmd=test")
        results.append(("body_scrollback_without_llm", "cmd=test" in body))
        body = rig.raw_send(s, "dir /", "[REDSEA] dir_ok")
        results.append(("body_redsea_without_llm", "dir_ok" in body))
        body = rig.raw_send(s, "scroll up 5", "[SCROLL] cmd=up")
        results.append(("body_scroll_up_without_llm", "offset=0x0000000000000005" in body))
        s.close()

        # --- B: connect, write memory, disconnect ---
        rig.start_bridge()
        rig.send("remember sealed fact is ZIRCON77", "[MEMORY] FACT")
        rig.kill_bridge()
        time.sleep(0.5)
        ok, n = chain_ok(rig.mem)
        results.append(("memory_written_then_bridge_killed", ok and n == 1))

        # --- C: body still responds with bridge killed ---
        s = rig.raw()
        body = rig.raw_send(s, "scrolltest 5", "[SCROLL] cmd=test")
        results.append(("body_responds_after_bridge_kill", "cmd=test" in body))
        s.close()

        # --- C: reconnect recovers identity/memory ---
        rig.start_bridge()
        r = rig.send("recall ZIRCON77", "[RECALL] n=")
        results.append(("reconnect_recalls_memory", any("ZIRCON77" in l for l in r)))
        ok, n = chain_ok(rig.mem)
        results.append(("ledger_chain_valid_after_reconnect", ok and n == 1))
        rig.kill_bridge()

        results.append(("no_kernel_panic", "*** KERNEL PANIC ***" not in "".join(rig.out)))
        results.append(("image_unsealed", au.sha256_file(IMG) == au.RELEASE_IMAGE_SHA256))
    finally:
        rig.stop()
        shutil.rmtree(tmp, ignore_errors=True)

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("LLM_DECOUPLING:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
