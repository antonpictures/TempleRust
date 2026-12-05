"""Human-authorized live promotion and O(1) rollback (Milestone 5, Vector 3).

Autonomous runners remain wrapped in NoPromotionClient and can NEVER promote or
revert. This module is invoked ONLY by explicit human action (via the Rust
authorize_promote port) after reviewing a hash-chained `accepted` receipt.
"""
import hashlib
import json
import os
import time

from . import autonomous as au
from . import experiment as exp
from . import protocol as proto
from . import self_model as sm

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_LLM_LEDGER = os.path.join(ROOT, "data", "llm-receipt.jsonl")
DEFAULT_AUDIT_LEDGER = os.path.join(ROOT, "data", "events.jsonl")


def _select_attempt(records: list, run_id: str = None, attempt: int = None) -> dict:
    candidates = [r for r in records if r.get("kind") == "llm_attempt"]
    if run_id is not None:
        candidates = [r for r in candidates if r.get("run_id") == run_id]
    if attempt is not None:
        candidates = [r for r in candidates if r.get("attempt") == attempt]
    else:
        candidates = [r for r in candidates if r.get("status") == "accepted"]
    if not candidates:
        raise ValueError("no matching accepted llm_attempt receipt found in ledger")
    target = candidates[-1]
    if target.get("status") != "accepted" or target.get("experiment", {}).get("result") != "accept":
        raise ValueError(
            f"refusing to promote non-accepted attempt (status={target.get('status')!r})"
        )
    return target


def authorize_promote(client, ledger_path: str = None, run_id: str = None,
                      attempt: int = None, slot_name: str = "varoom_opt",
                      audit_ledger: str = None) -> dict:
    """Verify ledger integrity + verifier acceptance, then hot-swap SLOTS[0] live."""
    if isinstance(client, au.NoPromotionClient):
        raise PermissionError("NoPromotionClient cannot authorize promotion; human client required")

    ledger_path = ledger_path or DEFAULT_LLM_LEDGER
    audit_ledger = audit_ledger or DEFAULT_AUDIT_LEDGER
    if not slot_name or len(slot_name.encode("ascii")) > 16:
        raise ValueError(f"slot_name must be 1..16 ASCII bytes: {slot_name!r}")
    if not os.path.exists(ledger_path) or not sm.chain_ok(ledger_path):
        raise ValueError(f"ledger hash chain invalid or missing: {ledger_path}")

    with open(ledger_path, "r", encoding="utf-8") as f:
        records = [json.loads(line) for line in f if line.strip()]

    target = _select_attempt(records, run_id=run_id, attempt=attempt)
    src = target.get("source") or ""
    if not src:
        raise ValueError("accepted receipt missing candidate source")
    computed_sha = hashlib.sha256(src.encode("ascii")).hexdigest()
    if computed_sha != target.get("source_sha256"):
        raise ValueError("candidate source SHA-256 mismatch against receipt")

    st_before = proto.state_fields(client.send(client.seq_counter(), "state"))
    gen_before = int(st_before["slot_generation"])

    if not exp.stage(client, slot_name, src, len(src), computed_sha):
        raise RuntimeError(f"staging failed prior to human promotion for {slot_name}")

    prom = client.send(client.seq_counter(), "promote", f"{slot_name} {computed_sha}")
    if prom is None or prom.get("status") != "OK":
        raise RuntimeError(f"kernel promote failed: {prom}")

    st_after = proto.state_fields(client.send(client.seq_counter(), "state"))
    gen_after = int(st_after["slot_generation"])
    if (
        st_after.get("active_name") != slot_name
        or st_after.get("active_hash") != computed_sha[:16]
        or st_after.get("active_hook") != "jit"
        or gen_after != gen_before + 1
    ):
        raise RuntimeError(f"post-promote state verification failed: {st_after}")

    os.makedirs(os.path.dirname(audit_ledger), exist_ok=True)
    event = {
        "kind": "human_promotion",
        "authorized_by": "human_cli",
        "ts_ns": time.time_ns(),
        "source_ledger": os.path.basename(ledger_path),
        "run_id": target.get("run_id"),
        "attempt": target.get("attempt"),
        "experiment_id": target.get("experiment", {}).get("experiment_id"),
        "slot_name": slot_name,
        "source_sha256": computed_sha,
        "boot_id": st_after["boot_id"],
        "prev_name": st_after.get("prev_name"),
        "prev_hash_prefix": st_after.get("prev_hash"),
        "slot_generation_before": gen_before,
        "slot_generation_after": gen_after,
    }
    return sm.append_event(audit_ledger, event)


def authorize_revert(client, expected_active_sha: str, expected_prev_sha: str = None,
                     audit_ledger: str = None) -> dict:
    """Human-authorized O(1) rollback to previous slot without recompilation."""
    if isinstance(client, au.NoPromotionClient):
        raise PermissionError("NoPromotionClient cannot authorize revert; human client required")

    audit_ledger = audit_ledger or DEFAULT_AUDIT_LEDGER
    if expected_prev_sha is None:
        expected_prev_sha = hashlib.sha256(b"").hexdigest()

    st_before = proto.state_fields(client.send(client.seq_counter(), "state"))
    gen_before = int(st_before["slot_generation"])

    rev = client.send(client.seq_counter(), "revert", f"{expected_active_sha} {expected_prev_sha}")
    if rev is None or rev.get("status") != "OK":
        raise RuntimeError(f"kernel revert failed: {rev}")

    st_after = proto.state_fields(client.send(client.seq_counter(), "state"))
    gen_after = int(st_after["slot_generation"])
    if gen_after != gen_before + 1 or st_after.get("active_hash") != expected_prev_sha[:16]:
        raise RuntimeError(f"post-revert state verification failed: {st_after}")

    os.makedirs(os.path.dirname(audit_ledger), exist_ok=True)
    event = {
        "kind": "human_revert",
        "authorized_by": "human_cli",
        "ts_ns": time.time_ns(),
        "expected_active_sha256": expected_active_sha,
        "restored_sha256": expected_prev_sha,
        "restored_name": st_after.get("active_name"),
        "active_hook": st_after.get("active_hook"),
        "boot_id": st_after["boot_id"],
        "slot_generation_before": gen_before,
        "slot_generation_after": gen_after,
    }
    return sm.append_event(audit_ledger, event)
