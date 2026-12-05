//! voiceprint_cli: Rust CLI over engine_voiceprint.
//! Drop-in replacement for tools/voiceprint.py and tools/voiceprint_vec.py:
//!   voiceprint_cli enroll <wav> [--path P] [--threshold D]
//!   voiceprint_cli compare <wav> [--path P] [--threshold D]
//!   voiceprint_cli vec <wav>
//!   voiceprint_cli chunks <wav>
//!   voiceprint_cli selftest
#![allow(dead_code)]

#[path = "engine_voiceprint.rs"]
mod engine_voiceprint;

fn default_path() -> String {
    std::env::var("HOME")
        .map(|h| format!("{}/.sifta-logs/voiceprint.json", h))
        .unwrap_or_else(|_| engine_voiceprint::DEFAULT_PATH.to_string())
}

fn err_json(msg: &str) -> String {
    serde_json::json!({"ok": false, "error": msg}).to_string()
}

fn run_enroll_compare(cmd: &str, args: &[String]) -> i32 {
    let wav = args.first().map(|s| s.as_str()).unwrap_or("");
    if wav.is_empty() { eprintln!("usage: voiceprint_cli {} <wav> [--path P] [--threshold D]", cmd); return 2; }
    let mut path = default_path();
    let mut thr: Option<f64> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--path" => { if let Some(v) = args.get(i + 1) { path = v.clone(); } i += 2; }
            "--threshold" => { thr = args.get(i + 1).and_then(|v| v.parse().ok()); i += 2; }
            _ => i += 1,
        }
    }
    let res = if cmd == "enroll" {
        engine_voiceprint::cmd_enroll(wav, &path, thr)
    } else {
        engine_voiceprint::cmd_compare(wav, &path, thr)
    };
    match res {
        Ok(line) => { println!("{}", line); 0 }
        Err(e) => { println!("{}", err_json(&e)); 1 }
    }
}

fn run_vec(args: &[String]) -> i32 {
    let Some(wav) = args.first() else { eprintln!("usage: voiceprint_cli vec <wav>"); return 2; };
    match engine_voiceprint::cmd_vec(wav, None) {
        Ok(line) => { println!("{}", line); 0 }
        Err(e) => { println!("{}", err_json(&e)); 1 }
    }
}

fn run_chunks(args: &[String]) -> i32 {
    let Some(wav) = args.first() else { eprintln!("usage: voiceprint_cli chunks <wav>"); return 2; };
    match engine_voiceprint::cmd_chunks(wav, None) {
        Ok(lines) => { for line in lines { println!("{}", line); } 0 }
        Err(e) => { println!("{}", err_json(&e)); 1 }
    }
}

fn run_selftest() -> i32 {
    let mut mean = vec![0.0f64; engine_voiceprint::DIM];
    mean[0] = -120.0;
    mean[20] = 300.0;
    let raw = engine_voiceprint::quantize_raw(&mean);
    let mut ok = raw[0] == -120 && raw[20] == 200 && raw[1] == 0;
    let scaled = engine_voiceprint::apply_scale(&raw, 2.5);
    ok = ok && scaled[0] == -300 && scaled[20] == 500;
    ok = ok && scaled.iter().all(|v| v.abs() <= 511);
    let clamp = engine_voiceprint::apply_scale(&[511; engine_voiceprint::DIM], 2.5);
    ok = ok && clamp == [511; engine_voiceprint::DIM];
    let y: Vec<f32> = (0..16000 * 7).map(|v| v as f32).collect();
    let chunks = engine_voiceprint::split_chunks(&y, 16000, 3, 3);
    ok = ok && chunks.len() == 3 && chunks[0].len() == 16000 * 3;
    ok = ok && engine_voiceprint::DEFAULT_SCALE == 2.5;
    println!("{}", serde_json::json!({"ok": ok, "dim": engine_voiceprint::DIM, "default_scale": engine_voiceprint::DEFAULT_SCALE}));
    if ok { 0 } else { 1 }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(|s| s.as_str()) {
        Some("enroll") | Some("compare") => run_enroll_compare(&args[0], &args[1..]),
        Some("vec") => run_vec(&args[1..]),
        Some("chunks") | Some("--chunks") => run_chunks(&args[1..]),
        Some("selftest") | Some("--selftest") => run_selftest(),
        _ => {
            eprintln!("usage: voiceprint_cli <enroll|compare|vec|chunks|selftest> ...");
            2
        }
    };
    std::process::exit(code);
}
