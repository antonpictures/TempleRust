#!/usr/bin/env python3
"""Gate: Ear Layer 2 — owner voiceprint (26-dim standardized distance).

Part A validates the real DSP metric with generated non-human fixtures:
  self distance ~0 -> owner; different voice -> background.
Part B drives the bridge with TEMPLE_VOICE_STUB=1:
  - voice id owner/background receipts
  - ear check combines Layer 1 (wake word/PTT) with Layer 2 identity
  - background speech cannot wake the cortex, even with a wake word
  - TRACE rows carry speaker="owner:GEORGE" / "background:OTHER"
  - enroll voice writes a 0600 profile
The kernel image is untouched by this gate.
"""
import json
import os
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time

import numpy as np
import soundfile as sf

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402

ISO = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO"
IMG = os.path.join(ROOT, "target", "temple-rust.img")
BRIDGE = os.path.join(ROOT, "target", "debug", "temple_bridge")
TOOL = os.path.join(ROOT, "target", "debug", "voiceprint_cli")


def make_fixtures(tmp):
    sr = 16000
    t = np.arange(int(3.0 * sr)) / sr
    a = (0.5 * np.sin(2 * np.pi * 180 * t)
         + 0.3 * np.sin(2 * np.pi * 360 * t)
         + 0.2 * np.sin(2 * np.pi * 540 * t)) * (1 + 0.1 * np.sin(2 * np.pi * 5 * t))
    b = (0.5 * np.sin(2 * np.pi * 260 * t)
         + 0.15 * np.sin(2 * np.pi * 520 * t)
         + 0.1 * np.sin(2 * np.pi * 780 * t))
    pa = os.path.join(tmp, "voice_a.wav")
    pb = os.path.join(tmp, "voice_b.wav")
    sf.write(pa, a.astype(np.float32), sr)
    sf.write(pb, b.astype(np.float32), sr)
    return pa, pb


def metric_checks(tmp, results):
    pa, pb = make_fixtures(tmp)
    profile = os.path.join(tmp, "profile.json")
    r = subprocess.run([TOOL, "enroll", pa, "--path", profile],
                       capture_output=True, text=True)
    results.append(("voiceprint_enroll_ok", r.returncode == 0 and '"ok":true' in r.stdout.replace(" ", "")))
    results.append(("voiceprint_mode_0600", (os.stat(profile).st_mode & 0o777) == 0o600))
    r = subprocess.run([TOOL, "compare", pa, "--path", profile],
                       capture_output=True, text=True)
    own = json.loads(r.stdout)
    results.append(("voiceprint_self_owner", own["owner"] and own["distance"] < 1e-6))
    r = subprocess.run([TOOL, "compare", pb, "--path", profile],
                       capture_output=True, text=True)
    other = json.loads(r.stdout)
    results.append(("voiceprint_other_background", (not other["owner"]) and other["distance"] > other["threshold"]))


