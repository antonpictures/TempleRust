//! Port of engine/test_self_model_chain.py — genesis / restart / tamper gate
//! for the SELF_MODEL event ledger. No QEMU, no Python.

#[path = "../../src/bin/engine_self_model.rs"]
mod engine_self_model;

use engine_self_model::{append_event, chain_ok};

#[test]
fn self_model_chain_genesis_restart_tamper() {
    let tmp = std::env::temp_dir().join(format!("templerust-chain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let path = tmp.join("events.jsonl");

    // Step 1: fresh ledger.
    assert!(!path.exists());

    // Step 2: three events; append_event re-reads the file each time (== restart).
    for i in 1..=3 {
        append_event(&path, serde_json::json!({"kind": "experiment", "step": i, "event_id": format!("e{}", i)})).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 3);

    // Step 3: chain intact after restart.
    assert!(chain_ok(&path), "chain broken after restart");

    // Step 4: fourth event after restart.
    append_event(&path, serde_json::json!({"kind": "decision", "step": 4, "event_id": "e4"})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4);

    // Step 5: full-chain verification from genesis.
    assert!(chain_ok(&path), "chain invalid from genesis");
    let events: Vec<serde_json::Value> = lines.iter().filter_map(|l| serde_json::from_str(l).ok()).collect();
    assert!(events[0].get("previous_event_hash").map(|v| v.is_null()).unwrap_or(true), "genesis must have no parent");
    assert_eq!(events[1].get("previous_event_hash").and_then(|v| v.as_str()), events[0].get("event_hash").and_then(|v| v.as_str()));
    assert_eq!(events[2].get("previous_event_hash").and_then(|v| v.as_str()), events[1].get("event_hash").and_then(|v| v.as_str()));
    assert_eq!(events[3].get("previous_event_hash").and_then(|v| v.as_str()), events[2].get("event_hash").and_then(|v| v.as_str()));

    // Step 6: tamper with second event payload, keep stored hash -> rejected.
    let mut tampered = events.clone();
    if let Some(o) = tampered[1].as_object_mut() { o.insert("step".into(), serde_json::json!(999)); }
    let mut body = String::new();
    for ev in &tampered {
        // canonical: sort keys, compact separators
        body.push_str(&canonical(ev));
        body.push('\n');
    }
    std::fs::write(&path, body).unwrap();
    assert!(!chain_ok(&path), "tampered event was accepted");

    let _ = std::fs::remove_dir_all(&tmp);
}

fn canonical(v: &serde_json::Value) -> String {
    engine_self_model::canonical_json(v)
}
