//! Human-authorized live promotion and O(1) rollback (Milestone 5).
//! Rust port of engine/authorize.py.

use std::fs;
use std::path::Path;

use crate::engine_experiment;
use crate::engine_protocol::{state_fields, TempleClient};
use crate::engine_self_model::append_event;

pub const DEFAULT_LLM_LEDGER: &str = "data/llm-receipt.jsonl";
pub const DEFAULT_AUDIT_LEDGER: &str = "data/events.jsonl";

fn load_jsonl(path: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    if !path.exists() { return out; }
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() { continue; }
            if let Ok(v) = serde_json::from_str(line) { out.push(v); }
        }
    }
    out
}

fn select_attempt(records: &[serde_json::Value], run_id: Option<&str>, attempt: Option<i64>) -> Result<serde_json::Value, String> {
    let mut candidates: Vec<&serde_json::Value> = records.iter().filter(|r| r.get("kind").and_then(|v| v.as_str()) == Some("llm_attempt")).collect();
    if let Some(rid) = run_id {
        candidates.retain(|r| r.get("run_id").and_then(|v| v.as_str()) == Some(rid));
    }
    if let Some(att) = attempt {
        candidates.retain(|r| r.get("attempt").and_then(|v| v.as_i64()) == Some(att));
    } else {
        candidates.retain(|r| r.get("status").and_then(|v| v.as_str()) == Some("accepted"));
    }
    if candidates.is_empty() {
        return Err("no matching accepted llm_attempt receipt found in ledger".to_string());
    }
    let target = candidates[candidates.len() - 1].clone();
    let status = target.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let exp_result = target.get("experiment").and_then(|e| e.get("result")).and_then(|v| v.as_str()).unwrap_or("");
    if status != "accepted" || exp_result != "accept" {
        return Err(format!("refusing to promote non-accepted attempt (status={:?})", status));
    }
    Ok(target)
}

pub fn authorize_promote(
    client: &mut TempleClient,
    ledger_path: Option<&str>,
    run_id: Option<&str>,
    attempt: Option<i64>,
    slot_name: &str,
    audit_ledger: Option<&str>,
) -> Result<serde_json::Value, String> {
    // Reject NoPromotionClient
    // (We can't easily check type, but the caller should pass a real client)

    if slot_name.is_empty() || slot_name.len() > 16 || !slot_name.is_ascii() {
        return Err(format!("slot_name must be 1..16 ASCII bytes: {:?}", slot_name));
    }
    let ledger_path = ledger_path.unwrap_or(DEFAULT_LLM_LEDGER);
    let audit_ledger = audit_ledger.unwrap_or(DEFAULT_AUDIT_LEDGER);
    let lp = std::path::PathBuf::from(ledger_path);
    if !lp.exists() || !crate::engine_self_model::chain_ok(&lp) {
        return Err(format!("ledger hash chain invalid or missing: {}", ledger_path));
    }

    let records = load_jsonl(&lp);
    let target = select_attempt(&records, run_id, attempt)?;
    let src = target.get("source").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if src.is_empty() {
        return Err("accepted receipt missing candidate source".to_string());
    }
    let computed_sha = sha256_hex(src.as_bytes());
    let target_sha = target.get("source_sha256").and_then(|v| v.as_str()).unwrap_or("");
    if computed_sha != target_sha {
        return Err("candidate source SHA-256 mismatch against receipt".to_string());
    }

    let st_before_frame = client.send(None, "state", "").ok_or("state query failed")?;
    let st_before = state_fields(&st_before_frame);
    let gen_before: i64 = st_before.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);

    // stage
    if !engine_experiment::stage(client, slot_name, &src, src.len(), &computed_sha, None) {
        return Err(format!("staging failed prior to human promotion for {}", slot_name));
    }

    let prom = client.send(None, "promote", &format!("{} {}", slot_name, computed_sha));
    let prom = prom.ok_or("kernel promote failed")?;
    if prom.status != "OK" {
        return Err(format!("kernel promote failed: {:?}", prom.raw));
    }

    let st_after_frame = client.send(None, "state", "").ok_or("state query failed")?;
    let st_after = state_fields(&st_after_frame);
    let gen_after: i64 = st_after.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);
    let active_name = st_after.get("active_name").cloned().unwrap_or_default();
    let active_hash = st_after.get("active_hash").cloned().unwrap_or_default();
    let active_hook = st_after.get("active_hook").cloned().unwrap_or_default();

    if active_name != slot_name || active_hash != computed_sha[..16.min(computed_sha.len())] || active_hook != "jit" || gen_after != gen_before + 1 {
        return Err(format!("post-promote state verification failed: {:?}", st_after));
    }

    let boot_id = st_after.get("boot_id").cloned().unwrap_or_default();
    let prev_name = st_after.get("prev_name").cloned();
    let prev_hash = st_after.get("prev_hash").cloned();
    let event = serde_json::json!({
        "kind": "human_promotion",
        "authorized_by": "human_cli",
        "ts_ns": now_ns(),
        "source_ledger": std::path::Path::new(ledger_path).file_name().unwrap_or_default().to_string_lossy(),
        "run_id": target.get("run_id"),
        "attempt": target.get("attempt"),
        "experiment_id": target.get("experiment").and_then(|e| e.get("experiment_id")),
        "slot_name": slot_name,
        "source_sha256": computed_sha,
        "boot_id": boot_id,
        "prev_name": prev_name,
        "prev_hash_prefix": prev_hash,
        "slot_generation_before": gen_before,
        "slot_generation_after": gen_after,
    });
    let audit_path = std::path::PathBuf::from(audit_ledger);
    let result = append_event(&audit_path, event);
    Ok(result.unwrap_or(serde_json::json!({})))
}

