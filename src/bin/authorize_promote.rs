//! Human key-turn CLI to promote an accepted candidate / O(1) revert.
//! Pure Rust port of tools/authorize_promote.py + engine/authorize.py,
//! with a self-contained COM1 client (no kernel `crate::crypto` dependency).
//!
//! Usage: authorize_promote --sock /tmp/temple-com1.sock [--ledger P]
//!        [--run-id ID] [--attempt N] [--slot NAME]
//!        authorize_promote --sock S --revert <active_sha> [<prev_sha>]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const DEFAULT_LEDGER: &str = "data/llm-receipt.jsonl";
const DEFAULT_AUDIT: &str = "data/events.jsonl";

fn sha256(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn build_request(seq: u64, command: &str, args: &str) -> Vec<u8> {
    let mut s = format!("@TH1 {} {}", seq, command);
    if !args.is_empty() { s.push(' '); s.push_str(args); }
    s.push('\n');
    s.into_bytes()
}

#[derive(Debug, Clone)]
struct Frame {
    seq: u64,
    status: String,
    rtype: String,
    payload: String,
}

fn parse_frame(line: &[u8]) -> Option<Frame> {
    let text = String::from_utf8_lossy(line);
    let line = text.trim_end();
    if !line.starts_with("@TR1 ") { return None; }
    let (prefix, crc_hex) = line.rsplit_once(' ')?;
    if crc_hex.len() != 8 { return None; }
    let want = u32::from_str_radix(crc_hex, 16).ok()?;
    if want != crc32(prefix.as_bytes()) { return None; }
    let f: Vec<&str> = line.split(' ').collect();
    if f.len() < 5 { return None; }
    Some(Frame {
        seq: f[1].parse().ok()?,
        status: f[2].to_string(),
        rtype: f[3].to_string(),
        payload: f[4..].join(" "),
    })
}

fn state_fields(f: &Frame) -> HashMap<String, String> {
    f.payload.split(' ').filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

struct Client {
    sock: UnixStream,
    buf: Vec<u8>,
    seq: u64,
}

impl Client {
    fn connect(path: &str) -> Result<Self, String> {
        let sock = UnixStream::connect(path).map_err(|e| e.to_string())?;
        sock.set_read_timeout(Some(Duration::from_millis(300))).ok();
        let mut c = Self { sock, buf: Vec::new(), seq: 0 };
        c.wait_prompt(Duration::from_secs(15));
        Ok(c)
    }
    fn wait_prompt(&mut self, limit: Duration) {
        let start = Instant::now();
        let mut buf = Vec::new();
        while start.elapsed() < limit && !buf.windows(5).any(|w| w == b"holy>") {
            let mut tmp = [0u8; 4096];
            match self.sock.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => continue,
            }
        }
        if let Some(i) = buf.windows(5).rposition(|w| w == b"holy>") {
            self.buf = buf[i + 5..].to_vec();
        }
    }
    fn next_seq(&mut self) -> u64 { self.seq += 1; self.seq }
    fn send(&mut self, command: &str, args: &str) -> Option<Frame> {
        let seq = self.next_seq();
        self.sock.write_all(&build_request(seq, command, args)).ok()?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=pos).collect();
                if let Some(frame) = parse_frame(&line) {
                    if frame.seq == seq { return Some(frame); }
                }
                continue;
            }
            if Instant::now() >= deadline { return None; }
            let mut tmp = [0u8; 4096];
            match self.sock.read(&mut tmp) {
                Ok(0) => return None,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(_) => return None,
            }
        }
    }
    fn state(&mut self) -> Result<HashMap<String, String>, String> {
        let f = self.send("state", "").ok_or("state query failed")?;
        Ok(state_fields(&f))
    }
}

fn read_jsonl(path: &Path) -> Vec<serde_json::Value> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new(); };
    text.lines().filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn canonical(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "null".into(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        serde_json::Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        serde_json::Value::Object(o) => {
            let mut keys: Vec<_> = o.keys().collect();
            keys.sort();
            format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), canonical(&o[*k]))).collect::<Vec<_>>().join(","))
        }
    }
}

fn chain_ok(path: &Path) -> bool {
    let records = read_jsonl(path);
    let mut prev = String::new();
    for r in &records {
        let mut v = r.clone();
        if let Some(o) = v.as_object_mut() { o.remove("event_hash"); }
        let hash = sha256(&canonical(&v));
        if r.get("event_hash").and_then(|x| x.as_str()) != Some(hash.as_str()) { return false; }
        if r.get("previous_event_hash").and_then(|x| x.as_str()).unwrap_or("") != prev { return false; }
        prev = hash;
    }
    !records.is_empty()
}

