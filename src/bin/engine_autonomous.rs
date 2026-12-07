//! Milestone 1 & 2: autonomous experiment runner with adversarial verification.
//! Rust port of engine/autonomous.py.
//!
//! The runner may propose, stage, benchmark, accept, or reject a candidate.
//! It MUST NOT promote or revert a candidate into the active image. Every
//! runner client is wrapped in `NoPromotionClient`, which refuses promote/revert.
//! Acceptance is a recorded decision requiring explicit human authorization,
//! never a deployment.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::engine_experiment::{self, BenchReceipt};
use crate::engine_policy as pol;
use crate::engine_protocol::{state_fields, ProtocolFrame, TempleClient};
use crate::engine_self_model as sm;

/// Historical Milestone 0/1 anchors (preserved permanently for lineage).
pub const M0_M1_IMAGE_SHA256: &str = "959404d644d796b3940edeabdf915c396bc062d15e8b7c4e78962acf3417dff7";
pub const M1_SOURCE_SNAPSHOT_SHA256: &str = "63090474f4517ee9dfdc9f70d28ba7e3a320a69a71b99e25fbda1f6b861555db";
/// Historical Milestone 2 anchors (SHA-256 state fingerprint supersedes CRC-32 in M3).
pub const M2_IMAGE_SHA256: &str = "5c5c0ed4ebccaf9baf0dc987721e7e39d88609c423c9e6bf95c583d88f4b8302";
pub const M2_SOURCE_SNAPSHOT_SHA256: &str = "60cba86979129234ce3aa3ebf9b0bc727a7d40b896ebeb2cf0203b0f77f84fbd";
/// Milestone 4 changed host-side prompt/docs only; kernel image is unchanged.
pub const M4_IMAGE_SHA256: &str = "a5f083dbf2dd809884d9367827b59517b105fc99510914a7beb73ef2697e4dab";
pub const M4_SOURCE_SNAPSHOT_SHA256: &str = "cd2b24cc10bb421d442578677b4e8ed90123a27ff19ae8cc3af69b9662c8de25";
pub const M4_INSPECT_IMAGE_SHA256: &str = "99cb10c1f2bd9e75f1b43e5accde9cf41d60d65ac5f9f657d23dd79499b9c05f";

/// Current release image anchor: DolDoc LK + ScanMsg/GetMsg + Trig Q24 + GR3D + Msg + mouse
/// + fault recovery + homeostasis + audio + decoupling.
pub const RELEASE_IMAGE_SHA256: &str = "07d141c5e82c89f560b967d46ed1ef655f82a965642cb6bb8d6880453b15b659";
pub const DEFAULT_INPUTS: [i64; 4] = [0, 1, 2, 3];

pub fn root_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn image_path() -> PathBuf {
    root_dir().join("target").join("temple-rust.img")
}

pub fn manifest_path() -> PathBuf {
    root_dir().join("RELEASE-MANIFEST.json")
}

pub fn experiments_path() -> PathBuf {
    root_dir().join("data").join("experiments.jsonl")
}

fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

// ---------------------------------------------------------------------------
// Hard boundary: promote/revert can never be issued by the runner.
// ---------------------------------------------------------------------------

pub struct NoPromotionClient<'a> {
    pub client: &'a mut TempleClient,
    pub blocked_attempts: u64,
}

impl<'a> NoPromotionClient<'a> {
    pub fn new(client: &'a mut TempleClient) -> Self {
        NoPromotionClient { client, blocked_attempts: 0 }
    }

    pub fn seq_counter(&mut self) -> u64 {
        self.client.seq_counter()
    }

    pub fn send(&mut self, command: &str, args: &str) -> Result<Option<ProtocolFrame>, String> {
        if command == "promote" || command == "revert" {
            self.blocked_attempts += 1;
            return Err(format!("autonomous runner cannot issue {}", command));
        }
        Ok(self.client.send(None, command, args))
    }
}

// ---------------------------------------------------------------------------
// Anchors / proposals
// ---------------------------------------------------------------------------

pub fn sha256_file(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut f = fs::File::open(path).expect("sha256_file open");
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).expect("sha256_file read");
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

