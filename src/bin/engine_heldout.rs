//! Held-out input evaluation for TempleRust experiments (host-side only).
//! Rust port of engine/heldout.py.
//!
//! SEARCH_INPUTS are visible to the proposing model during candidate discovery.
//! HELDOUT_INPUTS are never shown in the goal/feedback text and are run only by
//! the final verdict gate, so a candidate cannot overfit the search set.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::engine_autonomous::{propose, run_experiment};
use crate::engine_protocol::TempleClient;
use crate::engine_self_model::append_event;

pub const SEARCH_INPUTS: [i64; 4] = [0, 1, 2, 3];
pub const HELDOUT_INPUTS: [i64; 8] = [5, 7, 11, 13, 17, 19, 23, 29];

fn search_and_heldout_disjoint() -> bool {
    !SEARCH_INPUTS.iter().any(|s| HELDOUT_INPUTS.contains(s))
}

/// Raise if explicit held-out set details appear in proposer context.
///
/// Raw digits are intentionally allowed: shader sources contain numbers such as
/// `arg*29`, which are not a disclosure of the held-out input schedule.
pub fn assert_no_leak(texts: &[&str]) -> Result<(), String> {
    let heldout_list = format!("{:?}", HELDOUT_INPUTS);
    let heldout_csv = HELDOUT_INPUTS
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let patterns = [
        "heldout".to_string(),
        "held-out".to_string(),
        "engine/heldout.py".to_string(),
        "heldout_inputs".to_string(),
        "search_inputs".to_string(),
        heldout_list,
        heldout_csv,
    ];
    for text in texts {
        let low = text.to_lowercase();
        for pat in &patterns {
            if low.contains(&pat.to_lowercase()) {
                return Err(format!("held-out evaluation details leaked: {:?}", pat));
            }
        }
    }
    Ok(())
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

/// Grade an already-accepted candidate on inputs it never saw during search.
pub fn heldout_verdict(
    client: &mut TempleClient,
    baseline: &Value,
    candidate_source: &str,
    ledger_path: &Path,
    runs: usize,
) -> Result<Value, String> {
    if !search_and_heldout_disjoint() {
        return Err("search and held-out inputs must be disjoint".to_string());
    }
    let proposed = propose(
        "m5_heldout",
        candidate_source,
        "held-out evaluation of accepted candidate (inputs hidden from proposer)",
        "no change",
    )?;
    let receipt = run_experiment(
        client,
        baseline,
        &proposed,
        runs,
        Some(&HELDOUT_INPUTS),
        Some(ledger_path),
    )?;
    let verdict = json!({
        "kind": "heldout_verdict",
        "schema_version": "templerust.heldout/v1",
        "experiment_id": format!("heldout-{}", now_ns()),
        "proposal_source_sha256": sha256_hex(candidate_source.as_bytes()),
        "search_inputs": SEARCH_INPUTS,
        "heldout_inputs": HELDOUT_INPUTS,
        "inputs_disjoint": search_and_heldout_disjoint(),
        "decision": receipt["decision"],
        "functional_equivalence": receipt["functional_equivalence"]["match"],
        "return_equivalence": receipt["functional_equivalence"]["return_match"],
        "repeat_consistency": receipt["repeat_consistency"]["match"],
        "state_integrity": receipt["state_integrity"]["match"],
        "image_sha256": receipt["final_active_image"]["sha256"],
        "image_unchanged": receipt["final_active_image"]["unchanged"],
        "source_experiment_id": receipt["experiment_id"],
    });
    append_event(ledger_path, verdict.clone()).map_err(|e| e.to_string())?;
    Ok(verdict)
}

// ---------------------------------------------------------------------------
// Tests: behavior mirrors engine/heldout.py.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_and_heldout_are_disjoint() {
        assert!(search_and_heldout_disjoint());
    }

    #[test]
    fn leak_patterns_rejected() {
        assert!(assert_no_leak(&["a normal goal text", "arg*29 shader"]).is_ok());
        for bad in [
            "heldout",
            "held-out",
            "engine/heldout.py",
            "heldout_inputs",
            "search_inputs",
            "[5, 7, 11, 13, 17, 19, 23, 29]",
            "5,7,11,13,17,19,23,29",
            "HELDOUT",
        ] {
            assert!(assert_no_leak(&[bad]).is_err(), "should reject {:?}", bad);
        }
    }
}
