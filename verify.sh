#!/usr/bin/env bash
# TempleRust release gate: 42 test suites + manifest SHA-256 + image hash.
set -eu
cd "$(dirname "$0")"

# Serialize gate runs. Two verify.sh instances both pkill QEMU and share
# /tmp/temple-*.sock, which makes suites fail for reasons unrelated to the code.
LOCK_DIR=/tmp/temple-verify.lock
acquired=0
for _ in $(seq 1 3600); do
    if mkdir "$LOCK_DIR" 2>/dev/null; then
        acquired=1
        echo $$ > "$LOCK_DIR/pid"
        break
    fi
    pid=$(cat "$LOCK_DIR/pid" 2>/dev/null || true)
    if [ -n "$pid" ] && ! kill -0 "$pid" 2>/dev/null; then
        rm -rf "$LOCK_DIR"
    fi
    sleep 1
done
if [ "$acquired" != "1" ]; then
    echo "[GATE] another verify run holds $LOCK_DIR"
    exit 1
fi
cleanup() { rm -rf "$LOCK_DIR" 2>/dev/null || true; }
trap cleanup EXIT INT TERM

# Gate suites run QEMU with "-display none"; the desktop launcher opens a
# "-display cocoa" window. Kill only the headless ones so a live GUI survives.
kill_headless_qemu() {
    # Strictly repo-scoped: only kill headless QEMU running THIS repo's image.
    # A competing verify.sh (standalone vs mirror) or a diagnostic probe must
    # never SIGKILL the other's active test_varoom_m5 QEMU.
    local repo_img="$PWD/target/temple-rust.img"
    local pids pid cmd
    pids=$(pgrep -f qemu-system-x86_64 2>/dev/null || true)
    for pid in $pids; do
        cmd=$(ps -p "$pid" -o command= 2>/dev/null || true)
        case "$cmd" in
            qemu-system-x86_64*)
                case "$cmd" in
                    *-display\ none*)
                        case "$cmd" in
                            *"$repo_img"*) kill -9 "$pid" 2>/dev/null || true ;;
                        esac ;;
                esac ;;
        esac
    done
}
# Test-only sockets. Never remove /tmp/temple-com1.sock — that is the live
# desktop bridge's socket.
clean_test_sockets() {
    rm -f /tmp/temple-m*.sock /tmp/temple-z*.sock /tmp/temple-flapbat.sock \
          /tmp/temple-heldout.sock /tmp/temple-pong.sock /tmp/temple-say.sock \
          /tmp/temple-test.sock /tmp/temple-tictactoe.sock \
          /tmp/temple-vlm-ser.sock 2>/dev/null || true
}

kill_headless_qemu
sleep 0.5
clean_test_sockets

unset TEMPLE_HIPPOCAMPUS TEMPLE_HIPPOCAMPUS_STUB TEMPLE_HIPPOCAMPUS_STUB_RESPONSE TEMPLE_HIPPOCAMPUS_VISION TEMPLE_HIPPOCAMPUS_VISION_STUB_RESPONSE TEMPLE_HIPPOCAMPUS_VISION_COOLDOWN_MS
IMG_SHA="63b6c581dc5d4caf3aeeffb4ce52a1c4588958f09449265b93acf8a7add0a708"
IMG="target/temple-rust.img"

echo "[GATE] Checking kernel image hash..."
test -f "$IMG" || { echo "[GATE] missing $IMG"; exit 1; }
actual=$(shasum -a 256 "$IMG" | awk '{print $1}')
test "$actual" = "$IMG_SHA" || { echo "[GATE] image hash mismatch: $actual != $IMG_SHA"; exit 1; }
echo "[GATE] image OK ($IMG_SHA)"

echo "[GATE] Checking standalone manifest..."
python3 - <<'PY'
import hashlib, json, os
m = json.load(open("STANDALONE-MANIFEST.json"))
count = m.get("count", len(m.get("files", {})))
missing = []
for rel, h in m["files"].items():
    if not os.path.isfile(rel):
        missing.append(rel)
    elif hashlib.sha256(open(rel, "rb").read()).hexdigest() != h:
        missing.append(rel + " (HASH MISMATCH)")
