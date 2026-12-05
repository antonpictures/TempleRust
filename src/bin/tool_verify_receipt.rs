//! Standalone TempleRust receipt verifier (pure Rust, no engine imports).
//! Full port of tools/verify_receipt.py: hash chain, experiment decisions,
//! source hashes, promotion boundaries and the kernel image seal.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub fn event_hash(ev: &Value) -> String {
    let mut ev = ev.clone();
    if let Some(obj) = ev.as_object_mut() {
        obj.remove("event_hash");
    }
    let canon = canonical_json(&ev);
    sha256_str(&canon)
}

pub fn read_events(path: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str(line) {
                out.push(v);
            }
        }
    }
    out
}

pub fn verify_chain(events: &[Value]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut prev: Option<Value> = None;
    for (i, ev) in events.iter().enumerate() {
        let peh = ev
            .get("previous_event_hash")
            .filter(|v| !v.is_null())
            .cloned();
        if peh != prev {
            errors.push(format!("event {}: previous_event_hash != prior hash", i));
        }
        if ev.get("event_hash").and_then(|v| v.as_str()) != Some(&event_hash(ev)) {
            errors.push(format!("event {}: event_hash mismatch (tampered payload)", i));
        }
        prev = ev.get("event_hash").filter(|v| !v.is_null()).cloned();
    }
    errors
}

fn median(mut xs: Vec<f64>) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    }
}

fn sorted_strings(v: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = v
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn f(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or(&Value::Null)
}

pub fn verify_experiment(ev: &Value, known_images: &[String]) -> Vec<String> {
    let mut errors = Vec::new();
    let d = get(ev, "decision");
    let m = get(ev, "measurements");
    let anchor = get(ev, "release_anchor");
    let final_active = get(ev, "final_active_image");
    let per = match m.get("per_input").and_then(|x| x.as_array()) {
        Some(p) if !p.is_empty() => p,
        _ => return errors,
    };

    let mut imps: Vec<f64> = Vec::new();
    let mut pixel_ok = true;
    let mut ret_ok = true;
    let mut repeat_ok = true;
    let mut state_ok = true;

    for e in per {
        let b = get(e, "baseline");
        let c = get(e, "candidate");
        let bc = match b.get("cycles").and_then(|x| x.as_array()) {
            Some(v) if !v.is_empty() => v,
            _ => {
                errors.push("empty cycle samples".into());
                continue;
            }
        };
        let cc = match c.get("cycles").and_then(|x| x.as_array()) {
            Some(v) if !v.is_empty() => v,
            _ => {
                errors.push("empty cycle samples".into());
                continue;
            }
        };
        let bm = median(bc.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect());
        let cm = median(cc.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect());
        imps.push(if bm != 0.0 { (bm - cm) / bm } else { 0.0 });
        if b.get("framebuffer_crc") != c.get("framebuffer_crc") {
            pixel_ok = false;
        }
        if b.get("ret") != c.get("ret") {
            ret_ok = false;
        }
        let crc_mm = c.get("crc_mismatches").and_then(|x| x.as_i64()).unwrap_or(0);
        let ret_mm = c.get("ret_mismatches").and_then(|x| x.as_i64()).unwrap_or(0);
        if crc_mm != 0 || ret_mm != 0 {
            repeat_ok = false;
        }
        if c.get("state_ok").and_then(|x| x.as_bool()) != Some(true) {
            state_ok = false;
        }
    }

    if !imps.is_empty() {
        let recorded = d.get("improvement_fraction").and_then(|x| x.as_f64());
        let min_imp = imps.iter().cloned().fold(f64::INFINITY, f64::min);
        match recorded {
            None => errors.push(format!(
                "improvement mismatch: recomputed={} recorded=None",
                min_imp
            )),
            Some(r) if (min_imp - r).abs() > 1e-9 => errors.push(format!(
                "improvement mismatch: recomputed={} recorded={}",
                min_imp, r
            )),
            _ => {}
        }
    }

    let mut expected: Vec<String> = Vec::new();
    if !pixel_ok {
        expected.push("functional_equivalence_failed".into());
    }
    if !ret_ok {
        expected.push("return_value_mismatch".into());
    }
    if !repeat_ok {
        expected.push("repeat_inconsistency".into());
    }
    if !state_ok {
        expected.push("state_integrity_failed".into());
    }
    if !imps.is_empty() {
        let min_imp = imps.iter().cloned().fold(f64::INFINITY, f64::min);
        if min_imp < f(d, "threshold") {
            expected.push("insufficient_improvement".into());
        }
    }
    if expected.is_empty() {
        expected.push("all_policy_checks_passed".into());
    }

    let recorded_reasons = sorted_strings(d.get("reasons"));
    let mut expected_sorted = expected.clone();
    expected_sorted.sort();
    if expected_sorted != recorded_reasons {
        let mut recorded_raw = sorted_strings(d.get("reasons"));
        recorded_raw.sort();
        errors.push(format!(
            "decision reasons mismatch: recomputed={:?} recorded={:?}",
            expected, recorded_raw
        ));
    }
    let expected_result = if expected == vec!["all_policy_checks_passed".to_string()] {
        "accept"
    } else {
        "reject"
    };
    if d.get("result").and_then(|x| x.as_str()) != Some(expected_result) {
        errors.push(format!(
            "decision result mismatch: recomputed={} recorded={}",
            expected_result,
            d.get("result").and_then(|x| x.as_str()).unwrap_or("None")
        ));
    }

    let anchor_image = anchor
        .get("image_sha256")
        .and_then(|x| x.as_str())
        .unwrap_or_default();
    if !known_images.iter().any(|k| k == anchor_image) {
        errors.push(format!("unknown/historical image anchor {}", anchor_image));
    }
    if final_active.get("sha256").and_then(|x| x.as_str()) != Some(anchor_image)
        || final_active.get("unchanged").and_then(|x| x.as_bool()) != Some(true)
    {
        errors.push("kernel image seal broken during experiment".into());
    }
    let promote_calls = final_active
        .get("promote_calls")
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let promo_auth = final_active
        .get("promotion_authorized")
        .and_then(|x| x.as_bool());
    if promote_calls != 0 || promo_auth != Some(false) {
        errors.push("autonomous promotion boundary violated".into());
    }
    errors
}

pub fn verify_attempt(ev: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    if ev.get("kind").and_then(|x| x.as_str()) != Some("llm_attempt") {
        return errors;
    }
    let src = ev.get("source").and_then(|x| x.as_str()).unwrap_or("");
    let sha = sha256_str(&src.chars().map(|c| if (c as u32) < 128 { c } else { '?' }).collect::<String>());
    if ev.get("source_sha256").and_then(|x| x.as_str()) != Some(&sha) {
        errors.push("llm_attempt source_sha256 mismatch".into());
    }
    let pb = get(ev, "promotion_boundary");
    let calls = pb.get("promote_calls").and_then(|x| x.as_i64()).unwrap_or(0);
    let auth = pb.get("promotion_authorized").and_then(|x| x.as_bool());
    if calls != 0 || auth != Some(false) {
        errors.push("llm_attempt promotion boundary violated".into());
    }
    errors
}

fn root_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn manifest_image() -> (Option<String>, Vec<String>) {
    let path = root_dir().join("RELEASE-MANIFEST.json");
    let mut known = Vec::new();
    let mut expected = None;
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            if let Some(s) = v.get("image_sha256").and_then(|x| x.as_str()) {
                expected = Some(s.to_string());
            }
            if let Some(obj) = v.as_object() {
                for (k, val) in obj {
                    if k.ends_with("_image_sha256") {
                        if let Some(s) = val.as_str() {
                            known.push(s.to_string());
                        }
                    }
                }
            }
        }
    }
    (expected, known)
}

