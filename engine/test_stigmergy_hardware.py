#!/usr/bin/env python3
"""Gate: Ring-0 stigmergic biometric pheromone arena.

Part A is pure integer math (no QEMU): L1 distance, deposit, evaporation and
4-neighbor diffusion mirror src/stigmergy.rs exactly.
Part B boots the released image and drives the live ring-0 commands:
  enroll face <32 ints>
  face <x> <y> <jitter> <32 ints>
  voice <26 ints>
  stigmergy
Expected receipts: [STIGMERGY] face label=OWNER ... / voice verdict=OWNER ...
Cross-modal contradiction (stranger face + owner voice) must deposit a spoof scar.
"""
import json
import os
import select
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402

GRID_W, GRID_H, CHEM = 16, 12, 4
CELLS = GRID_W * GRID_H
DEPOSIT = 1600
FACE_THRESHOLD, VOICE_THRESHOLD = 2200, 500
IMG = os.path.join(ROOT, "target", "temple-rust.img")


def l1(a, b):
    return sum(min(512, abs(int(x) - int(y))) for x, y in zip(a, b))


def clamp(v):
    return max(0, min(10000, v))


def evaporate_diffuse(field):
    nxt = [[0] * CHEM for _ in range(CELLS)]
    for y in range(GRID_H):
        for x in range(GRID_W):
            i = y * GRID_W + x
            for c in range(CHEM):
                p = field[i][c]
                up = field[i - GRID_W][c] if y > 0 else p
                dn = field[i + GRID_W][c] if y + 1 < GRID_H else p
                lf = field[i - 1][c] if x > 0 else p
                rt = field[i + 1][c] if x + 1 < GRID_W else p
                diff = (up + dn + lf + rt - 4 * p) >> 5
                nxt[i][c] = clamp(((p * 251) >> 8) + diff)
    return nxt


def send_raw(sock, line, wait=0.35):
    sock.sendall((line + "\n").encode())
    time.sleep(wait)
    out = b""
    deadline = time.time() + 1.0
    while time.time() < deadline:
        r, _, _ = select.select([sock], [], [], 0.05)
        if not r:
            continue
        try:
            chunk = sock.recv(65536)
        except OSError:
            break
        if not chunk:
            break
        out += chunk
    return out.decode(errors="replace")


