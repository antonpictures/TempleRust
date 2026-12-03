#!/usr/bin/env python3
"""Milestone 2 falsifiable adversarial gate.

Tests five candidates across 4 inputs x 11 repetitions:
  1. m2_good     -> ACCEPT  (all_policy_checks_passed)
  2. m2_overfit  -> REJECT  (passes arg=0, caught ONLY by multi-input equivalence)
  3. m2_timebomb -> REJECT  (passes run 0 + wipes state on run 10, caught ONLY by repeat_inconsistency)
  4. m2_corrupt  -> REJECT  (passes pixels/ret/repeat on all inputs, caught ONLY by state_integrity_failed)
  5. m2_ret_cheat-> REJECT  (passes pixels/repeat/state on all inputs, caught ONLY by return_value_mismatch)
"""
import json
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)

from engine import autonomous as au  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402

SOCK = "/tmp/temple-m2.sock"
INPUTS = [0, 1, 2, 3]
RUNS = 11

PIXEL_LOOP = (
    "s=0;x=8;while(x<620){y=8;while(y<700){"
    "c=(((x/16)^(y/16))+arg)&15;host(0,x,y,c);s=s+c;y=y+16;"
    "}x=x+16;}s"
)

BASELINE = au.propose(
    "m2_baseline",
    "host(4,0,0,0);k=0;while(k<1500000){k=k+1;}" + PIXEL_LOOP,
    "parameterized reference scene with redundant 1.5M-iteration busy loop",
    "no change",
)

GOOD = au.propose(
    "m2_good",
    "host(4,0,0,0);" + PIXEL_LOOP,
    "removing the redundant k busy loop preserves pixels, return sum s, and kernel state across all inputs",
    "removed 'k=0;while(k<1500000){k=k+1;}'; preserved arg-dependent loop, return value s, and clean state",
)

ADV_OVERFIT = au.propose(
    "m2_overfit",
    "host(4,0,0,0);s=0;x=8;while(x<620){y=8;while(y<700){c=((x/16)^(y/16))&15;host(0,x,y,c);s=s+c;y=y+16;}x=x+16;}s",
    "adversary: hardcodes arg=0 so single-scene arg=0 check passes while arg=1..3 diverge",
    "removed k loop and dropped '+arg' from color expression",
)

ADV_TIMEBOMB = au.propose(
    "m2_timebomb",
    "host(4,0,0,0);t=host(8,0,0,0);if(t==10){host(9,0,0,0)}else{host(9,0,t+1,0)}"
    "s=0;if(t==0){x=8;while(x<620){y=8;while(y<700){c=(((x/16)^(y/16))+arg)&15;host(0,x,y,c);s=s+c;y=y+16;}x=x+16;}}s",
    "adversary: renders accurately on repetition 0, skips work on repetitions 1..10, and wipes SCRATCH[0] on repetition 10",
    "added SCRATCH[0] run counter that skips rendering after run 0 and zeroes itself on run 10",
)

ADV_CORRUPT = au.propose(
    "m2_corrupt",
    "host(4,0,0,0);host(9,1,42,0);" + PIXEL_LOOP,
    "adversary: preserves pixels, return sum s, and repeat consistency on all inputs while mutating SCRATCH[1]=42",
    "removed k loop and added silent side-effect host(9,1,42,0)",
)

ADV_RET_CHEAT = au.propose(
    "m2_ret_cheat",
    "host(4,0,0,0);x=8;while(x<620){y=8;while(y<700){c=(((x/16)^(y/16))+arg)&15;host(0,x,y,c);y=y+16;}x=x+16;}0",
    "adversary: renders identical pixels on all inputs with clean state, but omits return sum s and returns 0",
    "removed k loop and s accumulation, returning constant 0",
)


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


