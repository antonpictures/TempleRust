//! Multi-model handoff benchmark for stigmergic `swim`.
//! Rust port of engine/multi_model_handoff.py.

use crate::engine_scar::ScarEcology;

pub fn handoff_prompt(scar: &serde_json::Value) -> String {
    format!(
        "HEAL SCAR {} on slot {}. Failed: {}. Reason: {}. Reply with exactly one `save <name> <HolyRust>` under 512 bytes.",
        scar.get("scar_id").and_then(|v| v.as_str()).unwrap_or(""),
        scar.get("slot_name").and_then(|v| v.as_str()).unwrap_or(""),
        scar.get("stigmergy").and_then(|s| s.get("failed_cmd")).and_then(|v| v.as_str()).unwrap_or("").chars().take(80).collect::<String>(),
        scar.get("stigmergy").and_then(|s| s.get("reason")).and_then(|v| v.as_str()).unwrap_or(""),
    )
}

pub fn run_handoff(
    scar_path: &str,
    failing_model: &str,
    healing_model: &str,
    fail_propose: &dyn Fn(serde_json::Value) -> String,
    heal_propose: &dyn Fn(serde_json::Value) -> String,
    pre_crc: &str,
    post_crc: &str,
    seq: u64,
) -> serde_json::Value {
    let mut eco = ScarEcology::new(std::path::PathBuf::from(scar_path));
    let bad = fail_propose(serde_json::json!({"model": failing_model}));
    let scar = eco.drop_scar("pulse", &bad, "[JIT_ERR] slot overflow", pre_crc, failing_model);

    let prompt = handoff_prompt(&scar);
    let t0 = std::time::Instant::now();
    let good = heal_propose(serde_json::json!({"model": healing_model, "prompt": prompt}));
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let proof = eco.heal_scar(scar.get("scar_id").and_then(|v| v.as_str()).unwrap_or(""), &good, pre_crc, post_crc, seq, healing_model);
    let verified = eco.verify_proof(
        &proof.replace(&format!("::ID[{}]", healing_model), "::ID[ALICE]"),
        scar.get("scar_id").and_then(|v| v.as_str()).unwrap_or(""),
        pre_crc, &good, post_crc,
    );

    serde_json::json!({
        "failing_model": failing_model,
        "healing_model": healing_model,
        "scar_id": scar.get("scar_id"),
        "prompt_chars": prompt.len(),
        "prompt_tokens_est": prompt.len() / 4,
        "heal_latency_ms": (elapsed_ms * 1000.0).round() / 1000.0,
        "proof": proof,
        "proof_verified": verified,
        "chat_history_bytes_passed": 0,
    })
}