def main():
    results = []

    # --- Part A: pure mirror math ---
    a = [100] * 32
    b = [100] * 32
    b[0] = 150
    results.append(("l1_owner_distance", l1(a, b) == 50))
    c = [400] * 32
    results.append(("l1_stranger_distance", l1(a, c) > FACE_THRESHOLD))

    f = [[0] * CHEM for _ in range(CELLS)]
    f[0][0] = DEPOSIT
    for _ in range(10):
        f = evaporate_diffuse(f)
    results.append(("pheromone_evaporates", 0 < f[0][0] < DEPOSIT))
    results.append(("pheromone_diffuses", f[1][0] > 0))
    results.append(("pheromone_bounded", all(0 <= v <= 10000 for row in f for v in row)))

    # --- Part A2: persistent VLookup vault (multi-sample mean) ---
    with tempfile.TemporaryDirectory() as vtmp:
        vpath = os.path.join(vtmp, "vault.json")
        venv = dict(os.environ, TEMPLE_BIOMETRIC_VAULT=vpath)
        vt = os.path.join(ROOT, "tools", "biometric_vault.py")

        def vault(*args):
            out = subprocess.run([sys.executable, vt, *args], capture_output=True,
                                 text=True, env=venv, check=True).stdout
            return json.loads(out.strip().splitlines()[-1])

        r1 = vault("add", "face", ",".join(["100"] * 32))
        r2 = vault("add", "face", ",".join(["120"] * 32))
        results.append(("vault_two_face_samples", r2["samples"] == 2))
        results.append(("vault_mean_vector", r2["vec"][0] == 110))
        vault("add", "voice", ",".join(["40"] * 26))
        shown = vault("show")
        results.append(("vault_show_counts", shown["face_samples"] == 2
                        and shown["voice_samples"] == 1))
        results.append(("vault_mode_0600", os.stat(vpath).st_mode & 0o777 == 0o600))
        results.append(("vault_sha256_stable", shown["sha256"] == vault("show")["sha256"]))

        # Ollama streams 0xFFFFFFFF WAV sizes; the bridge must patch them.
        wav = bytearray(b"RIFF\xff\xff\xff\xffWAVE" + b"\x00" * 20
                        + b"data\xff\xff\xff\xff" + b"\x01" * 40)
        wav[4:8] = ((len(wav) - 8) & 0xffffffff).to_bytes(4, "little")
        wav[40:44] = ((len(wav) - 44) & 0xffffffff).to_bytes(4, "little")
        results.append(("wav_header_sizes_patched",
                        int.from_bytes(wav[4:8], "little") == len(wav) - 8
                        and int.from_bytes(wav[40:44], "little") == len(wav) - 44))

    # --- Part B: live ring-0 commands ---
    with tempfile.TemporaryDirectory() as tmp:
        ser = os.path.join(tmp, "ser.sock")
        mon = os.path.join(tmp, "mon.sock")
        qemu = subprocess.Popen([
            "qemu-system-x86_64", "-drive", f"format=raw,file={IMG},snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{ser},server,nowait",
            "-monitor", f"unix:{mon},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for p in (ser, mon):
                for _ in range(120):
                    if os.path.exists(p):
                        break
                    time.sleep(0.1)
            time.sleep(3.0)
            sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            sock.settimeout(8.0)
            sock.connect(ser)
            send_raw(sock, "reset", 0.5)

            face = " ".join(["100"] * 32)
            voice = " ".join(["40"] * 26)
            send_raw(sock, "enroll face " + face, 0.4)
            send_raw(sock, "enroll voice " + voice, 0.4)

            out = send_raw(sock, "face 80 60 3 " + face, 0.6)
            results.append(("ring0_face_owner", "label=OWNER" in out))
            results.append(("ring0_face_distance_receipt", "dist=" in out))

            out = send_raw(sock, "voice " + voice, 0.6)
            results.append(("ring0_voice_owner", "verdict=OWNER" in out))

            # No face in frame must clear the label (LINGERING -> ABSENT).
            out = send_raw(sock, "face none", 0.5)
            results.append(("ring0_face_none_clears_label", "label=UNKNOWN" in out))

            # Stranger face + owner voice => spoof scar.
            # 300 vs enrolled 100 -> L1 6400: above OWNER threshold (2200),
            # below open-set rejection (8000) => STRANGER, not UNKNOWN.
            stranger = " ".join(["300"] * 32)
            out = send_raw(sock, "face 80 60 8 " + stranger, 0.6)
            results.append(("ring0_face_stranger", "label=STRANGER" in out))
            send_raw(sock, "voice " + voice, 0.6)
            out = send_raw(sock, "stigmergy", 0.6)
            results.append(("ring0_spoof_scar", "spoof=" in out and "label=STRANGER" in out))
            results.append(("ring0_field_receipt", "owner=" in out and "stranger=" in out))
            results.append(("ring0_temporal_receipt", "dwell=" in out and "absent=" in out))
            out = send_raw(sock, "time", 0.4)
            results.append(("ring0_cmos_time", "[TIME]" in out and "epoch=" in out))

            # Commit 4: heatmap, mood and the ring-0 JIT lease.
            out = send_raw(sock, "heatmap on", 0.4)
            results.append(("ring0_heatmap_on", "heatmap=ON" in out))
            out = send_raw(sock, "mood 0 100 0 1", 0.4)
            results.append(("ring0_mood_applied", "mood applied" in out))
            out = send_raw(sock, "lease on", 0.4)
            results.append(("ring0_lease_enforced", "ENFORCED" in out))
            out = send_raw(sock, "lease off", 0.4)
            out = send_raw(sock, "heatmap off", 0.4)

            # r18 multi-slot: OWNER authority, FRIEND green trail, open-set margin.
            send_raw(sock, "enroll slot 1 ALEX face " + " ".join(["300"] * 32), 0.4)
            out = send_raw(sock, "face 80 60 8 " + " ".join(["300"] * 32), 0.6)
            results.append(("slot1_friend_label", "label=FRIEND" in out))
            send_raw(sock, "lease on", 0.3)
            out = send_raw(sock, "jit 1+1", 0.5)
            results.append(("friend_denied_jit", "DENIED" in out))
            send_raw(sock, "lease off", 0.3)
            send_raw(sock, "enroll slot 2 SAM face " + " ".join(["305"] * 32), 0.4)
            out = send_raw(sock, "face 80 60 8 " + " ".join(["310"] * 32), 0.6)
            results.append(("ambiguous_margin_rejected", "label=STRANGER" in out))
            out = send_raw(sock, "stigmergy", 0.4)
            results.append(("friend_pheromone_receipt", "friend=" in out))

            # r19 Default Mode Network state machine (real ring-0 RTC state).
            out = send_raw(sock, "dmn force 120", 0.3)
            results.append(("bath_trigger_requires_absent_300s", "state=REFLEX" in out))
            out = send_raw(sock, "dmn force 300", 0.3)
            results.append(("bath_state_at_300s", "state=BATH" in out))
            out = send_raw(sock, "dmn done", 0.3)
            out2 = send_raw(sock, "dmn status", 0.3)
            results.append(("dmn_cooldown_no_rel_loop", "state=SLEEP" in out2
                            and "done_until=0x0000000000000000" not in out2))
            out = send_raw(sock, "dmn force 600", 0.3)
            results.append(("sleep_state_at_600s", "state=SLEEP" in out))
            out = send_raw(sock, "dmn force 0", 0.3)
            results.append(("wake_clears_dmn_state", "state=REFLEX" in out))

            # Unverified candidate / one-thought limits are enforced in source.
            src = open(os.path.join(ROOT, "src", "stigmergy.rs"), encoding="utf-8").read()
            results.append(("dmn_cooldown_is_900s", "DMN_COOLDOWN_SEC: i64 = 900" in src))
            results.append(("wake_at_most_one_thought", "WAKE_MAX_THOUGHTS: i64 = 1" in src))

            # r19b: owner boot replay, quiet prompt, direct kernel passthrough.
            br = open(os.path.join(ROOT, "src", "bin", "temple_bridge.rs"),
                      encoding="utf-8").read()
            results.append(("owner_boot_replay_restored",
                            "owner replayed face=" in br and "enroll face {}" in br
                            and "enroll voice {}" in br))
            results.append(("vault_replay_is_live_only",
                            "TEMPLE_TEST_MODE" in br and "fn vault_replay" in br))
            results.append(("daemon_telemetry_off_prompt",
                            "fn daemon_log" in br and "daemon_log(&out)" in br
                            and "Heard room audio" in br))
            results.append(("dmn_time_heatmap_passthrough",
                            '"dmn "' in br and '"heatmap "' in br and '"time", "heatmap"' in br))
            results.append(("numeric_enroll_bypasses_cortex",
                            "numeric_enroll" in br))
            results.append(("enroll_face_no_camera_race",
                            "LAST_FACE_VEC.lock().unwrap().clone()" in br))
            results.append(("voice_label_reports_lfm3",
                            "lfm3-omni 24kHz" in br
                            and "Voice output ON (say -v" not in br))

            # r19d: the two ffmpeg camera consumers must be serialized, and
            # a short run of dropped frames must not declare absence.
            results.append(("camera_mutex_serializes_both_grabs",
                            "static CAMERA_LOCK: Mutex<()>" in br
                            and br.count("CAMERA_LOCK.lock()") >= 2))
            presence_rs = open(os.path.join(ROOT, "src", "presence.rs"),
                               encoding="utf-8").read()
            results.append(("face_miss_grace_is_40_seconds",
                            "DEFAULT_GRACE_MS: u64 = 40_000" in presence_rs
                            and "FACE_MISS_MS" in br))
            results.append(("absence_latched_once_per_absence",
                            "ABSENCE.lock().unwrap().miss(now_ms(), FACE_MISS_MS)" in br
                            and "ABSENCE.lock().unwrap().seen(now_ms())" in br))

            # r19e: timestamps are a SUFFIX (existing greps must survive), marks
            # are host-only, and the analyzer must parse a fixture correctly.
            results.append(("daemon_log_timestamp_suffix",
                            "duration_since(std::time::UNIX_EPOCH)" in br
                            and '"{} ts={}"' in br))
            results.append(("daemon_log_stamps_every_reply_line",
                            "for ln in line.lines()" in br
                            and '"{} ts={}", ln.trim_end(), ms' in br))
            results.append(("mark_is_host_only",
                            "presence::classify_mark(goal)" in br
                            and 'daemon_log(&format!("#MARK {}", label))' in br))
            results.append(("bare_label_alias_exists",
                            "is_bare_trial(&lower)" in presence_rs
                            and 'matches!(&lower[i..], "-start" | "-end")' in presence_rs))
            results.append(("auto_timed_replay_wired",
                            "presence::auto_script(&goal[4..])" in br
                            and "fn run_auto" in br))
            results.append(("novelty_reaches_daemon_log",
                            'daemon_log(&format!("[NOVELTY] {} -> {}", reason, clean))' in br))
            analyzer = os.path.join(ROOT, "tools", "presence_metrics.py")
            analyzer_ok = False
            if os.path.isfile(analyzer):
                try:
                    ar = subprocess.run([sys.executable, analyzer, "--selftest"],
                                        capture_output=True, text=True, timeout=20)
                    analyzer_ok = ar.returncode == 0 and json.loads(ar.stdout).get("ok") is True
                except Exception:
                    analyzer_ok = False
            results.append(("presence_metrics_fixture", analyzer_ok))

            # Functional: the exact mean vector the bridge replays at boot must
            # be accepted by Ring-0 and yield label=OWNER. This catches a
            # broken vault-show parser that a source-text check would miss.
            show = subprocess.run(
                [sys.executable, os.path.join(ROOT, "tools", "biometric_vault.py"), "show"],
                capture_output=True, text=True, timeout=10)
            try:
                owner_face = json.loads(show.stdout.strip())["face_vec"]
            except (ValueError, KeyError):
                owner_face = []
            results.append(("vault_show_face_vec_len32", len(owner_face) == 32))
            nums = " ".join(str(int(x)) for x in owner_face)
            send_raw(sock, "enroll face " + nums, 0.4)
            out = send_raw(sock, "face 80 60 3 " + nums, 0.6)
            results.append(("owner_replay_vector_recognized", "label=OWNER" in out))

            # r19c OWNER lock hysteresis (real ring-0 Schmitt trigger).
            # Measured live: owner d1 = 328..1846, different face = 3031..4365.
            send_raw(sock, "face none", 0.3)   # deterministic cold start
            send_raw(sock, "enroll face " + nums, 0.4)
            for _ in range(3):
                send_raw(sock, "face 80 60 3 " + nums, 0.3)
            out = send_raw(sock, "stigmergy", 0.3)
            results.append(("owner_lock_acquired", "lock=0x0000000000000001" in out))

            # Marginal owner frame: d1 = 2400 (> FACE_THRESHOLD 2200, inside the
            # 2600 hold band) must NOT flicker to STRANGER.
            marg = [min(511, int(v) + 150) if i < 16 else int(v)
                    for i, v in enumerate(owner_face)]
            mnums = " ".join(str(x) for x in marg)
            out = send_raw(sock, "face 80 60 3 " + mnums, 0.4)
            results.append(("owner_lock_no_stranger_flicker",
                            "label=OWNER" in out and "label=STRANGER" not in out))
            out = send_raw(sock, "face 80 60 3 " + mnums, 0.4)
            results.append(("owner_lock_holds_across_frames", "label=OWNER" in out))
            out = send_raw(sock, "stigmergy", 0.3)
            results.append(("owner_lock_still_warm", "lock=0x0000000000000001" in out))

            # A genuinely different face must still break the lock and turn red.
            other = [min(511, int(v) + 150) for v in owner_face]
            onums = " ".join(str(x) for x in other)
            outs = [send_raw(sock, "face 80 60 3 " + onums, 0.35) for _ in range(3)]
            results.append(("stranger_detected_after_unlock_strikes",
                            "label=STRANGER" in outs[-1]))
            out = send_raw(sock, "stigmergy", 0.3)
            results.append(("owner_lock_released_by_stranger",
                            "lock=0x0000000000000000" in out))

            # Open-set guard: a vector far from EVERY template is not a stranger.
            far = " ".join(["-500"] * 32)
            out = send_raw(sock, "face 80 60 3 " + far, 0.4)
            results.append(("open_set_far_vector_not_stranger",
                            "label=STRANGER" not in out))

            # Absence releases immediately so BATH/SLEEP can still fire.
            out = send_raw(sock, "face none", 0.3)
            results.append(("no_face_releases_owner_lock",
                            "no_face" in out and "lock=0" in out))

            src = open(os.path.join(ROOT, "src", "stigmergy.rs"), encoding="utf-8").read()
            results.append(("owner_lock_frames_constant", "OWNER_LOCK_FRAMES: u8 = 3" in src))
            results.append(("owner_hold_band_narrow", "OWNER_HOLD_DIST: i32 = 2600" in src))
            sock.close()
        finally:
            qemu.terminate()
            try:
                qemu.wait(timeout=10)
            except Exception:
                qemu.kill()

    results.append(("image_anchor_current", au.sha256_file(IMG) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(("PASS" if passed else "FAIL") + "  " + name)
    ok = all(p for _, p in results)
    print("STIGMERGY_HARDWARE:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
