#!/usr/bin/env python3
"""Gate: host-only presence logic — grace latch, trial marks, auto replay.

Part A compiles tools/presence_gate.rs (which includes src/presence.rs) with
rustc and runs the pure state-machine/parser assertions. No QEMU, no camera,
no Ollama, so the released kernel image is never touched.

Part B proves the analyzer's absence column is live on a synthetic log, and
Part C checks that the bridge actually wires the pure logic in (the rustc gate
cannot exercise sockets or clocks).
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)


def main():
    results = []

    # --- Part A: pure rust gate ---
    rs = os.path.join(ROOT, "tools", "presence_gate.rs")
    with tempfile.TemporaryDirectory() as tmp:
        binary = os.path.join(tmp, "presence_gate")
        cp = subprocess.run(
            ["rustc", "--edition", "2021", rs, "-o", binary],
            capture_output=True, text=True,
        )
        if cp.returncode != 0:
            sys.stderr.write(cp.stderr)
            results.append(("rustc_compile", False))
        else:
            run = subprocess.run([binary], capture_output=True, text=True)
            sys.stdout.write(run.stdout)
            if run.returncode != 0:
                sys.stderr.write(run.stderr)
            results.append(("presence_gate_pure",
                            run.returncode == 0
                            and "PRESENCE_GATE: ALL_PASS" in run.stdout))

    # --- Part B: analyzer must count a logged novelty announcement ---
    analyzer = os.path.join(ROOT, "tools", "presence_metrics.py")
    analyzer_ok = False
    try:
        ar = subprocess.run([sys.executable, analyzer, "--selftest"],
                            capture_output=True, text=True, timeout=20)
        if ar.returncode == 0:
            analyzer_ok = json.loads(ar.stdout).get("ok") is True
    except Exception:
        analyzer_ok = False
    results.append(("analyzer_absence_column", analyzer_ok))

    # --- Part C: bridge wiring (clock/I/O live in the bridge, not presence.rs) ---
    bridge = os.path.join(ROOT, "src", "bin", "temple_bridge.rs")
    with open(bridge, encoding="utf-8") as f:
        br = f.read()
    results.append(("bridge_uses_presence_module",
                    '#[path = "../presence.rs"]' in br
                    and "mod presence;" in br))
    results.append(("bridge_grace_is_latched",
                    "FACE_MISS_MS: u64 = presence::AbsenceGate::DEFAULT_GRACE_MS" in br
                    and "ABSENCE.lock().unwrap().miss(now_ms(), FACE_MISS_MS)" in br
                    and "ABSENCE.lock().unwrap().seen(now_ms())" in br))
    results.append(("bridge_mark_alias_wired",
                    "presence::classify_mark(goal)" in br
                    and "fn emit_mark" in br
                    and 'daemon_log(&format!("#MARK {}", label))' in br))
    results.append(("bridge_auto_wired",
                    "presence::auto_script(&goal[4..])" in br
                    and "fn run_auto" in br))
    results.append(("novelty_logged_to_daemon_log",
                    'daemon_log(&format!("[NOVELTY] {} -> {}", reason, clean))' in br))

    ok = all(v for _, v in results)
    for name, passed in results:
        print(f"  {'PASS' if passed else 'FAIL'}  {name}")
    print("PRESENCE_HOST:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
