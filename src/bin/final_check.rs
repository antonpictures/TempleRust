//! Milestone 0 gate — JIT arithmetic + CRC-valid STATE frame over raw COM1.
//! Pure Rust port of tools/final_check.py (std only, no Python).
//!
//! Usage: final_check [--sock PATH] [--image PATH] [--no-qemu] [--selftest]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DEFAULT_SOCK: &str = "/tmp/temple-final.sock";

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn find_state_frame(buf: &str) -> Option<(String, String, String, bool)> {
    for line in buf.lines() {
        let line = line.trim().trim_start_matches("holy> ").trim();
        if line.starts_with("@TR1 1 ") {
            let (body, crc) = line.rsplit_once(' ')?;
            if crc.len() != 8 { continue; }
            // Python computes CRC over the whole frame, including the @TR1 prefix.
            let calc = format!("{:08x}", crc32(body.as_bytes()));
            return Some((line.to_string(), crc.to_string(), calc.clone(), calc == crc));
        }
    }
    None
}

fn wait_for(buf: &Arc<Mutex<String>>, marker: &str, seconds: f64) -> bool {
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    while Instant::now() < deadline {
        if buf.lock().map(|b| b.contains(marker)).unwrap_or(false) { return true; }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn run(sock_path: &str, image: &PathBuf, spawn_qemu: bool) -> i32 {
    let _ = std::fs::remove_file(sock_path);
    let child = if spawn_qemu {
        match Command::new("qemu-system-x86_64")
            .args(["-drive", &format!("format=raw,file={},snapshot=on", image.display()),
                   "-m", "256M", "-display", "none", "-no-reboot",
                   "-serial", &format!("unix:{},server,nowait", sock_path)])
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        {
            Ok(c) => Some(c),
            Err(e) => { eprintln!("[FINAL] qemu spawn failed: {}", e); return 1; }
        }
    } else { None };

    let deadline = Instant::now() + Duration::from_secs(10);
    while !std::path::Path::new(sock_path).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1000));

    let mut sock = match UnixStream::connect(sock_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[FINAL] connect {}: {}", sock_path, e);
            if let Some(mut c) = child { let _ = c.kill(); }
            return 1;
        }
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let mut writer = match sock.try_clone() {
        Ok(w) => w,
        Err(e) => { eprintln!("[FINAL] clone socket: {}", e); return 1; }
    };
    let buf = Arc::new(Mutex::new(String::new()));
    let reader_buf = Arc::clone(&buf);
    std::thread::spawn(move || loop {
        let mut tmp = [0u8; 65536];
        match sock.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut b) = reader_buf.lock() { b.push_str(&String::from_utf8_lossy(&tmp[..n])); }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        }
    });

    std::thread::sleep(Duration::from_secs(2)); // drain boot logs
    let jit_ok = if writer.write_all(b"jit 1+2*3\n").is_ok() {
        wait_for(&buf, "jit ret=7", 20.0)
    } else { false };
    println!("MILESTONE0_JIT: {}", if jit_ok { "PASS" } else { "FAIL" });

    let state_ok = writer.write_all(b"@TH1 1 state\n").is_ok() && wait_for(&buf, "@TR1 1 ", 20.0);
    let mut crc_ok = false;
    if state_ok {
        let snapshot = buf.lock().map(|b| b.clone()).unwrap_or_default();
        if let Some((frame, crc, calc, ok)) = find_state_frame(&snapshot) {
            println!("FRAME: {}", frame);
            println!("CRC: {} calc: {} ok: {}", crc, calc, ok);
            crc_ok = ok;
        }
    }
    println!("MILESTONE0_STATE_FRAME: {}", if crc_ok { "PASS" } else { "FAIL" });
    if let Some(mut c) = child { let _ = c.kill(); let _ = c.wait(); }
    let pass = jit_ok && crc_ok;
    println!("FINAL_MILESTONE0: {}", if pass { "ALL_PASS" } else { "FAIL" });
    if pass { 0 } else { 1 }
}

fn selftest() -> i32 {
    let body = "@TR1 1 1 OK ACK a=1 b=2";
    let frame = format!("{} {:08x}", body, crc32(body.as_bytes()));
    let buf = format!("holy> jit ret=7\nholy> {}\n", frame);
    let Some((got, crc, _calc, ok)) = find_state_frame(&buf) else {
        println!("[SELFTEST] frame parse failed");
        return 1;
    };
    let pass = got == frame && ok && crc == format!("{:08x}", crc32(body.as_bytes()))
        && crc32(b"123456789") == 0xcbf4_3926;
    println!("[SELFTEST] frame={} crc={} ok={}", got, crc, pass);
    if pass { 0 } else { 1 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") { std::process::exit(selftest()); }
    let value = |name: &str, default: &str| -> String {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned()).unwrap_or_else(|| default.into())
    };
    let sock = value("--sock", DEFAULT_SOCK);
    let image = PathBuf::from(value("--image", &format!("{}/target/temple-rust.img", env!("CARGO_MANIFEST_DIR"))));
    let spawn = !args.iter().any(|a| a == "--no-qemu");
    std::process::exit(run(&sock, &image, spawn));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_vector() { assert_eq!(crc32(b"123456789"), 0xcbf4_3926); }

    #[test]
    fn state_frame_detection() {
        let body = "@TR1 1 1 OK ACK a=1 b=2";
        let good = format!("{} {:08x}", body, crc32(body.as_bytes()));
        let (f, c, _calc, ok) = find_state_frame(&format!("holy> {}\n", good)).unwrap();
        assert_eq!(f, good);
        assert_eq!(c, format!("{:08x}", crc32(body.as_bytes())));
        assert!(ok);
        assert!(!find_state_frame(&format!("{} deadbeef\n", body)).unwrap().3);
    }
}
