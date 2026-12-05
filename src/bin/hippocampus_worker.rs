//! Episodic-memory consolidation worker — pure Rust port of
//! `ANTON_SIFTA/Organs/hippocampus.py` plus the Ollama-consult behavior of the
//! temple_bridge hippocampus loop.
//!
//! The upstream module is a JSONL ledger (`events.jsonl`) with `log_event`,
//! `load_events` and `consolidate`; it has no CLI in Python, so this binary
//! exposes those operations as a newline-delimited stdin/stdout protocol and
//! adds the Ollama `ask` operation used by the bridge.
//!
//! Protocol (one JSON object per stdin line, one JSON object per stdout line):
//!   {"op":"log","event":{"type":"sensors","data":{...}}}
//!       -> {"event_id":"<uuid4>"}
//!   {"op":"load","since":0.0}
//!       -> {"events":[...]}
//!   {"op":"consolidate","retention_hours":168.0}
//!       -> {"generated_ts":...,"event_count":...,"types":{...}}
//!   {"op":"ask","evidence":"...","kind":"TRACE"}
//!       -> {"kind":"TRACE","body":"..."} or {"skip":true}
//! A bare JSON object with no `op` is treated as `log`.
//!
//! Diagnostics go to stderr; stdout stays machine-readable.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Minimal JSON (std-only): parse + compact/pretty serialize
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        if let J::Str(s) = self { Some(s) } else { None }
    }
    fn as_f64(&self) -> Option<f64> {
        if let J::Num(n) = self { Some(*n) } else { None }
    }
    fn compact(&self) -> String {
        match self {
            J::Null => "null".into(),
            J::Bool(b) => b.to_string(),
            J::Num(n) => format_num(*n),
            J::Str(s) => quote(s),
            J::Arr(a) => format!("[{}]", a.iter().map(J::compact).collect::<Vec<_>>().join(",")),
            J::Obj(o) => format!(
                "{{{}}}",
                o.iter()
                    .map(|(k, v)| format!("{}:{}", quote(k), v.compact()))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
    fn pretty(&self, indent: usize) -> String {
        match self {
            J::Arr(a) if a.is_empty() => "[]".into(),
            J::Arr(a) => {
                let pad = " ".repeat(indent + 2);
                let items: Vec<String> = a.iter().map(|v| format!("{}{}", pad, v.pretty(indent + 2))).collect();
                format!("[\n{}\n{}]", items.join(",\n"), " ".repeat(indent))
            }
            J::Obj(o) if o.is_empty() => "{}".into(),
            J::Obj(o) => {
                let pad = " ".repeat(indent + 2);
                let items: Vec<String> = o.iter()
                    .map(|(k, v)| format!("{}{}: {}", pad, quote(k), v.pretty(indent + 2)))
                    .collect();
                format!("{{\n{}\n{}}}", items.join(",\n"), " ".repeat(indent))
            }
            _ => self.compact(),
        }
    }
}

fn format_num(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        let s = format!("{}", n);
        s
    }
}

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if c < '\u{20}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Parser<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Self { Self { b: s.as_bytes(), p: 0 } }
    fn ws(&mut self) { while self.p < self.b.len() && self.b[self.p].is_ascii_whitespace() { self.p += 1; } }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        let c = *self.b.get(self.p).ok_or("unexpected end of JSON")?;
        match c {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => Ok(J::Str(self.string()?)),
            b't' if self.take(b"true") => Ok(J::Bool(true)),
            b'f' if self.take(b"false") => Ok(J::Bool(false)),
            b'n' if self.take(b"null") => Ok(J::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(format!("unexpected JSON byte {:?}", c as char)),
        }
    }
    fn take(&mut self, word: &[u8]) -> bool {
        if self.b.get(self.p..self.p + word.len()) == Some(word) {
            self.p += word.len();
            true
        } else {
            false
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.p += 1; // opening quote
        let mut out = String::new();
        while self.p < self.b.len() {
            let c = self.b[self.p];
            self.p += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let e = *self.b.get(self.p).ok_or("bad escape")?;
                    self.p += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(self.b.get(self.p..self.p + 4).ok_or("bad unicode escape")?)
                                .map_err(|e| e.to_string())?;
                            let cp = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                            self.p += 4;
                            if let Some(ch) = char::from_u32(cp) { out.push(ch); }
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                _ => {
                    let start = self.p - 1;
                    let n = self.b[start..].iter().position(|&x| x == b'"' || x == b'\\').unwrap_or(self.b.len() - start);
                    out.push_str(std::str::from_utf8(&self.b[start..start + n]).map_err(|e| e.to_string())?);
                    self.p = start + n;
                }
            }
        }
        Err("unterminated string".into())
    }
    fn number(&mut self) -> Result<J, String> {
        let start = self.p;
        while self.p < self.b.len() && matches!(self.b[self.p], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
            self.p += 1;
        }
        let s = std::str::from_utf8(&self.b[start..self.p]).map_err(|e| e.to_string())?;
        s.parse::<f64>().map(J::Num).map_err(|e| e.to_string())
    }
    fn object(&mut self) -> Result<J, String> {
        self.p += 1;
        let mut items = Vec::new();
        loop {
            self.ws();
            if self.b.get(self.p) == Some(&b'}') { self.p += 1; return Ok(J::Obj(items)); }
            if self.b.get(self.p) != Some(&b'"') { return Err("expected object key".into()); }
            let k = self.string()?;
            self.ws();
            if self.b.get(self.p) != Some(&b':') { return Err("expected ':'".into()); }
            self.p += 1;
            let v = self.value()?;
            items.push((k, v));
            self.ws();
            match self.b.get(self.p) {
                Some(b',') => self.p += 1,
                Some(b'}') => { self.p += 1; return Ok(J::Obj(items)); }
                _ => return Err("expected ',' or '}'".into()),
            }
        }
    }
    fn array(&mut self) -> Result<J, String> {
        self.p += 1;
        let mut items = Vec::new();
        loop {
            self.ws();
            if self.b.get(self.p) == Some(&b']') { self.p += 1; return Ok(J::Arr(items)); }
            let v = self.value()?;
            items.push(v);
            self.ws();
            match self.b.get(self.p) {
                Some(b',') => self.p += 1,
                Some(b']') => { self.p += 1; return Ok(J::Arr(items)); }
                _ => return Err("expected ',' or ']'".into()),
            }
        }
    }
}

