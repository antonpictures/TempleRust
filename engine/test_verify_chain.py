#!/usr/bin/env python3
"""Gate: standalone chain verifier detects tampering, forgeries, and bad causality."""
import copy
import json
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import replay_log as rl  # noqa: E402
from engine import sifta_scar as ss  # noqa: E402
from engine import verify_chain as vc  # noqa: E402


def write_jsonl(path, rows):
    with open(path, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps(r) + "\n")


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        rp = os.path.join(tmp, "r.jsonl")
        sp = os.path.join(tmp, "s.jsonl")

        r1 = {"seq": 1, "command": "save a host(4,0,0,0);host(0,4,4,14);0",
              "pre": "a" * 16, "post": "b" * 16, "prev": "a" * 16, "hash": ""}
        r1["hash"] = rl.receipt_hash(r1)
        r2 = {"seq": 2, "command": "exec a", "pre": "b" * 16, "post": "c" * 16,
              "prev": r1["hash"], "hash": ""}
        r2["hash"] = rl.receipt_hash(r2)
        write_jsonl(rp, [r1, r2])

        rows, errs = vc.load_jsonl(rp, "replay")
        ok, frames, errs = vc.verify_replay(rows, errs)
        results.append(("valid_receipt_chain", ok and frames == 2 and not errs))

        # Tampered Merkle hash
        bad = copy.deepcopy([r1, r2])
        bad[1]["command"] = "exec X"
        ok2, _, errs2 = vc.verify_replay(bad, [])
        results.append(("merkle_tamper_detected", not ok2 and any("hash" in e for e in errs2)))

        # Scar with valid PoS signature and causal digests
        eco = ss.ScarEcology(path=sp)
        sc = eco.drop_scar("a", r1["command"], "[JIT_ERR] slot overflow", "a" * 16)
        eco.heal_scar(sc["scar_id"], r1["command"], "a" * 16, "b" * 16, 1)
        srows, serrs = vc.load_jsonl(sp, "scars")
        healed, bleeding, serrs = vc.verify_scars(srows, serrs, rows)
        results.append(("valid_scar_chain", healed == 1 and bleeding == 0 and not serrs))

        # Forged ::SIG
        forged = copy.deepcopy(srows)
        forged[0]["stigmergy"]["sig"] = "0" * 16
        _, _, ferrs = vc.verify_scars(forged, [], rows)
        results.append(("forged_sig_detected", any("SIG" in e for e in ferrs)))

        # Duplicate scar_id
        dup = srows + [copy.deepcopy(srows[0])]
        _, _, derrs = vc.verify_scars(dup, [], rows)
        results.append(("duplicate_scar_detected", any("duplicate" in e for e in derrs)))

        # Out-of-order pre/post digests
        ooo = copy.deepcopy(srows)
        ooo[0]["stigmergy"]["pre_crc"] = "c" * 16
        ooo[0]["stigmergy"]["post_crc"] = "a" * 16
        ooo[0]["stigmergy"]["sig"] = __import__("hashlib").sha256(
            f"{ooo[0]['scar_id']}|{'c'*16}|{ooo[0]['stigmergy']['healed_cmd']}|{'a'*16}".encode()
        ).hexdigest()[:16]
        _, _, oerrs = vc.verify_scars(ooo, [], rows)
        results.append(("out_of_order_detected", any("order" in e for e in oerrs)))

        # CLI exit codes
        results.append(("cli_zero_on_valid", vc.main(["--replay", rp, "--scars", sp]) == 0))
        # strict mode must fail when a BLEEDING scar remains
        eco2 = ss.ScarEcology(path=os.path.join(tmp, "bleeding.jsonl"))
        eco2.drop_scar("b", "save b 0", "[JIT_ERR] overflow", "a" * 16)
        results.append(("cli_nonzero_on_fail",
                        vc.main(["--replay", rp,
                                 "--scars", os.path.join(tmp, "bleeding.jsonl"),
                                 "--strict"]) != 0))

    results.append(("kernel_image_unchanged",
                    au.sha256_file(os.path.join(ROOT, "target", "temple-rust.img")) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("VERIFY_CHAIN_MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
