//! ANTON-SIFTA cryptographic stigmergy for TempleRust Ring-0 swimmers.
//! Rust port of engine/sifta_scar.py.
//! - Exorcist pre-gate (validate HolyRust before it reaches COM1)
//! - .scar pheromone ledger (data/scars.jsonl) with exponential decay
//! - Proof-of-Swimming receipt (SHA-256 truncated signature)
//! - Stigmergic framebuffer HUD rendering via jit host(3)/host(10)

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn default_scar_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data").join("scars.jsonl")
}

fn now_ts() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

fn sha256_hex16(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let d = h.finalize();
    let mut out = String::with_capacity(16);
    for b in d.iter().take(8) {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

pub fn sanitize_holyrust(cmd: &str) -> String {
    let mut s = cmd.trim().to_string();
    if s.starts_with("```") {
        s = s.trim_matches('`').trim().to_string();
        let lower = s.to_lowercase();
        if lower.starts_with("holyrust") || lower.starts_with("holyc") {
            // Python: s.split("\n", 1)[-1].strip() -- with no newline the whole
            // string is the last element, so it is kept (stripped).
            s = match s.split_once('\n') {
                Some((_, rest)) => rest.trim().to_string(),
                None => s.trim().to_string(),
            };
        }
    }
    if s.contains('\n') {
        s = s.lines().next().unwrap_or("").trim().to_string();
    }
    if let Some(idx) = s.find("//") {
        s = s[..idx].trim().to_string();
    }
    let s = compact_punctuation(&s);
    let s = collapse_whitespace(&s);
    expand_c_isms(&s)
}

/// Mirror of `re.sub(r"\s*([;{},=<>+*/-])\s*", r"\1", s)`.
fn compact_punctuation(s: &str) -> String {
    fn is_punct(c: char) -> bool {
        matches!(c, ';' | '{' | '}' | ',' | '=' | '<' | '>' | '+' | '*' | '/' | '-')
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if is_punct(c) {
            while out.ends_with(char::is_whitespace) {
                out.pop();
            }
            out.push(c);
            while chars.peek().map(|c| c.is_whitespace()).unwrap_or(false) {
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Mirror of `re.sub(r"\s+", " ", s).strip()`.
fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    out
}

fn expand_c_isms(s: &str) -> String {
    let s = rewrite_incdec(s, '+');
    let s = rewrite_incdec(&s, '-');
    let s = rewrite_compound(&s, '+');
    let s = rewrite_compound(&s, '-');
    s.replace("||", "|").replace("&&", "&")
}

/// Mirror of `re.sub(r"([a-z])\s*\+\+", r"\1=\1+1", s)` (and the `--` variant).
fn rewrite_incdec(s: &str, op: char) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_lowercase() {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j + 1 < chars.len() && chars[j] == op && chars[j + 1] == op {
                // Replacement text is not rescanned, matching re.sub.
                out.push(c);
                out.push('=');
                out.push(c);
                out.push(op);
                out.push('1');
                i = j + 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Mirror of `re.sub(r"([a-z])\s*\+=\s*([^;}]+)", r"\1=\1+\2", s)` (and `-=`).
fn rewrite_compound(s: &str, op: char) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_lowercase() {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j + 1 < chars.len() && chars[j] == op && chars[j + 1] == '=' {
                let mut k = j + 2;
                while k < chars.len() && chars[k].is_whitespace() {
                    k += 1;
                }
                // `[^;}]+` is greedy up to the first ';' or '}' (or end).
                let mut end = k;
                while end < chars.len() && chars[end] != ';' && chars[end] != '}' {
                    end += 1;
                }
                if end > k {
                    out.push(c);
                    out.push('=');
                    out.push(c);
                    out.push(op);
                    out.extend(&chars[k..end]);
                    i = end;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

pub fn validate_holyrust(cmd: &str) -> (bool, String) {
    let s = cmd.trim();
    if s.is_empty() {
        return (false, "empty command".to_string());
    }
    if s.len() > 500 {
        return (false, format!("too long: {} bytes", s.len()));
    }
    if s.contains('\n') || s.contains('\r') || s.contains('\0') {
        return (false, "multi-line or null byte".to_string());
    }
    let low = s.to_lowercase();
    for bad in ["int ", "import ", "using ", "#include", "class ", "def ", "fn main", "```"] {
        if low.contains(bad) {
            return (false, format!("forbidden token: {}", bad.trim()));
        }
    }
    if s.contains("//") {
        return (false, "comments not allowed in command body".to_string());
    }
    if s.contains("/*") || s.contains("*/") {
        return (false, "block comments not allowed".to_string());
    }
    // Balanced parens/braces
    let mut paren: i32 = 0;
    let mut brace: i32 = 0;
    for ch in s.chars() {
        match ch {
            '(' => paren += 1,
            ')' => { paren -= 1; if paren < 0 { return (false, "unbalanced parens".to_string()); } }
            '{' => brace += 1,
            '}' => { brace -= 1; if brace < 0 { return (false, "unbalanced braces".to_string()); } }
            _ => {}
        }
    }
    if paren != 0 { return (false, "unbalanced parens".to_string()); }
    if brace != 0 { return (false, "unbalanced braces".to_string()); }
    // Unbalanced quotes
    let quote_count = s.chars().filter(|&c| c == '"').count();
    if quote_count % 2 != 0 {
        return (false, "unbalanced quotes".to_string());
    }
    let allowed_re = regex_lite_match(s);
    if !allowed_re {
        return (false, "disallowed characters".to_string());
    }
    // Logical/shift/power operators are rejected before parsing (matches the
    // Python exorcist gate).
    if s.contains("||") || s.contains("&&") {
        return (false, "logical || and && not supported; use nested if(a){if(b){...}}".to_string());
    }
    if s.contains(">>") || s.contains("<<") {
        return (false, "shift >> and << not supported; use /2 or *2 instead".to_string());
    }
    if s.contains("**") {
        return (false, "power ** not supported; write x*x instead".to_string());
    }
    if s.contains(" for ") || s.starts_with("for ") {
        return (false, "for loops not supported; use while".to_string());
    }
    if s.starts_with("patch frame ") && s.split(';').next().unwrap_or("").contains(" save ") {
        return (false, "nested 'save' inside patch frame; emit only one command".to_string());
    }
    if has_infinite_while(s) {
        return (false, "infinite while(1) forbidden in 60FPS frame hook".to_string());
    }
    if let Some(reason) = braceless_if(s) {
        return (false, reason);
    }
    if let Some(bad) = bad_identifier(s) {
        return (false, format!("invalid identifier {:?}", bad));
    }
    if s.contains("((x/16)^(y/16))&15") {
        return (false, "banned XOR grid boilerplate".to_string());
    }
    // Math operator budget
    let ops_count = count_ops(s);
    let max_ops: usize = if s.starts_with("patch ") { 48 } else { 16 };
    if ops_count > max_ops {
        return (false, format!("too many math ops: {} > {}", ops_count, max_ops));
    }
    (true, "ok".to_string())
}

fn has_infinite_while(s: &str) -> bool {
    // Matches while(1), while(2), while(0==0), while(1==1) with optional spaces.
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i + 5 <= bytes.len() {
        if &bytes[i..i + 5] == b"while" {
            let mut j = i + 5;
            while j < bytes.len() && (bytes[j] as char).is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                let start = j + 1;
                let mut end = start;
                let mut depth = 1;
                while end < bytes.len() && depth > 0 {
                    if bytes[end] == b'(' {
                        depth += 1;
                    } else if bytes[end] == b')' {
                        depth -= 1;
                    }
                    end += 1;
                }
                let inner: String = s[start..end.saturating_sub(1)].chars().filter(|c| !c.is_whitespace()).collect();
                let numeric = inner.parse::<u64>().map(|v| v != 0).unwrap_or(false);
                if numeric || inner == "0==0" || inner == "1==1" {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn braceless_if(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'i' && bytes[i + 1] == b'f' {
            let mut j = i + 2;
            while j < bytes.len() && (bytes[j] as char).is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                let mut depth = 0i32;
                while j < bytes.len() {
                    if bytes[j] == b'(' {
                        depth += 1;
                    } else if bytes[j] == b')' {
                        depth -= 1;
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    j += 1;
                }
                while j < bytes.len() && (bytes[j] as char).is_ascii_whitespace() {
                    j += 1;
                }
                if j >= bytes.len() || bytes[j] != b'{' {
                    return Some("if(...) must use braces: if(x<0){x=0;}".to_string());
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    None
}

fn bad_identifier(cmd: &str) -> Option<String> {
    const ALLOWED: &[&str] = &[
        "while", "if", "else", "return", "host", "arg", "save", "jit", "exec", "reset", "patch",
        "frame", "cmd", "demo", "cube", "varoom", "maze", "blocks", "inspect", "doodle", "flapbat",
        "flap", "tictactoe", "ttt", "say", "oracle", "evolve", "ls", "help", "clear", "about",
        "color", "reboot", "presets", "run",
    ];
    let mut scan = cmd.split("//").next().unwrap_or("");
    if scan.starts_with("save ") {
        let parts: Vec<&str> = scan.splitn(3, ' ').collect();
        scan = if parts.len() == 3 { parts[2] } else { "" };
    } else if let Some(r) = scan.strip_prefix("patch frame ") {
        scan = r;
    } else if let Some(r) = scan.strip_prefix("patch cmd ") {
        scan = r;
    } else if scan.starts_with("jit ") || scan.starts_with("say ") || scan.starts_with("oracle ")
        || scan.starts_with("exec ") || scan.starts_with("frame ")
    {
        scan = scan.splitn(2, ' ').nth(1).unwrap_or("");
    }
    if scan.starts_with("save ") {
        scan = scan.splitn(3, ' ').last().unwrap_or("");
    }
    let mut token = String::new();
    let flush = |token: &mut String| -> Option<String> {
        if token.is_empty() {
            return None;
        }
        let t = token.clone();
        token.clear();
        if ALLOWED.contains(&t.as_str()) {
            return None;
        }
        if t.len() != 1 || !t.chars().next().map(|c| c.is_ascii_lowercase()).unwrap_or(false) {
            return Some(t);
        }
        None
    };
    for c in scan.chars() {
        if c.is_ascii_alphabetic() || c == '_' {
            token.push(c);
        } else if let Some(bad) = flush(&mut token) {
            return Some(bad);
        }
    }
    flush(&mut token)
}

fn regex_lite_match(s: &str) -> bool {
    // Matches Python: ^[A-Za-z0-9_\s\(\)\{\}\[\];:,\.\+\-\*/%=<>!&\|\^\"]+$
    s.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c,
            '_' | ' ' | '\t' | '(' | ')' | '{' | '}' | '[' | ']' | ';' | ':' | ',' | '.' |
            '+' | '-' | '*' | '/' | '%' | '=' | '<' | '>' | '!' | '&' | '|' | '^' | '"'
        )
    })
}

fn count_ops(s: &str) -> usize {
    // Count carefully: don't double-count <= as < and = etc.
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut count = 0usize;
    while i < bytes.len() {
        let two = if i + 1 < bytes.len() { std::str::from_utf8(&bytes[i..i+2]).ok() } else { None };
        if let Some(t2) = two {
            if matches!(t2, "==" | "!=" | "<=" | ">=") {
                count += 1;
                i += 2;
                continue;
            }
        }
        let c = bytes[i] as char;
        if matches!(c, '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '<' | '>') {
            // '=' alone is assignment-ish but python counted '==', '!=' etc separately and also '=' in pattern? 
            // Python: ("+", "-", "*", "/", "%", "&", "|", "^", "==", "!=", "<=", ">=", "<", ">")
            // It does NOT count standalone '='. Good.
            count += 1;
        }
        i += 1;
    }
    count
}

fn load_scars(path: &Path) -> Vec<serde_json::Value> {
    let Ok(text) = fs::read_to_string(path) else { return Vec::new(); };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            out.push(v);
        }
    }
    out
}

fn save_scars(scars: &[serde_json::Value], path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = fs::File::create(path)?;
    for s in scars {
        let line = serde_json::to_string(s).unwrap_or_else(|_| "{}".to_string());
        f.write_all(line.as_bytes())?;
        f.write_all(b"\n")?;
    }
    Ok(())
}

pub struct ScarEcology {
    pub path: PathBuf,
    pub scars: Vec<serde_json::Value>,
}

impl ScarEcology {
    pub fn new(path: PathBuf) -> Self {
        let scars = load_scars(&path);
        ScarEcology { path, scars }
    }

    pub fn reload(&mut self) {
        self.scars = load_scars(&self.path);
    }

    pub fn persist(&self) -> std::io::Result<()> {
        save_scars(&self.scars, &self.path)
    }

    pub fn drop_scar(&mut self, slot_name: &str, failed_cmd: &str, reason: &str, state_crc: &str, agent_id: &str) -> serde_json::Value {
        self.reload();
        let scar_id = sha256_hex16(&format!("{}|{}|{}|{}", slot_name, failed_cmd, reason, state_crc));
        let scar = serde_json::json!({
            "scar_id": scar_id,
            "ts": now_ts(),
            "agent_id": agent_id,
            "slot_name": slot_name,
            "body_hash": state_crc,
            "action": "REPAIR_FAILED",
            "scent": {
                "potency": 0.999,
                "decay_lambda": 0.02888,
                "danger_level": "HIGH",
            },
            "stigmergy": {
                "status": "BLEEDING",
                "failed_cmd": failed_cmd,
                "reason": reason,
            },
        });
        self.scars.push(scar.clone());
        let _ = self.persist();
        scar
    }

    fn decayed_potency(scar: &serde_json::Value, now: f64) -> f64 {
        let ts = scar.get("ts").and_then(|v| v.as_f64()).unwrap_or(now);
        let delta_hours = (now - ts) / 3600.0;
        let lam = scar.get("scent").and_then(|s| s.get("decay_lambda")).and_then(|v| v.as_f64()).unwrap_or(0.02888);
        let potency = scar.get("scent").and_then(|s| s.get("potency")).and_then(|v| v.as_f64()).unwrap_or(0.999);
        potency * (-lam * delta_hours).exp()
    }

    pub fn active_bleeding_scars(&mut self, now: Option<f64>) -> Vec<serde_json::Value> {
        self.reload();
        let now = now.unwrap_or_else(now_ts);
        let mut out: Vec<(f64, serde_json::Value)> = Vec::new();
        for s in &self.scars {
            let status = s.get("stigmergy").and_then(|x| x.get("status")).and_then(|v| v.as_str()).unwrap_or("");
            if status != "BLEEDING" { continue; }
            let p = Self::decayed_potency(s, now);
            out.push((p, s.clone()));
        }
        out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        out.into_iter().map(|(_, s)| s).collect()
    }

    pub fn heal_scar(&mut self, scar_id: &str, healed_cmd: &str, pre_crc: &str, post_crc: &str, seq: u64, agent_id: &str) -> String {
        self.reload();
        let mut result = String::new();
        let mut found = false;
        for s in &mut self.scars {
            let id = s.get("scar_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if id != scar_id { continue; }
            let sig16 = sha256_hex16(&format!("{}|{}|{}|{}", scar_id, pre_crc, healed_cmd, post_crc));
            let slot_name = s.get("slot_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(stig) = s.get_mut("stigmergy").and_then(|v| v.as_object_mut()) {
                stig.insert("status".to_string(), serde_json::json!("HEALED"));
                stig.insert("healed_cmd".to_string(), serde_json::json!(healed_cmd));
                stig.insert("pre_crc".to_string(), serde_json::json!(pre_crc));
                stig.insert("post_crc".to_string(), serde_json::json!(post_crc));
                stig.insert("seq".to_string(), serde_json::json!(seq));
                stig.insert("sig".to_string(), serde_json::json!(sig16.clone()));
            }
            if let Some(scent) = s.get_mut("scent").and_then(|v| v.as_object_mut()) {
                scent.insert("potency".to_string(), serde_json::json!(0.0));
            }
            result = format!(
                "<///[o|o]/// ::ID[{}] ::FROM[BLEEDING]::TO[HEALED]::SEQ[{:03}] ::SLOT[{}] ::H[{}] ::SIG[{}]>",
                agent_id, seq, slot_name, post_crc, sig16
            );
            found = true;
            break;
        }
        if found { let _ = self.persist(); }
        result
    }

    pub fn verify_proof(&mut self, proof: &str, scar_id: &str, pre_crc: &str, healed_cmd: &str, post_crc: &str) -> bool {
        self.reload();
        for s in &self.scars {
            let id = s.get("scar_id").and_then(|v| v.as_str()).unwrap_or("");
            if id != scar_id { continue; }
            let sig16 = sha256_hex16(&format!("{}|{}|{}|{}", scar_id, pre_crc, healed_cmd, post_crc));
            let slot_name = s.get("slot_name").and_then(|v| v.as_str()).unwrap_or("");
            let seq = s.get("stigmergy").and_then(|x| x.get("seq")).and_then(|v| v.as_u64()).unwrap_or(0);
            let expected = format!(
                "<///[o|o]/// ::ID[ALICE] ::FROM[BLEEDING]::TO[HEALED]::SEQ[{:03}] ::SLOT[{}] ::H[{}] ::SIG[{}]>",
                seq, slot_name, post_crc, sig16
            );
            return proof == expected;
        }
        false
    }

    pub fn all_scars(&mut self) -> Vec<serde_json::Value> {
        self.reload();
        self.scars.clone()
    }

    pub fn evaporate(&mut self, now: Option<f64>) -> usize {
        self.reload();
        let now = now.unwrap_or_else(now_ts);
        let mut extinct = 0usize;
        for s in &mut self.scars {
            let status = s.get("stigmergy").and_then(|x| x.get("status")).and_then(|v| v.as_str()).unwrap_or("");
            if status != "BLEEDING" { continue; }
            let p = Self::decayed_potency(s, now);
            if let Some(scent) = s.get_mut("scent").and_then(|v| v.as_object_mut()) {
                scent.insert("current_potency".to_string(), serde_json::json!((p * 1_000_000.0).round() / 1_000_000.0));
            }
            if p <= 0.001 { extinct += 1; }
        }
        let _ = self.persist();
        extinct
    }

    pub fn garbage_collect(&mut self, max_potency: f64, min_age_hours: f64, now: Option<f64>) -> usize {
        self.reload();
        let now = now.unwrap_or_else(now_ts);
        let before = self.scars.len();
        let mut kept = Vec::new();
        for s in &self.scars {
            let status = s.get("stigmergy").and_then(|x| x.get("status")).and_then(|v| v.as_str()).unwrap_or("");
            if status == "HEALED" {
                let ts = s.get("ts").and_then(|v| v.as_f64()).unwrap_or(now);
                let age_hours = (now - ts) / 3600.0;
                if age_hours >= min_age_hours && Self::decayed_potency(s, now) <= max_potency {
                    continue;
                }
            }
            kept.push(s.clone());
        }
        self.scars = kept;
        let _ = self.persist();
        before - self.scars.len()
    }
}

pub fn render_stigmergy_hud(slot_states: &[serde_json::Value], proof_line: &str) -> Vec<String> {
    let mut cmds: Vec<String> = Vec::new();
    // Top banner
    let banner: String = "<///[o|o]///".chars().enumerate()
        .map(|(i, ch)| format!("host(10,{},24+{},18,14);", ch as u32, i * 12))
        .collect();
    cmds.push(format!("jit {}0", banner));
    // 8 slot cells
    for i in 0..8 {
        let st = slot_states.get(i);
        let status = st.and_then(|s| s.get("status")).and_then(|v| v.as_str()).unwrap_or("EMPTY");
        let y = 480 + (i as i32) * 24;
        let (color, width) = match status {
            "BLEEDING" => {
                let potency = st.and_then(|s| s.get("potency")).and_then(|v| v.as_f64()).unwrap_or(0.999);
                (12i32, 24 + (potency * 200.0) as i32)
            }
            "HEALED" => (10i32, 224i32),
            _ => (8i32, 40i32),
        };
        cmds.push(format!("jit host(3,24,{},{},{});0", y, 24 + width, color));
    }
    if !proof_line.is_empty() {
        let text: String = proof_line.chars().take(72).collect();
        let glyphs: String = text.chars().enumerate()
            .map(|(i, ch)| format!("host(10,{},24+{},24,10);", ch as u32, i * 8))
            .collect();
        cmds.push(format!("jit {}0", glyphs));
    }
    cmds
}

// ---------------------------------------------------------------------------
// Tests: expected values generated by the Python original
// (engine/sifta_scar.py::sanitize_holyrust).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod sanitize_tests {
    use super::*;

    fn check(input: &str, expected: &str) {
        assert_eq!(sanitize_holyrust(input), expected, "input: {:?}", input);
    }

    #[test]
    fn strips_markdown_fences() {
        check("```holyrust\nhost(0,x,y,c);\n```", "host(0,x,y,c);");
        check("```holyc\nif (a) { b = c + 1; }\n```", "if (a){b=c+1;}");
        check("```\nhost(3, 0, 0, 10, 2);\n```", "host(3,0,0,10,2);");
    }

    #[test]
    fn fence_without_newline_keeps_text() {
        // Python: "holyrust host(...)".split("\n", 1)[-1] == the whole string.
        check("```holyrust host(0,0,0,1)", "holyrust host(0,0,0,1)");
    }

    #[test]
    fn strips_comments_and_extra_lines() {
        check("host(0,x,y,c);  // draw pixel", "host(0,x,y,c);");
        check("host(1,2,3,4);\nhost(5,6,7,8);", "host(1,2,3,4);");
    }

    #[test]
    fn compacts_punctuation_and_whitespace() {
        check("if ( a ) { b = c + 1 ; }", "if ( a ){b=c+1;}");
        check("  host( 1 , 2 , 3 )  ", "host( 1,2,3 )");
        check("foo    bar", "foo bar");
        check("\t a\t=\tb \t", "a=b");
        check("if(a>=b){c=a/b;}", "if(a>=b){c=a/b;}");
    }

    #[test]
    fn expands_increment_and_decrement() {
        check("x++;", "x=x+1;");
        check("x -- ;", "x=x-1;");
        check("while( x < 10 ) { x ++ ; }", "while( x<10 ){x=x+1;}");
        check("x+++y", "x=x+1+y");
        check("x++--", "x=x+1--");
        // Uppercase identifiers are not touched by the [a-z] pattern.
        check("A++ B--", "A++B--");
    }

    #[test]
    fn expands_compound_assignment() {
        check("a+=b;c-=2;", "a=a+b;c=c-2;");
        check("x += y*z;", "x=x+y*z;");
        check("a-=b;", "a=a-b;");
        check("```holyrust\nwhile(x<2){ x += 1; }\n```", "while(x<2){x=x+1;}");
    }

    #[test]
    fn logical_operators_reduced() {
        check("a || b && c", "a | b & c");
    }
}
