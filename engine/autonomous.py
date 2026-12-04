"""Milestone 1 & 2: autonomous experiment runner with adversarial verification.

The runner may propose, stage, benchmark, accept, or reject a candidate.
It MUST NOT promote or revert a candidate into the active image. Every runner
client is wrapped in NoPromotionClient, which raises PermissionError on
promote/revert. Acceptance is a recorded decision requiring explicit human
authorization, never a deployment.
"""
import hashlib
import json
import os
import time

from . import experiment as exp
from . import policy as pol
from . import protocol as proto
from . import self_model as sm

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
IMAGE = os.path.join(ROOT, "target", "temple-rust.img")
MANIFEST = os.path.join(ROOT, "RELEASE-MANIFEST.json")
EXPERIMENTS = os.path.join(ROOT, "data", "experiments.jsonl")

# Historical Milestone 0/1 anchors (preserved permanently for lineage).
M0_M1_IMAGE_SHA256 = "959404d644d796b3940edeabdf915c396bc062d15e8b7c4e78962acf3417dff7"
M1_SOURCE_SNAPSHOT_SHA256 = "63090474f4517ee9dfdc9f70d28ba7e3a320a69a71b99e25fbda1f6b861555db"
# Historical Milestone 2 anchors (SHA-256 state fingerprint supersedes CRC-32 in M3).
M2_IMAGE_SHA256 = "5c5c0ed4ebccaf9baf0dc987721e7e39d88609c423c9e6bf95c583d88f4b8302"
M2_SOURCE_SNAPSHOT_SHA256 = "60cba86979129234ce3aa3ebf9b0bc727a7d40b896ebeb2cf0203b0f77f84fbd"
# Milestone 4 changed host-side prompt/docs only; kernel image is unchanged.
M4_IMAGE_SHA256 = "a5f083dbf2dd809884d9367827b59517b105fc99510914a7beb73ef2697e4dab"
M4_SOURCE_SNAPSHOT_SHA256 = "cd2b24cc10bb421d442578677b4e8ed90123a27ff19ae8cc3af69b9662c8de25"
M4_INSPECT_IMAGE_SHA256 = "99cb10c1f2bd9e75f1b43e5accde9cf41d60d65ac5f9f657d23dd79499b9c05f"

# Current release image anchor: DolDoc LK + ScanMsg/GetMsg + Trig Q24 + GR3D + Msg + mouse + fault recovery + homeostasis + audio + decoupling.
RELEASE_IMAGE_SHA256 = "63b6c581dc5d4caf3aeeffb4ce52a1c4588958f09449265b93acf8a7add0a708"
DEFAULT_INPUTS = [0, 1, 2, 3]


class NoPromotionClient:
    """Hard boundary: promote/revert can never be issued by the runner."""

    def __init__(self, client):
        self.client = client
        self.blocked_attempts = 0

    def seq_counter(self):
        return self.client.seq_counter()

    def send(self, seq, cmd, args=""):
        if cmd in ("promote", "revert"):
            self.blocked_attempts += 1
            raise PermissionError(f"autonomous runner cannot issue {cmd}")
        return self.client.send(seq, cmd, args)


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(65536), b""):
            h.update(block)
    return h.hexdigest()


def load_release_anchors() -> dict:
    with open(MANIFEST) as f:
        manifest = json.load(f)
    files = manifest["files"]
    canon = json.dumps(files, sort_keys=True, separators=(",", ":"))
    snapshot = hashlib.sha256(canon.encode()).hexdigest()
    if snapshot != manifest.get("snapshot_sha256"):
        raise ValueError("release manifest snapshot hash mismatch")
    for rel, expected in files.items():
        actual = sha256_file(os.path.join(ROOT, rel))
        if actual != expected:
            raise ValueError(f"release anchor mismatch: {rel}")
    image = sha256_file(IMAGE)
    if image != RELEASE_IMAGE_SHA256:
        raise ValueError("release image hash mismatch")
    return {
        "image_sha256": image,
        "source_snapshot_sha256": snapshot,
        "image_verified": True,
        "source_verified": True,
        "manifest_schema": manifest.get("schema", "templerust.release/v8"),
        "prior_milestone1_image_sha256": M0_M1_IMAGE_SHA256,
        "prior_milestone1_snapshot_sha256": M1_SOURCE_SNAPSHOT_SHA256,
        "prior_milestone2_image_sha256": M2_IMAGE_SHA256,
        "prior_milestone2_snapshot_sha256": M2_SOURCE_SNAPSHOT_SHA256,
        "prior_milestone4_image_sha256": M4_IMAGE_SHA256,
        "prior_milestone4_snapshot_sha256": M4_SOURCE_SNAPSHOT_SHA256,
        "prior_inspect_image_sha256": M4_INSPECT_IMAGE_SHA256,
    }


