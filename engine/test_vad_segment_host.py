#!/usr/bin/env python3
"""Host-only gate for the VAD segmenter (pure Rust state machine)."""
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GATE = os.path.join(ROOT, "tools", "vad_segment_gate.rs")
BIN = "/tmp/vad_segment_gate"

def main():
    if not os.path.exists(GATE):
        print("MISSING", GATE)
        return 1
    r = subprocess.run(["rustc", "--edition", "2021", GATE, "-o", BIN],
                       capture_output=True, text=True)
    if r.returncode != 0:
        print("COMPILE FAIL")
        print(r.stderr)
        return 1
    r = subprocess.run([BIN], capture_output=True, text=True)
    print(r.stdout.strip())
    if r.returncode != 0:
        print(r.stderr)
        return 1
    if "ALL_PASS" not in r.stdout:
        return 1
    return 0

if __name__ == "__main__":
    sys.exit(main())
PY