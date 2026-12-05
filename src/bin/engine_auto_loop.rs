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

// ---------------------------------------------------------------------------
// AutoLoop: bounded propose/repair/heal loop (port of the Python class)
// ---------------------------------------------------------------------------

pub const ALLOWED_START: [&str; 2] = ["save ", "exec "];
pub const DEFAULT_LOG: &str = "data/auto-swarm-receipt.jsonl";

/// Optional scar ecology hooks. Default is a no-op so the loop is usable
/// without the stigmergy ledger.
pub trait ScarSink {
    fn drop_scar(&mut self, _slot: &str, _cmd: &str, _err: &str, _pre: &str) {}
    fn heal(&mut self, _slot: &str, _cmd: &str, _pre: &str, _post: &str, _seq: u64) -> String {
        String::new()
    }
}

pub struct NoScars;
impl ScarSink for NoScars {}

/// `[JIT_ERR]` line picker: first line containing the marker, else "slot overflow".
pub fn parse_jit_error(out: &str) -> String {
    out.lines()
        .find(|line| line.contains("[JIT_ERR]"))
        .map(|line| line.trim().to_string())
        .unwrap_or_else(|| "slot overflow".to_string())
}

/// `re.match(r"save\s+([a-zA-Z0-9_-]+)", cmd)`.
pub fn save_slot(cmd: &str) -> Option<String> {
    let rest = cmd.strip_prefix("save")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let name: String = rest
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

/// `cmd.split()[1] if cmd.startswith("save ") else "_"`.
pub fn slot_name_for(cmd: &str) -> String {
    if cmd.starts_with("save ") {
        cmd.split_whitespace().nth(1).unwrap_or("_").to_string()
    } else {
        "_".to_string()
    }
}

/// The `seen_cmds` / `seen_skills` bookkeeping of `AutoLoop.run`.
#[derive(Debug, Default, Clone)]
pub struct CommandGate {
    seen_cmds: HashSet<String>,
    seen_skills: HashSet<String>,
}

impl CommandGate {
    pub fn new() -> Self { Self::default() }

    /// Reject invalid or repeated commands; on acceptance remember it and any
    /// `save <name>` skill.
    pub fn admit(&mut self, cmd: &str) -> bool {
        if !valid_command(cmd) || self.seen_cmds.contains(cmd) {
            return false;
        }
        self.seen_cmds.insert(cmd.to_string());
        if let Some(skill) = save_slot(cmd) {
            self.seen_skills.insert(skill);
        }
        true
    }

    pub fn seen_cmds(&self) -> usize { self.seen_cmds.len() }
    pub fn seen_skills(&self) -> Vec<String> {
        let mut v: Vec<String> = self.seen_skills.iter().cloned().collect();
        v.sort();
        v
    }
}

pub struct AutoLoop<'a, F>
where
    F: FnMut(&serde_json::Value, &[serde_json::Value]) -> String,
{
    pub client: &'a mut TempleClient,
    pub chain: LoopChain,
    pub propose: F,
    pub log_path: Option<String>,
    pub records: Vec<serde_json::Value>,
    pub ecology: Option<&'a mut dyn ScarSink>,
    pub gate: CommandGate,
}

impl<'a, F> AutoLoop<'a, F>
where
    F: FnMut(&serde_json::Value, &[serde_json::Value]) -> String,
{
    pub fn new(
        client: &'a mut TempleClient,
        propose: F,
        log_path: Option<String>,
        ecology: Option<&'a mut dyn ScarSink>,
    ) -> Self {
        AutoLoop {
            client,
            chain: LoopChain::new(),
            propose,
            log_path,
            records: Vec::new(),
            ecology,
            gate: CommandGate::new(),
        }
    }

    /// seq 0 is anchored to a freshly reset kernel state.
    pub fn anchor(&mut self) -> Result<String, String> {
        self.client
            .sock
            .write_all(b"reset\n")
            .map_err(|e| e.to_string())?;
        wait_prompt_and_drain(self.client)?;
        let crc = state_crc(self.client)?;
        self.chain.genesis = Some(crc.clone());
        Ok(crc)
    }

    fn read_state(&mut self) -> Result<serde_json::Value, String> {
        let mut state = read_state(self.client, &mut self.chain)?;
        if let Some(obj) = state.as_object_mut() {
            obj.insert("skills".into(), serde_json::json!(self.gate.seen_skills()));
        }
        Ok(state)
    }

    fn write(&mut self, cmd: &str) -> Result<(String, serde_json::Value), String> {
        write_cmd(self.client, &mut self.chain, cmd)
    }

    fn scar_slot_heal(&mut self, slot: &str, cmd: &str, pre: &str, post: &str, seq: u64) -> String {
        match self.ecology.as_mut() {
            Some(eco) => eco.heal(slot, cmd, pre, post, seq),
            None => String::new(),
        }
    }

    fn scar_slot_drop(&mut self, slot: &str, cmd: &str, err: &str, pre: &str) {
        if let Some(eco) = self.ecology.as_mut() {
            eco.drop_scar(slot, cmd, err, pre);
        }
    }

    pub fn run(&mut self, cycles: usize) -> Result<serde_json::Value, String> {
        let n = cycles.clamp(1, MAX_CYCLES);
        self.anchor()?;
        let mut accepted = 0u32;
        let mut rejected = 0u32;
        for _ in 0..n {
            let state = self.read_state()?;
            let cmd = (self.propose)(&state, &self.records);
            if !self.gate.admit(&cmd) {
                rejected += 1;
                continue;
            }
            let slot = slot_name_for(&cmd);
            let (mut out, mut rec) = self.write(&cmd)?;
            if out.contains("[JIT_ERR]") {
                let err = parse_jit_error(&out);
                self.scar_slot_drop(&slot, &cmd, &err, rec.get("pre").and_then(|v| v.as_str()).unwrap_or(""));
                let mut repair_state = state.clone();
                if let Some(obj) = repair_state.as_object_mut() {
                    obj.insert("error".into(), serde_json::json!(err));
                }
                let repair = (self.propose)(&repair_state, &self.records);
                if !self.gate.admit(&repair) {
                    rejected += 1;
                    continue;
                }
                let (out2, rec2) = self.write(&repair)?;
                out = out2;
                rec = rec2;
                if out.contains("[JIT_ERR]") {
                    self.scar_slot_drop(&slot, &repair, "JIT_ERR after repair", rec.get("pre").and_then(|v| v.as_str()).unwrap_or(""));
                    rejected += 1;
                    continue;
                }
                let pre = rec.get("pre").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let post = rec.get("post").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let seq = rec.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
                let proof = self.scar_slot_heal(&slot, &repair, &pre, &post, seq);
                if !proof.is_empty() {
                    rec["proof_of_swimming"] = serde_json::json!(proof);
                }
            } else {
                let pre = rec.get("pre").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let post = rec.get("post").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let seq = rec.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
                let proof = self.scar_slot_heal(&slot, &cmd, &pre, &post, seq);
                if !proof.is_empty() {
                    rec["proof_of_swimming"] = serde_json::json!(proof);
                }
            }
            self.records.push(rec);
            accepted += 1;
        }
        let chain_ok = if self.chain.receipts.is_empty() { true } else { verify_chain(&self.chain)? };
        let final_state_crc = self
            .chain
            .receipts
            .last()
            .and_then(|r| r.get("post"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| self.chain.genesis.clone());
        if let Some(path) = &self.log_path {
            if let Some(parent) = std::path::Path::new(path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut body = String::new();
            for rec in &self.records {
                body.push_str(&serde_json::to_string(rec).unwrap_or_default());
                body.push('\n');
            }
            let _ = std::fs::write(path, body);
        }
        Ok(serde_json::json!({
            "cycles": n,
            "accepted": accepted,
            "rejected": rejected,
            "final_state_crc": final_state_crc,
            "chain_ok": chain_ok,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jit_error_picks_marker_line() {
        let out = "noise\n[JIT_ERR] unexpected token at 12\nmore";
        assert_eq!(parse_jit_error(out), "[JIT_ERR] unexpected token at 12");
        assert_eq!(parse_jit_error("no error"), "slot overflow");
    }

    #[test]
    fn save_slot_matches_regex_semantics() {
        assert_eq!(save_slot("save wave host(0,0,0,0);0"), Some("wave".into()));
        assert_eq!(save_slot("save my-skill_2 x=1"), Some("my-skill_2".into()));
        assert_eq!(save_slot("save"), None);
        assert_eq!(save_slot("saved wave"), None);
        assert_eq!(save_slot("exec wave"), None);
    }

    #[test]
    fn slot_name_for_uses_second_word() {
        assert_eq!(slot_name_for("save wave host(0,0,0,0);0"), "wave");
        assert_eq!(slot_name_for("exec wave"), "_");
    }

    #[test]
    fn gate_rejects_invalid_and_repeats() {
        let mut g = CommandGate::new();
        assert!(g.admit("save a host(4,0,0,0);0"));
        assert!(!g.admit("save a host(4,0,0,0);0"), "repeat must be rejected");
        assert!(!g.admit("jit 1+1"), "invalid prefix must be rejected");
        assert!(g.admit("exec a"));
        assert_eq!(g.seen_cmds(), 2);
        assert_eq!(g.seen_skills(), vec!["a".to_string()]);
    }
}