if missing:
    for m in missing[:20]:
        print("[GATE] MANIFEST FAIL:", m)
    raise SystemExit(1)
print(f"[GATE] manifest OK ({count} files)")
PY

echo "[GATE] Running 42 test suites..."
GATE_SNAP=$(python3 -c 'import json;print(json.load(open("STANDALONE-MANIFEST.json"))["snapshot_sha256"][:16])')
GATE_PASS="${GATE_PASS:-single}"
LOGROOT="/tmp/temple-gate-logs/${GATE_SNAP}/${GATE_PASS}"
mkdir -p "$LOGROOT"
echo "[GATE] pass=$GATE_PASS snapshot=$GATE_SNAP logs=$LOGROOT"
fail=0
SUITES="${TEMPLE_GATE_SUITES:-test_sha256_vectors test_conformance test_self_model_chain test_autonomous test_adversarial test_state_digest test_llm_loop test_varoom_m5 test_vlm_agent test_heldout_verifier test_heldout_leak test_verifier_adversarial test_flapbat test_tictactoe test_say test_replay_log test_auto_loop test_sifta_stigmergy test_verify_chain test_handoff test_live_builder test_self_healing test_awareness_memory test_afteregypt test_gr_sprite test_hippocampus test_hippocampus_vision test_dd_sprite_scrollback test_ear_identity test_llm_decoupling test_audio test_homeostasis test_fault_recovery test_mouse test_msg test_gr3d test_trig test_doldoc_lk test_wait_prompt_race test_stigmergy_hardware test_presence_host test_voice_calibration}"
for t in $SUITES; do
    log="${LOGROOT}/${t}.log"
    rc=0
    python3 -m engine.$t >"$log" 2>&1 || rc=$?
    last_line="$(tail -n 1 "$log" 2>/dev/null || true)"
    if [ -n "${TEMPLE_GATE_INJECT_FAIL:-}" ] && [ "$t" = "$TEMPLE_GATE_INJECT_FAIL" ]; then
        echo "[GATE] FAIL  $t (injected, rc=$rc log=$log)"
        fail=1
    elif printf '%s\n' "$last_line" | grep -Fq 'ALL_PASS'; then
        echo "[GATE] PASS  $t"
    else
        echo "[GATE] FAIL  $t (rc=$rc log=$log)"
        (tail -5 "$log" 2>/dev/null | sed 's/^/[GATE]   /') || true
        fail=1
    fi
    kill_headless_qemu || true
    sleep 0.5
    clean_test_sockets || true
    sleep 2
done

echo "[GATE] Running golden sample verifier..."
if python3 -m engine.verify_chain --replay examples/sample_verified_run/replay.jsonl --scars examples/sample_verified_run/scars.jsonl --strict >/dev/null 2>&1; then
    echo "[GATE] PASS  sample_verified_run"
else
    echo "[GATE] FAIL  sample_verified_run"; fail=1
fi

if [ "$fail" = "1" ]; then
    # Snapshot failing pass evidence before any second pass can overwrite it.
    ARCHIVE="/tmp/temple-gate-archive/$(date -u +%Y%m%dT%H%M%SZ)-${GATE_SNAP}-pass${GATE_PASS}"
    mkdir -p "$ARCHIVE"
    cp -R "$LOGROOT" "$ARCHIVE/logs"
    echo "[GATE] archived failing logs: $ARCHIVE"
    # Keep only the last 5 archives for this manifest snapshot.
    ls -1dt /tmp/temple-gate-archive/*-"${GATE_SNAP}"-* 2>/dev/null | tail -n +6 | xargs -r rm -rf || true
    echo "[GATE] RESULT: FAILURES_PRESENT"
    exit 1
fi
echo "[GATE] RESULT: ALL_PASS"
