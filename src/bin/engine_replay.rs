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

#[derive(Debug, PartialEq, Eq)]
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

    /// seq 0 is anchored to a freshly reset kernel state.
    pub fn anchor(&mut self) -> Result<String, ReceiptError> {
        self.client
            .sock
            .write_all(b"reset\n")
            .map_err(|e| ReceiptError(e.to_string()))?;
        self.wait_prompt(10.0)?;
        let g = self.state_crc()?;
        self.genesis = Some(g.clone());
        Ok(g)
    }

    pub fn record(&mut self, command: &str) -> Result<serde_json::Value, ReceiptError> {
        let Some(genesis) = self.genesis.clone() else {
            return Err(ReceiptError("call anchor() first".to_string()));
        };
        let pre = self.state_crc()?;
        let seq = self.receipts.len() as u64 + 1;
        let mut cmd_bytes = command.as_bytes().to_vec();
        cmd_bytes.push(b'\n');
        self.client.sock.write_all(&cmd_bytes).map_err(|e| ReceiptError(e.to_string()))?;
        self.wait_prompt(10.0)?;
        let post = self.state_crc()?;
        let prev = self
            .receipts
            .last()
            .and_then(|r| r.get("hash"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or(genesis);
        let mut receipt = serde_json::json!({
            "seq": seq,
            "command": command,
            "pre": pre,
            "post": post,
            "prev": prev,
        });
        let h = receipt_hash(&receipt);
        receipt["hash"] = serde_json::json!(h);
        self.receipts.push(receipt.clone());
        Ok(receipt)
    }

    pub fn record_scripted_swim(&mut self) -> Result<serde_json::Value, ReceiptError> {
        self.record("land")
    }

    /// Contiguous pre/post chain from the genesis anchor (port of
    /// `MutationLog.verify`): prev links, receipt hashes, post/pre continuity
    /// and seq+1 continuity.
    pub fn verify_chain(&self) -> Result<bool, ReceiptError> {
        let Some(genesis) = &self.genesis else {
            return Err(ReceiptError("empty chain or missing anchor".to_string()));
        };
        verify_receipts(&self.receipts, genesis)
    }

    /// Last post-state fingerprint, or the genesis anchor for an empty chain.
    pub fn final_hash(&self) -> Option<String> {
        self.receipts
            .last()
            .and_then(|r| r.get("post"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| self.genesis.clone())
    }
}

/// Pure chain verifier (testable without a socket).
pub fn verify_receipts(receipts: &[serde_json::Value], genesis: &str) -> Result<bool, ReceiptError> {
    if receipts.is_empty() {
        return Err(ReceiptError("empty chain or missing anchor".to_string()));
    }
    let first_pre = receipts[0].get("pre").and_then(|v| v.as_str()).unwrap_or("");
    if first_pre != genesis {
        return Ok(false);
    }
    let mut expected_prev = genesis.to_string();
    let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for r in receipts {
        let seq = r.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        if seen.contains(&seq) {
            return Err(ReceiptError(format!("duplicate seq: {}", seq)));
        }
        seen.insert(seq);
        let prev = r.get("prev").and_then(|v| v.as_str()).unwrap_or("");
        if prev != expected_prev {
            return Ok(false);
        }
        let h = receipt_hash(r);
        let got = r.get("hash").and_then(|v| v.as_str()).unwrap_or("");
        if got != h {
            return Ok(false);
        }
        expected_prev = got.to_string();
    }
    for pair in receipts.windows(2) {
        let (prev, cur) = (&pair[0], &pair[1]);
        if prev.get("post") != cur.get("pre") {
            return Ok(false);
        }
        let ps = prev.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        let cs = cur.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        if cs != ps + 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    const GENESIS: &str = "0123456789abcdef";

    fn receipt(seq: u64, command: &str, pre: &str, post: &str, prev: &str) -> serde_json::Value {
        let mut r = serde_json::json!({
            "seq": seq, "command": command, "pre": pre, "post": post, "prev": prev,
        });
        let h = receipt_hash(&r);
        r["hash"] = serde_json::json!(h);
        r
    }

    fn valid_chain() -> Vec<serde_json::Value> {
        let r1 = receipt(1, "inspect", GENESIS, "aaaaaaaaaaaaaaaa", GENESIS);
        let p1 = r1["hash"].as_str().unwrap().to_string();
        let r2 = receipt(2, "save foo host(0,1,2,3);", "aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb", &p1);
        let p2 = r2["hash"].as_str().unwrap().to_string();
        let r3 = receipt(3, "exec bar", "bbbbbbbbbbbbbbbb", "cccccccccccccccc", &p2);
        vec![r1, r2, r3]
    }

    #[test]
    fn receipt_hash_matches_python() {
        let r = serde_json::json!({"seq": 1, "command": "inspect", "pre": "0123456789abcdef", "post": "fedcba9876543210"});
        assert_eq!(receipt_hash(&r), "a3de19e407ff0f7a");
        let r = serde_json::json!({"seq": 2, "command": "save foo host(0,1,2,3);", "pre": "fedcba9876543210", "post": "0000000000000000"});
        assert_eq!(receipt_hash(&r), "9d1e22dbd6d14364");
        let r = serde_json::json!({"seq": 3, "command": "", "pre": "", "post": ""});
        assert_eq!(receipt_hash(&r), "22655aed3a31a857");
    }

    #[test]
    fn valid_chain_verifies() {
        assert_eq!(verify_receipts(&valid_chain(), GENESIS), Ok(true));
    }

    #[test]
    fn empty_chain_is_error() {
        assert!(verify_receipts(&[], GENESIS).is_err());
    }

    #[test]
    fn wrong_genesis_fails() {
        assert_eq!(verify_receipts(&valid_chain(), "ffffffffffffffff"), Ok(false));
    }

    #[test]
    fn broken_prev_link_fails() {
        let mut chain = valid_chain();
        chain[2]["prev"] = serde_json::json!("deadbeefdeadbeef");
        assert_eq!(verify_receipts(&chain, GENESIS), Ok(false));
    }

    #[test]
    fn tampered_hash_fails() {
        let mut chain = valid_chain();
        chain[1]["hash"] = serde_json::json!("0000000000000000");
        assert_eq!(verify_receipts(&chain, GENESIS), Ok(false));
    }

    #[test]
    fn seq_discontinuity_fails() {
        let mut chain = valid_chain();
        chain[2]["seq"] = serde_json::json!(7);
        let h = receipt_hash(&chain[2]);
        chain[2]["hash"] = serde_json::json!(h);
        assert_eq!(verify_receipts(&chain, GENESIS), Ok(false));
    }
}