pub fn load_release_anchors() -> Result<Value, String> {
    let text = fs::read_to_string(manifest_path()).map_err(|e| e.to_string())?;
    let manifest: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let files = manifest
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "release manifest missing files".to_string())?
        .clone();
    let canon = sm::canonical_json(&Value::Object(files.clone()));
    let snapshot = sha256_hex(canon.as_bytes());
    if Some(snapshot.as_str()) != manifest.get("snapshot_sha256").and_then(|v| v.as_str()) {
        return Err("release manifest snapshot hash mismatch".to_string());
    }
    for (rel, expected) in &files {
        let actual = sha256_file(&root_dir().join(rel));
        if expected.as_str() != Some(actual.as_str()) {
            return Err(format!("release anchor mismatch: {}", rel));
        }
    }
    let image = sha256_file(&image_path());
    if image != RELEASE_IMAGE_SHA256 {
        return Err("release image hash mismatch".to_string());
    }
    Ok(json!({
        "image_sha256": image,
        "source_snapshot_sha256": snapshot,
        "image_verified": true,
        "source_verified": true,
        "manifest_schema": manifest.get("schema").and_then(|v| v.as_str()).unwrap_or("templerust.release/v8"),
        "prior_milestone1_image_sha256": M0_M1_IMAGE_SHA256,
        "prior_milestone1_snapshot_sha256": M1_SOURCE_SNAPSHOT_SHA256,
        "prior_milestone2_image_sha256": M2_IMAGE_SHA256,
        "prior_milestone2_snapshot_sha256": M2_SOURCE_SNAPSHOT_SHA256,
        "prior_milestone4_image_sha256": M4_IMAGE_SHA256,
        "prior_milestone4_snapshot_sha256": M4_SOURCE_SNAPSHOT_SHA256,
        "prior_inspect_image_sha256": M4_INSPECT_IMAGE_SHA256,
    }))
}

/// Host-side proposal. No human picks the winner; the policy does.
pub fn propose(name: &str, source: &str, hypothesis: &str, exact_change: &str) -> Result<Value, String> {
    if name.is_empty() || name.len() > 16 || !name.is_ascii() {
        return Err(format!("proposal name must be 1..16 ASCII bytes: {:?}", name));
    }
    if !source.is_ascii() {
        return Err("proposal source must be ASCII".to_string());
    }
    Ok(json!({
        "name": name,
        "source": source,
        "source_sha256": sha256_hex(source.as_bytes()),
        "hypothesis": hypothesis,
        "exact_change": exact_change,
    }))
}

// ---------------------------------------------------------------------------
// Milestone 1 replay evaluator
// ---------------------------------------------------------------------------

/// Milestone 1 replay evaluator for legacy single-input receipts.
pub fn evaluate_v1(
    baseline_cycles: &[f64],
    candidate_cycles: &[f64],
    functional_match: bool,
    failures: i64,
    runs_requested: usize,
    runs_completed: usize,
    same_boot: bool,
    same_source: bool,
) -> Value {
    let d = pol::decide(
        baseline_cycles,
        candidate_cycles,
        functional_match,
        failures,
        runs_requested,
        runs_completed,
        same_boot,
        same_source,
    );
    let mut reasons: Vec<&str> = Vec::new();
    if !functional_match {
        reasons.push("functional_equivalence_failed");
    }
    if d["improvement_fraction"].as_f64().unwrap_or(0.0)
        < d["promotion_threshold"].as_f64().unwrap_or(0.0)
    {
        reasons.push("insufficient_improvement");
    }
    if d["runs_completed"].as_u64().unwrap_or(0) < d["required_runs"].as_u64().unwrap_or(0) {
        reasons.push("insufficient_runs");
    }
    if d["failures"].as_i64().unwrap_or(0) != 0 {
        reasons.push("failed_runs");
    }
    if !same_boot {
        reasons.push("boot_session_mismatch");
    }
    if !same_source {
        reasons.push("source_hash_mismatch");
    }
    let result = if d["result"] == "accept" { "accept" } else { "reject" };
    if result == "accept" {
        reasons = vec!["all_policy_checks_passed"];
    }
    json!({
        "policy_version": d["policy_version"],
        "result": result,
        "reasons": reasons,
        "improvement_fraction": d["improvement_fraction"],
        "baseline_median": d["baseline_median"],
        "candidate_median": d["candidate_median"],
        "threshold": d["promotion_threshold"],
        "required_runs": d["required_runs"],
        "runs_completed": d["runs_completed"],
    })
}

