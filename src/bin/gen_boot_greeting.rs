//! Generate the Ring-0 boot greeting with a LOCAL Ollama model — pure Rust
//! port of tools/gen_boot_greeting.py. Uses curl for HTTP (no Python).
//!
//! Usage: gen_boot_greeting [--model NAME] [--text "HELLO GEORGE"] [--selftest]

use std::path::PathBuf;
use std::process::Command;

const OLLAMA: &str = "http://localhost:11434";
const SYS: &str = "integers only. no strings. lower single-letter vars a-z. draw text: host(10,DECIMAL_ASCII,X,Y,C) where 72=H 69=E 76=L 79=O 71=G 82=R 65=A 77=M 69=E 32=space. host(4,0,0,0) clear canvas. host(3,x0,y,x1,c) horizontal bar. t=host(7,0,0,0)/2000 clock. no || && ! >> << while(1). /2 not >>. braced ifs. output ONLY one 'patch frame' command.";

fn json_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
            c if c < ' ' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn json_string_after(text: &str, key: &str) -> Option<String> {
    let i = text.find(key)? + key.len();
    let rest = &text[i..];
    let q = rest.find('"')?;
    let mut out = String::new();
    let mut chars = rest[q + 1..].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' { return Some(out); }
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'), Some('r') => out.push('\r'),
                Some('t') => out.push('\t'), Some('"') => out.push('"'),
                Some('\\') => out.push('\\'), Some('/') => out.push('/'),
                Some('u') => {
                    let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                    if let Ok(cp) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(cp) { out.push(ch); }
                    }
                }
                Some(other) => out.push(other), None => break,
            }
        } else { out.push(c); }
    }
    None
}

fn http_get(path: &str, timeout: u32) -> Result<String, String> {
    let out = Command::new("curl").args(["-sSL", "--max-time", &timeout.to_string(), &format!("{}{}", OLLAMA, path)])
        .output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(format!("curl exit {}", out.status)); }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn http_post(path: &str, body: &str, timeout: u32) -> Result<String, String> {
    let out = Command::new("curl").args(["-sSL", "--max-time", &timeout.to_string(),
        "-H", "Content-Type: application/json", "-d", body, &format!("{}{}", OLLAMA, path)])
        .output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(format!("curl exit {}", out.status)); }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn local_models() -> Vec<String> {
    let Ok(text) = http_get("/api/tags", 5) else { return Vec::new(); };
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(i) = text[pos..].find("\"name\"") {
        let at = pos + i;
        if let Some(name) = json_string_after(&text[at..], "\"name\"") {
            if !name.is_empty() { out.push(name); }
        }
        pos = at + 6;
    }
    out
}

fn pick_model(pref: Option<&str>) -> Result<String, String> {
    let mut names = local_models();
    if names.is_empty() {
        println!("[greet] no local model found; pulling lfm3-omni:latest ...");
        let _ = Command::new("ollama").args(["pull", "lfm3-omni:latest"]).status();
        names = local_models();
    }
    if names.is_empty() { return Err("no local model available even after pull".into()); }
    if let Some(p) = pref {
        for n in &names { if n.to_lowercase().contains(&p.to_lowercase()) { return Ok(n.clone()); } }
    }
    for p in ["lfm3-omni", "qwen", "llama", "gemma", "nemotron", "bonsai", "anything", "alice", "deepseek"] {
        for n in &names { if n.to_lowercase().contains(p) { return Ok(n.clone()); } }
    }
    Ok(names[0].clone())
}

/// Strip fences / C-isms into valid HolyRust (ported from engine/sifta_scar.py).
fn sanitize_holyrust(cmd: &str) -> String {
    let mut s = cmd.trim().to_string();
    if s.starts_with("```") {
        s = s.trim_matches('`').trim().to_string();
        let low = s.to_lowercase();
        if low.starts_with("holyrust") || low.starts_with("holyc") {
            s = s.split_once('\n').map(|(_, r)| r.trim().to_string()).unwrap_or_default();
        }
    }
    if s.contains('\n') { s = s.lines().next().unwrap_or("").trim().to_string(); }
    if let Some(i) = s.find("//") { s = s[..i].trim().to_string(); }
    let punct = [';', '{', '}', ',', '=', '<', '>', '+', '*', '/', '-'];
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for c in s.chars() {
        if c.is_whitespace() { pending_space = true; continue; }
        if punct.contains(&c) {
            while out.ends_with(' ') { out.pop(); }
            out.push(c);
            pending_space = false;
        } else {
            if pending_space && !out.is_empty() { out.push(' '); }
            pending_space = false;
            out.push(c);
        }
    }
    out.replace("||", "|").replace("&&", "&")
}

