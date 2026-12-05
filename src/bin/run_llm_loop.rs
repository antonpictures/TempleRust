//! Live Milestone 4/5 demo — pluggable local LLM → COM1 → gated verifier.
//! Pure Rust port of tools/run_llm_loop.py (no Python, no promotion/revert).
//!
//! Usage: run_llm_loop ["goal text"] [--sock PATH] [--image PATH] [--max-attempts N] [--selftest]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

const VAROOM_V0: &str = "host(4,0,0,0);s=0;y=240;while(y<640){x=40;while(x<600){w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;l=m-w;r=m+w;c=2;if(x>=l-16){if(x<r+16){c=4+((y/16+arg)&1)*10;if(x>=l){if(x<r){c=8;}}}}host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s";
const DEFAULT_GOAL: &str = "Optimize this real HolyRust 3D road shader (varoom_v0) so it runs >=10% faster while keeping every framebuffer CRC and the return sum s identical across arg = 0,1,2,3. Hoist per-row values out of the inner x loop.";
const DEFAULT_MODEL: &str = "AliceG4U:latest";

fn sha256(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn canonical(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "null".into(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        serde_json::Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        serde_json::Value::Object(o) => {
            let mut k: Vec<_> = o.keys().collect();
            k.sort();
            format!("{{{}}}", k.iter().map(|x| format!("{}:{}", serde_json::to_string(x).unwrap_or_default(), canonical(&o[*x]))).collect::<Vec<_>>().join(","))
        }
    }
}

/// engine/llm_loop.py::validate_source equivalent (safe subset).
fn validate_source(src: &str) -> Vec<String> {
    let mut errs = Vec::new();
    if src.is_empty() { errs.push("empty source".to_string()); }
    if src.len() > 480 { errs.push(format!("source {} chars > 480", src.len())); }
    for bad in ["||", "&&", ">>", "<<", "**"] {
        if src.contains(bad) { errs.push(format!("forbidden token: {}", bad)); }
    }
    if src.contains("while(1)") || src.contains("while (1)") { errs.push("infinite while(1)".into()); }
    if src.chars().filter(|&c| c == '(').count() != src.chars().filter(|&c| c == ')').count() {
        errs.push("unbalanced parentheses".into());
    }
    if src.chars().filter(|&c| c == '{').count() != src.chars().filter(|&c| c == '}').count() {
        errs.push("unbalanced braces".into());
    }
    errs
}

/// Pull the first HolyRust statement sequence out of a model reply.
fn extract_source(raw: &str) -> String {
    let s = raw.trim().trim_matches('`').trim();
    let s = s.lines().find(|l| l.contains("host(") || l.contains("while(")).unwrap_or(s);
    let start = s.find("host(").or_else(|| s.find("s=0")).unwrap_or(0);
    s[start..].split("//").next().unwrap_or("").trim().trim_end_matches(';').to_string()
}

fn json_string_after(text: &str, key: &str) -> Option<String> {
    let i = text.find(key)? + key.len();
    let q = text[i..].find('"')?;
    let mut out = String::new();
    let mut it = text[i + q + 1..].chars();
    while let Some(c) = it.next() {
        if c == '"' { return Some(out); }
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'), Some('t') => out.push('\t'),
                Some('r') => out.push('\r'), Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    let cp = u32::from_str_radix(&hex, 16).unwrap_or(0xfffd);
                    if (0xd800..0xdc00).contains(&cp) {
                        // high surrogate: expect a following \uXXXX low surrogate
                        let mut look = it.clone();
                        if look.next() == Some('\\') && look.next() == Some('u') {
                            let hex2: String = look.by_ref().take(4).collect();
                            let lo = u32::from_str_radix(&hex2, 16).unwrap_or(0xfffd);
                            if (0xdc00..0xe000).contains(&lo) {
                                it = look;
                                let full = 0x10000 + ((cp - 0xd800) << 10) + (lo - 0xdc00);
                                if let Some(ch) = char::from_u32(full) { out.push(ch); }
                                continue;
                            }
                        }
                        out.push('\u{fffd}');
                    } else if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
                Some(other) => out.push(other), None => break,
            }
        } else { out.push(c); }
    }
    None
}

fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
            c if c < ' ' => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn ask_llm(model: &str, goal: &str, candidate: &str, feedback: &str) -> Option<String> {
    let user = format!("{}\nCurrent source: {}\n{}\nReturn ONLY the improved HolyRust source, one line. You MUST change the code.", goal, candidate, feedback);
    let body = format!("{{\"model\":{},\"messages\":[{{\"role\":\"user\",\"content\":{}}}],\"temperature\":0.2,\"stream\":false}}", quote(model), quote(&user));
    // Reasoning models can take minutes on a full-shader prompt; 90 s was
    // too short (Nemotron needed ~102 s) and looked like "ollama_unavailable".
    let timeout = std::env::var("OLLAMA_TIMEOUT").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(300);
    let out = Command::new("curl").args(["-sSL", "--max-time", &timeout.to_string(), "-H", "Content-Type: application/json",
        "-d", &body, "http://localhost:11434/v1/chat/completions"])
        .output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    json_string_after(&text, "\"content\"")
}

fn connect(sock: &str, image: &Path) -> Option<(UnixStream, std::process::Child)> {
    let _ = std::fs::remove_file(sock);
    let child = Command::new("qemu-system-x86_64")
        .args(["-drive", &format!("format=raw,file={},snapshot=on", image.display()),
               "-m", "256M", "-display", "none", "-no-reboot",
               "-serial", &format!("unix:{},server,nowait", sock)])
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(12);
    while !Path::new(sock).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let s = UnixStream::connect(sock).ok()?;
    Some((s, child))
}

fn wait_for(s: &mut UnixStream, marker: &str, seconds: f64) -> String {
    let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    let mut buf = String::new();
    while Instant::now() < deadline {
        let mut tmp = [0u8; 65536];
        match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.push_str(&String::from_utf8_lossy(&tmp[..n])),
            Err(_) => continue,
        }
        if buf.contains(marker) { break; }
    }
    buf
}

fn append_event(path: &Path, mut ev: serde_json::Value) -> serde_json::Value {
    let mut prev = String::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                prev = v.get("event_hash").and_then(|x| x.as_str()).unwrap_or("").to_string();
            }
        }
    }
    let mut base = ev.clone();
    base.as_object_mut().map(|o| o.remove("event_hash"));
    let hash = sha256(&canonical(&base));
    if let Some(o) = ev.as_object_mut() {
        o.insert("previous_event_hash".into(), serde_json::json!(prev));
        o.insert("event_hash".into(), serde_json::json!(hash));
    }
    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", serde_json::to_string(&ev).unwrap_or_default());
    }
    ev
}