// ---------------------------------------------------------------------------
// Experiment runner
// ---------------------------------------------------------------------------

fn need<'a>(m: &'a HashMap<String, String>, k: &str) -> Result<&'a str, String> {
    m.get(k).map(|s| s.as_str()).ok_or_else(|| format!("state frame missing {}", k))
}

fn measurement_dict(r: &BenchReceipt, init_crc: &str) -> Value {
    json!({
        "arg": r.arg,
        "runs_completed": r.runs_completed,
        "failures": r.failures,
        "cycles": r.cycles,
        "median_cycles": r.median_cycles(),
        "framebuffer_crc": r.framebuffer_crc,
        "ret": r.ret,
        "crc_mismatches": r.crc_mismatches,
        "ret_mismatches": r.ret_mismatches,
        "state_ok": r.state_ok,
        "initial_state_crc": init_crc,
        "state_before": r.state_before,
        "state_after": r.state_after,
        "source_hash": r.fields.get("hash").map(|s| s.to_lowercase()).unwrap_or_default(),
        "kernel_boot_id": r.boot_id,
        "slot_generation": r.slot_generation,
    })
}

fn bench_with_clean_init(
    guarded: &mut NoPromotionClient<'_>,
    proposal: &Value,
    runs: usize,
    arg: i64,
) -> Result<(BenchReceipt, String), String> {
    let reset_info = engine_experiment::reset_scratch(&mut *guarded.client)?;
    let init_crc = reset_info
        .get("state_crc")
        .cloned()
        .ok_or_else(|| "reset_scratch missing state_crc".to_string())?;
    let name = proposal["name"].as_str().unwrap_or_default();
    let src = proposal["source"].as_str().unwrap_or_default();
    let sha = proposal["source_sha256"].as_str().unwrap_or_default();
    if !engine_experiment::stage(&mut *guarded.client, name, src, src.len(), sha, None) {
        return Err(format!("staging failed for {}", name));
    }
    let receipt = engine_experiment::bench(&mut *guarded.client, name, runs, Some(arg));
    if !receipt.valid || receipt.status.as_deref() != Some("OK") || receipt.rtype.as_deref() != Some("BENCH") {
        let frame = receipt.raw.as_ref().map(|f| format!("@TR1 {} {} {} {}", f.seq, f.status, f.rtype, f.payload)).unwrap_or_default();
        return Err(format!("bench failed for {} (arg={}): {}", name, arg, frame));
    }
    if receipt.runs_completed != runs {
        return Err(format!("incomplete bench for {}: {}", name, receipt.runs_completed));
    }
    Ok((receipt, init_crc))
}

