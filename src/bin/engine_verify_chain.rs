//! Standalone verifier: audit replay receipts + .scar ecology end-to-end.
//! Rust port of engine/verify_chain.py.

use std::fs;
use std::path::Path;

use crate::engine_replay;

pub fn load_jsonl(path: &Path, label: &str) -> (Vec<serde_json::Value>, Vec<String>) {
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    if !path.exists() { return (rows, errors); }
    if let Ok(text) = fs::read_to_string(path) {
        for (lineno, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() { continue; }
            match serde_json::from_str::<serde_json::Value>(line) {
                Ok(v) => rows.push(v),
                Err(e) => errors.push(format!("{} line {}: malformed JSON ({})", label, lineno + 1, e)),
            }
        }
    }
    (rows, errors)
}

pub fn verify_replay(rows: &[serde_json::Value], errors: &mut Vec<String>) -> (bool, usize) {
    if rows.is_empty() { return (true, 0); }
    for (i, r) in rows.iter().enumerate() {
        if r.get("hash").and_then(|v| v.as_str()) != Some(&engine_replay::receipt_hash(r)) {
            errors.push(format!("replay line {}: bad hash link seq={:?}", i + 1, r.get("seq")));
        }
        if i > 0 {
            let prev = &rows[i - 1];
            if r.get("prev") != prev.get("hash") {
                errors.push(format!("replay line {}: broken prev link seq={:?}", i + 1, r.get("seq")));
            }
            if r.get("pre") != prev.get("post") {
                errors.push(format!("replay line {}: pre/post mismatch seq={:?}", i + 1, r.get("seq")));
            }
            let seq = r.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
            let prev_seq = prev.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
            if seq != prev_seq + 1 {
                errors.push(format!("replay line {}: seq discontinuity", i + 1));
            }
        }
    }
    (errors.is_empty(), rows.len())
}

pub fn verify_scars(rows: &[serde_json::Value], errors: &mut Vec<String>, replay_rows: &[serde_json::Value], strict: bool) -> (usize, usize) {
    let mut seen = std::collections::HashSet::new();
    let mut healed = 0usize;
    let mut bleeding = 0usize;
    let mut digest_order = std::collections::BTreeMap::new();
    for r in replay_rows {
        for key in &["pre", "post"] {
            if let Some(d) = r.get(key).and_then(|v| v.as_str()) {
                digest_order.entry(d.to_string()).or_insert_with(|| r.get("seq").and_then(|v| v.as_u64()).unwrap_or(0));
            }
        }
    }
    for (i, s) in rows.iter().enumerate() {
        let sid = s.get("scar_id").and_then(|v| v.as_str()).unwrap_or("");
        if !seen.insert(sid.to_string()) {
            errors.push(format!("scars line {}: duplicate scar_id {}", i + 1, sid));
        }
        let scent = s.get("scent").cloned().unwrap_or(serde_json::json!({}));
        let pot = scent.get("potency").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if !(0.0..=0.999).contains(&pot) {
            errors.push(format!("scars line {}: invalid potency {}", i + 1, pot));
        }
        let st = s.get("stigmergy").cloned().unwrap_or(serde_json::json!({}));
        let status = st.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if status == "BLEEDING" {
            bleeding += 1;
            continue;
        }
        if status != "HEALED" {
            errors.push(format!("scars line {}: unknown status {}", i + 1, status));
            continue;
        }
        healed += 1;
        let sig = st.get("sig").and_then(|v| v.as_str());
        let pre = st.get("pre_crc").and_then(|v| v.as_str()).unwrap_or("");
        let post = st.get("post_crc").and_then(|v| v.as_str()).unwrap_or("");
        let cmd = st.get("healed_cmd").and_then(|v| v.as_str()).unwrap_or("");
        if sig.is_none() {
            errors.push(format!("scars line {}: HEALED scar missing ::SIG", i + 1));
            continue;
        }
        let expect = sha256_hex_str(&format!("{}|{}|{}|{}", sid, pre, cmd, post));
        if sig.unwrap() != expect {
            errors.push(format!("scars line {}: forged ::SIG for {}", i + 1, sid));
        }
        if digest_order.contains_key(pre) && digest_order.contains_key(post) {
            let pre_seq = digest_order[pre];
            let post_seq = digest_order[post];
            if pre_seq > post_seq {
                errors.push(format!("scars line {}: out-of-order pre_crc/post_crc for {}", i + 1, sid));
            }
        } else if !pre.is_empty() && !post.is_empty() {
            errors.push(format!("scars line {}: pre/post digest not in replay log for {}", i + 1, sid));
        }
    }
    if strict && bleeding > 0 {
        errors.push(format!("strict: {} BLEEDING scar(s) remain unhealed", bleeding));
    }
    (healed, bleeding)
}

pub fn verify_all(replay_path: &Path, scars_path: &Path, strict: bool) -> (bool, usize, usize, usize, Vec<String>) {
    let mut errors = Vec::new();
    let (rrows, e1) = load_jsonl(replay_path, "replay");
    let (srows, e2) = load_jsonl(scars_path, "scars");
    errors.extend(e1);
    errors.extend(e2);
    let (_, frames) = verify_replay(&rrows, &mut errors);
    let (healed, bleeding) = verify_scars(&srows, &mut errors, &rrows, strict);
    let ok = errors.is_empty();
    (ok, frames, healed, bleeding, errors)
}

fn sha256_hex_str(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect::<String>()[..16].to_string()
}
