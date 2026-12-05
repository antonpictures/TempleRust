//! TempleRust promotion-policy — Rust port of engine/policy.py.

use std::cmp::Ordering as CmpOrd;

pub const REQUIRED_RUNS: usize = 11;
pub const PROMOTION_THRESHOLD: f64 = 0.05;

pub fn median(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut s = samples.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(CmpOrd::Equal));
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

pub fn decide(
    baseline_cycles: &[f64],
    candidate_cycles: &[f64],
    framebuffer_match: bool,
    failures: i64,
    runs_requested: usize,
    runs_completed: usize,
    same_boot: bool,
    same_source: bool,
) -> serde_json::Value {
    let inc = runs_completed >= REQUIRED_RUNS && runs_completed == runs_requested;
    let zero_fail = failures == 0;
    let ok_boot = same_boot;
    let ok_src = same_source;
    let cand_med = if candidate_cycles.is_empty() { 0.0 } else { median(candidate_cycles) };
    let base_med = if baseline_cycles.is_empty() { 0.0 } else { median(baseline_cycles) };
    let improvement = if base_med > 0.0 { (base_med - cand_med) / base_med } else { 0.0 };
    let accept = inc && zero_fail && ok_boot && ok_src && framebuffer_match
        && improvement >= PROMOTION_THRESHOLD;
    serde_json::json!({
        "policy_version": "promotion-policy/v1",
        "result": if accept { "accept" } else { "inconclusive" },
        "reasons": serde_json::Value::Array(vec![]),
        "authorized": false,
        "improvement_fraction": if base_med > 0.0 { improvement } else { 0.0 },
        "baseline_median": base_med,
        "candidate_median": cand_med,
        "framebuffer_match": framebuffer_match,
        "failures": failures,
        "runs_completed": runs_completed,
        "required_runs": REQUIRED_RUNS,
        "promotion_threshold": PROMOTION_THRESHOLD,
    })
}

pub fn decide_multi_input(
    per_input: &[serde_json::Value],
    required_runs: usize,
    threshold: f64,
    same_boot: bool,
    same_source: bool,
) -> serde_json::Value {
    if per_input.is_empty() {
        return serde_json::json!({
            "policy_version": "adversarial-policy/v2",
            "result": "reject",
            "reasons": ["insufficient_runs"],
            "authorized": false,
            "improvement_fraction": 0.0,
            "per_input_improvements": [],
            "baseline_median": 0.0,
            "candidate_median": 0.0,
            "threshold": threshold,
            "required_runs": required_runs,
            "runs_completed": 0,
        });
    }

    let mut reasons: Vec<String> = Vec::new();

    let init_eq = per_input.iter().all(|e| {
        let b = &e["baseline"];
        let c = &e["candidate"];
        b["initial_state_crc"] == c["initial_state_crc"]
            && b["state_before"] == b["initial_state_crc"]
            && c["state_before"] == c["initial_state_crc"]
    });
    if !init_eq { reasons.push("initial_state_mismatch".to_string()); }

    let pixel_match = per_input.iter().all(|e| {
        e["baseline"]["framebuffer_crc"] == e["candidate"]["framebuffer_crc"]
    });
    if !pixel_match { reasons.push("functional_equivalence_failed".to_string()); }

    let ret_match = per_input.iter().all(|e| {
        e["baseline"]["ret"] == e["candidate"]["ret"]
    });
    if !ret_match { reasons.push("return_value_mismatch".to_string()); }

    let repeat_ok = per_input.iter().all(|e| {
        let b = &e["baseline"];
        let c = &e["candidate"];
        b["crc_mismatches"] == 0 && b["ret_mismatches"] == 0
            && c["crc_mismatches"] == 0 && c["ret_mismatches"] == 0
    });
    if !repeat_ok { reasons.push("repeat_inconsistency".to_string()); }

    let state_ok = per_input.iter().all(|e| {
        let b = &e["baseline"];
        let c = &e["candidate"];
        b["state_ok"].as_bool().unwrap_or(false)
            && b["state_before"] == b["state_after"]
            && c["state_ok"].as_bool().unwrap_or(false)
            && c["state_before"] == c["state_after"]
    });
    if !state_ok { reasons.push("state_integrity_failed".to_string()); }

    let min_runs_completed = per_input.iter().map(|e| {
        e["baseline"]["runs_completed"].as_u64().unwrap_or(0).min(
            e["candidate"]["runs_completed"].as_u64().unwrap_or(0))
    }).min().unwrap_or(0) as usize;

    let runs_ok = per_input.iter().all(|e| {
        let b = &e["baseline"];
        let c = &e["candidate"];
        let br = b["runs_completed"].as_u64().unwrap_or(0) as usize;
        let cr = c["runs_completed"].as_u64().unwrap_or(0) as usize;
        let rr = e["runs_requested"].as_u64().unwrap_or(0) as usize;
        br >= required_runs && br == rr && cr >= required_runs && cr == rr
    });

    let failures_total: i64 = per_input.iter().map(|e| {
        e["baseline"]["failures"].as_i64().unwrap_or(0)
            + e["candidate"]["failures"].as_i64().unwrap_or(0)
    }).sum();

    let mut improvements: Vec<f64> = Vec::new();
    let mut base_medians: Vec<f64> = Vec::new();
    let mut cand_medians: Vec<f64> = Vec::new();

    for e in per_input {
        let bc: Vec<f64> = e["baseline"]["cycles"].as_array()
            .map(|a| a.iter().filter_map(|v| v.as_f64()).collect()).unwrap_or_default();
        let cc: Vec<f64> = e["candidate"]["cycles"].as_array()
            .map(|a| a.iter().filter_map(|v| v.as_f64()).collect()).unwrap_or_default();
        let bm = median(&bc);
        let cm = median(&cc);
        base_medians.push(bm);
        cand_medians.push(cm);
        let imp = if bm > 0.0 { (bm - cm) / bm } else { 0.0 };
        improvements.push(imp);
    }

    let min_improvement = improvements.iter().cloned().fold(f64::INFINITY, f64::min);
    let min_improvement = if improvements.is_empty() { 0.0 } else { min_improvement };

    if min_improvement < threshold { reasons.push("insufficient_improvement".to_string()); }
    if !runs_ok { reasons.push("insufficient_runs".to_string()); }
    if failures_total > 0 { reasons.push("failed_runs".to_string()); }
    if !same_boot { reasons.push("boot_id_mismatch".to_string()); }
    if !same_source { reasons.push("source_hash_mismatch".to_string()); }

    let result = if reasons.is_empty() { "accept" } else { "reject" };
    if result == "accept" { reasons = vec!["all_policy_checks_passed".to_string()]; }

    serde_json::json!({
        "policy_version": "adversarial-policy/v2",
        "result": result,
        "reasons": reasons,
        "authorized": false,
        "improvement_fraction": min_improvement,
        "per_input_improvements": improvements,
        "baseline_median": median(&base_medians),
        "candidate_median": median(&cand_medians),
        "threshold": threshold,
        "required_runs": required_runs,
        "runs_completed": min_runs_completed,
    })
}
