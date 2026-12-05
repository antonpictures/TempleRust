//! Port of engine/test_verifier_adversarial.py — adversarial verifier testing.
//! Feeds `target/debug/tool_verify_receipt` deliberately tampered ledgers and
//! asserts rejection. No QEMU, no Python.

use std::process::Command;

// gate-tests/ lives inside the repo: the repo root is the parent.
fn repo_root() -> String {
    // gate-tests/ lives inside the repo: the repo root is the parent.
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_string_lossy().to_string()
}
const SOURCE_RECEIPT: &str = "examples/fixtures/varoom-receipt-m5.jsonl";

fn verifier() -> String { format!("{}/target/debug/tool_verify_receipt", repo_root()) }
fn source_receipt() -> String { format!("{}/{}", repo_root(), SOURCE_RECEIPT) }

fn run_verifier(path: &str) -> (i32, String) {
    match Command::new(verifier()).arg(path).output() {
        Ok(out) => (
            out.status.code().unwrap_or(-1),
            format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
        ),
        Err(_) => (-1, String::new()),
    }
}

fn canonical(v: &serde_json::Value) -> String {
    // json.dumps(sort_keys=True, separators=(",", ":"))
    fn rec(v: &serde_json::Value) -> String {
        match v {
            serde_json::Value::Null => "null".into(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
            serde_json::Value::Array(a) => format!("[{}]", a.iter().map(rec).collect::<Vec<_>>().join(",")),
            serde_json::Value::Object(o) => {
                let mut k: Vec<_> = o.keys().collect(); k.sort();
                format!("{{{}}}", k.iter().map(|x| format!("{}:{}", serde_json::to_string(x).unwrap_or_default(), rec(&o[*x]))).collect::<Vec<_>>().join(","))
            }
        }
    }
    rec(v)
}

fn sha256(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn write_jsonl(path: &std::path::Path, rows: &[serde_json::Value]) {
    let mut body = String::new();
    for r in rows { body.push_str(&canonical(r)); body.push('\n'); }
    std::fs::write(path, body).unwrap();
}

fn load_rows() -> Vec<serde_json::Value> {
    std::fs::read_to_string(source_receipt()).unwrap().lines().filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[test]
fn adversarial_verifier_milestone5() {
    let tmp = std::env::temp_dir();
    let rows = load_rows();

    // Baseline passes.
    let (code, _) = run_verifier(&source_receipt());
    assert_eq!(code, 0, "source_receipt_passes_verifier");

    // 1. Altered cycle sample (tampered measurements without re-chaining).
    let mut bad = rows.clone();
    for ev in bad.iter_mut() {
        if ev.get("kind").and_then(|v| v.as_str()) == Some("experiment") {
            let n = ev.get("measurements").and_then(|m| m.get("candidate")).and_then(|c| c.get("cycles")).and_then(|c| c.as_array()).map(|a| a.len()).unwrap_or(0);
            ev.get_mut("measurements").unwrap().get_mut("candidate").unwrap().as_object_mut().unwrap()
                .insert("cycles".into(), serde_json::json!(vec![999999999i64; n]));
            break;
        }
    }
    let p1 = tmp.join(format!("vc1-{}.jsonl", std::process::id())); write_jsonl(&p1, &bad);
    assert_ne!(run_verifier(p1.to_str().unwrap()).0, 0, "verifier_rejects_altered_cycles");
    let _ = std::fs::remove_file(&p1);

    // 2. Reordered lines.
    let mut reordered = rows.clone();
    if reordered.len() >= 2 { reordered.swap(0, 1); }
    let p2 = tmp.join(format!("vc2-{}.jsonl", std::process::id())); write_jsonl(&p2, &reordered);
    let (code2, out2) = run_verifier(p2.to_str().unwrap());
    assert!(code2 != 0 && out2.contains("previous_event_hash"), "verifier_rejects_reordered_ledger: {}", out2);
    let _ = std::fs::remove_file(&p2);

    // 3. Edited decision reason (recompute event_hash to isolate reason check).
    let mut bad3 = rows.clone();
    for ev in bad3.iter_mut() {
        if ev.get("kind").and_then(|v| v.as_str()) == Some("experiment") {
            ev.get_mut("decision").unwrap().as_object_mut().unwrap().insert("reasons".into(), serde_json::json!(["fake_reason_injected"]));
            let mut e = ev.clone(); e.as_object_mut().unwrap().remove("event_hash");
            let h = sha256(&canonical(&e));
            ev.as_object_mut().unwrap().insert("event_hash".into(), serde_json::json!(h));
            break;
        }
    }
    let p3 = tmp.join(format!("vc3-{}.jsonl", std::process::id())); write_jsonl(&p3, &bad3);
    let (code3, out3) = run_verifier(p3.to_str().unwrap());
    assert!(code3 != 0 && out3.contains("decision reasons mismatch"), "verifier_rejects_edited_reasons: {}", out3);
    let _ = std::fs::remove_file(&p3);

    // 4. Modified payload without updating event_hash.
    let mut bad4 = rows.clone();
    for ev in bad4.iter_mut() {
        if ev.get("kind").and_then(|v| v.as_str()) == Some("experiment") {
            ev.get_mut("decision").unwrap().as_object_mut().unwrap().insert("improvement_fraction".into(), serde_json::json!(0.9999));
            break;
        }
    }
    let p4 = tmp.join(format!("vc4-{}.jsonl", std::process::id())); write_jsonl(&p4, &bad4);
    let (code4, out4) = run_verifier(p4.to_str().unwrap());
    assert!(code4 != 0 && out4.contains("event_hash mismatch"), "verifier_rejects_unhashed_payload_tamper: {}", out4);
    let _ = std::fs::remove_file(&p4);
}
