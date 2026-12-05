//! Port of engine/test_handoff.py — multi-model stigmergic handoff +
//! pheromone evaporation / GC. No QEMU, no Python.

#[path = "../../src/bin/engine_multi_model_handoff.rs"]
mod engine_multi_model_handoff;
#[path = "../../src/bin/engine_autonomous.rs"]
mod engine_autonomous;
#[path = "../../src/bin/engine_experiment.rs"]
mod engine_experiment;
#[path = "../../src/bin/engine_policy.rs"]
mod engine_policy;
#[path = "../../src/bin/engine_protocol.rs"]
mod engine_protocol;
#[path = "../../src/bin/engine_scar.rs"]
mod engine_scar;
#[path = "../../src/bin/engine_self_model.rs"]
mod engine_self_model;
#[path = "../../src/crypto.rs"]
pub mod crypto;

use engine_multi_model_handoff::run_handoff;
use engine_scar::ScarEcology;

fn fail_propose(_s: serde_json::Value) -> String {
    "save pulse ".to_string() + &"host(0,0,0,0);".repeat(30) + "0"
}
fn heal_propose(_s: serde_json::Value) -> String {
    "save pulse host(4,0,0,0);host(0,40,40,14);0".to_string()
}

#[test]
fn handoff_evaporation_gate() {
    let tmp = std::env::temp_dir().join(format!("templerust-handoff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let sp = tmp.join("scars.jsonl");
    let sp = sp.to_str().unwrap();

    let h = run_handoff(sp, "bonsai-2-uncensored:9b", "gemini-3.5-flash-lite",
        &fail_propose, &heal_propose, &"a".repeat(16), &"b".repeat(16), 7);
    assert!(h.get("proof_verified").and_then(|v| v.as_bool()).unwrap_or(false), "cross_model_proof_verified");
    assert_eq!(h.get("chat_history_bytes_passed").and_then(|v| v.as_u64()), Some(0), "zero_chat_history");
    assert!(h.get("prompt_tokens_est").and_then(|v| v.as_u64()).unwrap_or(999) < 200, "terrain_prompt_is_small");
    assert_ne!(h.get("failing_model"), h.get("healing_model"), "different_model_names");

    let mut eco = ScarEcology::new(sp.into());
    let scars = eco.all_scars();
    let s0 = &scars[0];
    assert_eq!(s0.get("stigmergy").and_then(|s| s.get("status")).and_then(|v| v.as_str()), Some("HEALED"), "scar_healed_by_second_model");
    assert_eq!(s0.get("agent_id").and_then(|v| v.as_str()), Some("bonsai-2-uncensored:9b"));

    // Evaporation: fresh BLEEDING scar decays below 0.001 after ~400h.
    let evap_path = tmp.join("evap.jsonl");
    let mut eco2 = ScarEcology::new(evap_path);
    let sc = eco2.drop_scar("x", "save x 0", "[JIT_ERR] overflow", &"c".repeat(16), "test");
    let now = sc.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0) + 400.0 * 3600.0;
    assert_eq!(eco2.evaporate(Some(now)), 1, "evaporation_reports_extinct");

    // GC: healed scars older than min age removed; fresh ones survive.
    let gc_path = tmp.join("gc.jsonl");
    let mut eco3 = ScarEcology::new(gc_path);
    let sc2 = eco3.drop_scar("y", "save y 0", "[JIT_ERR] overflow", &"d".repeat(16), "test");
    let ts = sc2.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let sid = sc2.get("scar_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    eco3.heal_scar(&sid, "save y ok", &"d".repeat(16), &"e".repeat(16), 1, "test");
    assert_eq!(eco3.garbage_collect(0.001, 1.0, Some(ts + 30.0 * 60.0)), 0, "gc_keeps_fresh_healed");
    assert_eq!(eco3.all_scars().len(), 1);
    assert_eq!(eco3.garbage_collect(0.001, 1.0, Some(ts + 48.0 * 3600.0)), 1, "gc_removes_old_healed");
    assert_eq!(eco3.all_scars().len(), 0);

    let _ = std::fs::remove_dir_all(&tmp);
}
