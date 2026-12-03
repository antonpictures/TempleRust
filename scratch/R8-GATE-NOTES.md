# R8 Gate Notes (2026-12-03)

## Candidate
- Image: `90289d522291b20a391a47c0c6b599cc995607ea75632bffd815922f5a92d7f7`
- Trig Q24 slice: IMPLEMENTED/TESTED standalone (engine.test_trig 11/11 PASS). NOT VERIFIED pending clean 2/2 37-suite gate.
- Manifests re-anchored for verify.sh per-suite logging: STANDALONE 150 `ac9cb4f0e5e559af`, RELEASE 141 `4a6eea6f347bf082`.
- Backup: `/tmp/temple-rust-candidate-90289d52.img`

## Gate history
- r8-1 (wrapper SIGKILL 137): r8-1 verify.sh pid 28469 finished `RESULT: FAILURES_PRESENT`; only listed fail `test_ear_identity`. Log had null-byte corruption (1432 bytes, 379 nulls). Standalone `engine.test_ear_identity` later PASS 16/16 on same image. Evidence integrity untrusted.
- r8b: script died mid-run due to `set -euo pipefail` + `tail|sed` SIGPIPE in FAIL branch; verify.sh fixed to capture per-suite logs to `/tmp/temple-gate-logs/<test>.log`.
- r8c: script died again (pipefail/SIGPIPE in PASS-check pipeline). Fixed by `rc=0; python ... || rc=$?`, `tail ... 2>/dev/null | grep -q ...`, subshell tail|sed `|| true`, cleanup `|| true`.
- r8d: Shell.NotFoundError from background tool; r8d-1 cut off after PASS test_gr_sprite, test_hippocampus.log empty, no processes. Standalone hippocampus PASS. Inconclusive/aborted.
- r8e: launched clean 2/2, logs `/tmp/vovernight-r8e-1.log`, `/tmp/vovernight-r8e-2.log`. **IN PROGRESS at note time**.

## Known flaky observations (not gate excuses)
- `test_varoom_m5`: BrokenPipeError once, PASS on retry (standalone).
- `test_adversarial`, `test_conformance`: timed out/crashed in earlier dirty runs; passed standalone when retried.

## Next ant
- On r8e completion: check both logs for `RESULT: ALL_PASS` and exit 0. If green, seal 90289d52, update M7/scratch, re-anchor manifests last, mark trig VERIFIED. If red, diagnose specific per-suite log; no seal.
- After green: Phase 4 remainder (blocking GetMsg/ScanMsg semantics, DolDoc LK clicks) before broader Phase 5. Keep bridge frozen.

## r8f (current)
- Fixes applied before launch: verify.sh ALL_PASS detection now uses `tail -n1` into var + `printf | grep -Fq` (no pipefail/SIGPIPE misclassification); `src/bin/temple_bridge.rs` retries Unix connect for 30s on ConnectionRefused/NotFound.
- Bridge rebuilt (`cargo build --bin temple_bridge --features bridge`), `engine.test_ear_identity` standalone PASS 16/16.
- Manifests re-anchored: STANDALONE 150 `4260c8e0be93a11e`, RELEASE 141 `73554863e9199a25`.
- Gate: `/tmp/vovernight-r8f-1.log`, `/tmp/vovernight-r8f-2.log` — running at note time.

## Result
- r8f: **GREEN**. 37-suite 2/2 ALL_PASS, EXIT1=0 EXIT2=0. Logs `/tmp/vovernight-r8f-1.log`, `/tmp/vovernight-r8f-2.log`. Candidate `90289d52...` sealed by this receipt.

## ScanMsg/GetMsg regression bisection (2026-12-03)
- Reproduced 377e9831 regression: `engine.test_dd_sprite_scrollback` fails with missing `[SCROLL] cmd=test` through bridge (direct serial OK).
- Bisection on kernel source: `src/msg.rs pop_match` alone = OK; shell `scanmsg` handler alone = OK (dd scrollback passes all except expected image_unsealed on mismatched anchor); adding `getmsg` handler = FAIL same symptom.
- Hypothesis: `getmsg` handler presence causes codegen/layout/timing side effect in no_std kernel; not yet root-caused. Do not re-add getmsg without reproducing dd scrollback green through bridge.

## r10 Result
- r10: **GREEN**. 37-suite 2/2 ALL_PASS, EXIT1=0 EXIT2=0 on 73837df8. ScanMsg/GetMsg re-landed with outlined getmsg.