fn select_attempt(records: &[serde_json::Value], run_id: Option<&str>, attempt: Option<i64>) -> Result<serde_json::Value, String> {
    let mut candidates: Vec<&serde_json::Value> = records.iter()
        .filter(|r| r.get("kind").and_then(|v| v.as_str()) == Some("llm_attempt")).collect();
    if let Some(rid) = run_id {
        candidates.retain(|r| r.get("run_id").and_then(|v| v.as_str()) == Some(rid));
    }
    if let Some(a) = attempt {
        candidates.retain(|r| r.get("attempt").and_then(|v| v.as_i64()) == Some(a));
    } else {
        candidates.retain(|r| r.get("status").and_then(|v| v.as_str()) == Some("accepted"));
    }
    let target = candidates.last().ok_or("no matching accepted llm_attempt receipt found in ledger")?.to_string();
    let v: serde_json::Value = serde_json::from_str(&target).unwrap();
    let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("");
    let result = v.get("experiment").and_then(|e| e.get("result")).and_then(|x| x.as_str()).unwrap_or("");
    if status != "accepted" || result != "accept" {
        return Err(format!("refusing to promote non-accepted attempt (status={:?})", status));
    }
    Ok(v)
}

fn stage(client: &mut Client, name: &str, source: &str, sha: &str) -> Result<(), String> {
    let f = client.send("stage_begin", &format!("{} {} {}", name, source.len(), sha)).ok_or("stage_begin failed")?;
    if f.status != "OK" { return Err("stage_begin rejected".into()); }
    let hex: String = source.as_bytes().iter().map(|b| format!("{:02x}", b)).collect();
    let mut off = 0usize;
    let mut pos = 0usize;
    while pos < hex.len() {
        let end = (pos + 384).min(hex.len());
        let part = &hex[pos..end];
        let f = client.send("stage_data", &format!("{} {} {}", name, off, part)).ok_or("stage_data failed")?;
        if f.status != "OK" { return Err("stage_data rejected".into()); }
        off += part.len() / 2;
        pos = end;
    }
    let f = client.send("stage_commit", name).ok_or("stage_commit failed")?;
    if f.status != "OK" { return Err("stage_commit rejected".into()); }
    Ok(())
}

fn promote(client: &mut Client, ledger: &str, run_id: Option<&str>, attempt: Option<i64>, slot: &str, audit: &str) -> Result<serde_json::Value, String> {
    if slot.is_empty() || !slot.is_ascii() || slot.len() > 16 {
        return Err(format!("slot_name must be 1..16 ASCII bytes: {:?}", slot));
    }
    let lp = Path::new(ledger);
    if !lp.exists() || !chain_ok(lp) { return Err(format!("ledger hash chain invalid or missing: {}", ledger)); }
    let target = select_attempt(&read_jsonl(lp), run_id, attempt)?;
    let src = target.get("source").and_then(|v| v.as_str()).unwrap_or("");
    if src.is_empty() { return Err("accepted receipt missing candidate source".into()); }
    let computed = sha256(src);
    if Some(computed.as_str()) != target.get("source_sha256").and_then(|v| v.as_str()) {
        return Err("candidate source SHA-256 mismatch against receipt".into());
    }
    let before = client.state()?;
    let gen_before: i64 = before.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);
    stage(client, slot, src, &computed)?;
    let prom = client.send("promote", &format!("{} {}", slot, computed)).ok_or("kernel promote failed")?;
    if prom.status != "OK" { return Err(format!("kernel promote failed: {:?}", prom)); }
    let after = client.state()?;
    let gen_after: i64 = after.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);
    if after.get("active_name").map(String::as_str) != Some(slot)
        || after.get("active_hash").map(String::as_str) != Some(&computed[..16])
        || after.get("active_hook").map(String::as_str) != Some("jit")
        || gen_after != gen_before + 1 {
        return Err(format!("post-promote state verification failed: {:?}", after));
    }
    let event = serde_json::json!({
        "kind": "human_promotion",
        "authorized_by": "human_cli",
        "ts_ns": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64,
        "source_ledger": Path::new(ledger).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
        "run_id": target.get("run_id"),
        "attempt": target.get("attempt"),
        "experiment_id": target.get("experiment").and_then(|e| e.get("experiment_id")),
        "slot_name": slot,
        "source_sha256": computed,
        "boot_id": after.get("boot_id"),
        "prev_name": after.get("prev_name"),
        "prev_hash_prefix": after.get("prev_hash"),
        "slot_generation_before": gen_before,
        "slot_generation_after": gen_after,
    });
    let path = Path::new(audit);
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).ok(); }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let mut v = event.clone();
        if let Some(o) = v.as_object_mut() { o.remove("event_hash"); }
        let hash = sha256(&canonical(&v));
        let mut ev = event.clone();
        ev.as_object_mut().unwrap().insert("event_hash".into(), serde_json::json!(hash));
        let _ = writeln!(f, "{}", serde_json::to_string(&ev).unwrap_or_default());
    }
    Ok(event)
}