/// Run one multi-input adversarial experiment and record its receipt. Never promotes.
pub fn run_experiment(
    client: &mut TempleClient,
    baseline: &Value,
    candidate: &Value,
    runs: usize,
    inputs: Option<&[i64]>,
    ledger_path: Option<&Path>,
) -> Result<Value, String> {
    let inputs_owned: Vec<i64>;
    let inputs: &[i64] = match inputs {
        Some(i) => i,
        None => {
            inputs_owned = DEFAULT_INPUTS.to_vec();
            &inputs_owned
        }
    };
    let ledger = ledger_path.map(|p| p.to_path_buf()).unwrap_or_else(experiments_path);

    let anchors = load_release_anchors()?;
    let image_before = sha256_file(&image_path());
    if image_before != RELEASE_IMAGE_SHA256 {
        return Err("active image differs from release anchor before experiment".to_string());
    }

    let mut guarded = NoPromotionClient::new(client);
    let st_before_frame = guarded
        .send("state", "")?
        .ok_or_else(|| "pre-experiment state check failed: no frame".to_string())?;
    if st_before_frame.status != "OK" {
        return Err(format!("pre-experiment state check failed: {:?}", st_before_frame));
    }
    let st_before = state_fields(&st_before_frame);
    if st_before.get("state_selfcheck").map(|s| s.as_str()) != Some("1") {
        return Err("kernel_state_crc32 self-check failed before experiment".to_string());
    }

    let mut per_input: Vec<Value> = Vec::new();
    let mut boot_ids: HashSet<String> = HashSet::new();
    boot_ids.insert(need(&st_before, "boot_id")?.to_string());
    let mut same_source = true;

    for &arg in inputs {
        let (b_rec, b_init) = bench_with_clean_init(&mut guarded, baseline, runs, arg)?;
        let (c_rec, c_init) = bench_with_clean_init(&mut guarded, candidate, runs, arg)?;
        let bm = measurement_dict(&b_rec, &b_init);
        let cm = measurement_dict(&c_rec, &c_init);
        boot_ids.insert(bm["kernel_boot_id"].as_str().unwrap_or("").to_string());
        boot_ids.insert(cm["kernel_boot_id"].as_str().unwrap_or("").to_string());
        if bm["source_hash"] != baseline["source_sha256"] || cm["source_hash"] != candidate["source_sha256"] {
            same_source = false;
        }
        per_input.push(json!({
            "arg": arg,
            "runs_requested": runs,
            "baseline": bm,
            "candidate": cm,
        }));
    }

    // Clean up scratch after the experiment so subsequent callers start clean too.
    engine_experiment::reset_scratch(&mut *guarded.client)?;

    let st_after_frame = guarded
        .send("state", "")?
        .ok_or_else(|| "post-experiment state check failed: no frame".to_string())?;
    if st_after_frame.status != "OK" {
        return Err(format!("post-experiment state check failed: {:?}", st_after_frame));
    }
    let st_after = state_fields(&st_after_frame);
    boot_ids.insert(need(&st_after, "boot_id")?.to_string());

    let same_boot = boot_ids.len() == 1
        && !boot_ids.contains("-")
        && !boot_ids.contains(&"0".repeat(16));
    let slot_unchanged = st_before.get("slot_generation") == st_after.get("slot_generation")
        && st_before.get("active_name") == st_after.get("active_name")
        && st_before.get("active_hash") == st_after.get("active_hash");
    if !slot_unchanged {
        return Err("active kernel slot changed during autonomous experiment".to_string());
    }

    let decision = pol::decide_multi_input(
        &per_input,
        pol::REQUIRED_RUNS,
        pol::PROMOTION_THRESHOLD,
        same_boot,
        same_source,
    );

    let image_after = sha256_file(&image_path());
    let unchanged = image_after == image_before;
    if !unchanged {
        return Err("active image changed during experiment".to_string());
    }

    let pixel_match_all = per_input
        .iter()
        .all(|e| e["baseline"]["framebuffer_crc"] == e["candidate"]["framebuffer_crc"]);
    let ret_match_all = per_input.iter().all(|e| e["baseline"]["ret"] == e["candidate"]["ret"]);
    let repeat_ok_all = per_input
        .iter()
        .all(|e| e["candidate"]["crc_mismatches"] == 0 && e["candidate"]["ret_mismatches"] == 0);
    let state_ok_all = per_input.iter().all(|e| {
        e["candidate"]["state_ok"].as_bool().unwrap_or(false)
            && e["candidate"]["state_before"] == e["candidate"]["state_after"]
    });

    let first = per_input.first().ok_or_else(|| "no inputs".to_string())?;

    let fe_per_input: Vec<Value> = per_input
        .iter()
        .map(|e| {
            json!({
                "arg": e["arg"],
                "baseline_crc": e["baseline"]["framebuffer_crc"],
                "candidate_crc": e["candidate"]["framebuffer_crc"],
                "pixel_match": e["baseline"]["framebuffer_crc"] == e["candidate"]["framebuffer_crc"],
                "baseline_ret": e["baseline"]["ret"],
                "candidate_ret": e["candidate"]["ret"],
                "ret_match": e["baseline"]["ret"] == e["candidate"]["ret"],
            })
        })
        .collect();
    let repeat_per_input: Vec<Value> = per_input
        .iter()
        .map(|e| {
            json!({
                "arg": e["arg"],
                "crc_mismatches": e["candidate"]["crc_mismatches"],
                "ret_mismatches": e["candidate"]["ret_mismatches"],
            })
        })
        .collect();
    let state_per_input: Vec<Value> = per_input
        .iter()
        .map(|e| {
            json!({
                "arg": e["arg"],
                "initial_state_eq": e["baseline"]["initial_state_crc"] == e["candidate"]["initial_state_crc"],
                "state_before": e["candidate"]["state_before"],
                "state_after": e["candidate"]["state_after"],
                "state_ok": e["candidate"]["state_ok"],
            })
        })
        .collect();

    let slot_generation_before: i64 = need(&st_before, "slot_generation")?
        .parse()
        .map_err(|_| "bad slot_generation before".to_string())?;
    let slot_generation_after: i64 = need(&st_after, "slot_generation")?
        .parse()
        .map_err(|_| "bad slot_generation after".to_string())?;

    let receipt = json!({
        "kind": "experiment",
        "schema_version": "templerust.experiment/v2",
        "experiment_id": format!("exp-{}", now_ns()),
        "release_anchor": anchors,
        "baseline": {
            "name": baseline["name"],
            "source_sha256": baseline["source_sha256"],
            "image_sha256": image_before,
        },
        "candidate": {
            "name": candidate["name"],
            "source_sha256": candidate["source_sha256"],
            "hypothesis": candidate["hypothesis"],
            "exact_change": candidate["exact_change"],
        },
        "test_inputs": {
            "command": "bench",
            "inputs": inputs,
            "runs_requested_per_input": runs,
            "initial_state_reset": "explicit reset_scratch before every baseline and candidate bench",
            "cycle_source": "rdtsc_qemu (execution receipt, not portable hardware benchmark)",
            "state_crc_mechanism": "SHA-256 state digest (full 256-bit internal, 64-bit wire prefix)",
            "frame": "@TH1 <seq> bench <name> <n> <arg>",
        },
        "measurements": {
            "per_input": per_input,
            "baseline": first["baseline"],
            "candidate": first["candidate"],
        },
        "functional_equivalence": {
            "match": pixel_match_all,
            "return_match": ret_match_all,
            "per_input": fe_per_input,
        },
        "repeat_consistency": {
            "match": repeat_ok_all,
            "per_input": repeat_per_input,
        },
        "state_integrity": {
            "match": state_ok_all,
            "mechanism": "SHA-256 over enumerated 10,708-byte kernel structures (SCRATCH, skill registry and SKILL_PAGE, JIT_PAGE persistent slots 1..3, hook pointers, slot_generation, active/prev slots, console cursor); see docs/MILESTONE-5.md",
            "cryptographic": true,
            "internal_digest_bits": 256,
            "wire_prefix_bits": 64,
            "whole_machine_proof": false,
            "instrumentation_selfcheck": st_before.get("state_selfcheck").map(|s| s.as_str()) == Some("1")
                && st_after.get("state_selfcheck").map(|s| s.as_str()) == Some("1"),
            "per_input": state_per_input,
        },
        "identity_checks": {
            "boot_id": st_before["boot_id"],
            "same_boot_id": same_boot,
            "same_boot_session": same_boot,
            "same_source": same_source,
            "active_slot_before": st_before["active_name"],
            "active_slot_after": st_after["active_name"],
            "slot_generation_before": slot_generation_before,
            "slot_generation_after": slot_generation_after,
        },
        "decision": decision,
        "final_active_image": {
            "sha256": image_after,
            "unchanged": unchanged,
            "slot_unchanged": slot_unchanged,
            "promotion_authorized": false,
            "promotion_requires_human": true,
            "promote_calls": guarded.blocked_attempts,
        },
    });

    if let Some(parent) = ledger.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    sm::append_event(&ledger, receipt.clone()).map_err(|e| e.to_string())?;
    Ok(receipt)
}

