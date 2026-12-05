//! Milestone 4: gated, local-LLM HolyRust candidate loop.
//! Rust port of engine/llm_loop.py + engine/heldout.py.
//! LLM HTTP goes through `curl` (no new HTTP crate deps).

use std::process::Command;

use super::engine_autonomous::{propose, run_experiment, NoPromotionClient};
use crate::engine_self_model::append_event;
use crate::engine_protocol::{state_fields, TempleClient};

// constants
pub const OLLAMA_BASE: &str = "http://localhost:11434";
pub const OLLAMA_URL: &str = "http://localhost:11434/v1/chat/completions";
pub const DEFAULT_MODEL: &str = "AliceG4U:latest";
pub const MAX_ATTEMPTS: usize = 5;
pub const REQUIRED_RUNS: usize = 11;
pub const INPUTS: [i64; 4] = [0, 1, 2, 3];
pub const LEDGER: &str = "data/llm-receipt.jsonl";
pub const FROZEN_LEDGER: &str = "data/llm-receipt-m4.jsonl";
pub const IMAGE: &str = "target/temple-rust.img";

// varoom baselines
pub const VAROOM_V0_SOURCE: &str = "host(4,0,0,0);s=0;y=240;while(y<640){x=40;while(x<600){w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;l=m-w;r=m+w;c=2;if(x>=l-16){if(x<r+16){c=4+((y/16+arg)&1)*10;if(x>=l){if(x<r){c=8;}}}}host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s";
pub const VAROOM_HOIST_SOURCE: &str = "host(4,0,0,0);s=0;y=240;while(y<640){w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;l=m-w;r=m+w;a=l-16;b=r+16;k=4+((y/16+arg)&1)*10;x=40;while(x<600){c=2;if(x>=a){if(x<b){c=k;if(x>=l){if(x<r){c=8;}}}}host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s";
pub const VAROOM_SPANS_SOURCE: &str = "host(4,0,0,0);s=0;y=240;while(y<640){w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;l=m-w;r=m+w;a=l-16;b=r+16;k=4+((y/16+arg)&1)*10;host(3,40,y,a,2);host(3,a,y,l,k);host(3,l,y,r,8);host(3,r,y,b,k);host(3,b,y,600,2);s=s+(a-40)*2+32*k+(r-l)*8+(600-b)*2;y=y+4;}s";

pub struct OllamaClient {
    pub model: String,
    pub url: String,
    pub timeout: u64,
    pub api_key: String,
}

const SYSTEM_PROMPT: &str = r#"You are a Ring-0 HolyRust code generator connected by COM1 to a
toy Rust kernel. Reply with ONLY raw HolyRust source code: no markdown, no
explanation, no shell command prefix, no `save`/`patch`/`jit` wrapper.

HolyRust grammar (EXACT, derived from src/jit.rs -- do not use any external
"LANG_SPEC.md" grammar; that is a different project):
  Program ::= Stmt*
  Stmt    ::= "if" "(" Expr ")" Block [ "else" Block ]
            | "while" "(" Expr ")" Block
            | "return" Expr
            | VAR "=" Expr | Expr
  Block   ::= "{" Stmt* "}" | Stmt
  Expr    ::= Cmp
  Cmp     ::= Add ( ("=="|"!="|"<="|">="|"<"|">") Add )*
  Add     ::= Mul ( ("+"|"-") Mul )*
  Mul     ::= Unary ( ("*"|"/"|"%"|"&"|"|"|"^") Unary )*
  Unary   ::= "-" Unary | Primary
  Primary ::= "(" Expr ")" | INT | "arg" | "host" "(" [Expr ("," Expr)*] ")" | VAR
  VAR     ::= one lowercase letter a..z (26 variables; no multi-letter names)
  INT     ::= decimal digits only (no hex, no floats, no strings)
Whitespace and ';' are skipped everywhere. Integers only, NO floats.
The last bare Expr (or `return`) supplies the 64-bit return value; otherwise 0.

host calls (all return integers, 1..5 arguments: id, a0, a1, a2, [a3=0]):
  host(0,x,y,color)      plot single pixel (x<632, y<712, color 0..15)
  host(3,x0,y,x1,color)  draw horizontal span x in [x0, x1) at row y when x0 < x1
  host(4,0,0,0)          clear the left canvas
  host(5,angle,0,0)      sin_q8 ; host(6,angle,0,0) cos_q8 (angle 0..255)
  host(7,0,0,0)          tick counter
  host(8,idx,0,0)        read scratch[idx] (idx masked 0..7)
  host(9,idx,val,0)      WRITE scratch[idx] -- the verifier detects state mutation
                         and will REJECT any candidate that writes scratch.