fn parse_json(s: &str) -> Result<J, String> {
    let mut p = Parser::new(s);
    let v = p.value()?;
    p.ws();
    Ok(v)
}

// ---------------------------------------------------------------------------
// Ledger
// ---------------------------------------------------------------------------

fn now_secs() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

fn uuid4() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut bytes);
    } else {
        let n = now_secs().to_bits() ^ (std::process::id() as u64).wrapping_mul(0x9E3779B9);
        bytes.copy_from_slice(&n.to_le_bytes().iter().chain(n.to_le_bytes().iter()).take(16).copied().collect::<Vec<_>>());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

struct Ledger {
    dir: PathBuf,
    log_file: PathBuf,
    summary_file: PathBuf,
}

impl Ledger {
    fn new(dir: PathBuf) -> Self {
        Self {
            log_file: dir.join("events.jsonl"),
            summary_file: dir.join("hippocampus_summary.json"),
            dir,
        }
    }

    fn load(&self, since: f64) -> Vec<J> {
        let text = match std::fs::read_to_string(&self.log_file) { Ok(t) => t, Err(_) => return Vec::new() };
        let mut out = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() { continue; }
            if let Ok(v) = parse_json(line) {
                if v.get("ts").and_then(J::as_f64).unwrap_or(0.0) >= since {
                    out.push(v);
                }
            }
        }
        out
    }

    fn log_event(&self, mut event: J) -> Result<String, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let is_obj = matches!(event, J::Obj(_));
        if !is_obj {
            event = J::Obj(vec![("event".into(), event)]);
        }
        if let J::Obj(ref mut kv) = event {
            if !kv.iter().any(|(k, _)| k == "ts") {
                kv.push(("ts".into(), J::Num(now_secs())));
            }
            if !kv.iter().any(|(k, _)| k == "event_id") {
                kv.push(("event_id".into(), J::Str(uuid4())));
            }
        }
        let id = event.get("event_id").and_then(J::as_str).unwrap_or("").to_string();
        use std::fs::OpenOptions;
        let mut f = OpenOptions::new().create(true).append(true).open(&self.log_file).map_err(|e| e.to_string())?;
        writeln!(f, "{}", event.compact()).map_err(|e| e.to_string())?;
        Ok(id)
    }

    fn consolidate(&self, retention_hours: f64) -> Result<J, String> {
        let cutoff = now_secs() - retention_hours * 3600.0;
        let recent = self.load(cutoff);
        let mut types: Vec<(String, J)> = Vec::new();
        for ev in &recent {
            let t = ev.get("type").and_then(J::as_str).unwrap_or("unknown").to_string();
            if let Some((_, J::Num(n))) = types.iter_mut().find(|(k, _)| k == &t) {
                *n += 1.0;
            } else {
                types.push((t, J::Num(1.0)));
            }
        }
        let summary = J::Obj(vec![
            ("generated_ts".into(), J::Num(now_secs())),
            ("event_count".into(), J::Num(recent.len() as f64)),
            ("types".into(), J::Obj(types)),
        ]);
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let mut tmp = self.summary_file.clone();
        tmp.set_extension("json.tmp");
        std::fs::write(&tmp, summary.pretty(0)).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.summary_file).map_err(|e| e.to_string())?;
        // Prune to recent only, preserving order and compact per-line JSON.
        let lines: Vec<String> = recent.iter().map(J::compact).collect();
        let mut body = lines.join("\n");
        if !body.is_empty() { body.push('\n'); }
        std::fs::write(&self.log_file, body).map_err(|e| e.to_string())?;
        Ok(summary)
    }
}

