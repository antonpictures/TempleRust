//! Scheduled TempleRust self-improvement tick (host-side, no promotion).
//! Rust port of tools/self_improve_tick.py.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn run(sock: &str, log: &str) -> (bool, String) {
    let instructions = ["inspect\n", "evolve 2\n"];
    let mut rec = serde_json::json!({
        "ts": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64(),
        "socket": sock,
        "instructions": instructions,
        "responses": [],
        "ok": false,
    });

    if !std::path::Path::new(sock).exists() {
        rec["error"] = serde_json::json!("COM1 socket missing; bridge/QEMU not running");
        append_log(log, &rec);
        return (false, format!("[TICK] ok=false instructions={} log={}", instructions.len(), log));
    }

    let mut responses: Vec<String> = Vec::new();
    let ok = match UnixStream::connect(sock) {
        Ok(mut s) => {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            for cmd in &instructions {
                let _ = s.write_all(cmd.as_bytes());
                std::thread::sleep(Duration::from_millis(500));
                let mut buf = Vec::new();
                loop {
                    let mut tmp = [0u8; 65536];
                    match s.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        Err(_) => break,
                    }
                }
                let text = String::from_utf8_lossy(&buf);
                responses.push(text.chars().rev().take(1200).collect::<String>().chars().rev().collect());
            }
            let _ = s.shutdown(std::net::Shutdown::Both);
            true
        }
        Err(e) => {
            rec["error"] = serde_json::json!(e.to_string());
            false
        }
    };

    rec["responses"] = serde_json::json!(responses);
    rec["ok"] = serde_json::json!(ok);
    append_log(log, &rec);
    (ok, format!("[TICK] ok={} instructions={} log={}", ok, instructions.len(), log))
}

fn append_log(log: &str, rec: &serde_json::Value) {
    if let Some(parent) = std::path::Path::new(log).parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(f, "{}", serde_json::to_string(rec).unwrap_or_default());
    }
}

/// CLI entry point. Usage: tool_self_improve_tick [--sock PATH] [--log PATH]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str, default: &str| -> String {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned()).unwrap_or_else(|| default.to_string())
    };
    let sock = value("--sock", "/tmp/temple-com1.sock");
    let log = value("--log", &format!("{}/data/self-improvement-ticks.jsonl", env!("CARGO_MANIFEST_DIR")));
    let (ok, line) = run(&sock, &log);
    println!("{}", line);
    if !ok { std::process::exit(1); }
}