Rules:
  - Source must be <= 512 ASCII bytes (compiled machine code <= 2048 bytes) and contain no string literals.
  - Keep framebuffer output and the final return value IDENTICAL to the baseline across all `arg` inputs.
  - Real optimizations include hoisting loop-invariant expressions out of inner pixel loops into outer scanline loops, or replacing contiguous pixel loops with `host(3,x0,y,x1,color)` spans while keeping the exact same pixel sum.
  - Optimization example: `y=0;while(y<64){w=y/4;x=0;while(x<64){host(0,x,y,w&15);x=x+1;}y=y+1;}` -- `w=y/4` is loop-invariant, so compute it once per y, never inside x.
  - Output exactly one raw HolyRust program, nothing else."#;

impl OllamaClient {
    pub fn new(model: Option<&str>, base_url: Option<&str>, timeout: Option<u64>, api_key: Option<&str>, url: Option<&str>) -> Self {
        let base = base_url.unwrap_or("http://localhost:11434").trim_end_matches('/').to_string();
        let u = if let Some(u) = url { u.to_string() } else if base_url.is_some() {
            format!("{}/v1/chat/completions", base)
        } else {
            "http://localhost:11434/v1/chat/completions".to_string()
        };
        let key = api_key.unwrap_or("").trim().to_string();
        OllamaClient {
            model: model.unwrap_or(DEFAULT_MODEL).to_string(),
            url: u,
            timeout: timeout.unwrap_or(90),
            api_key: key,
        }
    }

    pub fn endpoint_kind(&self) -> &'static str {
        if self.url.contains("localhost") || self.url.contains("127.0.0.1") {
            if self.api_key.is_empty() { "local_ollama" } else { "openai_compatible" }
        } else { "openai_compatible" }
    }

    pub fn api_key_redacted(&self) -> bool { !self.api_key.is_empty() }

    pub fn ask(&self, goal: &str, feedback: &str) -> Result<String, String> {
        let user = format!("Goal: {}\n\nVerifier feedback on previous attempt:\n{}", goal, feedback);

        let payload = serde_json::json!({
            "model": self.model,
            "temperature": 0.2,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": user},
            ],
        });
        let body = serde_json::to_string(&payload).unwrap_or_default();
        // write body to temp file for curl
        let tmp = std::env::temp_dir().join("llm_payload.json");
        let _ = std::fs::write(&tmp, &body);
        let mut cmd = Command::new("curl");
        cmd.arg("-s").arg("-S")
            .arg("-X").arg("POST")
            .arg(&self.url)
            .arg("-H").arg("Content-Type: application/json")
            .arg("-d").arg(format!("@{}", tmp.display()))
            .arg("--max-time").arg(self.timeout.to_string());
        if !self.api_key.is_empty() {
            cmd.arg("-H").arg(format!("Authorization: Bearer {}", self.api_key));
        }
        let out = cmd.output().map_err(|e| format!("curl failed: {}", e))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!("LLM HTTP error: {}", stderr));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let data: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("json parse: {}", e))?;
        let content = data.get("choices").and_then(|c| c.get(0))
            .and_then(|c| c.get("message")).and_then(|m| m.get("content"))
            .and_then(|v| v.as_str()).unwrap_or("");
        if content.trim().is_empty() {
            return Err("LLM returned empty response".to_string());
        }
        Ok(content.trim().to_string())
    }
}

pub fn extract_source(raw: &str) -> String {
    let s = raw.trim();
    let s = if s.starts_with("```") {
        let parts: Vec<&str> = s.lines().filter(|l| !l.trim().starts_with("```")).collect();
        parts.join("\n").trim().to_string()
    } else { s.to_string() };
    let lines: Vec<String> = s.lines().map(|l| l.trim().trim_matches('`').trim().to_string()).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() { return String::new(); }
    let strip_comment = |line: &str| -> String {
        line.split("//").next().unwrap_or(line).trim().to_string()
    };
    for line in &lines {
        if line.contains("host(") || line.contains("while(") || line.contains(';') {
            return strip_comment(line);
        }
    }
    strip_comment(&lines[0])
}