// ---------------------------------------------------------------------------
// Ollama HTTP client (mirrors temple_bridge::ask_ollama_hippocampus)
// ---------------------------------------------------------------------------

fn ollama_ask(url: &str, model: &str, system: &str, prompt: &str, timeout_ms: u64) -> Option<String> {
    let addr = url.trim_start_matches("http://").trim_end_matches('/');
    let (host, port) = match addr.split_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(11434)),
        None => (addr.to_string(), 11434),
    };
    let mut stream = TcpStream::connect(format!("{}:{}", host, port)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(timeout_ms)));
    let body = J::Obj(vec![
        ("model".into(), J::Str(model.into())),
        ("system".into(), J::Str(system.into())),
        ("prompt".into(), J::Str(prompt.into())),
        ("stream".into(), J::Bool(false)),
    ]).compact();
    let req = format!(
        "POST /api/generate HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        host,
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let payload = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or(&text);
    let v = parse_json(payload).ok()?;
    v.get("response").and_then(J::as_str).map(str::to_string)
}

/// Strict literal-substring validator (same rule as the bridge worker).
fn validate_response(response: &str, evidence: &str) -> Option<(String, String)> {
    let response = response.trim();
    if response.is_empty() || response.eq_ignore_ascii_case("SKIP") { return None; }
    let ev = evidence.to_lowercase();
    for line in response.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        let (kind, body) = if let Some(rest) = line.strip_prefix("TRACE:") { ("TRACE", rest.trim()) }
            else if let Some(rest) = line.strip_prefix("CONSOLIDATE:") { ("CONSOLIDATE", rest.trim()) }
            else if let Some(rest) = line.strip_prefix("SUPERSEDE:") { ("SUPERSEDE", rest.trim()) }
            else { continue; };
        let body = body.trim_matches('"').trim();
        if body.is_empty() { continue; }
        if ev.contains(&body.to_lowercase()) {
            return Some((kind.to_string(), body.to_string()));
        }
        eprintln!("[HIPPOCAMPUS] reject reason=unsupported_text kind={} body={}", kind, body.chars().take(60).collect::<String>());
    }
    None
}

