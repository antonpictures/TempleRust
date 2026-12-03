#!/usr/bin/env python3
"""Milestone 3 gate: SHA-256 kernel state fingerprint coverage + non-mutation.

No new COM1 commands are used. Mutations go through existing shell commands
(jit/patch/save/clear/reset/about) and existing protocol commands
(stage_*/bench/reset_scratch/promote/revert). Shell mutations are followed by
`clear` so the right-pane console cursor returns to its origin and does not
mask the component under test.
"""
import hashlib
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)

from engine import experiment as exp  # noqa: E402
from engine import protocol as proto  # noqa: E402

SOCK = "/tmp/temple-m3.sock"


def start_qemu():
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    img = os.path.join(ROOT, "target", "temple-rust.img")
    p = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        if os.path.exists(SOCK):
            break
        time.sleep(0.1)
    return p


def shell(client, line: str):
    client.sock.sendall(line.encode("ascii") + b"\n")
    time.sleep(0.15)


def digest(client) -> str:
    f = client.send(client.seq_counter(), "state")
    assert f is not None and f.get("status") == "OK" and f.get("type") == "STATE", f
    fields = proto.state_fields(f)
    assert fields.get("state_selfcheck") == "1", "kernel selfcheck failed (digest mutation)"
    value = fields.get("state_crc", "")
    assert len(value) == 16 and all(c in "0123456789abcdef" for c in value), value
    return value


def reset_scratch_digest(client) -> str:
    f = client.send(client.seq_counter(), "reset_scratch")
    assert f is not None and f.get("status") == "OK" and f.get("type") == "ACK", f
    fields = proto.state_fields(f)
    assert fields.get("scratch_zero") == "1" and fields.get("state_selfcheck") == "1", fields
    value = fields.get("state_crc", "")
    assert len(value) == 16, value
    return value


def main() -> int:
    results = []
    qemu = start_qemu()
    client = None
    try:
        client = proto.TempleClient(SOCK, timeout=30.0)

        # --- Non-mutation: repeated computation is stable, selfcheck=1 ---
        d0 = digest(client)
        d0b = digest(client)
        results.append(("digest_computation_does_not_mutate_state", d0 == d0b))
        results.append(("reset_scratch_digest_matches_state_digest", reset_scratch_digest(client) == d0))

        # --- SCRATCH (64-bit wire prefix of SHA-256) ---
        scratch_src = "host(9,1,42,0)"
        sha = hashlib.sha256(scratch_src.encode()).hexdigest()
        staged_before = digest(client)
        assert exp.stage(client, "m3_scratch", scratch_src, len(scratch_src), sha)
        results.append(("staging_slot_excluded_from_digest", digest(client) == staged_before))
        br = exp.bench(client, "m3_scratch", 1)
        assert br.valid and br.status == "OK" and br.runs_completed == 1, br.frame
        results.append(("scratch_write_breaks_sok_and_s0_s1", not br.state_ok and br.state_before != br.state_after))
        d_scratch = digest(client)
        results.append(("scratch_change_changes_digest", d_scratch != d0))
        results.append(("reset_scratch_restores_digest", reset_scratch_digest(client) == d0))

        # --- Console cursor only (about prints text; clear resets cursor to origin row) ---
        shell(client, "about")
        d_cursor = digest(client)
        results.append(("cursor_change_changes_digest", d_cursor != d0))
        shell(client, "clear")
        d_base = digest(client)
        results.append(("clear_changes_cursor_digest", d_base != d_cursor))
        shell(client, "clear")
        results.append(("clear_is_idempotent", digest(client) == d_base))

        # --- Skill registry + SKILL_PAGE (cursor neutralized by clear) ---
        shell(client, "save digsk 0")
        shell(client, "clear")
        d_skill = digest(client)
        results.append(("skill_change_changes_digest", d_skill != d_base))
        shell(client, "save digsk 0")
        shell(client, "clear")
        results.append(("identical_skill_change_is_deterministic", digest(client) == d_skill))
        shell(client, "save digsk 1")
        shell(client, "clear")
        results.append(("skill_byte_change_changes_digest", digest(client) != d_skill))

        # --- Persistent JIT slots + hook pointers (cursor neutralized by clear) ---
        shell(client, "patch frame 0")
        shell(client, "clear")
        d_frame0 = digest(client)
        results.append(("patch_frame_changes_digest", d_frame0 != d_base))
        shell(client, "patch frame 1")
        shell(client, "clear")
        d_frame1 = digest(client)
        results.append(("jit_page_byte_change_changes_digest", d_frame1 != d_frame0))
        shell(client, "reset")
        shell(client, "clear")
        d_hooknull = digest(client)
        results.append(("hook_pointer_change_changes_digest", d_hooknull != d_frame1))

        shell(client, "patch cmd 0")
        shell(client, "clear")
        d_cmd0 = digest(client)
        results.append(("patch_cmd_changes_digest", d_cmd0 != d_hooknull))
        shell(client, "reset")
        shell(client, "clear")
        results.append(("custom_cmd_pointer_change_changes_digest", digest(client) != d_cmd0))

        # --- slot_generation + active/prev slots (existing protocol commands) ---
        prom_src = "host(4,0,0,0);0"
        prom_sha = hashlib.sha256(prom_src.encode()).hexdigest()
        assert exp.stage(client, "m3prom", prom_src, len(prom_src), prom_sha)
        before_prom = digest(client)
        empty_sha = hashlib.sha256(b"").hexdigest()
        fp = client.send(client.seq_counter(), "promote", f"m3prom {prom_sha}")
        assert fp is not None and fp.get("status") == "OK", fp
        after_prom = digest(client)
        results.append(("promote_changes_generation_and_slots_digest", after_prom != before_prom))
        fr = client.send(client.seq_counter(), "revert", f"{prom_sha} {empty_sha}")
        assert fr is not None and fr.get("status") == "OK", fr
        results.append(("revert_changes_generation_and_slots_digest", digest(client) != after_prom))

        # --- Promotion boundary unchanged ---
        st = proto.state_fields(client.send(client.seq_counter(), "state"))
        results.append(("active_slot_is_cube_after_revert", st.get("active_name") == "cube"))

    finally:
        if client is not None:
            try:
                client.sock.close()
            except Exception:
                pass
        qemu.terminate()
        try:
            qemu.wait(timeout=10)
        except Exception:
            qemu.kill()

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("STATE_DIGEST_MILESTONE3:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