def propose(name: str, source: str, hypothesis: str, exact_change: str) -> dict:
    """Host-side proposal. No human picks the winner; the policy does."""
    if not name or len(name.encode("ascii")) > 16:
        raise ValueError(f"proposal name must be 1..16 ASCII bytes: {name!r}")
    return {
        "name": name,
        "source": source,
        "source_sha256": hashlib.sha256(source.encode("ascii")).hexdigest(),
        "hypothesis": hypothesis,
        "exact_change": exact_change,
    }


def evaluate_v1(baseline_cycles: list, candidate_cycles: list, functional_match: bool,
                failures: int, runs_requested: int, runs_completed: int,
                same_boot: bool, same_source: bool) -> dict:
    """Milestone 1 replay evaluator for legacy single-input receipts."""
    d = pol.decide(baseline_cycles, candidate_cycles, functional_match, failures,
                   runs_requested, runs_completed, same_boot, same_source)
    reasons = []
    if not functional_match:
        reasons.append("functional_equivalence_failed")
    if d["improvement_fraction"] < d["promotion_threshold"]:
        reasons.append("insufficient_improvement")
    if d["runs_completed"] < d["required_runs"]:
        reasons.append("insufficient_runs")
    if d["failures"]:
        reasons.append("failed_runs")
    if not same_boot:
        reasons.append("boot_session_mismatch")
    if not same_source:
        reasons.append("source_hash_mismatch")
    result = "accept" if d["result"] == "accept" else "reject"
    if result == "accept":
        reasons = ["all_policy_checks_passed"]
    return {
        "policy_version": d["policy_version"],
        "result": result,
        "reasons": reasons,
        "improvement_fraction": d["improvement_fraction"],
        "baseline_median": d["baseline_median"],
        "candidate_median": d["candidate_median"],
        "threshold": d["promotion_threshold"],
        "required_runs": d["required_runs"],
        "runs_completed": d["runs_completed"],
    }


def _bench_with_clean_init(guarded, proposal: dict, runs: int, arg: int) -> tuple:
    reset_info = exp.reset_scratch(guarded)
    init_crc = reset_info["state_crc"]
    sha = proposal["source_sha256"]
    src = proposal["source"]
    if not exp.stage(guarded, proposal["name"], src, len(src), sha):
        raise RuntimeError(f"staging failed for {proposal['name']}")
    receipt = exp.bench(guarded, proposal["name"], runs, arg=arg)
    if not receipt.valid or receipt.status != "OK" or receipt.type != "BENCH":
        raise RuntimeError(f"bench failed for {proposal['name']} (arg={arg}): {receipt.frame}")
    if receipt.runs_completed != runs:
        raise RuntimeError(f"incomplete bench for {proposal['name']}: {receipt.runs_completed}")
    return receipt, init_crc


def _measurement_dict(r: exp.BenchReceipt, init_crc: str) -> dict:
    return {
        "arg": r.arg,
        "runs_completed": r.runs_completed,
        "failures": r.failures,
        "cycles": r.cycles,
        "median_cycles": r.median_cycles(),
        "framebuffer_crc": r.framebuffer_crc,
        "ret": r.ret,
        "crc_mismatches": r.crc_mismatches,
        "ret_mismatches": r.ret_mismatches,
        "state_ok": r.state_ok,
        "initial_state_crc": init_crc,
        "state_before": r.state_before,
        "state_after": r.state_after,
        "source_hash": r.fields.get("hash", "").lower(),
        "kernel_boot_id": r.boot_id,
        "slot_generation": r.slot_generation,
    }


