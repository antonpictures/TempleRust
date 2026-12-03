#!/usr/bin/env python3
"""TempleRust COM1 end-to-end conformance gates against live headless QEMU."""
import hashlib
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)

from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402
from engine import policy as pol  # noqa: E402
from engine import experiment as exp  # noqa: E402

QEMU_IMG = os.path.join(ROOT, "target", "temple-rust.img")
SOCK = "/tmp/temple-test.sock"
EVENTS = os.path.join(ROOT, "data", "events.jsonl")

WAVES = {
    "wave_v1": "host(4,0,0,0);x=8;while(x<620){y=8;while(y<700){c=((x/16)^(y/16))&15;host(0,x,y,c);y=y+16;}x=x+16;}0",
    "wave_v2": "n=0;while(n<60000){n=n+1;}n",
    "oob_safe": "a=host(99,1,2,3);b=host(-1,1,2,3);a+b+arg",
    "slow_t10": "k=0;while(k<5000000){k=k+1;}k",
}


def start_qemu():
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    p = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={QEMU_IMG},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        if os.path.exists(SOCK):
            break
        time.sleep(0.1)
    return p


def stop_qemu(p):
    p.terminate()
    try:
        p.wait(timeout=10)
    except Exception:
        p.kill()


def sha256_hex(s: str) -> str:
    return hashlib.sha256(s.encode()).hexdigest()


def stage(client, name: str, source: str) -> bool:
    return exp.stage(client, name, source, len(source), sha256_hex(source))