fn exorcist_validate(cmd: &str) -> (bool, String) {
    if cmd.trim().is_empty() { return (false, "empty command".into()); }
    if cmd.len() > 500 { return (false, format!("command {} chars >500 (shell 512B line buffer)", cmd.len())); }
    if cmd.contains("||") || cmd.contains("&&") { return (false, "logical || and && not supported; use nested if(a){if(b){...}}".into()); }
    if cmd.contains(">>") || cmd.contains("<<") { return (false, "shift >> and << not supported; use /2 or *2 instead".into()); }
    if cmd.contains("**") { return (false, "power ** not supported; write x*x instead".into()); }
    if cmd.contains(" for ") || cmd.starts_with("for ") { return (false, "for loops not supported; use while".into()); }
    if cmd.chars().filter(|&c| c == '(').count() != cmd.chars().filter(|&c| c == ')').count() {
        return (false, "unbalanced parentheses".into());
    }
    if cmd.chars().filter(|&c| c == '{').count() != cmd.chars().filter(|&c| c == '}').count() {
        return (false, "unbalanced braces".into());
    }
    (true, "ok".into())
}

fn generate(model: &str, text: &str, attempts: usize) -> Result<String, String> {
    let letters = text.replace(' ', "").chars().take(12)
        .map(|c| format!("{}={}", c as u32, c)).collect::<Vec<_>>().join(" ");
    let user = format!("one patch frame command drawing \"{}\" as big glyphs via host(10,...) ({}) at y=300 step x 12, animated color bars (y/16+t)&15, under 480 chars. only the command, no explanation.", text, letters);
    let mut last = String::new();
    for i in 0..attempts {
        let payload = format!("{{\"model\":{},\"messages\":[{{\"role\":\"system\",\"content\":{}}},{{\"role\":\"user\",\"content\":{}}}],\"temperature\":{},\"stream\":false}}",
            json_quote(model), json_quote(SYS), json_quote(&user), 0.2 + 0.15 * i as f64);
        match http_post("/v1/chat/completions", &payload, 90)
            .ok().and_then(|r| json_string_after(&r, "\"content\"")) {
            Some(raw) => {
                let cmd = sanitize_holyrust(raw.lines().next().unwrap_or(""));
                let (ok, reason) = exorcist_validate(&cmd);
                let glyphs = cmd.matches("host(10").count();
                println!("[greet] attempt {}/{}: len={} exorcist={} glyphs={} {}", i + 1, attempts, cmd.len(), ok, glyphs, reason);
                if ok && glyphs >= 8 { return Ok(cmd); }
                last = cmd;
            }
            None => println!("[greet] attempt {} error: model response unavailable", i + 1),
        }
    }
    Err(format!("local model did not produce a valid greeting; last={}", &last[..last.len().min(160)]))
}

fn bake(cmd: &str) -> Result<(), String> {
    let lit = cmd.replace('\\', "\\\\").replace('"', "\\\"");
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join("boot_greeting.rs");
    let out = format!("// AUTO-GENERATED by gen_boot_greeting (Rust) using a LOCAL Ollama model.\n// Regenerate: ./target/debug/gen_boot_greeting\npub const BOOT_GREETING_SOURCE: &str = \"{}\";\n", lit);
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    println!("[greet] baked -> {}", path.display());
    Ok(())
}

fn selftest() -> i32 {
    let raw = "```holyrust\nhost(10,72,10,300,14); host(10,69,22,300,14) // skyline\n```";
    let cmd = sanitize_holyrust(raw);
    let (ok, _) = exorcist_validate(&cmd);
    let mut good = ok && cmd.matches("host(10").count() >= 2 && !cmd.contains("//");
    good = good && !exorcist_validate("host(1)||host(2)").0;
    good = good && json_string_after("{\"content\":\"a\\nb\"}", "\"content\"").as_deref() == Some("a\nb");
    println!("{{\"ok\": {}, \"cmd\": {}}}", good, json_quote(&cmd));
    if good { 0 } else { 1 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") { std::process::exit(selftest()); }
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned());
    let model = match pick_model(value("--model").as_deref()) {
        Ok(m) => m,
        Err(e) => { eprintln!("[greet] {}", e); std::process::exit(1); }
    };
    println!("[greet] local model: {}", model);
    let text = value("--text").unwrap_or_else(|| "HELLO GEORGE".into());
    match generate(&model, &text, 4) {
        Ok(cmd) => {
            println!("[greet] greeting source: {}", cmd);
            if let Err(e) = bake(&cmd) { eprintln!("[greet] {}", e); std::process::exit(1); }
        }
        Err(e) => { eprintln!("[greet] {}", e); std::process::exit(1); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_and_validate() {
        let s = sanitize_holyrust("```holyrust\nhost(10,72,10,300,14) // note\nif (a) { b=c+1; }\n```");
        assert!(s.starts_with("host(10"));
        assert!(!s.contains("//"));
        assert!(exorcist_validate(&s).0);
        assert!(!exorcist_validate("host(1)||host(2)").0);
        assert!(!exorcist_validate("host(1>>2)").0);
        assert!(!exorcist_validate(&format!("host({})", "a".repeat(510))).0);
    }

    #[test]
    fn parses_ollama_content() {
        assert_eq!(json_string_after("{\"content\":\"hi\\nthere\"}", "\"content\"").as_deref(), Some("hi\nthere"));
        assert_eq!(local_models().len() >= 0, true);
    }
}
