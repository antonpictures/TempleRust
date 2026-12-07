//! Rust port of verify.sh: the TempleRust release gate.
//!
//! Checks the kernel image seal, every file in STANDALONE-MANIFEST.json, runs the
//! Rust gate harness (gate-tests), and verifies that the live biometric vault was
//! not mutated. Serialized with /tmp/temple-verify.lock.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const IMG_SHA: &str = "3530d2642905695462a00505f1e10a97ee160e8dfd1b3dd1fdc10cfe25a65152";
const LOCK_DIR: &str = "/tmp/temple-verify.lock";
const IMG: &str = "target/temple-rust.img";

struct LockGuard;
impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(LOCK_DIR);
    }
}

fn sha256_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Some(h.finalize().iter().map(|b| format!("{:02x}", b)).collect())
}

fn process_alive(pid: i32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn vault_sha() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = PathBuf::from(home).join(".sifta-logs").join("biometric_vault.json");
    if !path.is_file() {
        return "ABSENT".into();
    }
    sha256_file(&path).unwrap_or_else(|| "NO_HASHER".into())
}

/// Kill only headless QEMU running THIS repo's image; a live GUI survives.
fn kill_headless_qemu(repo_img: &Path) {
    let out = Command::new("pgrep").arg("-f").arg("qemu-system-x86_64").output();
    let Ok(out) = out else { return };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    for pid in text.split_whitespace() {
        let Ok(cmd) = Command::new("ps").args(["-p", pid, "-o", "command="]).output() else { continue };
        let cmd = String::from_utf8_lossy(&cmd.stdout);
        if cmd.contains("-display none") && cmd.contains(&repo_img.to_string_lossy().to_string()) {
            let _ = Command::new("kill").args(["-9", pid]).status();
        }
    }
}