pub fn validate_source(src: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if src.is_empty() { return vec!["empty_source".to_string()]; }
    if src.bytes().any(|b| b > 127) { errors.push("non_ascii".to_string()); }
    if src.len() > 512 { errors.push("too_long_over_512".to_string()); }
    if src.contains('"') || src.contains('\'') || src.contains('`') { errors.push("string_literals_unsupported".to_string()); }
    if src.matches('(').count() != src.matches(')').count() { errors.push("unbalanced_()".to_string()); }
    if src.matches('{').count() != src.matches('}').count() { errors.push("unbalanced_{}".to_string()); }
    if src.contains("||") || src.contains("&&") {
        errors.push("logical_operators_unsupported".to_string());
    }
    if src.contains(">>") || src.contains("<<") {
        errors.push("shift_operators_unsupported".to_string());
    }
    let lowered = src.to_lowercase();
    for bad in ["save ", "patch ", "jit ", "promote", "revert", "reset_scratch", "@th1", "@tr1"] {
        if lowered.contains(bad) { errors.push("shell_or_protocol_command_not_source".to_string()); }
    }
    errors
}

pub fn compact_experiment(receipt: &serde_json::Value) -> serde_json::Value {
    let d = receipt.get("decision").cloned().unwrap_or(serde_json::json!({}));
    serde_json::json!({
        "result": d.get("result").cloned().unwrap_or(serde_json::json!(null)),
        "reasons": d.get("reasons").cloned().unwrap_or(serde_json::json!([])),
        "improvement_fraction": d.get("improvement_fraction").cloned().unwrap_or(serde_json::json!(0)),
        "pixel_match": receipt.get("functional_equivalence").and_then(|v| v.get("match")).cloned().unwrap_or(serde_json::json!(false)),
        "return_match": receipt.get("functional_equivalence").and_then(|v| v.get("return_match")).cloned().unwrap_or(serde_json::json!(false)),
        "repeat_match": receipt.get("repeat_consistency").and_then(|v| v.get("match")).cloned().unwrap_or(serde_json::json!(false)),
        "state_match": receipt.get("state_integrity").and_then(|v| v.get("match")).cloned().unwrap_or(serde_json::json!(false)),
        "experiment_id": receipt.get("experiment_id").cloned().unwrap_or(serde_json::json!(null)),
    })
}

// heldout
pub const SEARCH_INPUTS: [i64; 4] = [0, 1, 2, 3];
pub const HELDOUT_INPUTS: [i64; 8] = [5, 7, 11, 13, 17, 19, 23, 29];

pub fn assert_no_leak(texts: &[String]) -> Result<(), String> {
    let patterns: Vec<String> = vec![
        "heldout".to_string(), "held-out".to_string(), "engine/heldout.py".to_string(),
        "heldout_inputs".to_string(), "search_inputs".to_string(),
        format!("{:?}", HELDOUT_INPUTS.to_vec()),
        HELDOUT_INPUTS.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","),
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

pub fn heldout_verdict(client: &mut TempleClient, baseline: &serde_json::Value, candidate_source: &str, ledger_path: &str, runs: usize) -> Result<serde_json::Value, String> {
    // disjoint check
    for a in SEARCH_INPUTS.iter() {
        if HELDOUT_INPUTS.contains(a) { return Err("search and held-out inputs must be disjoint".to_string()); }
    }
    let proposed = propose("m5_heldout", candidate_source, "held-out evaluation of accepted candidate (inputs hidden from proposer)", "no change").map_err(|e| e)?;
    let heldout_inputs = HELDOUT_INPUTS.to_vec();
    let lp = std::path::PathBuf::from(ledger_path);
    let receipt = run_experiment(client, baseline, &proposed, runs, Some(&heldout_inputs), Some(&lp))?;
    let verdict = serde_json::json!({
        "kind": "heldout_verdict",
        "schema_version": "templerust.heldout/v1",
        "experiment_id": format!("heldout-{}", now_ns()),
        "proposal_source_sha256": sha256_str(candidate_source),
        "search_inputs": SEARCH_INPUTS.to_vec(),
        "heldout_inputs": HELDOUT_INPUTS.to_vec(),
        "inputs_disjoint": true,
        "decision": receipt.get("decision").cloned().unwrap_or(serde_json::json!({})),
        "functional_equivalence": receipt.get("functional_equivalence").and_then(|v| v.get("match")).cloned().unwrap_or(serde_json::json!(false)),
        "return_equivalence": receipt.get("functional_equivalence").and_then(|v| v.get("return_match")).cloned().unwrap_or(serde_json::json!(false)),
        "repeat_consistency": receipt.get("repeat_consistency").and_then(|v| v.get("match")).cloned().unwrap_or(serde_json::json!(false)),
        "state_integrity": receipt.get("state_integrity").and_then(|v| v.get("match")).cloned().unwrap_or(serde_json::json!(false)),
        "image_sha256": receipt.get("final_active_image").and_then(|v| v.get("sha256")).cloned().unwrap_or(serde_json::json!(null)),
        "image_unchanged": receipt.get("final_active_image").and_then(|v| v.get("unchanged")).cloned().unwrap_or(serde_json::json!(false)),
        "source_experiment_id": receipt.get("experiment_id").cloned().unwrap_or(serde_json::json!(null)),
    });
    let _ = append_event(&std::path::PathBuf::from(ledger_path), verdict.clone());
    Ok(verdict)
}

fn sha256_str(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let d = h.finalize();
    let mut out = String::with_capacity(64);
    for b in d.iter() { out.push_str(&format!("{:02x}", b)); }
    out
}

fn now_ns() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() }

