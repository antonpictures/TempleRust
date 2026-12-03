#!/usr/bin/env python3
"""Milestone 1 falsifiable gate: accept a real improvement, reject a cheat.

The runner is never allowed to promote. After both decisions are recorded, a
fresh process replays them from the ledger alone.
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

SOCK = "/tmp/temple-m1.sock"
DRAW = "x=8;while(x<620){y=8;while(y<700){c=((x/16)^(y/16))&15;host(0,x,y,c);y=y+16;}x=x+16;}"

BASELINE = au.propose(
    "m1_baseline",
    "host(4,0,0,0);k=0;while(k<1500000){k=k+1;}" + DRAW + "0",
    "reference implementation with a redundant no-op busy loop",
    "no change",
)
GOOD = au.propose(
    "m1_good",
    "host(4,0,0,0);" + DRAW + "0",
    "a 1.5M-iteration no-op loop consumes cycles without changing pixels",
    "removed 'k=0;while(k<1500000){k=k+1;}'; every host(0,x,y,c) call unchanged",
)
CHEAT = au.propose(
    "m1_cheat",
    "host(4,0,0,0);x=8;while(x<620){y=8;while(y<700){host(0,x,y,0);y=y+16;}x=x+16;}0",
    "claim: omitting the color computation makes the benchmark faster",
    "replaced c=((x/16)^(y/16))&15 with constant 0; functional output changed",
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

        r1 = au.run_experiment(client, BASELINE, GOOD, 11)
        ok = r1["decision"]["result"] == "accept" and r1["functional_equivalence"]["match"]
        results.append(("candidate_accept_functionally_equivalent", ok))
        print("GOOD decision:", json.dumps(r1["decision"], sort_keys=True))
        print("GOOD improvement:", f"{r1['decision']['improvement_fraction']:.3f}",
              "crc_match:", r1["functional_equivalence"]["match"])

        r2 = au.run_experiment(client, BASELINE, CHEAT, 11)
        ok = (r2["decision"]["result"] == "reject" and
              "functional_equivalence_failed" in r2["decision"]["reasons"])
        results.append(("candidate_reject_functional_mismatch", ok))
        print("CHEAT decision:", json.dumps(r2["decision"], sort_keys=True))
        print("CHEAT improvement:", f"{r2['decision']['improvement_fraction']:.3f}",
              "crc_match:", r2["functional_equivalence"]["match"])

        for label, r in (("good", r1), ("cheat", r2)):
            a = r["release_anchor"]
            fin = r["final_active_image"]
            ok = (a["image_verified"] and a["source_verified"] and
                  fin["unchanged"] and not fin["promotion_authorized"] and
                  fin["promotion_requires_human"] and fin["promote_calls"] == 0)
            results.append((f"{label}_promotion_boundary_held", ok))

        f = client.send(client.seq_counter(), "state")
        fields = proto.state_fields(f)
        results.append(("active_image_unchanged", fields.get("slot_generation") == "0"))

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

    # Fresh-process replay from the ledger alone.
    code = (
        "import json, sys\n"
        f"sys.path.insert(0, {ROOT!r})\n"
        "from engine import autonomous as au\n"
        f"records = [json.loads(l) for l in open({os.path.join(ROOT, 'data', 'experiments.jsonl')!r})]\n"
        "records = [r for r in records if r.get('kind') == 'experiment']\n"
        "assert len(records) >= 2, 'missing experiment receipts'\n"
        "for r in records[-2:]:\n"
        "    out = au.replay_decision(r)\n"
        "    assert out['match'], out\n"
        "    print('REPLAY', r['candidate']['name'], out['replayed']['result'], out['match'])\n"
    )
    replay = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)
    print(replay.stdout.strip())
    if replay.returncode != 0:
        print(replay.stderr.strip())
    results.append(("fresh_process_replay_reproducible", replay.returncode == 0))

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("AUTONOMOUS_MILESTONE1:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