// ---------------------------------------------------------------------------
// Replay
// ---------------------------------------------------------------------------

/// Recompute a decision from recorded evidence only (no kernel needed).
/// Supports both Milestone 1 (v1) and Milestone 2 (v2) experiment receipts.
pub fn replay_decision(receipt: &Value) -> Value {
    let recorded = &receipt["decision"];
    let m = &receipt["measurements"];
    let ids = &receipt["identity_checks"];
    let replayed: Value = if m.get("per_input").is_some() {
        let per_input: Vec<Value> = m["per_input"].as_array().cloned().unwrap_or_default();
        let required_runs = recorded
            .get("required_runs")
            .and_then(|v| v.as_u64())
            .unwrap_or(pol::REQUIRED_RUNS as u64) as usize;
        let threshold = recorded
            .get("threshold")
            .and_then(|v| v.as_f64())
            .unwrap_or(pol::PROMOTION_THRESHOLD);
        let same_boot = ids
            .get("same_boot_id")
            .or_else(|| ids.get("same_boot_session"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let same_source = ids["same_source"].as_bool().unwrap_or(false);
        pol::decide_multi_input(&per_input, required_runs, threshold, same_boot, same_source)
    } else {
        let fe = receipt["functional_equivalence"]["match"].as_bool().unwrap_or(false);
        let cycles = |v: &Value| -> Vec<f64> {
            v.as_array()
                .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
                .unwrap_or_default()
        };
        let baseline_cycles = cycles(&m["baseline"]["cycles"]);
        let candidate_cycles = cycles(&m["candidate"]["cycles"]);
        let failures = m["candidate"].get("failures").and_then(|v| v.as_i64()).unwrap_or(0);
        let runs_requested = m["baseline"]["runs_completed"].as_u64().unwrap_or(0) as usize;
        let runs_completed = m["candidate"]["runs_completed"].as_u64().unwrap_or(0) as usize;
        let same_boot = ids["same_boot_session"].as_bool().unwrap_or(false);
        let same_source = ids["same_source"].as_bool().unwrap_or(false);
        evaluate_v1(
            &baseline_cycles,
            &candidate_cycles,
            fe,
            failures,
            runs_requested,
            runs_completed,
            same_boot,
            same_source,
        )
    };
    json!({
        "match": replayed["result"] == recorded["result"] && replayed["reasons"] == recorded["reasons"],
        "recorded": {"result": recorded["result"], "reasons": recorded["reasons"]},
        "replayed": {"result": replayed["result"], "reasons": replayed["reasons"]},
    })
}

// ---------------------------------------------------------------------------
// Tests: expected values generated by the Python original.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_v1_matches_python() {
        let baseline = vec![100.0, 102.0, 101.0, 99.0, 100.0, 98.0, 101.0, 100.0, 99.0, 100.0, 100.0];
        let candidate = vec![90.0, 91.0, 89.0, 92.0, 90.0, 90.0, 88.0, 91.0, 90.0, 89.0, 90.0];
        let d = evaluate_v1(&baseline, &candidate, true, 0, 11, 11, true, true);
        assert_eq!(d["result"], "accept");
        assert_eq!(d["reasons"][0], "all_policy_checks_passed");
        assert_eq!(d["runs_completed"], 11);

        let d = evaluate_v1(&baseline, &candidate, false, 2, 11, 5, false, false);
        assert_eq!(d["result"], "reject");
        let reasons: Vec<&str> = d["reasons"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(
            reasons,
            vec![
                "functional_equivalence_failed",
                "insufficient_runs",
                "failed_runs",
                "boot_session_mismatch",
                "source_hash_mismatch"
            ]
        );

        // Candidate barely differs from baseline -> insufficient improvement.
        let weak = vec![99.0, 102.0, 98.0, 101.0, 100.0, 99.0, 100.0, 100.0, 101.0, 98.0, 101.0];
        let d = evaluate_v1(&baseline, &weak, true, 0, 11, 11, true, true);
        assert_eq!(d["result"], "reject");
        assert_eq!(d["reasons"][0], "insufficient_improvement");
        assert_eq!(d["improvement_fraction"], 0.0);
    }

    fn v2_receipt() -> Value {
        let per_input = vec![
            json!({
                "arg": 0, "runs_requested": 11,
                "baseline": {
                    "arg": 0, "runs_completed": 11, "failures": 0,
                    "cycles": [100.0, 101.0, 99.0, 100.0, 102.0, 98.0, 100.0, 101.0, 99.0, 100.0, 100.0],
                    "framebuffer_crc": "aaaa", "ret": 7, "crc_mismatches": 0, "ret_mismatches": 0,
                    "state_ok": true, "initial_state_crc": "init0", "state_before": "init0", "state_after": "init0",
                    "source_hash": "basehash", "kernel_boot_id": "boot-1", "slot_generation": 3,
                },
                "candidate": {
                    "arg": 0, "runs_completed": 11, "failures": 0,
                    "cycles": [90.0, 91.0, 89.0, 90.0, 92.0, 88.0, 90.0, 91.0, 89.0, 90.0, 90.0],
                    "framebuffer_crc": "aaaa", "ret": 7, "crc_mismatches": 0, "ret_mismatches": 0,
                    "state_ok": true, "initial_state_crc": "init0", "state_before": "init0", "state_after": "init0",
                    "source_hash": "candhash", "kernel_boot_id": "boot-1", "slot_generation": 3,
                },
            }),
            json!({
                "arg": 1, "runs_requested": 11,
                "baseline": {
                    "arg": 1, "runs_completed": 11, "failures": 0,
                    "cycles": [200.0, 201.0, 199.0, 200.0, 202.0, 198.0, 200.0, 201.0, 199.0, 200.0, 200.0],
                    "framebuffer_crc": "bbbb", "ret": 9, "crc_mismatches": 0, "ret_mismatches": 0,
                    "state_ok": true, "initial_state_crc": "init1", "state_before": "init1", "state_after": "init1",
                    "source_hash": "basehash", "kernel_boot_id": "boot-1", "slot_generation": 3,
                },
                "candidate": {
                    "arg": 1, "runs_completed": 11, "failures": 0,
                    "cycles": [180.0, 181.0, 179.0, 180.0, 182.0, 178.0, 180.0, 181.0, 179.0, 180.0, 180.0],
                    "framebuffer_crc": "bbbb", "ret": 9, "crc_mismatches": 0, "ret_mismatches": 0,
                    "state_ok": true, "initial_state_crc": "init1", "state_before": "init1", "state_after": "init1",
                    "source_hash": "candhash", "kernel_boot_id": "boot-1", "slot_generation": 3,
                },
            }),
        ];
        // Recorded decision produced by engine/policy.py (not recomputed here).
        let decision: Value = serde_json::from_str(
            r#"{"authorized":false,"baseline_median":150.0,"candidate_median":135.0,"improvement_fraction":0.1,
                "per_input_improvements":[0.1,0.1],"policy_version":"adversarial-policy/v2",
                "reasons":["all_policy_checks_passed"],"required_runs":11,"result":"accept",
                "runs_completed":11,"threshold":0.05}"#,
        )
        .unwrap();
        json!({
            "kind": "experiment",
            "schema_version": "templerust.experiment/v2",
            "measurements": {"per_input": per_input},
            "identity_checks": {"same_boot_id": true, "same_source": true},
            "decision": decision,
        })
    }

    #[test]
    fn replay_v2_matches_python() {
        let r = replay_decision(&v2_receipt());
        // Exact output of engine/autonomous.py replay_decision on the same receipt.
        assert_eq!(
            r,
            serde_json::from_str::<Value>(
                r#"{"match":true,"recorded":{"reasons":["all_policy_checks_passed"],"result":"accept"},
                    "replayed":{"reasons":["all_policy_checks_passed"],"result":"accept"}}"#
            )
            .unwrap()
        );
    }

    #[test]
    fn replay_v1_matches_python() {
        let baseline = vec![100.0, 101.0, 99.0, 100.0, 102.0, 98.0, 100.0, 101.0, 99.0, 100.0, 100.0];
        let candidate = vec![90.0, 91.0, 89.0, 90.0, 92.0, 88.0, 90.0, 91.0, 89.0, 90.0, 90.0];
        let decision = evaluate_v1(&baseline, &candidate, true, 0, 11, 11, true, true);
        let receipt = json!({
            "measurements": {
                "baseline": {"cycles": baseline, "runs_completed": 11},
                "candidate": {"cycles": candidate, "runs_completed": 11, "failures": 0},
            },
            "functional_equivalence": {"match": true},
            "identity_checks": {"same_boot_session": true, "same_source": true},
            "decision": decision,
        });
        let r = replay_decision(&receipt);
        assert_eq!(r["match"], true);
        assert_eq!(r["replayed"]["result"], "accept");
    }

    #[test]
    fn propose_shape() {
        let p = propose("cand0", "int x = 1;", "faster", "raise constant").unwrap();
        assert_eq!(p["name"], "cand0");
        assert_eq!(p["source_sha256"].as_str().unwrap().len(), 64);
        assert!(propose("", "int x = 1;", "h", "c").is_err());
        assert!(propose("this-name-is-way-too-long", "int x = 1;", "h", "c").is_err());
    }
}
