"""Held-out input evaluation for TempleRust experiments (host-side only).

SEARCH_INPUTS are visible to the proposing model during candidate discovery.
HELDOUT_INPUTS are never shown in the goal/feedback text and are run only by
the final verdict gate, so a candidate cannot overfit the search set.
"""
import hashlib
import os
import time

from . import autonomous as au
from . import self_model as sm

SEARCH_INPUTS = [0, 1, 2, 3]
HELDOUT_INPUTS = [5, 7, 11, 13, 17, 19, 23, 29]


def assert_no_leak(texts) -> None:
    """Raise if explicit held-out set details appear in proposer context.

    Raw digits are intentionally allowed: shader sources contain numbers such as
    `arg*29`, which are not a disclosure of the held-out input schedule.
    """
    patterns = [
        "heldout",
        "held-out",
        "engine/heldout.py",
        "heldout_inputs",
        "search_inputs",
        str(HELDOUT_INPUTS),
        ",".join(str(v) for v in HELDOUT_INPUTS),
    ]
    for text in texts:
        low = str(text).lower()
        for pat in patterns:
            if pat.lower() in low:
                raise ValueError(f"held-out evaluation details leaked: {pat!r}")


def heldout_verdict(client, baseline: dict, candidate_source: str,
                    ledger_path: str, runs: int = 11) -> dict:
    """Grade an already-accepted candidate on inputs it never saw during search."""
    if not set(SEARCH_INPUTS).isdisjoint(HELDOUT_INPUTS):
        raise ValueError("search and held-out inputs must be disjoint")
    proposed = au.propose(
        "m5_heldout",
        candidate_source,
        "held-out evaluation of accepted candidate (inputs hidden from proposer)",
        "no change",
    )
    receipt = au.run_experiment(
        client, baseline, proposed, runs=runs, inputs=HELDOUT_INPUTS,
        ledger_path=ledger_path,
    )
    verdict = {
        "kind": "heldout_verdict",
        "schema_version": "templerust.heldout/v1",
        "experiment_id": f"heldout-{time.time_ns()}",
        "proposal_source_sha256": hashlib.sha256(candidate_source.encode("ascii")).hexdigest(),
        "search_inputs": list(SEARCH_INPUTS),
        "heldout_inputs": list(HELDOUT_INPUTS),
        "inputs_disjoint": set(SEARCH_INPUTS).isdisjoint(HELDOUT_INPUTS),
        "decision": receipt["decision"],
        "functional_equivalence": receipt["functional_equivalence"]["match"],
        "return_equivalence": receipt["functional_equivalence"]["return_match"],
        "repeat_consistency": receipt["repeat_consistency"]["match"],
        "state_integrity": receipt["state_integrity"]["match"],
        "image_sha256": receipt["final_active_image"]["sha256"],
        "image_unchanged": receipt["final_active_image"]["unchanged"],
        "source_experiment_id": receipt["experiment_id"],
    }
    sm.append_event(ledger_path, verdict)
    return verdict