/// json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=True)
fn canonical_json(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => quote_ascii(s),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical_json).collect::<Vec<_>>().join(",")
        ),
        Value::Object(o) => {
            let mut keys: Vec<_> = o.keys().collect();
            keys.sort();
            format!(
                "{{{}}}",
                keys.iter()
                    .map(|k| format!("{}:{}", quote_ascii(k), canonical_json(&o[*k])))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    }
}

fn quote_ascii(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{08}' => o.push_str("\\b"),
            '\u{0c}' => o.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let cp = c as u32;
                if cp <= 0xffff {
                    o.push_str(&format!("\\u{:04x}", cp));
                } else {
                    let n = cp - 0x10000;
                    o.push_str(&format!(
                        "\\u{:04x}\\u{:04x}",
                        0xd800 + (n >> 10),
                        0xdc00 + (n & 0x3ff)
                    ));
                }
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn sha256_str(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

/// CLI entry point. Usage: tool_verify_receipt [file.jsonl ...] [--image-sha256 HEX]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut image_sha: Option<String> = None;
    let mut idx = 0usize;
    while idx < args.len() {
        if args[idx] == "--image-sha256" {
            image_sha = args.get(idx + 1).cloned();
            idx += 2;
        } else {
            idx += 1;
        }
    }

    let (manifest_expected, manifest_known) = manifest_image();
    let expected = match image_sha.or(manifest_expected) {
        Some(e) => e,
        None => {
            println!("FAIL: no expected kernel image SHA-256 (use --image-sha256)");
            std::process::exit(2);
        }
    };
    let mut known = manifest_known;
    if !known.iter().any(|k| k == &expected) {
        known.push(expected.clone());
    }

    let mut all_ok = true;
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--image-sha256" {
            i += 2;
            continue;
        }
        let p = args[i].clone();
        i += 1;
        let events = read_events(Path::new(&p));
        let mut errors = verify_chain(&events);
        let mut experiments = 0usize;
        let mut attempts = 0usize;
        for ev in &events {
            match ev.get("kind").and_then(|x| x.as_str()) {
                Some("experiment") => {
                    experiments += 1;
                    let id = ev
                        .get("experiment_id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("?");
                    for e in verify_experiment(ev, &known) {
                        errors.push(format!("experiment {}: {}", id, e));
                    }
                }
                Some("llm_attempt") => {
                    attempts += 1;
                    let id = ev
                        .get("attempt")
                        .and_then(|x| x.as_i64())
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "?".into());
                    for e in verify_attempt(ev) {
                        errors.push(format!("attempt {}: {}", id, e));
                    }
                }
                _ => {}
            }
        }
        let ok = errors.is_empty();
        all_ok = all_ok && ok;
        let seal = if expected.len() >= 16 { &expected[..16] } else { &expected };
        println!(
            "{}: {} events={} experiments={} attempts={} chain_ok={} image_seal={}",
            p,
            if ok { "PASS" } else { "FAIL" },
            events.len(),
            experiments,
            attempts,
            verify_chain(&events).is_empty(),
            seal
        );
        for e in errors.iter().take(20) {
            println!("  ERROR {}", e);
        }
    }
    println!(
        "RECEIPT_VERIFIER: {}",
        if all_ok { "ALL_PASS" } else { "FAILURES_PRESENT" }
    );
    std::process::exit(if all_ok { 0 } else { 1 });
}