const DEFAULT_SYSTEM: &str = "You are the hippocampus of TempleRust, a background memory-consolidation organ. Emit ONE row or SKIP.";
const DEFAULT_MODEL: &str = "lfm3-omni";

fn handle(req: &J, ledger: &Ledger, state: &State) -> Result<J, String> {
    let op = req.get("op").and_then(J::as_str).unwrap_or("log");
    match op {
        "log" => {
            let event = req.get("event").cloned().unwrap_or_else(|| req.clone());
            let id = ledger.log_event(event)?;
            Ok(J::Obj(vec![("event_id".into(), J::Str(id))]))
        }
        "load" => {
            let since = req.get("since").and_then(J::as_f64).unwrap_or(0.0);
            Ok(J::Obj(vec![("events".into(), J::Arr(ledger.load(since)))]))
        }
        "consolidate" => {
            let hours = req.get("retention_hours").and_then(J::as_f64).unwrap_or(state.retention_hours);
            ledger.consolidate(hours)
        }
        "ask" => {
            let evidence = req.get("evidence").and_then(J::as_str).unwrap_or("").to_string();
            let response = if state.stub {
                let excerpt: String = evidence.chars().take(40).collect();
                if let Ok(custom) = std::env::var("TEMPLE_HIPPOCAMPUS_STUB_RESPONSE") {
                    if !custom.is_empty() { custom } else { format!("TRACE: {}", excerpt) }
                } else {
                    format!("TRACE: {}", excerpt)
                }
            } else {
                let model = req.get("model").and_then(J::as_str).unwrap_or(&state.model);
                let prompt = format!("Evidence:\n{}\n\nEmit ONE row or SKIP.", evidence);
                match ollama_ask(&state.ollama_url, model, DEFAULT_SYSTEM, &prompt, state.timeout_ms) {
                    Some(r) => r,
                    None => return Ok(J::Obj(vec![("skip".into(), J::Bool(true)), ("reason".into(), J::Str("ollama_unavailable".into()))])),
                }
            };
            match validate_response(&response, &evidence) {
                Some((kind, body)) => Ok(J::Obj(vec![
                    ("kind".into(), J::Str(kind.clone())),
                    ("body".into(), J::Str(body.clone())),
                    ("event_id".into(), J::Str(ledger.log_event(J::Obj(vec![
                        ("type".into(), J::Str("consolidation".into())),
                        ("kind".into(), J::Str(kind)),
                        ("body".into(), J::Str(body)),
                    ]))?)),
                ])),
                None => Ok(J::Obj(vec![("skip".into(), J::Bool(true))])),
            }
        }
        other => Err(format!("unknown op {}", other)),
    }
}

struct State {
    retention_hours: f64,
    stub: bool,
    model: String,
    ollama_url: String,
    timeout_ms: u64,
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", USAGE);
        return;
    }
    let dir = arg(&args, "--state")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(".sifta_state/hippocampus"));
    let state = State {
        retention_hours: arg(&args, "--retention-hours").and_then(|v| v.parse().ok()).unwrap_or(168.0),
        stub: args.iter().any(|a| a == "--stub") || std::env::var("TEMPLE_HIPPOCAMPUS_STUB").map(|v| v == "1").unwrap_or(false),
        model: arg(&args, "--model").unwrap_or_else(|| std::env::var("TEMPLE_HIPPOCAMPUS_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into())),
        ollama_url: arg(&args, "--ollama-url").unwrap_or_else(|| "http://127.0.0.1:11434".into()),
        timeout_ms: arg(&args, "--timeout-ms").and_then(|v| v.parse().ok()).unwrap_or(30_000),
    };
    let ledger = Ledger::new(dir);
    if args.iter().any(|a| a == "--once") {
        let req = match parse_json(&args.last().cloned().unwrap_or_default()) {
            Ok(v) => v,
            Err(e) => { eprintln!("[HIPPOCAMPUS] bad request: {}", e); std::process::exit(2); }
        };
        match handle(&req, &ledger, &state) {
            Ok(v) => println!("{}", v.compact()),
            Err(e) => { eprintln!("[HIPPOCAMPUS] {}", e); std::process::exit(1); }
        }
        return;
    }
    let stdin = std::io::stdin();
    for line in BufReader::new(stdin.lock()).lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        match parse_json(&line) {
            Err(e) => eprintln!("[HIPPOCAMPUS] bad JSON: {}", e),
            Ok(req) => match handle(&req, &ledger, &state) {
                Ok(v) => {
                    println!("{}", v.compact());
                    let _ = std::io::stdout().flush();
                }
                Err(e) => eprintln!("[HIPPOCAMPUS] {}", e),
            },
        }
    }
}

