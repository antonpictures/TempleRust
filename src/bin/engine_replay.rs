//! Host-side observational mutation ledger over the kernel's state fingerprint.
//! Rust port of engine/replay_log.py.
//!
//! Records (seq, command, pre_hash, post_hash) for each raw COM1 shell mutation.
//! Strictly observational: it never issues promote/revert and never changes kernel code.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use crate::engine_protocol::{state_fields, TempleClient};

pub fn receipt_hash(receipt: &serde_json::Value) -> String {
    let pre = receipt.get("pre").and_then(|v| v.as_str()).unwrap_or("");
    let seq = receipt.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
    let command = receipt.get("command").and_then(|v| v.as_str()).unwrap_or("");
    let post = receipt.get("post").and_then(|v| v.as_str()).unwrap_or("");
    let payload = format!("{}|{}|{}|{}", pre, seq, command, post);
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest;
    hasher.update(payload.as_bytes());
    let d = hasher.finalize();
    let mut out = String::with_capacity(16);
    for b in d.iter().take(8) {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

#[derive(Debug)]
pub struct ReceiptError(pub String);
impl std::fmt::Display for ReceiptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}", self.0) }
}
impl std::error::Error for ReceiptError {}

pub struct MutationLog<'a> {
    pub client: &'a mut TempleClient,
    pub receipts: Vec<serde_json::Value>,
    pub genesis: Option<String>,
}

impl<'a> MutationLog<'a> {
    pub fn new(client: &'a mut TempleClient) -> Self {
        MutationLog { client, receipts: Vec::new(), genesis: None }
    }

    pub fn state_crc(&mut self) -> Result<String, ReceiptError> {
        let frame = self.client.send(None, "state", "")
            .ok_or_else(|| ReceiptError("state query failed".to_string()))?;
        if frame.status != "OK" || frame.rtype != "STATE" {
            return Err(ReceiptError("state query failed".to_string()));
        }
        let fields = state_fields(&frame);
        let crc = fields.get("state_crc").cloned().unwrap_or_default();
        if crc.len() != 16 {
            return Err(ReceiptError(format!("malformed state_crc: {:?}", crc)));
        }
        Ok(crc)
    }

    pub fn wait_prompt(&mut self, deadline_s: f64) -> Result<(), ReceiptError> {
        let deadline = Instant::now() + Duration::from_secs_f64(deadline_s);
        let mut buf: Vec<u8> = Vec::new();
        let old_timeout = self.client.timeout;
        self.client.sock.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| ReceiptError(e.to_string()))?;
        while Instant::now() < deadline {
            let mut tmp = [0u8; 4096];
            match self.client.sock.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(5).any(|w| w == b"holy>") {
                        let _ = self.client.sock.set_read_timeout(Some(old_timeout));
                        return Ok(());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(_) => break,
            }
        }
        let _ = self.client.sock.set_read_timeout(Some(old_timeout));
        Err(ReceiptError("prompt not observed after mutation".to_string()))
    }

    pub fn begin(&mut self) -> Result<String, ReceiptError> {
        let g = self.state_crc()?;
        self.genesis = Some(g.clone());
        Ok(g)
    }

    pub fn record(&mut self, command: &str) -> Result<serde_json::Value, ReceiptError> {
        let pre = if let Some(last) = self.receipts.last() {
            last.get("post").and_then(|v| v.as_str()).unwrap_or("").to_string()
        } else if let Some(g) = &self.genesis {
            g.clone()
        } else {
            self.begin()?
        };
        let seq = self.client.seq_counter();
        let mut cmd_bytes = command.as_bytes().to_vec();
        cmd_bytes.push(b'\n');
        self.client.sock.write_all(&cmd_bytes).map_err(|e| ReceiptError(e.to_string()))?;
        self.wait_prompt(10.0)?;
        let post = self.state_crc()?;
        let mut receipt = serde_json::json!({
            "seq": seq,
            "command": command,
            "pre": pre,
            "post": post,
        });
        let h = receipt_hash(&receipt);
        receipt["hash"] = serde_json::json!(h);
        self.receipts.push(receipt.clone());
        Ok(receipt)
    }

    pub fn record_scripted_swim(&mut self) -> Result<serde_json::Value, ReceiptError> {
        self.record("land")
    }

    pub fn verify_chain(&self) -> Result<bool, ReceiptError> {
        let Some(genesis) = &self.genesis else {
            return Err(ReceiptError("no genesis receipt".to_string()));
        };
        let mut prev = genesis.clone();
        let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for r in &self.receipts {
            let seq = r.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
            if seen.contains(&seq) {
                return Err(ReceiptError(format!("duplicate seq: {}", seq)));
            }
            seen.insert(seq);
            let pre = r.get("pre").and_then(|v| v.as_str()).unwrap_or("");
            if pre != prev {
                return Err(ReceiptError(format!("chain break before seq {}", seq)));
            }
            let h = receipt_hash(r);
            let got = r.get("hash").and_then(|v| v.as_str()).unwrap_or("");
            if got != h {
                return Err(ReceiptError(format!("receipt hash mismatch at seq {}", seq)));
            }
            prev = r.get("post").and_then(|v| v.as_str()).unwrap_or("").to_string();
        }
        Ok(true)
    }
}