def main() -> int:
    results = []
    qemu = start_qemu()
    client = None
    try:
        client = proto.TempleClient(SOCK, timeout=15.0)

        # ---- Gate 1: state frame is valid + carries required keys + selfcheck ----
        seq = client.seq_counter()
        f = client.send(seq, "state")
        assert f is not None, "gate1: state frame was None (CRC/parse fail)"
        assert f["status"] == "OK" and f["type"] == "STATE"
        flds = proto.state_fields(f)
        for k in ("kernel_version", "boot_id", "tick", "framebuffer_crc", "slot_generation", "state_crc", "state_selfcheck"):
            assert k in flds, f"gate1: state missing key {k}"
        assert flds["active_name"] == "cube", f"gate1: unexpected active_name={flds.get('active_name')}"
        assert flds["active_hash"] == sha256_hex("")[:16], f"gate1: unexpected active_hash={flds.get('active_hash')}"
        assert flds["slot_generation"] == "0", f"gate1: slot_generation={flds.get('slot_generation')}"
        assert flds["state_selfcheck"] == "1", "gate1: state_crc selfcheck mutated state"
        boot_id_0 = flds["boot_id"]
        results.append(("gate_1_state_frame_valid", True))

        # ---- Gate 2: sequence echo / monotonic + boot_id stability ----
        seq = client.seq_counter()
        f2 = client.send(seq, "state")
        assert f2 is not None and f2["seq"] == seq, "gate2: seq echo mismatch"
        flds2 = proto.state_fields(f2)
        assert flds2["boot_id"] == boot_id_0 and boot_id_0 != "0" * 16, (
            f"gate1b: unstable boot_id {boot_id_0} vs {flds2.get('boot_id')}"
        )
        results.append(("gate_1b_boot_id_stable", True))
        results.append(("gate_2_sequence_echo", True))

        # ---- Gate 3: malformed @TR1 line is ignored, session survives ----
        client.sock.sendall(b"@TR1 9999 BOGUS\n")
        time.sleep(0.5)
        seq = client.seq_counter()
        f3 = client.send(seq, "state")
        assert f3 is not None and f3["seq"] == seq, "gate3: session broken by malformed frame"
        results.append(("gate_3_malformed_ignored", True))

        # ---- Gate 4: bench bounds + out-of-bounds host() safety ----
        assert stage(client, "oob_safe", WAVES["oob_safe"])
        roob = exp.bench(client, "oob_safe", 3, arg=17)
        assert roob.valid and roob.status == "OK" and roob.ret == 17 and roob.state_ok, (
            f"gate4: oob_safe failed: {roob.frame}"
        )
        assert stage(client, "wave_v1", WAVES["wave_v1"])
        seq = client.seq_counter()
        fbad = client.send(seq, "bench", "wave_v1 0")
        assert fbad is not None and fbad.get("status") == "ERR", "gate4: bench n=0 must ERR"
        seq = client.seq_counter()
        fbad2 = client.send(seq, "bench", "wave_v1 102")
        assert fbad2 is not None and fbad2.get("status") == "ERR", "gate4: bench n=102 must ERR"
        seq = client.seq_counter()
        fok = client.send(seq, "bench", "wave_v1 11")
        assert fok is not None and fok.get("status") == "OK", "gate4: bench n=11 must OK"
        results.append(("gate_4_bench_bounds", True))

        # ---- Gate 4b/4c: oversized results (n=21 and n=22) return explicit error, never panic ----
        seq = client.seq_counter()
        fbig = client.send(seq, "bench", "wave_v1 21")
        assert fbig is not None and fbig.get("status") == "ERR", "gate4b: bench n=21 must ERR"
        assert fbig.get("payload") == "code=FRAME_TOO_LONG", f"gate4b: wrong error code: {fbig}"
        results.append(("gate_4b_frame_too_long_explicit", True))

        seq = client.seq_counter()
        fbig22 = client.send(seq, "bench", "wave_v1 22")
        assert fbig22 is not None and fbig22.get("status") == "ERR", "gate4c: bench n=22 must ERR"
        assert fbig22.get("payload") == "code=FRAME_TOO_LONG", f"gate4c: wrong error code: {fbig22}"
        results.append(("gate_4c_bench_22_no_panic", True))

        # ---- Gate 5: stage + bench roundtrip + exact name match ----
        assert stage(client, "wave_v2", WAVES["wave_v2"])
        seq = client.seq_counter()
        fprefix = client.send(seq, "bench", "wave 11")
        assert fprefix is not None and fprefix.get("status") == "ERR" and fprefix.get("payload") == "code=NO_STAGED", (
            f"gate5: prefix name 'wave' matched 'wave_v2': {fprefix}"
        )
        fb = exp.bench(client, "wave_v2", 11)
        assert fb.valid and fb.status == "OK" and fb.type == "BENCH"
        assert fb.runs_completed == 11, f"gate5: runs_completed={fb.runs_completed}"
        assert len(fb.cycles) == 11, f"gate5: cycles len={len(fb.cycles)}"
        assert fb.framebuffer_crc and fb.framebuffer_crc != "-", "gate5: no framebuffer_crc"
        assert fb.fields.get("hash", "").lower() == sha256_hex(WAVES["wave_v2"]), "gate5: bench hash mismatch"
        assert fb.ret == 60000 and fb.crc_mismatches == 0 and fb.ret_mismatches == 0 and fb.state_ok
        assert fb.boot_id == boot_id_0
        results.append(("gate_5_stage_bench_roundtrip", True))

        # ---- Gate 5b: corrupted stage_data (SHA mismatch) fails stage_commit ----
        good_src = WAVES["wave_v2"]
        bad_hex = ("ff" + good_src.encode().hex()[2:])
        f_sb = client.send(client.seq_counter(), "stage_begin", f"corrupt_1 {len(good_src)} {sha256_hex(good_src)}")
        assert f_sb is not None and f_sb.get("status") == "OK"
        f_sd = client.send(client.seq_counter(), "stage_data", f"corrupt_1 0 {bad_hex}")
        assert f_sd is not None and f_sd.get("status") == "OK"
        f_sc = client.send(client.seq_counter(), "stage_commit", "corrupt_1")
        assert f_sc is not None and f_sc.get("status") == "ERR" and f_sc.get("payload") == "code=STAGE_FAIL", (
            f"gate5b: corrupted stage_commit succeeded: {f_sc}"
        )
        results.append(("gate_5b_corrupt_stage_rejected", True))

        # ---- Gate 6: baseline bench + promotion policy decision ----
        assert stage(client, "wave_v1", WAVES["wave_v1"])
        fb1 = exp.bench(client, "wave_v1", 11)
        assert fb1.valid and fb1.status == "OK"
        dec = pol.decide(fb1.cycles, fb.cycles, True, fb.failures, 11, 11)
        assert dec["result"] == "accept", f"gate6: policy rejected candidate: {dec}"
        results.append(("gate_6_promote_policy_accept", True))

        # ---- Gate 7: promote bad-hash -> ERR ; good-hash -> OK + real STATE fields ----
        seq = client.seq_counter()
        fpm = client.send(seq, "promote", f"wave_v1 {'0' * 64}")
        assert fpm is not None and fpm.get("status") == "ERR", "gate7: promote w/ bad sha must ERR"
        seq = client.seq_counter()
        fpr = client.send(seq, "promote", f"wave_v1 {sha256_hex(WAVES['wave_v1'])}")
        assert fpr is not None and fpr.get("status") == "OK", f"gate7: promote good failed: {fpr}"
        st_prom = proto.state_fields(client.send(client.seq_counter(), "state"))
        assert st_prom["active_name"] == "wave_v1", f"gate7: active_name={st_prom.get('active_name')}"
        assert st_prom["active_hash"] == sha256_hex(WAVES["wave_v1"])[:16]
        assert st_prom["prev_name"] == "cube"
        assert st_prom["slot_generation"] == "1", f"gate7: slot_generation={st_prom.get('slot_generation')}"
        results.append(("gate_7_promote_flow", True))

        # ---- Gate 8: revert O(1) (prev slot holds former active after promote) ----
        seq = client.seq_counter()
        frev = client.send(seq, "revert", f"{sha256_hex(WAVES['wave_v1'])} {sha256_hex('')}")
        assert frev is not None and frev.get("status") == "OK", f"gate8: revert failed: {frev}"
        st_rev = proto.state_fields(client.send(client.seq_counter(), "state"))
        assert st_rev["active_name"] == "cube", f"gate8: active_name={st_rev.get('active_name')}"
        assert st_rev["prev_name"] == "wave_v1", f"gate8: prev_name={st_rev.get('prev_name')}"
        assert st_rev["slot_generation"] == "2", f"gate8: slot_generation={st_rev.get('slot_generation')}"
        results.append(("gate_8_revert_o1", True))

        # ---- Gate 9: events.jsonl hash chain ----
        os.makedirs(os.path.dirname(EVENTS), exist_ok=True)
        ev = {"event_id": "conformance-gate9", "kind": "conformance", "gate": 9}
        sm.append_event(EVENTS, ev)
        assert sm.chain_ok(EVENTS), "gate9: events.jsonl hash chain broken"
        results.append(("gate_9_events_hash_chain", True))

        # ---- Gate 10: real in-flight timeout on active client -> state reconcile ----
        assert stage(client, "slow_t10", WAVES["slow_t10"])
        client.set_timeout(0.2)
        timed_out = False
        try:
            client.send(client.seq_counter(), "bench", "slow_t10 50")
            raise AssertionError("gate10: bench should have timed out")
        except TimeoutError:
            timed_out = True
        finally:
            client.set_timeout(15.0)
        assert timed_out, "gate10: no timeout observed"
        results.append(("gate_10_timeout_reconcile", True))

        seq = client.seq_counter()
        f10 = client.send(seq, "state")
        assert f10 is not None and f10.get("status") == "OK" and f10.get("seq") == seq, (
            f"gate10b: reconcile state failed: {f10}"
        )
        assert client.stale_frames >= 1, "gate10b: expected stale timed-out frame to be discarded"
        assert proto.state_fields(f10)["boot_id"] == boot_id_0
        results.append(("gate_10b_timeout_reconcile_state_ok", True))

    finally:
        if client is not None:
            try:
                client.sock.close()
            except Exception:
                pass
        stop_qemu(qemu)

    ok = True
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
        if not passed:
            ok = False
    print("CONFORMANCE:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
