#!/usr/bin/env python3
"""Gate: ANTON-SIFTA Ring-0 stigmergic .scar pheromones + Proof-of-Swimming.

No kernel changes. Host-side only.
"""
import copy
import hashlib
import json
import math
import os
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402

OVERFLOW_CMD = "save pulse " + "host(0,0,0,0);" * 30 + "0"


def main() -> int:
    results = []

    # 1. Exorcist pre-gate
    ok1, _ = ss.exorcist_validate("save x host(4,0,0,0);host(0,10,10,14);0")
    ok2, _ = ss.exorcist_validate("save x host(4,0,0,0);{host(0,10,10,14);0")
    ok3, _ = ss.exorcist_validate("save x host(4,0,0,0);host(0,10,10,14);c=((x/16)^(y/16))&15;0")
    ok4, _ = ss.exorcist_validate("save x host(4,0,0,0);host(0,10,10,14);" + "+".join(["1"] * 20) + ";0")
    results.append(("exorcist_catches_unbalanced_and_xor_boilerplate",
                    ok1 and not ok2 and not ok3 and not ok4))

    # 2. Pheromone exponential decay
    scar = ss.ScarEcology.__new__(ss.ScarEcology)
    scar.scars = [{"scar_id": "test", "ts": time.time() - 24 * 3600,
                   "scent": {"potency": 0.999, "decay_lambda": 0.02888},
                   "stigmergy": {"status": "BLEEDING"}}]
    potency = scar._decayed_potency(scar.scars[0])
    results.append(("pheromone_exponential_decay", abs(potency - 0.5) < 0.01))

    # 3-5 require a live QEMU kernel
    with tempfile.TemporaryDirectory() as tmp:
        ser = os.path.join(tmp, "ser.sock")
        mon = os.path.join(tmp, "mon.sock")
        for p in (ser, mon):
            if os.path.exists(p):
                os.unlink(p)
        img = os.path.join(ROOT, "target", "temple-rust.img")
        qemu = subprocess.Popen([
            "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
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
            from engine import protocol as proto
            client = proto.TempleClient(ser, timeout=8.0)
            from engine import auto_loop as al
            from engine import replay_log as rl

            # Anchor to fresh reset
            client.sock.sendall(b"reset\n")
            time.sleep(0.4)
            # Get genesis crc
            frame = client.send(client.seq_counter(), "state")
            genesis = proto.state_fields(frame).get("state_crc", "")

            # Drop a bleeding scar manually (simulating JIT_ERR)
            eco = ss.ScarEcology(path=os.path.join(tmp, "scars.jsonl"))
            bad_cmd = OVERFLOW_CMD
            scar = eco.drop_scar("pulse", bad_cmd, "[JIT_ERR] slot overflow", genesis)
            results.append(("bleeding_scar_dropped", scar["stigmergy"]["status"] == "BLEEDING"
                            and eco._decayed_potency(scar) > 0.99))

            # Cooperative heal: send a valid short skill
            good_cmd = "save pulse host(4,0,0,0);host(0,40,40,14);0"
            client.sock.sendall((good_cmd + "\n").encode())
            time.sleep(0.5)
            frame2 = client.send(client.seq_counter(), "state")
            post_crc = proto.state_fields(frame2).get("state_crc", "")
            proof = eco.heal_scar(scar["scar_id"], good_cmd, genesis, post_crc, 1)
            results.append(("stigmergic_cooperative_heal", "HEALED" in proof or eco.all_scars()[0]["stigmergy"]["status"] == "HEALED"))

            # Verify proof signature
            results.append(("proof_of_swimming_verifies",
                            eco.verify_proof(proof, scar["scar_id"], genesis, good_cmd, post_crc)))

            # Tamper: flip a char in post_crc -> signature must fail
            bad_post = post_crc[:-1] + ("0" if post_crc[-1] != "0" else "1")
            results.append(("proof_tamper_rejected",
                            not eco.verify_proof(proof, scar["scar_id"], genesis, good_cmd, bad_post)))
        finally:
            qemu.terminate()
            try:
                qemu.wait(timeout=10)
            except Exception:
                qemu.kill()

    results.append(("kernel_image_unchanged",
                    au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("SIFTA_STIGMERGY_MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
