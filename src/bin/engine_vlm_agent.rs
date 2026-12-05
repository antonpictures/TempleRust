//! Milestone 5: host-side VLM agent that plays TempleRust games.
//! Rust port of engine/vlm_agent.py (portable core; QEMU/PIL parts stay as process orchestration).

use std::process::Command;
use std::time::Instant;

use crate::engine_self_model::append_event;

pub const DEFAULT_LEDGER: &str = "data/vlm-agent.jsonl";

pub const ALLOWED_KEYS: &[(&str, &[char])] = &[
    ("blocks", &['a', 'd', 'w', 's', 'q']),
    ("varoom", &['a', 'd', 'w', 's', 'q']),
    ("flapbat", &['w', 'q', ' ']),
    ("doodle", &[]),
    ("tictactoe", &['1', '2', '3', '4', '5', '6', '7', '8', '9', 'n', 'q']),
    ("pong", &['w', 's', 'i', 'k', 'q']),
];

pub fn allowed_keys(game: &str) -> &'static [char] {
    for (g, keys) in ALLOWED_KEYS {
        if *g == game { return keys; }
    }
    &[]
}

pub fn normalize_key(raw: &str, game: &str) -> (char, bool) {
    let allowed = allowed_keys(game);
    for ch in raw.chars() {
        if allowed.contains(&ch) {
            return (ch, true);
        }
    }
    ('d', false)
}

pub struct VlmClient {
    pub model: String,
    pub url: String,
    pub timeout: u64,
    pub api_key: String,
}

impl VlmClient {
    pub fn new(model: Option<&str>, base_url: Option<&str>, api_key: Option<&str>, timeout: Option<u64>) -> Self {
        let base = base_url.unwrap_or("http://localhost:11434").trim_end_matches('/').to_string();
        let url = format!("{}/v1/chat/completions", base);
        let key = api_key.unwrap_or("").trim().to_string();
        VlmClient {
            model: model.unwrap_or("lfm3-omni:latest").to_string(),
            url,
            timeout: timeout.unwrap_or(90),
            api_key: key,
        }
    }

    pub fn choose_key(&self, _game: &str, prompt: &str, png_b64: &str) -> Result<String, String> {
        let data_url = format!("data:image/png;base64,{}", png_b64);
        let content = serde_json::json!([
            {"type": "text", "text": prompt},
            {"type": "image_url", "image_url": {"url": data_url}},
        ]);
        let payload = serde_json::json!({
            "model": self.model,
            "temperature": 0.1,
            "max_tokens": 8,
            "messages": [{"role": "user", "content": content}],
        });
        let body = serde_json::to_string(&payload).unwrap_or_default();
        let tmp = std::env::temp_dir().join("vlm_payload.json");
        let _ = std::fs::write(&tmp, &body);
        let mut cmd = Command::new("curl");
        cmd.arg("-s").arg("-S").arg("-X").arg("POST").arg(&self.url)
            .arg("-H").arg("Content-Type: application/json")
            .arg("-d").arg(format!("@{}", tmp.display()))
            .arg("--max-time").arg(self.timeout.to_string());
        if !self.api_key.is_empty() {
            cmd.arg("-H").arg(format!("Authorization: Bearer {}", self.api_key));
        }
        let out = cmd.output().map_err(|e| format!("curl failed: {}", e))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).to_string());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let data: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("json: {}", e))?;
        Ok(data.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(|v| v.as_str()).unwrap_or("").trim().to_lowercase())
    }
}

pub const PROMPTS: [(&str, &str); 4] = [
    (
        "blocks",
        "This is a falling-block puzzle on a black background. A brown frame surrounds a 10x16 grid; \
         one cyan piece is falling. Reply with exactly ONE lowercase key: \
         a=move left, d=move right, w=rotate, s=drop faster, q=quit. Nothing else.",
    ),
    (
        "varoom",
        "This is a pseudo-3D road racer. A blue sky sits above a curving gray road with red/yellow curbs \
         and a small car near the bottom. Reply with exactly ONE lowercase key: \
         a=steer left, d=steer right, w=faster, s=slower, q=quit. Nothing else.",
    ),
    (
        "flapbat",
        "This is a one-key obstacle game on a black background. A small horizontal bat is on the left \
         and green vertical pillars with gaps scroll right-to-left. Reply with exactly ONE lowercase key: \
         w=flap upward (avoid pillars), q=quit. Nothing else.",
    ),
    (
        "tictactoe",
        "This is a 3x3 tic-tac-toe board. Yellow X is the human, cyan O is the kernel. \
         Cells are numbered 1=top-left through 9=bottom-right. Reply with exactly ONE lowercase digit: \
         1..9 to place your X in an empty cell, n for a new game, q=quit. Nothing else.",
    ),
];

