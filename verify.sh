#!/usr/bin/env bash
# TempleRust release gate: test suites + manifest SHA-256 + image hash.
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

# Pre-flight: a live bridge writes to the same vault we are about to check for
# hermeticity. Failing here gives an intelligible cause instead of a confusing
# "vault changed" at the end of 42 suites. We never kill it -- the operator owns it.
if pgrep -f 'temple_bridge' >/dev/null 2>&1; then
    echo "[GATE] gate requires a quiet machine: live bridge detected"
    exit 1
fi

# Hermeticity: no suite may mutate the operator's live biometric vault.
# r20's `enroll voice` writes up to three chunks, so a rig that forgets the
# TEMPLE_BIOMETRIC_VAULT/HOME overrides is caught byte-for-byte.
# Fail CLOSED: a missing hasher must never look like "unchanged" -- `awk`
# masks a failed hasher in a pipeline, so validate the digest itself.
if [ -z "${HOME:-}" ]; then
    echo "[GATE] FAIL HOME is unset; cannot verify vault hermeticity"
    exit 1
fi
VAULT_FILE="$HOME/.sifta-logs/biometric_vault.json"
vault_sha() {
    if [ ! -f "$VAULT_FILE" ]; then echo ABSENT; return 0; fi
    local h=""
    if command -v sha256sum >/dev/null 2>&1; then
        h=$(sha256sum "$VAULT_FILE" 2>/dev/null | awk '{print $1}')
    elif command -v shasum >/dev/null 2>&1; then
        h=$(shasum -a 256 "$VAULT_FILE" 2>/dev/null | awk '{print $1}')
    else
        echo NO_HASHER; return 1
    fi
    if printf '%s' "$h" | grep -Eq '^[0-9a-fA-F]{64}$'; then
        echo "$h"; return 0
    fi
    echo NO_HASHER; return 1
}
VAULT_BEFORE=$(vault_sha) || VAULT_BEFORE=NO_HASHER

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
IMG_SHA="fb25e0b5c913da3b2219a5d30ebb26ad6cd9e4a99d0aa85d0790910993d5ef01"
IMG="target/temple-rust.img"

echo "[GATE] Checking kernel image hash..."
test -f "$IMG" || { echo "[GATE] missing $IMG"; exit 1; }
actual=$(shasum -a 256 "$IMG" | awk '{print $1}')
test "$actual" = "$IMG_SHA" || { echo "[GATE] image hash mismatch: $actual != $IMG_SHA"; exit 1; }
echo "[GATE] image OK ($IMG_SHA)"

echo "[GATE] Checking standalone manifest..."
MANIFEST_FAIL=0
MANIFEST_COUNT=0
while IFS=$'\t' read -r rel h; do
    [ -z "$rel" ] && continue
    MANIFEST_COUNT=$((MANIFEST_COUNT+1))
    if [ ! -f "$rel" ]; then
        echo "[GATE] MANIFEST FAIL: $rel"
        MANIFEST_FAIL=$((MANIFEST_FAIL+1))
        continue
    fi
    actual=$(shasum -a 256 "$rel" | awk '{print $1}')
    if [ "$actual" != "$h" ]; then
        echo "[GATE] MANIFEST FAIL: $rel (HASH MISMATCH)"
        MANIFEST_FAIL=$((MANIFEST_FAIL+1))
    fi
done < <(sed -n '/"files": {/,/^  }/p' STANDALONE-MANIFEST.json \
         | grep -E '^    "' \
         | sed -E 's/^    "([^"]+)": "([0-9a-f]{64})",?$/\1\t\2/')
if [ "$MANIFEST_FAIL" != "0" ]; then
    exit 1
fi
echo "[GATE] manifest OK (${MANIFEST_COUNT} files)"

GATE_SNAP=$(grep -o '"snapshot_sha256": "[0-9a-f]*"' STANDALONE-MANIFEST.json | head -1 | cut -d'"' -f4 | cut -c1-16)
GATE_PASS="${GATE_PASS:-single}"
LOGROOT="/tmp/temple-gate-logs/${GATE_SNAP}/${GATE_PASS}"
mkdir -p "$LOGROOT"
echo "[GATE] pass=$GATE_PASS snapshot=$GATE_SNAP logs=$LOGROOT"
fail=0

echo "[GATE] Running Rust gate harness (gate-tests)..."
if (cd gate-tests && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}" cargo test --offline >"$LOGROOT/gate-tests.log" 2>&1); then
    echo "[GATE] PASS  gate-tests"
else
    echo "[GATE] FAIL  gate-tests (log=$LOGROOT/gate-tests.log)"
    tail -20 "$LOGROOT/gate-tests.log" | sed 's/^/[GATE]   /' || true
    fail=1
fi

VAULT_AFTER=$(vault_sha) || VAULT_AFTER=NO_HASHER
if [ "$VAULT_BEFORE" = "NO_HASHER" ] || [ "$VAULT_AFTER" = "NO_HASHER" ]; then
    echo "[GATE] FAIL cannot verify vault hermeticity - no usable SHA-256 tool"
    fail=1
elif [ "$VAULT_BEFORE" != "$VAULT_AFTER" ]; then
    echo "[GATE] FAIL live biometric vault changed: $VAULT_BEFORE -> $VAULT_AFTER"
    fail=1
else
    echo "[GATE] live vault unchanged ($VAULT_AFTER)"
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
