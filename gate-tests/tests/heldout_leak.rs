//! Port of engine/test_heldout_leak.py — held-out input schedule must never
//! enter proposer context. No QEMU, no Python.

#[path = "../../src/crypto.rs"]
pub mod crypto;
#[path = "../../src/bin/engine_heldout.rs"]
mod engine_heldout;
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

use engine_heldout::{assert_no_leak, HELDOUT_INPUTS};

const LEDGERS: [&str; 2] = ["examples/fixtures/varoom-receipt-m5.jsonl", "examples/fixtures/llm-receipt-m4.jsonl"];
// gate-tests/ lives inside the repo: the repo root is the parent.
fn repo_root() -> String {
    // gate-tests/ lives inside the repo: the repo root is the parent.
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_string_lossy().to_string()
}

fn repo(path: &str) -> String {
    format!("{}/{}", repo_root(), path)
}

fn extract_system_prompt(py: &str) -> String {
    let key = "SYSTEM_PROMPT = \"\"\"";
    if let Some(i) = py.find(key) {
        let rest = &py[i + key.len()..];
        if let Some(end) = rest.find("\"\"\"") {
            return rest[..end].to_string();
        }
    }
    String::new()
}

fn live_goal() -> String {
    let src = std::fs::read_to_string(repo("src/bin/run_llm_loop.rs")).unwrap_or_default();
    // DEFAULT_GOAL: &str = "..."
    if let Some(i) = src.find("DEFAULT_GOAL: &str = \"") {
        let rest = &src[i + "DEFAULT_GOAL: &str = \"".len()..];
        if let Some(end) = rest.find('"') { return rest[..end].to_string(); }
    }
    String::new()
}

#[test]
fn heldout_leak_gate() {
    let llm_rs = std::fs::read_to_string(repo("src/bin/engine_llm_loop.rs")).unwrap_or_default();
    let system_prompt = extract_system_prompt(&llm_rs);
    let mut contexts: Vec<String> = vec![system_prompt, live_goal()];

    for rel in LEDGERS {
        if let Ok(text) = std::fs::read_to_string(repo(rel)) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                if let Ok(ev) = serde_json::from_str::<serde_json::Value>(line) {
                    if ev.get("kind").and_then(|v| v.as_str()) == Some("llm_attempt") {
                        contexts.push(ev.get("goal").map(|v| v.to_string()).unwrap_or_default());
                        contexts.push(ev.get("feedback").map(|v| v.to_string()).unwrap_or_default());
                    }
                }
            }
        }
    }

    let refs: Vec<&str> = contexts.iter().map(String::as_str).collect();
    // held-out schedule absent from proposer context
    assert!(assert_no_leak(&refs).is_ok(), "held-out details leaked: {:?}", assert_no_leak(&refs));

    // no explicit held-out values in receipt goals
    let heldout_str = format!("{:?}", HELDOUT_INPUTS);
    assert!(!contexts.join(" ").contains(&heldout_str));

    // negative control: guard fires on explicit disclosure
    let mut with_leak = refs.clone();
    let leak = format!("heldout_inputs={:?}", HELDOUT_INPUTS);
    with_leak.push(&leak);
    assert!(assert_no_leak(&with_leak).is_err(), "leak guard did not fire");

    // runtime guard wired into proposer loop before each LLM call
    assert!(llm_rs.contains("assert_no_leak(&[goal.to_string(), feedback.clone()])"), "runtime guard not wired in llm_loop");
}