const USAGE: &str = "hippocampus_worker — episodic JSONL memory + Ollama consolidation\n\
  --state DIR            ledger dir (default: ./.sifta_state/hippocampus)\n\
  --retention-hours N    consolidation window (default: 168)\n\
  --ollama-url URL       default http://127.0.0.1:11434\n\
  --model NAME           default lfm3-omni\n\
  --stub                 deterministic stub (TEMPLE_HIPPOCAMPUS_STUB=1)\n\
  --timeout-ms N         Ollama timeout (default 30000)\n\
  --once '<json>'        handle one request and exit\n\
  (otherwise reads one JSON request per stdin line)";

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("hippo-test-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn json_roundtrip() {
        let s = "{\"type\":\"sensors\",\"n\":3,\"ok\":true,\"data\":[1,2,null],\"name\":\"a\\\"b\"}";
        let v = parse_json(s).unwrap();
        assert_eq!(v.get("n").and_then(J::as_f64), Some(3.0));
        assert_eq!(v.get("name").and_then(J::as_str), Some("a\"b"));
        assert!(parse_json(&v.compact()).unwrap() == v);
        assert!(parse_json("{\"x\":}").is_err());
    }

    #[test]
    fn ledger_log_load_consolidate() {
        let d = tmpdir("ledger");
        let l = Ledger::new(d.clone());
        let id1 = l.log_event(J::Obj(vec![("type".into(), J::Str("sensors".into()))])).unwrap();
        let id2 = l.log_event(parse_json("{\"type\":\"voice\",\"data\":{\"x\":1}}").unwrap()).unwrap();
        assert_ne!(id1, id2);
        assert!(uuid4().len() == 36);
        assert_eq!(l.load(0.0).len(), 2);
        let s = State { retention_hours: 168.0, stub: true, model: DEFAULT_MODEL.into(), ollama_url: "http://127.0.0.1:11434".into(), timeout_ms: 1000 };
        let summary = handle(&parse_json("{\"op\":\"consolidate\"}").unwrap(), &l, &s).unwrap();
        assert_eq!(summary.get("event_count").and_then(J::as_f64), Some(2.0));
        assert!(d.join("hippocampus_summary.json").exists());
        assert_eq!(l.load(0.0).len(), 2); // pruning keeps recent events
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn stub_ask_validates_evidence() {
        let d = tmpdir("ask");
        let l = Ledger::new(d.clone());
        let s = State { retention_hours: 168.0, stub: true, model: DEFAULT_MODEL.into(), ollama_url: "http://127.0.0.1:11434".into(), timeout_ms: 1000 };
        let req = parse_json("{\"op\":\"ask\",\"evidence\":\"project codename is ZIRCON77\"}").unwrap();
        let out = handle(&req, &l, &s).unwrap();
        assert_eq!(out.get("kind").and_then(J::as_str), Some("TRACE"));
        assert!(out.get("body").and_then(J::as_str).unwrap().contains("ZIRCON77"));
        let bad = validate_response("CONSOLIDATE: hallucinated", "real evidence").is_none();
        assert!(bad);
        assert!(validate_response("SKIP", "evidence").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