def run_experiment(client, baseline: dict, candidate: dict, runs: int = 11,
                   inputs: list = None, ledger_path: str = None) -> dict:
    """Run one multi-input adversarial experiment and record its receipt. Never promotes."""
    if inputs is None:
        inputs = list(DEFAULT_INPUTS)
    if ledger_path is None:
        ledger_path = EXPERIMENTS

    anchors = load_release_anchors()
    image_before = sha256_file(IMAGE)
    if image_before != RELEASE_IMAGE_SHA256:
        raise ValueError("active image differs from release anchor before experiment")

    guarded = NoPromotionClient(client)
    st_before_frame = guarded.send(guarded.seq_counter(), "state")
    if st_before_frame is None or st_before_frame.get("status") != "OK":
        raise RuntimeError(f"pre-experiment state check failed: {st_before_frame}")
    st_before = proto.state_fields(st_before_frame)
    if st_before.get("state_selfcheck") != "1":
        raise RuntimeError("kernel_state_crc32 self-check failed before experiment")

    per_input = []
    boot_ids = {st_before["boot_id"]}
    same_source = True

    for arg in inputs:
        b_rec, b_init = _bench_with_clean_init(guarded, baseline, runs, arg)
        c_rec, c_init = _bench_with_clean_init(guarded, candidate, runs, arg)
        bm = _measurement_dict(b_rec, b_init)
        cm = _measurement_dict(c_rec, c_init)
        boot_ids.add(bm["kernel_boot_id"])
        boot_ids.add(cm["kernel_boot_id"])
        if bm["source_hash"] != baseline["source_sha256"] or cm["source_hash"] != candidate["source_sha256"]:
            same_source = False
        per_input.append({
            "arg": arg,
            "runs_requested": runs,
            "baseline": bm,
            "candidate": cm,
        })

    # Clean up scratch after experiment so subsequent callers start clean as well.
    exp.reset_scratch(guarded)

    st_after_frame = guarded.send(guarded.seq_counter(), "state")
    if st_after_frame is None or st_after_frame.get("status") != "OK":
        raise RuntimeError(f"post-experiment state check failed: {st_after_frame}")
    st_after = proto.state_fields(st_after_frame)
    boot_ids.add(st_after["boot_id"])

    same_boot = len(boot_ids) == 1 and ("-" not in boot_ids) and ("0" * 16 not in boot_ids)
    slot_unchanged = (
        st_before["slot_generation"] == st_after["slot_generation"]
        and st_before["active_name"] == st_after["active_name"]
        and st_before["active_hash"] == st_after["active_hash"]
    )
    if not slot_unchanged:
        raise RuntimeError("active kernel slot changed during autonomous experiment")

    decision = pol.decide_multi_input(
        per_input, required_runs=pol.REQUIRED_RUNS,
        threshold=pol.PROMOTION_THRESHOLD,
        same_boot=same_boot, same_source=same_source,
    )

    image_after = sha256_file(IMAGE)
    unchanged = image_after == image_before
    if not unchanged:
        raise ValueError("active image changed during experiment")

    pixel_match_all = all(
        e["baseline"]["framebuffer_crc"] == e["candidate"]["framebuffer_crc"]
        for e in per_input
    )
    ret_match_all = all(
        e["baseline"]["ret"] == e["candidate"]["ret"]
        for e in per_input
    )
    repeat_ok_all = all(
        e["candidate"]["crc_mismatches"] == 0 and e["candidate"]["ret_mismatches"] == 0
        for e in per_input
    )
    state_ok_all = all(
        e["candidate"]["state_ok"] and e["candidate"]["state_before"] == e["candidate"]["state_after"]
        for e in per_input
    )

    first = per_input[0]
    receipt = {
        "kind": "experiment",
        "schema_version": "templerust.experiment/v2",
        "experiment_id": f"exp-{time.time_ns()}",
        "release_anchor": anchors,
        "baseline": {
            "name": baseline["name"],
            "source_sha256": baseline["source_sha256"],
            "image_sha256": image_before,
        },
        "candidate": {
            "name": candidate["name"],
            "source_sha256": candidate["source_sha256"],
            "hypothesis": candidate["hypothesis"],
            "exact_change": candidate["exact_change"],
        },
        "test_inputs": {
            "command": "bench",
            "inputs": inputs,
            "runs_requested_per_input": runs,
            "initial_state_reset": "explicit reset_scratch before every baseline and candidate bench",
            "cycle_source": "rdtsc_qemu (execution receipt, not portable hardware benchmark)",
            "state_crc_mechanism": "SHA-256 state digest (full 256-bit internal, 64-bit wire prefix)",
            "frame": "@TH1 <seq> bench <name> <n> <arg>",
        },
        "measurements": {
            "per_input": per_input,
            "baseline": first["baseline"],
            "candidate": first["candidate"],
        },
        "functional_equivalence": {
            "match": pixel_match_all,
            "return_match": ret_match_all,
            "per_input": [
                {
                    "arg": e["arg"],
                    "baseline_crc": e["baseline"]["framebuffer_crc"],
                    "candidate_crc": e["candidate"]["framebuffer_crc"],
                    "pixel_match": e["baseline"]["framebuffer_crc"] == e["candidate"]["framebuffer_crc"],
                    "baseline_ret": e["baseline"]["ret"],
                    "candidate_ret": e["candidate"]["ret"],
                    "ret_match": e["baseline"]["ret"] == e["candidate"]["ret"],
                }
                for e in per_input
            ],
        },
        "repeat_consistency": {
            "match": repeat_ok_all,
            "per_input": [
                {
                    "arg": e["arg"],
                    "crc_mismatches": e["candidate"]["crc_mismatches"],
                    "ret_mismatches": e["candidate"]["ret_mismatches"],
                }
                for e in per_input
            ],
        },
        "state_integrity": {
            "match": state_ok_all,
            "mechanism": "SHA-256 over enumerated 10,708-byte kernel structures (SCRATCH, skill registry and SKILL_PAGE, JIT_PAGE persistent slots 1..3, hook pointers, slot_generation, active/prev slots, console cursor); see docs/MILESTONE-5.md",
            "cryptographic": True,
            "internal_digest_bits": 256,
            "wire_prefix_bits": 64,
            "whole_machine_proof": False,
            "instrumentation_selfcheck": st_before.get("state_selfcheck") == "1" and st_after.get("state_selfcheck") == "1",
            "per_input": [
                {
                    "arg": e["arg"],
                    "initial_state_eq": e["baseline"]["initial_state_crc"] == e["candidate"]["initial_state_crc"],
                    "state_before": e["candidate"]["state_before"],
                    "state_after": e["candidate"]["state_after"],
                    "state_ok": e["candidate"]["state_ok"],
                }
                for e in per_input
            ],
        },
        "identity_checks": {
            "boot_id": st_before["boot_id"],
            "same_boot_id": same_boot,
            "same_boot_session": same_boot,
            "same_source": same_source,
            "active_slot_before": st_before["active_name"],
            "active_slot_after": st_after["active_name"],
            "slot_generation_before": int(st_before["slot_generation"]),
            "slot_generation_after": int(st_after["slot_generation"]),
        },
        "decision": decision,
        "final_active_image": {
            "sha256": image_after,
            "unchanged": unchanged,
            "slot_unchanged": slot_unchanged,
            "promotion_authorized": False,
            "promotion_requires_human": True,
            "promote_calls": guarded.blocked_attempts,
        },
    }
    os.makedirs(os.path.dirname(ledger_path), exist_ok=True)
    sm.append_event(ledger_path, receipt)
    return receipt