fn revert(client: &mut Client, active: &str, prev: Option<&str>) -> Result<serde_json::Value, String> {
    let before = client.state()?;
    let gen_before: i64 = before.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);
    let p = prev.unwrap_or("");
    let r = client.send("revert", &format!("{} {}", active, p)).ok_or("kernel revert failed")?;
    if r.status != "OK" { return Err(format!("kernel revert failed: {:?}", r)); }
    let after = client.state()?;
    let gen_after: i64 = after.get("slot_generation").and_then(|v| v.parse().ok()).unwrap_or(0);
    if gen_after != gen_before + 1 { return Err(format!("post-revert state verification failed: {:?}", after)); }
    Ok(serde_json::json!({
        "kind": "human_revert",
        "authorized_by": "human_cli",
        "ts_ns": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64,
        "expected_active_sha256": active,
        "expected_prev_sha256": p,
        "slot_generation_before": gen_before,
        "slot_generation_after": gen_after,
    }))
}

fn value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") { println!("{}", USAGE); return; }
    let sock = value(&args, "--sock").unwrap_or_else(|| "/tmp/temple-com1.sock".into());
    let ledger = value(&args, "--ledger").unwrap_or_else(|| format!("{}/{}", env!("CARGO_MANIFEST_DIR"), DEFAULT_LEDGER));
    let audit = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), DEFAULT_AUDIT);
    let slot = value(&args, "--slot").unwrap_or_else(|| "varoom_opt".into());
    let run_id = value(&args, "--run-id");
    let attempt = value(&args, "--attempt").and_then(|s| s.parse().ok());
    let mut client = match Client::connect(&sock) {
        Ok(c) => c,
        Err(e) => { eprintln!("[HUMAN] connect {}: {}", sock, e); std::process::exit(1); }
    };
    let result = if let Some(i) = args.iter().position(|a| a == "--revert") {
        let active = args.get(i + 1).cloned().unwrap_or_default();
        let prev = args.get(i + 2).cloned();
        revert(&mut client, &active, prev.as_deref()).map(|ev| ("[HUMAN-REVERT]", ev))
    } else {
        promote(&mut client, &ledger, run_id.as_deref(), attempt, &slot, &audit).map(|ev| ("[HUMAN-PROMOTE]", ev))
    };
    match result {
        Ok((tag, ev)) => println!("{} {}", tag, serde_json::to_string(&ev).unwrap_or_default()),
        Err(e) => { eprintln!("[HUMAN] {}", e); std::process::exit(1); }
    }
}

const USAGE: &str = "authorize_promote — human-authorized COM1 slot promote / O(1) revert\n\
  --sock PATH       COM1 socket (default /tmp/temple-com1.sock)\n\
  --ledger PATH     LLM receipt ledger (default data/llm-receipt.jsonl)\n\
  --run-id ID       specific accepted run\n\
  --attempt N       specific attempt number\n\
  --slot NAME       slot name (default varoom_opt)\n\
  --revert SHA [PREV]  revert active slot";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_and_framing() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let frame = build_request(1, "state", "");
        assert_eq!(frame, b"@TH1 1 state\n");
        let prefix = "@TR1 1 OK ACK a=1 b=2";
        let line = format!("{} {:08x}\n", prefix, crc32(prefix.as_bytes()));
        let f = parse_frame(line.as_bytes()).unwrap();
        assert_eq!(f.seq, 1);
        assert_eq!(f.status, "OK");
        assert!(!f.payload.is_empty());
        assert_eq!(state_fields(&f).get("a").map(String::as_str), Some("1"));
        assert!(parse_frame(b"@TR1 1 OK ACK deadbeef\n").is_none());
    }

    #[test]
    fn sha_and_ledger_selection() {
        assert_eq!(sha256("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let recs: Vec<serde_json::Value> = serde_json::from_str(
            r#"[{"kind":"llm_attempt","status":"accepted","attempt":1,"run_id":"x","experiment":{"result":"accept"},"source":"a","source_sha256":"x"}]"#).unwrap();
        let t = select_attempt(&recs, Some("x"), None).unwrap();
        assert_eq!(t.get("source").and_then(|v| v.as_str()), Some("a"));
        assert!(select_attempt(&recs, Some("missing"), None).is_err());
    }
}
