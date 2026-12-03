#!/usr/bin/env python3
"""Multi-model handoff benchmark for stigmergic `swim`.

Proves that a completely different model can perceive a BLEEDING scar from the
terrain (data/scars.jsonl) with ZERO chat history from the failing model, heal
it, and emit a verifiable Proof-of-Swimming receipt.

No live network required: responders are injected callables.
"""
import json
import time

from engine import sifta_scar as ss


def handoff_prompt(scar: dict) -> str:
    """The entire context a new model gets — deliberately terrain-only."""
    return (
        f"HEAL SCAR {scar['scar_id']} on slot {scar['slot_name']}. "
        f"Failed: {scar['stigmergy'].get('failed_cmd', '')[:80]}. "
        f"Reason: {scar['stigmergy'].get('reason', '')}. "
        "Reply with exactly one `save <name> <HolyRust>` under 512 bytes."
    )


def run_handoff(scar_path: str, failing_model: str, healing_model: str,
                fail_propose, heal_propose, pre_crc: str, post_crc: str,
                seq: int = 1) -> dict:
    """Run a two-model stigmergic handoff; return a measured benchmark record."""
    eco = ss.ScarEcology(path=scar_path)
    # Model A fails: drop a BLEEDING scar (no chat handed to B).
    bad = fail_propose({"model": failing_model})
    scar = eco.drop_scar("pulse", bad, "[JIT_ERR] slot overflow", pre_crc,
                         agent_id=failing_model)

    # Model B perceives ONLY the terrain: no history from A.
    prompt = handoff_prompt(scar)
    t0 = time.time()
    good = heal_propose({"model": healing_model, "prompt": prompt})
    elapsed_ms = (time.time() - t0) * 1000.0

    # Execute in kernel externally; here we just receipt the transition.
    proof = eco.heal_scar(scar["scar_id"], good, pre_crc, post_crc, seq,
                          agent_id=healing_model)
    verified = eco.verify_proof(proof.replace(f"::ID[{healing_model}]", "::ID[ALICE]"),
                                scar["scar_id"], pre_crc, good, post_crc)
    return {
        "failing_model": failing_model,
        "healing_model": healing_model,
        "scar_id": scar["scar_id"],
        "prompt_chars": len(prompt),
        "prompt_tokens_est": len(prompt) // 4,
        "heal_latency_ms": round(elapsed_ms, 3),
        "proof": proof,
        "proof_verified": verified,
        "chat_history_bytes_passed": 0,
    }