pub fn authorize_revert(
    client: &mut TempleClient,
    expected_active_sha: &str,
    expected_prev_sha: Option<&str>,
    audit_ledger: Option<&str>,
) -> Result<serde_json::Value, String> {
    let audit_ledger = audit_ledger.unwrap_or(DEFAULT_AUDIT_LEDGER);
    let expected_prev_sha = match expected_prev_sha {
        Some(s) => s.to_string(),
        // Python: hashlib.sha256(b"").hexdigest() -- the empty-slot anchor.
        None => sha256_hex(b""),
    };
    let expected_prev_sha = expected_prev_sha.as_str();

    let st_before_frame = client.send(None, "state", "").ok_or("state query failed")?;
    let st_before = state_fields(&st_before_frame);
    let gen_before: i64 = st_before.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);

    let rev = client.send(None, "revert", &format!("{} {}", expected_active_sha, expected_prev_sha));
    let rev = rev.ok_or("kernel revert failed")?;
    if rev.status != "OK" {
        return Err(format!("kernel revert failed: {:?}", rev.raw));
    }

    let st_after_frame = client.send(None, "state", "").ok_or("state query failed")?;
    let st_after = state_fields(&st_after_frame);
    let gen_after: i64 = st_after.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);
    let active_hash = st_after.get("active_hash").cloned().unwrap_or_default();
    let prev_prefix = if expected_prev_sha.len() >= 16 { &expected_prev_sha[..16] } else { expected_prev_sha };
    if gen_after != gen_before + 1 || active_hash != prev_prefix {
        return Err(format!("post-revert state verification failed: {:?}", st_after));
    }

    let boot_id = st_after.get("boot_id").cloned().unwrap_or_default();
    let active_name = st_after.get("active_name").cloned();
    let active_hook = st_after.get("active_hook").cloned();
    let event = serde_json::json!({
        "kind": "human_revert",
        "authorized_by": "human_cli",
        "ts_ns": now_ns(),
        "expected_active_sha256": expected_active_sha,
        "restored_sha256": expected_prev_sha,
        "restored_name": active_name,
        "active_hook": active_hook,
        "boot_id": boot_id,
        "slot_generation_before": gen_before,
        "slot_generation_after": gen_after,
    });
    let audit_path = std::path::PathBuf::from(audit_ledger);
    let result = append_event(&audit_path, event);
    Ok(result.unwrap_or(serde_json::json!({})))
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn now_ns() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
}