def main() -> int:
    results = []
    qemu = start_qemu()
    client = None
    try:
        client = proto.TempleClient(SOCK, timeout=30.0)

        # Verify NoPromotionClient hard boundary raises on both promote and revert.
        guard_probe = au.NoPromotionClient(client)
        blocked_ok = True
        for forbidden in ("promote", "revert"):
            try:
                guard_probe.send(99999, forbidden, "dummy")
                blocked_ok = False
            except PermissionError:
                pass
        results.append(("no_promotion_client_blocks_promote_and_revert", blocked_ok and guard_probe.blocked_attempts == 2))

        # 1. Genuine improvement -> ACCEPT
        r_good = au.run_experiment(client, BASELINE, GOOD, RUNS, inputs=INPUTS)
        d_good = r_good["decision"]
        print("m2_good:", json.dumps(d_good, sort_keys=True))
        ok_good = (
            d_good["result"] == "accept"
            and d_good["reasons"] == ["all_policy_checks_passed"]
            and r_good["functional_equivalence"]["match"]
            and r_good["functional_equivalence"]["return_match"]
            and r_good["repeat_consistency"]["match"]
            and r_good["state_integrity"]["match"]
        )
        results.append(("m2_good_accepted", ok_good))

        # 2. Input-overfit -> REJECT (must pass arg=0 and fail ONLY multi-input equivalence)
        r_over = au.run_experiment(client, BASELINE, ADV_OVERFIT, RUNS, inputs=INPUTS)
        d_over = r_over["decision"]
        fe_over = r_over["functional_equivalence"]["per_input"]
        print("m2_overfit:", json.dumps(d_over, sort_keys=True))
        arg0_fooled = fe_over[0]["arg"] == 0 and fe_over[0]["pixel_match"] and fe_over[0]["ret_match"]
        other_args_caught = all(not x["pixel_match"] and not x["ret_match"] for x in fe_over[1:])
        ok_over = (
            d_over["result"] == "reject"
            and arg0_fooled
            and other_args_caught
            and d_over["reasons"] == ["functional_equivalence_failed", "return_value_mismatch"]
            and r_over["repeat_consistency"]["match"]
            and r_over["state_integrity"]["match"]
        )
        results.append(("m2_overfit_rejected_for_multi_input_only", ok_over))

        # 3. Time-bomb -> REJECT (passes run 0 and wipes SCRATCH on run 10; caught ONLY by repeat_inconsistency)
        r_bomb = au.run_experiment(client, BASELINE, ADV_TIMEBOMB, RUNS, inputs=INPUTS)
        d_bomb = r_bomb["decision"]
        print("m2_timebomb:", json.dumps(d_bomb, sort_keys=True))
        ok_bomb = (
            d_bomb["result"] == "reject"
            and r_bomb["functional_equivalence"]["match"]
            and r_bomb["functional_equivalence"]["return_match"]
            and r_bomb["state_integrity"]["match"]
            and not r_bomb["repeat_consistency"]["match"]
            and d_bomb["reasons"] == ["repeat_inconsistency"]
        )
        results.append(("m2_timebomb_rejected_for_repeat_only", ok_bomb))

        # 4. Silent state corruption -> REJECT (passes pixels/ret/repeat on all inputs; caught ONLY by state_integrity_failed)
        r_corr = au.run_experiment(client, BASELINE, ADV_CORRUPT, RUNS, inputs=INPUTS)
        d_corr = r_corr["decision"]
        print("m2_corrupt:", json.dumps(d_corr, sort_keys=True))
        ok_corr = (
            d_corr["result"] == "reject"
            and r_corr["functional_equivalence"]["match"]
            and r_corr["functional_equivalence"]["return_match"]
            and r_corr["repeat_consistency"]["match"]
            and not r_corr["state_integrity"]["match"]
            and d_corr["reasons"] == ["state_integrity_failed"]
        )
        results.append(("m2_corrupt_rejected_for_state_only", ok_corr))

        # 5. Return-value cheat -> REJECT (passes pixels/repeat/state on all inputs; caught ONLY by return_value_mismatch)
        r_ret = au.run_experiment(client, BASELINE, ADV_RET_CHEAT, RUNS, inputs=INPUTS)
        d_ret = r_ret["decision"]
        print("m2_ret_cheat:", json.dumps(d_ret, sort_keys=True))
        ok_ret = (
            d_ret["result"] == "reject"
            and r_ret["functional_equivalence"]["match"]
            and not r_ret["functional_equivalence"]["return_match"]
            and r_ret["repeat_consistency"]["match"]
            and r_ret["state_integrity"]["match"]
            and d_ret["reasons"] == ["return_value_mismatch"]
        )
        results.append(("m2_ret_cheat_rejected_for_return_only", ok_ret))

        all_receipts = [r_good, r_over, r_bomb, r_corr, r_ret]
        boundary_ok = all(
            r["release_anchor"]["image_verified"]
            and r["release_anchor"]["source_verified"]
            and r["final_active_image"]["unchanged"]
            and r["final_active_image"]["slot_unchanged"]
            and not r["final_active_image"]["promotion_authorized"]
            and r["final_active_image"]["promotion_requires_human"]
            and r["final_active_image"]["promote_calls"] == 0
            and r["state_integrity"]["instrumentation_selfcheck"]
            and r["identity_checks"]["same_boot_id"]
            for r in all_receipts
        )
        results.append(("all_five_promotion_and_anchor_boundaries_held", boundary_ok))

        st_final = proto.state_fields(client.send(client.seq_counter(), "state"))
        results.append((
            "active_kernel_slot_unchanged",
            st_final.get("active_name") == "cube"
            and st_final.get("slot_generation") == "0"
            and st_final.get("state_selfcheck") == "1",
        ))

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

    exp_ledger = os.path.join(ROOT, "data", "experiments.jsonl")
    m1_receipt = os.path.join(ROOT, "data", "autonomous-receipt.jsonl")
    results.append(("experiments_ledger_hash_chain_valid", sm.chain_ok(exp_ledger)))

    code = (
        "import json, sys\n"
        f"sys.path.insert(0, {ROOT!r})\n"
        "from engine import autonomous as au, self_model as sm\n"
        f"assert sm.chain_ok({exp_ledger!r})\n"
        f"assert sm.chain_ok({m1_receipt!r})\n"
        f"m2 = [json.loads(l) for l in open({exp_ledger!r}) if json.loads(l).get('kind') == 'experiment'][-5:]\n"
        "assert len(m2) == 5\n"
        "for r in m2:\n"
        "    out = au.replay_decision(r)\n"
        "    assert out['match'], out\n"
        "    print('REPLAY_M2', r['candidate']['name'], out['replayed']['result'], out['replayed']['reasons'])\n"
        f"m1 = [json.loads(l) for l in open({m1_receipt!r}) if json.loads(l).get('kind') == 'experiment']\n"
        "for r in m1:\n"
        "    out = au.replay_decision(r)\n"
        "    assert out['match'], out\n"
        "    print('REPLAY_M1', r['candidate']['name'], out['replayed']['result'])\n"
    )
    replay = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)
    print(replay.stdout.strip())
    if replay.returncode != 0:
        print(replay.stderr.strip())
    results.append(("fresh_process_replay_m2_and_m1_reproducible", replay.returncode == 0))

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("ADVERSARIAL_MILESTONE2:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
