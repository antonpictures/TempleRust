//! Port of engine/test_verify_chain.py — standalone chain verifier detects
//! tampering, forgeries, bad causality. No QEMU, no Python.

#[path = "../../src/bin/engine_verify_chain.rs"]
mod engine_verify_chain;
#[path = "../../src/bin/engine_replay.rs"]
mod engine_replay;
#[path = "../../src/bin/engine_scar.rs"]
mod engine_scar;
#[path = "../../src/bin/engine_autonomous.rs"]
mod engine_autonomous;
#[path = "../../src/bin/engine_experiment.rs"]
mod engine_experiment;
#[path = "../../src/bin/engine_policy.rs"]
mod engine_policy;
#[path = "../../src/bin/engine_protocol.rs"]
mod engine_protocol;
#[path = "../../src/bin/engine_self_model.rs"]
mod engine_self_model;
#[path = "../../src/crypto.rs"]
pub mod crypto;

use engine_replay::receipt_hash;
use engine_scar::ScarEcology;
use engine_verify_chain::{load_jsonl, verify_replay, verify_scars};

fn canonical(v: &serde_json::Value) -> String { engine_self_model::canonical_json(v) }

fn receipt(seq: u64, command: &str, pre: &str, post: &str, prev: &str) -> serde_json::Value {
    let mut r = serde_json::json!({"seq": seq, "command": command, "pre": pre, "post": post, "prev": prev, "hash": ""});
    let h = receipt_hash(&r);
    r.as_object_mut().unwrap().insert("hash".into(), serde_json::json!(h));
    r
}

fn sha16(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect::<String>()[..16].to_string()
}

#[test]
fn verify_chain_milestone6() {
    let tmp = std::env::temp_dir().join(format!("templerust-vc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let rp = tmp.join("r.jsonl");
    let sp = tmp.join("s.jsonl");

    let r1 = receipt(1, "save a host(4,0,0,0);host(0,4,4,14);0", &"a".repeat(16), &"b".repeat(16), &"a".repeat(16));
    let r2 = receipt(2, "exec a", &"b".repeat(16), &"c".repeat(16), r1.get("hash").and_then(|v| v.as_str()).unwrap_or(""));
    let rows = vec![r1.clone(), r2.clone()];
    std::fs::write(&rp, rows.iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect::<String>()).unwrap();

    let (loaded, mut errs) = load_jsonl(&rp, "replay");
    let (ok, frames) = verify_replay(&loaded, &mut errs);
    assert!(ok && frames == 2 && errs.is_empty(), "valid_receipt_chain: {:?}", errs);

    // Tampered Merkle hash.
    let mut bad = rows.clone();
    bad[1].as_object_mut().unwrap().insert("command".into(), serde_json::json!("exec X"));
    let mut e2 = Vec::new();
    let (ok2, _) = verify_replay(&bad, &mut e2);
    assert!(!ok2 && e2.iter().any(|e| e.contains("hash")), "merkle_tamper_detected");

    // Scar with valid PoS signature and causal digests.
    let mut eco = ScarEcology::new(sp.clone());
    let sc = eco.drop_scar("a", r1.get("command").and_then(|v| v.as_str()).unwrap(), "[JIT_ERR] slot overflow", &"a".repeat(16), "test");
    let sid = sc.get("scar_id").and_then(|v| v.as_str()).unwrap().to_string();
    eco.heal_scar(&sid, r1.get("command").and_then(|v| v.as_str()).unwrap(), &"a".repeat(16), &"b".repeat(16), 1, "test");
    let (srows, mut serrs) = load_jsonl(&sp, "scars");
    let (healed, bleeding) = verify_scars(&srows, &mut serrs, &loaded, false);
    assert!(healed == 1 && bleeding == 0 && serrs.is_empty(), "valid_scar_chain: {:?}", serrs);

    // Forged ::SIG.
    let mut forged = srows.clone();
    forged[0].as_object_mut().unwrap()
        .get_mut("stigmergy").unwrap().as_object_mut().unwrap()
        .insert("sig".into(), serde_json::json!("0".repeat(16)));
    let mut ferrs = Vec::new();
    let _ = verify_scars(&forged, &mut ferrs, &loaded, false);
    assert!(ferrs.iter().any(|e| e.contains("SIG")), "forged_sig_detected: {:?}", ferrs);

    // Duplicate scar_id.
    let mut dup = srows.clone();
    dup.push(srows[0].clone());
    let mut derrs = Vec::new();
    let _ = verify_scars(&dup, &mut derrs, &loaded, false);
    assert!(derrs.iter().any(|e| e.contains("duplicate")), "duplicate_scar_detected: {:?}", derrs);

    // Out-of-order pre/post digests (recompute sig to isolate ordering check).
    let mut ooo = srows.clone();
    {
        let st = ooo[0].as_object_mut().unwrap().get_mut("stigmergy").unwrap().as_object_mut().unwrap();
        st.insert("pre_crc".into(), serde_json::json!("c".repeat(16)));
        st.insert("post_crc".into(), serde_json::json!("a".repeat(16)));
        let healed = st.get("healed_cmd").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let sig = sha16(&format!("{}|{}|{}|{}", sid, "c".repeat(16), healed, "a".repeat(16)));
        st.insert("sig".into(), serde_json::json!(sig));
    }
    let mut oerrs = Vec::new();
    let _ = verify_scars(&ooo, &mut oerrs, &loaded, false);
    assert!(oerrs.iter().any(|e| e.contains("order") || e.contains("digest")), "out_of_order_detected: {:?}", oerrs);

    let _ = std::fs::remove_dir_all(&tmp);
    let _ = canonical(&serde_json::json!({}));
}