class Rig:
    def __init__(self, tmp):
        self.tmp = tmp
        self.ser = os.path.join(tmp, "temple-voice.sock")
        self.mem = os.path.join(tmp, "awareness-voice-id.jsonl")
        self.alice = os.path.join(tmp, "alice-voice-id.log")
        self.profile = os.path.join(tmp, "profile.json")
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
        ], stdout=subprocess.DEVNULL, stderr=open(os.path.join(self.tmp, "qemu.err"), "w"))
        for _ in range(150):
            if os.path.exists(self.ser):
                break
            if self.qemu.poll() is not None:
                break
            time.sleep(0.1)
        if not os.path.exists(self.ser):
            err_path = os.path.join(self.tmp, "qemu.err")
            err = open(err_path, "r", errors="replace").read() if os.path.exists(err_path) else "(no stderr)"
            raise RuntimeError(f"qemu failed to create socket (exit={self.qemu.poll()}): {err[:600]}")
        time.sleep(2.5)

    def start_bridge(self, distance, stub_wav=None):
        env = dict(os.environ)
        # Hermeticity: `enroll voice` below writes through biometric_vault.py,
        # which otherwise targets ~/.sifta-logs/biometric_vault.json. Both the
        # vault override and HOME must point at the rig's tempdir, or a gate
        # run silently mutates the operator's live OWNER template (r20 enrolls
        # up to three chunks per command). The voiceprint path was already
        # overridden below; this closes the sibling write path. HOME=tmp also
        # redirects the bridge's daemon log into the tempdir; verified benign
        # (this suite does no toolchain/network fetch and passes with it set).
        env["HOME"] = self.tmp
        env["TEMPLE_BIOMETRIC_VAULT"] = os.path.join(self.tmp, "biometric_vault.json")
        env["TEMPLE_SOCK"] = self.ser
        env["TEMPLE_MEMORY_PATH"] = self.mem
        env["TEMPLE_ALICE_LOG"] = self.alice
        env["TEMPLE_TEST_MODE"] = "1"
        env["TEMPLE_EAR_GATE"] = "1"
        env["TEMPLE_VOICE_ID"] = "1"
        env["TEMPLE_VOICE_STUB"] = "1"
        env["TEMPLE_VOICE_STUB_DISTANCE"] = str(distance)
        env["TEMPLE_VOICE_STUB_THRESHOLD"] = "3.0"
        env["TEMPLE_VOICEPRINT_PATH"] = self.profile
        env.pop("TEMPLE_HIPPOCAMPUS", None)
        env.pop("TEMPLE_HIPPOCAMPUS_STUB", None)
        if stub_wav:
            env["TEMPLE_VOICE_STUB_WAV"] = stub_wav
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

    def stop(self):
        self.stop_bridge()
        if self.qemu:
            self.qemu.terminate()
            try:
                self.qemu.wait(timeout=5)
            except Exception:
                self.qemu.kill()
            self.qemu = None


def main():
    results = []
    tmp = tempfile.mkdtemp(prefix="temple-voice-")
    rig = Rig(tmp)
    try:
        metric_checks(tmp, results)

        pa, _pb = make_fixtures(tmp)

        rig.boot_qemu()

        # --- owner voice ---
        rig.start_bridge(1.0, stub_wav=pa)
        r = rig.send("voice id", "[VOICE] speaker=owner:GEORGE")
        results.append(("voice_id_owner", any("distance=1.000000" in l for l in r)))
        r = rig.send("ear check TEMPLE hello", "[EAR] check")
        results.append(("owner_with_wake_wakes", any("wake=yes" in l for l in r)))
        r = rig.send("enroll voice", "[VOICE] enrolled")
        results.append(("enroll_writes_profile", os.path.exists(rig.profile)
                        and (os.stat(rig.profile).st_mode & 0o777) == 0o600))
        r = rig.send("voice trace TEMPLE hello", "[VOICE] trace")
        results.append(("owner_trace_tag", any("speaker=owner:GEORGE" in l for l in r)))
        rig.stop_bridge()

        # --- background voice ---
        rig.start_bridge(5.0)
        r = rig.send("voice id", "[VOICE] speaker=background:OTHER")
        results.append(("voice_id_background", any("speaker=background:OTHER" in l for l in r)))
        r = rig.send("ear check TEMPLE hello", "[EAR] check")
        results.append(("background_with_wake_blocked", any("wake=no" in l for l in r)
                        and any("speaker=background:OTHER" in l for l in r)))
        r = rig.send("voice trace TEMPLE hello", "[VOICE] trace")
        results.append(("background_trace_tag", any("speaker=background:OTHER" in l for l in r)))
        ledger = open(rig.mem, "r", encoding="utf-8").read() if os.path.exists(rig.mem) else ""
        results.append(("ledger_has_background_tag", 'speaker=\\"background:OTHER\\"' in ledger
                        or 'speaker="background:OTHER"' in ledger))
        rig.stop_bridge()

        # --- no wake word + PTT ---
        rig.start_bridge(1.0)
        r = rig.send("ear check hello there", "[EAR] check")
        results.append(("no_wake_word_blocked", any("wake=no" in l for l in r)))
        r = rig.send("talk", "[EAR] PTT armed")
        r = rig.send("ear check hello there", "[EAR] check")
        results.append(("ptt_bypasses_gate", any("ptt=true" in l and "wake=yes" in l for l in r)))
        rig.stop_bridge()

        results.append(("no_kernel_panic", "*** KERNEL PANIC ***" not in "".join(rig.out)))
        results.append(("image_unsealed", au.sha256_file(IMG) == au.RELEASE_IMAGE_SHA256))
    finally:
        rig.stop()
        shutil.rmtree(tmp, ignore_errors=True)

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("EAR_IDENTITY:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