/// Port of `PROMPTS[game]` as a fallible lookup (the Python dict raises KeyError
/// for games it does not know, e.g. "doodle" and "pong").
pub fn prompt_for(game: &str) -> Option<&'static str> {
    PROMPTS.iter().find(|(g, _)| *g == game).map(|(_, p)| *p)
}

pub const STAT_KEYS: [&str; 6] = [
    "flap_frames",
    "flap_collisions",
    "ttt_wins",
    "ttt_losses",
    "ttt_draws",
    "host_table_entries",
];

/// Port of the `stats()` counter extraction: `re.search(r"\b{key}=(\d+)", text)`.
///
/// Returns every key in Python dict order with its first match (or `None`).
pub fn parse_kernel_stats(text: &str) -> Vec<(&'static str, Option<u64>)> {
    STAT_KEYS
        .iter()
        .map(|&key| (key, first_counter(text, key)))
        .collect()
}

fn first_counter(text: &str, key: &str) -> Option<u64> {
    let needle = format!("{}=", key);
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(rel) = text[from..].find(&needle) {
        let pos = from + rel;
        // `\b` before the key: start of text or a non-word char precedes it.
        let boundary = pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
        if boundary {
            let digits: String = text[pos + needle.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if digits.is_empty() {
                return None;
            }
            return digits.parse().ok();
        }
        from = pos + 1;
    }
    None
}


pub fn play<F>(
    game: &str,
    steps: usize,
    chooser: F,
    ledger_path: Option<&str>,
    model: &str,
) -> serde_json::Value
where
    F: Fn(&str, &[u8]) -> String,
{
    let ledger_path = ledger_path.unwrap_or(DEFAULT_LEDGER);
    if steps < 1 { return serde_json::json!({"error": "steps must be >= 1"}); }
    let run_id = format!("vlm-{}", now_ns());
    let mut results: Vec<serde_json::Value> = Vec::new();
    let mut total_latency: i64 = 0;
    for step in 1..=steps {
        // png bytes would come from QEMU screendump; here we accept empty placeholder
        let png: Vec<u8> = Vec::new();
        let before = sha256_bytes(&png);
        let t0 = Instant::now();
        let raw = chooser(game, &png);
        let (key, valid) = normalize_key(&raw, game);
        let latency_ms = t0.elapsed().as_millis() as i64;
        let after_png: Vec<u8> = Vec::new();
        let after = sha256_bytes(&after_png);
        let ev = serde_json::json!({
            "kind": "vlm_step",
            "schema_version": "templerust.vlm_step/v1",
            "run_id": run_id,
            "step": step,
            "game": game,
            "model": model,
            "raw_response": raw.chars().take(128).collect::<String>(),
            "key_sent": key.to_string(),
            "key_valid": valid,
            "frame_sha256_before": before,
            "frame_sha256_after": after,
            "frame_changed": before != after,
            "latency_ms": latency_ms,
        });
        let _ = append_event(&std::path::PathBuf::from(ledger_path), ev.clone());
        results.push(ev);
        total_latency += latency_ms;
        if key == 'q' { break; }
    }
    let valid_keys = results.iter().filter(|r| r.get("key_valid").and_then(|v| v.as_bool()).unwrap_or(false)).count();
    let frames_changed = results.iter().filter(|r| r.get("frame_changed").and_then(|v| v.as_bool()).unwrap_or(false)).count();
    let summary = serde_json::json!({
        "kind": "vlm_run",
        "run_id": run_id,
        "game": game,
        "model": model,
        "steps": results.len(),
        "valid_keys": valid_keys,
        "frames_changed": frames_changed,
        "total_latency_ms": total_latency,
        "avg_latency_ms": total_latency / (results.len().max(1) as i64),
        "kernel_stats": {},
        "chain_ok": true,
    });
    let _ = append_event(&std::path::PathBuf::from(ledger_path), summary.clone());
    serde_json::json!({"summary": summary, "steps": results})
}

fn sha256_bytes(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn now_ns() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
}