// run_loop
pub fn run_loop<F>(
    client: &mut TempleClient,
    baseline: &serde_json::Value,
    goal: &str,
    mut llm: F,
    max_attempts: usize,
    runs: usize,
    inputs: Option<Vec<i64>>,
    ledger_path: Option<&str>,
    model: Option<&str>,
) -> Result<serde_json::Value, String>
where
    F: FnMut(&str, &str) -> Result<String, String>,
{
    if max_attempts < 1 { return Err("max_attempts must be >= 1".to_string()); }
    let inputs = inputs.unwrap_or_else(|| INPUTS.to_vec());
    let ledger_path = ledger_path.unwrap_or(LEDGER);
    let mut guard = NoPromotionClient::new(client);
    // probes
    let _ = guard.send("promote", "probe");
    let _ = guard.send("revert", "probe probe");

    let anchors = super::engine_autonomous::load_release_anchors().unwrap_or(serde_json::json!({}));
    let image_before = super::engine_autonomous::sha256_file(&super::engine_autonomous::image_path());
    let run_id = format!("m4-{}", now_ns());
    let model_name = model.unwrap_or("scripted-fake").to_string();
    let endpoint_kind = "scripted_fake".to_string();
    let api_key_redacted = false;
    let mut feedback = "First attempt. No prior feedback.".to_string();
    let mut attempts: Vec<serde_json::Value> = Vec::new();
    let mut status = "exhausted".to_string();
    let mut accepted: Option<serde_json::Value> = None;

    for attempt in 1..=max_attempts {
        let mut attempt_receipt = serde_json::json!({
            "kind": "llm_attempt",
            "schema_version": "templerust.llm_attempt/v1",
            "run_id": run_id,
            "attempt": attempt,
            "max_attempts": max_attempts,
            "model": model_name,
            "endpoint_kind": endpoint_kind,
            "api_key_redacted": api_key_redacted,
            "goal": goal,
            "feedback": feedback,
            "release_anchor": anchors,
            "status": "pending",
        });
        // assert_no_leak
        if let Err(e) = assert_no_leak(&[goal.to_string(), feedback.clone()]) {
            attempt_receipt["status"] = serde_json::json!("llm_error");
            attempt_receipt["error"] = serde_json::json!(e);
            feedback = format!("Local model failed: {}. Return raw HolyRust source only.", e);
            let _ = append_event(&std::path::PathBuf::from(ledger_path), attempt_receipt.clone());
            attempts.push(attempt_receipt);
            continue;
        }
        let raw = match llm(goal, &feedback) {
            Ok(r) => r,
            Err(e) => {
                attempt_receipt["status"] = serde_json::json!("llm_error");
                attempt_receipt["error"] = serde_json::json!(e);
                feedback = format!("Local model failed: {}. Return raw HolyRust source only.", e);
                let _ = append_event(&std::path::PathBuf::from(ledger_path), attempt_receipt.clone());
                attempts.push(attempt_receipt);
                continue;
            }
        };
        let src = extract_source(&raw);
        let errors = validate_source(&src);
        attempt_receipt["raw_response"] = serde_json::json!(raw.chars().take(2048).collect::<String>());
        attempt_receipt["source"] = serde_json::json!(src);
        attempt_receipt["source_sha256"] = serde_json::json!(sha256_str(&src));
        attempt_receipt["static_validation"] = serde_json::json!({"ok": errors.is_empty(), "errors": errors});

        if !errors.is_empty() {
            attempt_receipt["status"] = serde_json::json!("static_invalid");
            attempt_receipt["promotion_boundary"] = serde_json::json!({
                "promote_calls": 0,
                "blocked_promote_probes": guard.blocked_attempts,
                "promotion_authorized": false,
            });
            feedback = format!("Static validation rejected your source: {}. Reply with ONLY one raw HolyRust program (integers only, <=512 ASCII bytes).", errors.join(", "));
            let _ = append_event(&std::path::PathBuf::from(ledger_path), attempt_receipt.clone());
            attempts.push(attempt_receipt);
            continue;
        }

        let proposal = match propose(&format!("m4_c{}", attempt), &src, "local LLM candidate", goal) { Ok(p) => p, Err(e) => { attempt_receipt["status"] = serde_json::json!("harness_error"); attempt_receipt["error"] = serde_json::json!(e); let _ = append_event(&std::path::PathBuf::from(ledger_path), attempt_receipt.clone()); attempts.push(attempt_receipt); continue; } };
        let lp = std::path::PathBuf::from(ledger_path);
        let experiment_receipt = match run_experiment(guard.client, baseline, &proposal, runs, Some(&inputs), Some(&lp)) {
            Ok(r) => r,
            Err(e) => {
                attempt_receipt["status"] = serde_json::json!("harness_error");
                attempt_receipt["error"] = serde_json::json!(e);
                attempt_receipt["promotion_boundary"] = serde_json::json!({
                    "promote_calls": 0,
                    "blocked_promote_probes": guard.blocked_attempts,
                    "promotion_authorized": false,
                });
                feedback = format!("Harness rejected your candidate: {}. Return valid raw HolyRust source.", e);
                let _ = append_event(&std::path::PathBuf::from(ledger_path), attempt_receipt.clone());
                attempts.push(attempt_receipt);
                continue;
            }
        };

        let d = experiment_receipt.get("decision").cloned().unwrap_or(serde_json::json!({}));
        let result = d.get("result").and_then(|v| v.as_str()).unwrap_or("");
        attempt_receipt["status"] = serde_json::json!(if result == "accept" { "accepted" } else { "rejected" });
        attempt_receipt["experiment"] = compact_experiment(&experiment_receipt);
        attempt_receipt["promotion_boundary"] = serde_json::json!({
            "promote_calls": experiment_receipt.get("final_active_image").and_then(|v| v.get("promote_calls")).cloned().unwrap_or(serde_json::json!(0)),
            "blocked_promote_probes": guard.blocked_attempts,
            "promotion_authorized": false,
            "promotion_requires_human": true,
        });
        let _ = append_event(&std::path::PathBuf::from(ledger_path), attempt_receipt.clone());
        attempts.push(attempt_receipt.clone());

        if result == "accept" {
            status = "accepted".to_string();
            accepted = Some(attempt_receipt);
            break;
        }
        let improvement = d.get("improvement_fraction").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let reasons = d.get("reasons").cloned().unwrap_or(serde_json::json!([]));
        feedback = format!("Verifier rejected candidate {}: reasons={:?}, improvement={:.4}. Keep framebuffer CRC and the return value identical across all inputs; do not write scratch.", attempt, reasons, improvement);
    }

    let image_after = super::engine_autonomous::sha256_file(&super::engine_autonomous::image_path());
    let final_state = guard.send("state", "").ok().flatten();
    let final_fields = final_state.as_ref().map(|f| state_fields(f)).unwrap_or_default();
    let summary = serde_json::json!({
        "kind": "llm_run",
        "schema_version": "templerust.llm_run/v1",
        "run_id": run_id,
        "model": model_name,
        "endpoint_kind": endpoint_kind,
        "api_key_redacted": api_key_redacted,
        "goal": goal,
        "status": status,
        "attempts": attempts.len(),
        "max_attempts": max_attempts,
        "accepted_attempt": accepted.as_ref().and_then(|a| a.get("attempt")).cloned(),
        "accepted_source_sha256": accepted.as_ref().and_then(|a| a.get("source_sha256")).cloned(),
        "promotion_boundary": {
            "promote_calls": 0,
            "blocked_promote_probes": guard.blocked_attempts,
            "promotion_authorized": false,
            "promotion_requires_human": true,
        },
        "active_slot": final_fields.get("active_name").cloned().unwrap_or_else(|| "-".to_string()),
        "slot_generation": final_fields.get("slot_generation").cloned().unwrap_or_else(|| "-".to_string()),
        "image_before": image_before,
        "image_after": image_after,
        "image_unchanged": image_before == image_after,
        "release_anchor": anchors,
    });
    let _ = append_event(&std::path::PathBuf::from(ledger_path), summary.clone());
    Ok(serde_json::json!({"status": status, "attempts": attempts, "summary": summary}))
}