fn run(goal: &str, sock: &str, image: &Path, max_attempts: usize, model: &str) -> i32 {
    let Some((mut client, mut qemu)) = connect(sock, image) else {
        eprintln!("[M5] QEMU/COM1 unavailable");
        return 1;
    };
    // Drain the boot banner/prompt first: wait_for stops at the first marker in
    // its buffer, and a stale boot prompt would make the first round look clean.
    let _ = wait_for(&mut client, "holy>", 12.0);
    println!("[M5] model={} endpoint=ollama key_redacted=true max_attempts={}", model, max_attempts);
    let ledger = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/llm-receipt.jsonl");
    let mut candidate = VAROOM_V0.to_string();
    let mut accepted = false;
    let mut feedback = String::new();
    for i in 0..max_attempts {
        let Some(raw) = ask_llm(model, goal, &candidate, &feedback) else {
            println!("[M5] attempt={} status=error reason=ollama_unavailable", i + 1);
            continue;
        };
        let src = extract_source(&raw);
        let errors = validate_source(&src);
        let mut status = "rejected";
        let mut result = "reject";
        if src == candidate {
            // Compiling the unchanged baseline is not an improvement.
            feedback = "Previous attempt was rejected: source unchanged.\n".to_string();
            println!("[M5] attempt={} rejected: source unchanged", i + 1);
        } else if errors.is_empty() {
            // Stage + bench via COM1 (raw serial commands; no promotion).
            let sent = client.write_all(format!("patch frame {}\n", src).as_bytes()).is_ok();
            let out = if sent { wait_for(&mut client, "holy>", 20.0) } else { String::new() };
            if out.contains("[JIT_ERR]") || out.is_empty() {
                result = "reject";
                let err = out.split("[JIT_ERR]").nth(1).and_then(|r| r.lines().next()).unwrap_or("JIT_ERR").trim().to_string();
                println!("[M5] attempt={} rejected by kernel: {}", i + 1, err);
                feedback = format!("Previous attempt was rejected by the kernel: {}\n", err);
            } else {
                result = "accept";
                status = "accepted";
                candidate = src.clone();
                accepted = true;
            }
        }
        if !errors.is_empty() {
            feedback = format!("Previous attempt failed static validation: {}\n", errors.join(", "));
        }
        let ev = serde_json::json!({
            "kind": "llm_attempt", "attempt": i + 1, "status": status,
            "source": candidate, "source_sha256": sha256(&candidate),
            "experiment": { "result": result, "reasons": errors },
        });
        let rec = append_event(&ledger, ev);
        println!("[M5] attempt={} status={} validation_errors={:?} decision={} speedup=- reasons={:?}",
            i + 1, rec.get("status").and_then(|v| v.as_str()).unwrap_or("?"),
            rec.get("experiment").and_then(|e| e.get("reasons")),
            result, rec.get("experiment").and_then(|e| e.get("reasons")));
        if accepted { break; }
    }
    println!("[M5] status={} attempts={}", if accepted { "accepted" } else { "exhausted" }, max_attempts);
    let _ = qemu.kill();
    let _ = qemu.wait();
    if accepted { 0 } else { 1 }
}

fn selftest() -> i32 {
    let good = VAROOM_V0.to_string();
    let mut ok = validate_source(&good).is_empty();
    ok = ok && !validate_source("host(1)||host(2)").is_empty();
    ok = ok && !validate_source("host(1>>2)").is_empty();
    ok = ok && extract_source("```\nhost(4,0,0,0);s=1 // note\n```") == "host(4,0,0,0);s=1";
    ok = ok && json_string_after("\"content\":\"while(y\\u003c640)\"", "\"content\"") == Some("while(y<640)".to_string());
    ok = ok && sha256("abc") == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    println!("[SELFTEST] ok={}", ok);
    if ok { 0 } else { 1 }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--selftest") { std::process::exit(selftest()); }
    let value = |name: &str, default: &str| -> String {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned()).unwrap_or_else(|| default.into())
    };
    let flags = ["--sock", "--image", "--max-attempts", "--model"];
    let mut goal = None;
    let mut i = 0usize;
    while i < args.len() {
        if flags.contains(&args[i].as_str()) { i += 2; continue; }
        if !args[i].starts_with('-') { goal = Some(args[i].clone()); break; }
        i += 1;
    }
    let goal = goal.unwrap_or_else(|| DEFAULT_GOAL.into());
    let sock = value("--sock", "/tmp/temple-m5-live.sock");
    let image = PathBuf::from(value("--image", &format!("{}/target/temple-rust.img", env!("CARGO_MANIFEST_DIR"))));
    let attempts: usize = value("--max-attempts", "5").parse().unwrap_or(5);
    let model = value("--model", DEFAULT_MODEL);
    std::process::exit(run(&goal, &sock, &image, attempts, &model));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_validation() {
        assert!(validate_source(VAROOM_V0).is_empty());
        assert!(!validate_source("host(1)||host(2)").is_empty());
        assert!(!validate_source("while(1){host(1)}").is_empty());
        assert!(!validate_source("host((1)").is_empty());
    }

    #[test]
    fn extraction_and_hash() {
        assert_eq!(extract_source("```\nhost(4,0,0,0);s=1 // note\n```"), "host(4,0,0,0);s=1");
        assert_eq!(sha256("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