fn utc_stamp() -> String {
    // date -u +%Y%m%dT%H%M%SZ equivalent
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = secs / 86_400;
    let (mut y, mut rem) = (1970i64, days as i64);
    loop {
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let len = if leap { 366 } else { 365 };
        if rem >= len { rem -= len; y += 1; } else { break; }
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let (mut mo, mut d) = (0usize, rem);
    while d >= months[mo] { d -= months[mo]; mo += 1; }
    let tod = secs % 86_400;
    format!("{:04}{:02}{:02}T{:02}{:02}{:02}Z", y, mo + 1, d + 1, tod / 3600, (tod % 3600) / 60, tod % 60)
}

fn update_manifests(root: &Path, extra: &[String]) -> i32 {
    for name in ["STANDALONE-MANIFEST.json", "RELEASE-MANIFEST.json"] {
        let path = root.join(name);
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(mut m) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let Some(files) = m.get_mut("files").and_then(|v| v.as_object_mut()) else { continue };
        files.retain(|k, _| Path::new(k).is_file());
        for rel in extra {
            if Path::new(rel).is_file() && !files.contains_key(rel) {
                if let Some(h) = sha256_file(Path::new(rel)) {
                    files.insert(rel.clone(), serde_json::Value::String(h));
                }
            }
        }
        for (k, v) in files.iter_mut() {
            if let Some(h) = sha256_file(Path::new(k)) {
                *v = serde_json::Value::String(h);
            }
        }
        let count = files.len();
        let canon = serde_json::to_string(&serde_json::Value::Object(files.clone())).unwrap_or_default();
        // Canonical JSON with sorted keys, matching the manifest convention.
        let sorted: std::collections::BTreeMap<String, serde_json::Value> = files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let canon = serde_json::to_string(&sorted).unwrap_or(canon);
        let mut h = Sha256::new();
        h.update(canon.as_bytes());
        let snap: String = h.finalize().iter().map(|b| format!("{:02x}", b)).collect();
        if let Some(obj) = m.as_object_mut() {
            obj.insert("count".into(), serde_json::json!(count));
            obj.insert("snapshot_sha256".into(), serde_json::json!(snap));
        }
        let _ = fs::write(&path, serde_json::to_string_pretty(&m).unwrap_or_default() + "\n");
        println!("[GATE] {}: count={} snapshot={}", name, count, &snap[..16.min(snap.len())]);
    }
    0
}

fn run() -> i32 {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let _ = std::env::set_current_dir(&root);
    let argv: Vec<String> = std::env::args().collect();
    if let Some(pos) = argv.iter().position(|a| a == "--update-manifest") {
        return update_manifests(&root, &argv[pos + 1..]);
    }

    // Serialize gate runs (mirrors the shell mkdir-lock loop).
    let mut acquired = false;
    for _ in 0..3600 {
        match fs::create_dir(LOCK_DIR) {
            Ok(()) => {
                let _ = fs::write(Path::new(LOCK_DIR).join("pid"), format!("{}", std::process::id()));
                acquired = true;
                break;
            }
            Err(_) => {
                let pid = fs::read_to_string(Path::new(LOCK_DIR).join("pid"))
                    .ok()
                    .and_then(|s| s.trim().parse::<i32>().ok());
                if let Some(p) = pid {
                    if !process_alive(p) {
                        let _ = fs::remove_dir_all(LOCK_DIR);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if !acquired {
        eprintln!("[GATE] another verify run holds {}", LOCK_DIR);
        return 1;
    }
    let _guard = LockGuard;

    // Pre-flight: never gate while a live bridge may write the vault.
    if Command::new("pgrep").arg("-f").arg("temple_bridge").output().map(|o| o.status.success()).unwrap_or(false) {
        eprintln!("[GATE] gate requires a quiet machine: live bridge detected");
        return 1;
    }
    if std::env::var("HOME").map(|h| h.is_empty()).unwrap_or(true) {
        eprintln!("[GATE] FAIL HOME is unset; cannot verify vault hermeticity");
        return 1;
    }
    let vault_before = vault_sha();

    kill_headless_qemu(&root.join(IMG));
    std::thread::sleep(Duration::from_millis(500));

    // Kernel image seal.
    println!("[GATE] Checking kernel image hash...");
    let img = root.join(IMG);
    if !img.is_file() {
        eprintln!("[GATE] missing {}", IMG);
        return 1;
    }
    let actual = sha256_file(&img).unwrap_or_default();
    if actual != IMG_SHA {
        eprintln!("[GATE] image hash mismatch: {} != {}", actual, IMG_SHA);
        return 1;
    }
    println!("[GATE] image OK ({})", IMG_SHA);

    // Manifest integrity.
    println!("[GATE] Checking standalone manifest...");
    let manifest_text = match fs::read_to_string("STANDALONE-MANIFEST.json") {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[GATE] MANIFEST FAIL: cannot read ({})", e);
            return 1;
        }
    };
    let manifest: serde_json::Value = match serde_json::from_str(&manifest_text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[GATE] MANIFEST FAIL: bad JSON ({})", e);
            return 1;
        }
    };
    let files = manifest.get("files").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let mut manifest_fail = 0usize;
    for (rel, expected) in &files {
        let expected = expected.as_str().unwrap_or("");
        if !Path::new(rel).is_file() {
            println!("[GATE] MANIFEST FAIL: {}", rel);
            manifest_fail += 1;
            continue;
        }
        let got = sha256_file(Path::new(rel)).unwrap_or_default();
        if got != expected {
            println!("[GATE] MANIFEST FAIL: {} (HASH MISMATCH)", rel);
            manifest_fail += 1;
        }
    }
    if manifest_fail != 0 {
        return 1;
    }
    println!("[GATE] manifest OK ({} files)", files.len());

    let snap: String = manifest
        .get("snapshot_sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(16)
        .collect();
    let pass = std::env::var("GATE_PASS").unwrap_or_else(|_| "single".into());
    let logroot = PathBuf::from(format!("/tmp/temple-gate-logs/{}/{}", snap, pass));
    let _ = fs::create_dir_all(&logroot);
    println!("[GATE] pass={} snapshot={} logs={}", pass, snap, logroot.display());
    let mut fail = false;

    // Rust harness.
    println!("[GATE] Running Rust gate harness (gate-tests)...");
    let harness_log = logroot.join("gate-tests.log");
    let target_dir = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let out = Command::new("cargo")
        .args(["test", "--offline"])
        .current_dir(root.join("gate-tests"))
        .env("CARGO_TARGET_DIR", &target_dir)
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let _ = fs::write(&harness_log, [o.stdout, o.stderr].concat());
            println!("[GATE] PASS  gate-tests");
        }
        Ok(o) => {
            let combined = [o.stdout, o.stderr].concat();
            let _ = fs::write(&harness_log, &combined);
            println!("[GATE] FAIL  gate-tests (log={})", harness_log.display());
            for line in String::from_utf8_lossy(&combined).lines().rev().take(20).collect::<Vec<_>>().into_iter().rev() {
                println!("[GATE]   {}", line);
            }
            fail = true;
        }
        Err(e) => {
            println!("[GATE] FAIL  gate-tests (cannot run cargo: {})", e);
            fail = true;
        }
    }

    // Vault hermeticity.
    let vault_after = vault_sha();
    if vault_before == "NO_HASHER" || vault_after == "NO_HASHER" {
        println!("[GATE] FAIL cannot verify vault hermeticity - no usable SHA-256 tool");
        fail = true;
    } else if vault_before != vault_after {
        println!("[GATE] FAIL live biometric vault changed: {} -> {}", vault_before, vault_after);
        fail = true;
    } else {
        println!("[GATE] live vault unchanged ({})", vault_after);
    }

    if fail {
        let archive = PathBuf::from(format!("/tmp/temple-gate-archive/{}-{}-pass{}", utc_stamp(), snap, pass));
        let _ = fs::create_dir_all(&archive);
        let _ = Command::new("cp").arg("-R").arg(&logroot).arg(archive.join("logs")).status();
        println!("[GATE] archived failing logs: {}", archive.display());
        // Keep only the last 5 archives for this snapshot.
        if let Ok(dir) = fs::read_dir("/tmp/temple-gate-archive") {
            let mut mine: Vec<PathBuf> = dir
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.file_name().map(|n| n.to_string_lossy().ends_with(&format!("-{}-pass{}", snap, pass))).unwrap_or(false))
                .collect();
            mine.sort_by(|a, b| b.cmp(a));
            for old in mine.into_iter().skip(5) {
                let _ = fs::remove_dir_all(old);
            }
        }
        println!("[GATE] RESULT: FAILURES_PRESENT");
        return 1;
    }
    println!("[GATE] RESULT: ALL_PASS");
    0
}

fn main() {
    let code = run();
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}
