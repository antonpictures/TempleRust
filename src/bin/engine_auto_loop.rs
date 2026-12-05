//! Bounded autonomous mutation loop with tamper-evident receipts.
//! Rust port of engine/auto_loop.py.
//! Host-side only: no kernel changes. `propose(state, history)` is injected.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::time::Duration;

use crate::engine_protocol::{state_fields, TempleClient};
use crate::engine_replay::receipt_hash;

pub const MAX_CYCLES: usize = 20;

pub fn valid_command(cmd: &str) -> bool {
    (cmd.starts_with("save ") || cmd.starts_with("exec "))
        && !cmd.contains('\n')
        && cmd.len() <= 512
}

fn drain(client: &mut TempleClient) -> String {
    let _ = client.sock.set_read_timeout(Some(Duration::from_millis(150)));
    let mut out: Vec<u8> = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        match client.sock.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    let _ = client.sock.set_read_timeout(Some(client.timeout));
    String::from_utf8_lossy(&out).to_string()
}

fn wait_prompt_and_drain(client: &mut TempleClient) -> Result<String, String> {
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(6.0);
    let mut buf: Vec<u8> = Vec::new();
    let old = client.timeout;
    let _ = client.sock.set_read_timeout(Some(Duration::from_millis(200)));
    loop {
        if std::time::Instant::now() > deadline {
            let _ = client.sock.set_read_timeout(Some(old));
            return Err("prompt not observed after mutation".to_string());
        }
        let mut tmp = [0u8; 4096];
        match client.sock.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(5).any(|w| w == b"holy>") { break; }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        }
    }
    let _ = client.sock.set_read_timeout(Some(old));
    let mut out = String::from_utf8_lossy(&buf).to_string();
    out.push_str(&drain(client));
    Ok(out)
}

pub struct LoopChain {
    pub receipts: Vec<serde_json::Value>,
    pub genesis: Option<String>,
}

impl LoopChain {
    pub fn new() -> Self { LoopChain { receipts: Vec::new(), genesis: None } }
}

pub fn state_crc(client: &mut TempleClient) -> Result<String, String> {
    let frame = client.send(None, "state", "").ok_or_else(|| "state query failed".to_string())?;
    if frame.status != "OK" || frame.rtype != "STATE" { return Err("state query failed".to_string()); }
    let fields = state_fields(&frame);
    let crc = fields.get("state_crc").cloned().unwrap_or_default();
    if crc.len() != 16 { return Err(format!("malformed state_crc: {:?}", crc)); }
    Ok(crc)
}

pub fn write_cmd(client: &mut TempleClient, chain: &mut LoopChain, command: &str) -> Result<(String, serde_json::Value), String> {
    let pre = state_crc(client)?;
    let mut cmd_bytes = command.as_bytes().to_vec();
    cmd_bytes.push(b'\n');
    client.sock.write_all(&cmd_bytes).map_err(|e| e.to_string())?;
    let out = wait_prompt_and_drain(client)?;
    let post = state_crc(client)?;
    let prev = chain.receipts.last()
        .and_then(|r| r.get("hash")).and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| chain.genesis.clone().unwrap_or_default());
    let mut rec = serde_json::json!({
        "seq": (chain.receipts.len() + 1) as u64,
        "command": command,
        "pre": pre,
        "post": post,
        "prev": prev,
        "hash": "",
    });
    let h = receipt_hash(&rec);
    rec["hash"] = serde_json::json!(h);
    chain.receipts.push(rec.clone());
    Ok((out, rec))
}

pub fn read_state(client: &mut TempleClient, chain: &mut LoopChain) -> Result<serde_json::Value, String> {
    let (out, _) = write_cmd(client, chain, "inspect")?;
    let mut slots_used: i64 = 0;
    for line in out.lines() {
        if let Some(pos) = line.find("skill_slots_used=") {
            let rest = &line[pos + "skill_slots_used=".len()..];
            let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = num.parse() { slots_used = n; }
        }
    }
    let state_crc = chain.receipts.last().and_then(|r| r.get("post")).and_then(|v| v.as_str()).unwrap_or("").to_string();
    Ok(serde_json::json!({ "state_crc": state_crc, "skill_slots_used": slots_used }))
}

pub fn verify_chain(chain: &LoopChain) -> Result<bool, String> {
    let Some(genesis) = &chain.genesis else { return Err("no genesis receipt".to_string()); };
    let mut prev = genesis.clone();
    let mut seen: HashSet<u64> = HashSet::new();
    for r in &chain.receipts {
        let seq = r.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        if !seen.insert(seq) { return Err(format!("duplicate seq: {}", seq)); }
        let pre = r.get("pre").and_then(|v| v.as_str()).unwrap_or("");
        if pre != prev { return Err(format!("chain break before seq {}", seq)); }
        let h = receipt_hash(r);
        let got = r.get("hash").and_then(|v| v.as_str()).unwrap_or("");
        if got != h { return Err(format!("receipt hash mismatch at seq {}", seq)); }
        prev = r.get("post").and_then(|v| v.as_str()).unwrap_or("").to_string();
    }
    Ok(true)
}
