//! TempleRust host experiment engine: stage -> bench -> decide orchestration.
//! Rust port of engine/experiment.py.

use crate::engine_protocol::{state_fields, ProtocolFrame, TempleClient};

#[derive(Debug, Clone)]
pub struct BenchReceipt {
    pub raw: Option<ProtocolFrame>,
    pub name: String,
    pub fields: std::collections::HashMap<String, String>,
    pub rtype: Option<String>,
    pub status: Option<String>,
    pub seq: Option<u64>,
    pub valid: bool,
    pub cycles: Vec<f64>,
    pub runs_requested: usize,
    pub runs_completed: usize,
    pub framebuffer_crc: String,
    pub failures: i64,
    pub boot_id: String,
    pub slot_generation: i64,
    pub arg: i64,
    pub ret: i64,
    pub crc_mismatches: i64,
    pub ret_mismatches: i64,
    pub state_ok: bool,
    pub state_before: String,
    pub state_after: String,
}

impl BenchReceipt {
    pub fn from_frame(frame: Option<ProtocolFrame>) -> Self {
        let mut fields = std::collections::HashMap::new();
        let mut name = String::new();
        let mut rtype = None;
        let mut status = None;
        let mut seq = None;
        let mut valid = false;
        if let Some(ref f) = frame {
            name = f.payload.clone();
            rtype = Some(f.rtype.clone());
            status = Some(f.status.clone());
            seq = Some(f.seq);
            valid = f.crc_ok;
            for kv in f.payload.split(' ') {
                if let Some((k, v)) = kv.split_once('=') {
                    fields.insert(k.to_string(), v.to_string());
                }
            }
        }
        let mut cycles: Vec<f64> = Vec::new();
        for (k, v) in &fields {
            if k.starts_with("cycles") {
                if let Ok(n) = v.parse::<f64>() { cycles.push(n); }
            }
        }
        let get = |k: &str, def: &str| -> String { fields.get(k).cloned().unwrap_or_else(|| def.to_string()) };
        let geti = |k: &str| -> i64 { fields.get(k).and_then(|v| v.parse().ok()).unwrap_or(0) };
        let getusize = |k: &str| -> usize { fields.get(k).and_then(|v| v.parse().ok()).unwrap_or(0) };
        BenchReceipt {
            raw: frame,
            name,
            fields: fields.clone(),
            rtype,
            status,
            seq,
            valid,
            cycles,
            runs_requested: getusize("runs_requested"),
            runs_completed: getusize("runs_completed"),
            framebuffer_crc: get("framebuffer_crc", "-"),
            failures: geti("failures"),
            boot_id: get("boot_id", "-"),
            slot_generation: geti("slot_generation"),
            arg: geti("a"),
            ret: geti("r"),
            crc_mismatches: geti("cm"),
            ret_mismatches: geti("rm"),
            state_ok: fields.get("sok").map(|v| v == "1").unwrap_or(false),
            state_before: get("s0", "-"),
            state_after: get("s1", "-"),
        }
    }

    pub fn median_cycles(&self) -> f64 {
        if self.cycles.is_empty() { return 0.0; }
        crate::engine_policy::median(&self.cycles)
    }
}

pub fn stage(client: &mut TempleClient, name: &str, source: &str, size: usize, sha: &str, chunk_hex: Option<&str>) -> bool {
    let hex_owned;
    let chunk_hex = if let Some(h) = chunk_hex { h } else {
        hex_owned = source.as_bytes().iter().map(|b| format!("{:02x}", b)).collect::<String>();
        &hex_owned
    };
    let f = client.send(None, "stage_begin", &format!("{} {} {}", name, size, sha));
    match f {
        Some(ref fr) if fr.status == "OK" => {}
        _ => return false,
    }
    let mut off: usize = 0;
    let mut pos: usize = 0;
    let chars: Vec<char> = chunk_hex.chars().collect();
    while pos < chars.len() {
        let end = (pos + 384).min(chars.len());
        let part: String = chars[pos..end].iter().collect();
        let f = client.send(None, "stage_data", &format!("{} {} {}", name, off, part));
        match f {
            Some(ref fr) if fr.status == "OK" => {}
            _ => return false,
        }
        off += part.len() / 2;
        pos = end;
    }
    let f = client.send(None, "stage_commit", name);
    matches!(f, Some(ref fr) if fr.status == "OK")
}

pub fn bench(client: &mut TempleClient, name: &str, n: usize, arg: Option<i64>) -> BenchReceipt {
    let args = match arg {
        Some(a) => format!("{} {} {}", name, n, a),
        None => format!("{} {}", name, n),
    };
    let f = client.send(None, "bench", &args);
    BenchReceipt::from_frame(f)
}

pub fn reset_scratch(client: &mut TempleClient) -> Result<std::collections::HashMap<String, String>, String> {
    let f = client.send(None, "reset_scratch", "");
    let f = f.ok_or_else(|| "reset_scratch failed: no frame".to_string())?;
    if f.status != "OK" || f.rtype != "ACK" {
        return Err(format!("reset_scratch failed: {:?}", f.raw));
    }
    let fields = state_fields(&f);
    if fields.get("scratch_zero").map(|v| v.as_str()) != Some("1")
        || fields.get("state_selfcheck").map(|v| v.as_str()) != Some("1") {
        return Err(format!("reset_scratch integrity check failed: {:?}", fields));
    }
    Ok(fields)
}