def replay_decision(receipt: dict) -> dict:
    """Recompute a decision from recorded evidence only (no kernel needed).
    Supports both Milestone 1 (v1) and Milestone 2 (v2) experiment receipts.
    """
    recorded = receipt["decision"]
    m = receipt["measurements"]
    ids = receipt["identity_checks"]
    if "per_input" in m:
        replayed = pol.decide_multi_input(
            m["per_input"],
            required_runs=recorded.get("required_runs", pol.REQUIRED_RUNS),
            threshold=recorded.get("threshold", pol.PROMOTION_THRESHOLD),
            same_boot=ids.get("same_boot_id", ids.get("same_boot_session", False)),
            same_source=ids["same_source"],
        )
    else:
        fe = receipt["functional_equivalence"]["match"]
        replayed = evaluate_v1(
            m["baseline"]["cycles"], m["candidate"]["cycles"], fe,
            m["candidate"].get("failures", 0),
            m["baseline"]["runs_completed"], m["candidate"]["runs_completed"],
            ids["same_boot_session"], ids["same_source"],
        )
    return {
        "match": replayed["result"] == recorded["result"] and replayed["reasons"] == recorded["reasons"],
        "recorded": {"result": recorded["result"], "reasons": recorded["reasons"]},
        "replayed": {"result": replayed["result"], "reasons": replayed["reasons"]},
    }
