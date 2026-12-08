//! Rust port of the non-suite checks in TempleRust `verify.sh`.
//!
//! Covers: gate lock serialization, live-bridge pre-flight, biometric-vault
//! hermeticity (fail-closed), repo-scoped headless-QEMU hygiene, test-socket
//! cleanup (never the live COM1 socket), env scrubbing, kernel image SHA-256
//! anchor, per-file + snapshot verification for both manifests, the default
//! suite list (+ env-gated extras), the golden-sample verifier invocation,
//! and failure-log archiving. Pure predicates are unit-tested; process-killing
//! helpers are thin IO wrappers that tests never invoke.

#[path = "../../src/bin/engine_self_model.rs"]
mod engine_self_model;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Constants mirrored from verify.sh
// ---------------------------------------------------------------------------

/// Hard-coded kernel image anchor (`IMG_SHA` in verify.sh).
pub const RELEASE_IMAGE_SHA256: &str =
    "47fe05610c668308432de8de750764ae82cd908689573ea85a2f26cc85c38d68";
pub const LOCK_DIR: &str = "/tmp/temple-verify.lock";
/// The live desktop bridge socket — never removed by socket cleanup.
pub const PROTECTED_SOCKET: &str = "/tmp/temple-com1.sock";
pub const VAULT_DIGEST_ABSENT: &str = "ABSENT";
pub const VAULT_DIGEST_NO_HASHER: &str = "NO_HASHER";

/// Test-only sockets removed between suites (exact list from
/// `clean_test_sockets` in verify.sh).
pub const TEST_SOCKETS: [&str; 9] = [
    "/tmp/temple-m1.sock",
    "/tmp/temple-m3.sock",
    "/tmp/temple-z1.sock",
    "/tmp/temple-flapbat.sock",
    "/tmp/temple-heldout.sock",
    "/tmp/temple-pong.sock",
    "/tmp/temple-say.sock",
    "/tmp/temple-test.sock",
    "/tmp/temple-tictactoe.sock",
];
pub const TEST_SOCKETS_EXTRA: [&str; 1] = ["/tmp/temple-vlm-ser.sock"];

/// Env vars unset before suites run (hippocampus stub isolation).
pub const SCRUBBED_ENV_VARS: [&str; 6] = [
    "TEMPLE_HIPPOCAMPUS",
    "TEMPLE_HIPPOCAMPUS_STUB",
    "TEMPLE_HIPPOCAMPUS_STUB_RESPONSE",
    "TEMPLE_HIPPOCAMPUS_VISION",
    "TEMPLE_HIPPOCAMPUS_VISION_STUB_RESPONSE",
    "TEMPLE_HIPPOCAMPUS_VISION_COOLDOWN_MS",
];

/// Default 35 suites, in verify.sh order.
pub const DEFAULT_SUITES: [&str; 35] = [
    "test_sha256_vectors", "test_conformance", "test_self_model_chain",
    "test_autonomous", "test_adversarial", "test_state_digest", "test_llm_loop",
    "test_varoom_m5", "test_vlm_agent", "test_heldout_leak",
    "test_verifier_adversarial", "test_flapbat", "test_tictactoe", "test_say",
    "test_replay_log", "test_auto_loop", "test_sifta_stigmergy",
    "test_verify_chain", "test_handoff", "test_live_builder",
    "test_self_healing", "test_awareness_memory", "test_afteregypt",
    "test_gr_sprite", "test_hippocampus", "test_hippocampus_vision",
    "test_ear_identity", "test_audio", "test_mouse", "test_msg", "test_gr3d",
    "test_trig", "test_doldoc_lk", "test_presence_host", "test_vad_segment_host",
];

pub const GOLDEN_SAMPLE_REPLAY: &str = "examples/sample_verified_run/replay.jsonl";
pub const GOLDEN_SAMPLE_SCARS: &str = "examples/sample_verified_run/scars.jsonl";

pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut f = fs::File::open(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{:02x}", b)).collect())
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------
// Gate lock (mkdir serialization + stale reclaim, as in verify.sh)
// ---------------------------------------------------------------------------

pub struct LockGuard {
    pub dir: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn pid_alive(pid: i32) -> bool {
    Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Acquire the gate lock at `dir`, reclaiming it if the recorded pid is dead.
/// Returns Err after `max_wait` if another live gate holds it. Pure of QEMU.
pub fn try_acquire_lock_at(dir: &Path, max_wait: Duration) -> Result<LockGuard, String> {
    let start = std::time::Instant::now();
    loop {
        match fs::create_dir(dir) {
            Ok(()) => {
                let _ = fs::write(dir.join("pid"), std::process::id().to_string());
                return Ok(LockGuard { dir: dir.to_path_buf() });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let pid_text = fs::read_to_string(dir.join("pid")).unwrap_or_default();
                let stale = pid_text
                    .trim()
                    .parse::<i32>()
                    .map(|pid| !pid_alive(pid))
                    .unwrap_or(false);
                if stale {
                    let _ = fs::remove_dir_all(dir);
                    continue;
                }
                if start.elapsed() >= max_wait {
                    return Err(format!("another verify run holds {}", dir.display()));
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(e) => return Err(format!("{}: {}", dir.display(), e)),
        }
    }
}

// ---------------------------------------------------------------------------
// Pre-flight: no live bridge on a gate machine (operator owns it; never kill)
// ---------------------------------------------------------------------------

/// Pure predicate over `pgrep -f temple_bridge` stdout.
pub fn pgrep_output_has_match(stdout: &str) -> bool {
    stdout.lines().any(|l| !l.trim().is_empty())
}

pub fn live_bridge_present() -> bool {
    match Command::new("pgrep").args(["-f", "temple_bridge"]).output() {
        Ok(out) => pgrep_output_has_match(&String::from_utf8_lossy(&out.stdout)),
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// Biometric vault hermeticity (fail closed, as in verify.sh)
// ---------------------------------------------------------------------------

/// `$HOME/.sifta-logs/biometric_vault.json` — exactly verify.sh's VAULT_FILE.
pub fn vault_path(home: &Path) -> PathBuf {
    home.join(".sifta-logs").join("biometric_vault.json")
}

/// "ABSENT" if missing, else the file's SHA-256 hex. A present-but-unreadable
/// or malformed digest is an error (never silently "unchanged").
pub fn vault_digest(path: &Path) -> Result<String, String> {
    if !path.exists() {
        return Ok(VAULT_DIGEST_ABSENT.to_string());
    }
    let h = sha256_file(path)?;
    if !is_valid_sha256_hex(&h) {
        return Err(VAULT_DIGEST_NO_HASHER.to_string());
    }
    Ok(h)
}

/// Mirror of verify.sh's post-run comparison, including fail-closed NO_HASHER.
pub fn check_vault_unchanged(before: &str, after: &str) -> Result<(), String> {
    if before == VAULT_DIGEST_NO_HASHER || after == VAULT_DIGEST_NO_HASHER {
        return Err("cannot verify vault hermeticity - no usable SHA-256 tool".to_string());
    }
    if before != after {
        return Err(format!("live biometric vault changed: {} -> {}", before, after));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Kernel image anchor
// ---------------------------------------------------------------------------

pub fn check_image_sha256(path: &Path, expected: &str) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("missing {}", path.display()));
    }
    let actual = sha256_file(path)?;
    if actual != expected {
        return Err(format!("image hash mismatch: {} != {}", actual, expected));
    }
    Ok(actual)
}

// ---------------------------------------------------------------------------
// Manifests: per-file SHA-256 + canonical snapshot (both manifests)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ManifestReport {
    pub count: usize,
    /// Failure strings in verify.sh format: `rel` or `rel (HASH MISMATCH)`.
    pub failures: Vec<String>,
    pub snapshot_sha256: String,
    pub snapshot16: String,
    pub snapshot_ok: bool,
}

/// Canonical JSON identical to Python `json.dumps(files, sort_keys=True,
/// separators=(",", ":"))` for the flat string->string files map.
pub fn manifest_snapshot(files: &BTreeMap<String, String>) -> String {
    use sha2::{Digest, Sha256};
    let canon = serde_json::to_string(files).unwrap_or_default();
    let mut h = Sha256::new();
    h.update(canon.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

/// Verify every listed file under `root` against `manifest_path`.
pub fn verify_manifest(root: &Path, manifest_path: &Path) -> Result<ManifestReport, String> {
    let text = fs::read_to_string(manifest_path)
        .map_err(|e| format!("{}: {}", manifest_path.display(), e))?;
    let m: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {}", manifest_path.display(), e))?;
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    if let Some(obj) = m.get("files").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            files.insert(k.clone(), v.as_str().unwrap_or("").to_string());
        }
    }
    let count = m
        .get("count")
        .and_then(|v| v.as_u64())
        .map(|c| c as usize)
        .unwrap_or(files.len());
    let mut failures = Vec::new();
    for (rel, expected) in &files {
        let p = root.join(rel);
        if !p.is_file() {
            failures.push(rel.clone());
        } else {
            match sha256_file(&p) {
                Ok(actual) if &actual == expected => {}
                _ => failures.push(format!("{} (HASH MISMATCH)", rel)),
            }
        }
    }
    let snapshot = manifest_snapshot(&files);
    let recorded = m
        .get("snapshot_sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(ManifestReport {
        count,
        failures,
        snapshot16: snapshot.chars().take(16).collect(),
        snapshot_sha256: snapshot.clone(),
        snapshot_ok: snapshot == recorded,
    })
}

// ---------------------------------------------------------------------------
// Socket + QEMU hygiene
// ---------------------------------------------------------------------------

/// True only for the live desktop bridge socket, which cleanup must keep.
pub fn is_protected_socket(path: &str) -> bool {
    Path::new(path).file_name().map(|n| n == "temple-com1.sock").unwrap_or(false)
}

/// Pure predicate mirroring `kill_headless_qemu`: process is qemu-system,
/// headless (`-display none`), and running THIS repo's image. GUI QEMU and
/// other repos' images are never matched.
pub fn is_repo_headless_qemu(cmdline: &str, repo_img: &str) -> bool {
    cmdline.starts_with("qemu-system-x86_64")
        && cmdline.contains("-display none")
        && cmdline.contains(repo_img)
}

/// Remove the given socket files, silently. Protected sockets are skipped.
pub fn clean_sockets(paths: &[&str]) {
    for p in paths {
        if is_protected_socket(p) {
            continue;
        }
        let _ = fs::remove_file(p);
    }
}

pub fn clean_test_sockets() {
    clean_sockets(&TEST_SOCKETS);
    clean_sockets(&TEST_SOCKETS_EXTRA);
}

/// Scrub hippocampus stub env vars exactly as verify.sh unsets them.
pub fn scrub_env() {
    for k in SCRUBBED_ENV_VARS {
        std::env::remove_var(k);
    }
}

// ---------------------------------------------------------------------------
// Suite list (default 35 + env-gated extras, in verify.sh order)
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct SuiteFlags {
    pub homeostasis: bool,
    pub heldout_verifier: bool,
    pub voice_calibration: bool,
    pub dd_sprite_scrollback: bool,
    pub llm_decoupling: bool,
    pub wait_prompt_race: bool,
    pub stigmergy_hardware: bool,
}

pub fn suites_with_flags(flags: SuiteFlags) -> Vec<&'static str> {
    let mut suites: Vec<&'static str> = DEFAULT_SUITES.to_vec();
    if flags.homeostasis { suites.push("test_homeostasis"); }
    if flags.heldout_verifier { suites.push("test_heldout_verifier"); }
    if flags.voice_calibration { suites.push("test_voice_calibration"); }
    if flags.dd_sprite_scrollback { suites.push("test_dd_sprite_scrollback"); }
    if flags.llm_decoupling { suites.push("test_llm_decoupling"); }
    if flags.wait_prompt_race { suites.push("test_wait_prompt_race"); }
    if flags.stigmergy_hardware { suites.push("test_stigmergy_hardware"); }
    // TEMPLE_RUN_FAULT=1 is a no-op in verify.sh (empty append).
    suites
}

// ---------------------------------------------------------------------------
// Golden sample + verdict + failure archive
// ---------------------------------------------------------------------------

/// The golden-sample verifier invocation from verify.sh, as argv (no shell).
pub fn golden_sample_argv() -> Vec<String> {
    vec![
        "python3".to_string(),
        "-m".to_string(),
        "engine.verify_chain".to_string(),
        "--replay".to_string(),
        GOLDEN_SAMPLE_REPLAY.to_string(),
        "--scars".to_string(),
        GOLDEN_SAMPLE_SCARS.to_string(),
        "--strict".to_string(),
    ]
}

pub fn verdict(fail: bool) -> &'static str {
    if fail { "FAILURES_PRESENT" } else { "ALL_PASS" }
}

/// Copy failing logs to `<archive_root>/<UTC-ts>-<snap16>-pass<pass>/logs`
/// and prune to the last 5 archives for this snapshot (verify.sh behavior).
pub fn archive_failures(
    logroot: &Path,
    archive_root: &Path,
    snap16: &str,
    pass: &str,
    utc_ts: &str,
) -> Result<PathBuf, String> {
    let archive = archive_root.join(format!("{}-{}-pass{}", utc_ts, snap16, pass));
    fs::create_dir_all(archive.join("logs")).map_err(|e| e.to_string())?;
    copy_dir(logroot, &archive.join("logs"))?;
    prune_archives(archive_root, snap16, 5);
    Ok(archive)
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            fs::create_dir_all(&to).map_err(|e| e.to_string())?;
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Keep the newest `keep` archives matching `*-<snap16>-*` (verify.sh uses
/// `ls -1dt` mtime order; directory names embed UTC timestamps, so name
/// order matches mtime order for same-second safety in tests use mtime).
pub fn prune_archives(archive_root: &Path, snap16: &str, keep: usize) {
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(archive_root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.contains(&format!("-{}-", snap16)) {
                let mt = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                dirs.push((mt, e.path()));
            }
        }
    }
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in dirs.into_iter().skip(keep) {
        let _ = fs::remove_dir_all(p);
    }
}

// ---------------------------------------------------------------------------
// Tests (tempdirs + pure predicates only; never the real lock/QEMU paths)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    struct TestDir(PathBuf);
    impl TestDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "templerust-gate-{}-{}-{}",
                std::process::id(),
                tag,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&p).unwrap();
            TestDir(p)
        }
        fn path(&self) -> &Path { &self.0 }
    }
    impl Drop for TestDir {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    fn write(p: &Path, data: &[u8]) {
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).unwrap(); }
        fs::File::create(p).unwrap().write_all(data).unwrap();
    }

    const ABC_SHA256: &str =
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn sha256_known_vector_and_validation() {
        let d = TestDir::new("sha");
        let f = d.path().join("abc.bin");
        write(&f, b"abc");
        assert_eq!(sha256_file(&f).unwrap(), ABC_SHA256);
        assert!(is_valid_sha256_hex(ABC_SHA256));
        assert!(!is_valid_sha256_hex("xyz"));
        assert!(!is_valid_sha256_hex(&ABC_SHA256[..63]));
    }

    #[test]
    fn vault_absent_present_and_hermeticity() {
        let d = TestDir::new("vault");
        let home = d.path().join("home");
        let v = vault_path(&home);
        assert_eq!(vault_digest(&v).unwrap(), "ABSENT");
        write(&v, b"abc");
        assert_eq!(vault_digest(&v).unwrap(), ABC_SHA256);
        assert!(check_vault_unchanged("ABSENT", "ABSENT").is_ok());
        assert!(check_vault_unchanged(ABC_SHA256, ABC_SHA256).is_ok());
        assert!(check_vault_unchanged("ABSENT", ABC_SHA256).is_err());
        assert!(check_vault_unchanged(VAULT_DIGEST_NO_HASHER, "ABSENT").is_err());
        assert!(check_vault_unchanged("ABSENT", VAULT_DIGEST_NO_HASHER).is_err());
    }

    #[test]
    fn image_anchor_ok_mismatch_missing() {
        let d = TestDir::new("img");
        let img = d.path().join("temple-rust.img");
        assert!(check_image_sha256(&img, ABC_SHA256).is_err());
        write(&img, b"abc");
        assert_eq!(check_image_sha256(&img, ABC_SHA256).unwrap(), ABC_SHA256);
        assert!(check_image_sha256(&img, RELEASE_IMAGE_SHA256).is_err());
    }

    #[test]
    fn manifest_ok_mismatch_missing_and_snapshot() {
        let d = TestDir::new("man");
        let root = d.path().join("repo");
        write(&root.join("a.txt"), b"abc");
        write(&root.join("b.txt"), b"xyz");
        let mut files = BTreeMap::new();
        files.insert("a.txt".to_string(), ABC_SHA256.to_string());
        files.insert("b.txt".to_string(), "0".repeat(64));
        files.insert("gone.txt".to_string(), "1".repeat(64));
        let snap = manifest_snapshot(&files);
        let manifest = json!({
            "count": 3,
            "files": files,
            "snapshot_sha256": snap,
        });
        let mp = root.join("STANDALONE-MANIFEST.json");
        write(&mp, serde_json::to_string(&manifest).unwrap().as_bytes());
        let rep = verify_manifest(&root, &mp).unwrap();
        assert_eq!(rep.count, 3);
        assert!(rep.snapshot_ok);
        assert_eq!(rep.snapshot16, snap[..16].to_string());
        assert_eq!(rep.failures.len(), 2);
        assert!(rep.failures.iter().any(|f| f == "gone.txt"));
        assert!(rep.failures.iter().any(|f| f.ends_with("(HASH MISMATCH)")));
    }

    #[test]
    fn manifest_snapshot_matches_engine_canonical() {
        // Cross-check BTreeMap serialization against the byte-exact Python
        // canonicalizer ported in engine_self_model.
        let files: BTreeMap<String, String> = BTreeMap::from([
            ("z.txt".to_string(), "ab".to_string()),
            ("a.txt".to_string(), "cd".to_string()),
        ]);
        let v = serde_json::to_value(&files).unwrap();
        assert_eq!(
            serde_json::to_string(&files).unwrap(),
            engine_self_model::canonical_json(&v)
        );
    }

    #[test]
    fn socket_protection_and_cleanup() {
        assert!(is_protected_socket("/tmp/temple-com1.sock"));
        assert!(!is_protected_socket("/tmp/temple-m1.sock"));
        let d = TestDir::new("sock");
        let keep = d.path().join("temple-com1.sock");
        let drop = d.path().join("temple-m1.sock");
        write(&keep, b"x");
        write(&drop, b"x");
        clean_sockets(&[
            keep.to_str().unwrap(),
            drop.to_str().unwrap(),
        ]);
        assert!(keep.exists(), "live COM1 socket must survive cleanup");
        assert!(!drop.exists());
    }

    #[test]
    fn qemu_predicate_repo_scoped_headless_only() {
        let img = "/repo/target/temple-rust.img";
        let headless = format!("qemu-system-x86_64 -drive file={} -display none", img);
        let gui = format!("qemu-system-x86_64 -drive file={} -display cocoa", img);
        let other = "qemu-system-x86_64 -drive file=/elsewhere/temple-rust.img -display none";
        assert!(is_repo_headless_qemu(&headless, img));
        assert!(!is_repo_headless_qemu(&gui, img));
        assert!(!is_repo_headless_qemu(other, img));
        assert!(!is_repo_headless_qemu("/bin/echo -display none x", img));
    }

    #[test]
    fn lock_acquire_contention_and_stale_reclaim() {
        let d = TestDir::new("lock");
        let lockdir = d.path().join("temple-verify.lock");
        let g1 = try_acquire_lock_at(&lockdir, Duration::from_millis(1)).unwrap();
        assert!(try_acquire_lock_at(&lockdir, Duration::from_millis(1)).is_err());
        drop(g1);
        let g2 = try_acquire_lock_at(&lockdir, Duration::from_millis(1)).unwrap();
        drop(g2);
        // Stale: dead pid recorded -> reclaimed immediately.
        fs::create_dir(&lockdir).unwrap();
        fs::write(lockdir.join("pid"), "999999").unwrap();
        let g3 = try_acquire_lock_at(&lockdir, Duration::from_millis(1)).unwrap();
        drop(g3);
    }

    #[test]
    fn bridge_preflight_predicate() {
        assert!(!pgrep_output_has_match(""));
        assert!(!pgrep_output_has_match("\n"));
        assert!(pgrep_output_has_match("12345\n"));
    }

    #[test]
    fn suite_list_exact_and_extras() {
        let s = suites_with_flags(SuiteFlags::default());
        assert_eq!(s.len(), 35);
        assert_eq!(s[0], "test_sha256_vectors");
        assert_eq!(s[34], "test_vad_segment_host");
        let flags = SuiteFlags { homeostasis: true, heldout_verifier: true, ..Default::default() };
        let s2 = suites_with_flags(flags);
        assert_eq!(s2.len(), 37);
        assert_eq!(s2[35], "test_homeostasis");
        assert_eq!(s2[36], "test_heldout_verifier");
        assert_eq!(SCRUBBED_ENV_VARS.len(), 6);
        assert!(SCRUBBED_ENV_VARS.contains(&"TEMPLE_HIPPOCAMPUS"));
    }

    #[test]
    fn verdict_strings() {
        assert_eq!(verdict(false), "ALL_PASS");
        assert_eq!(verdict(true), "FAILURES_PRESENT");
    }

    #[test]
    fn golden_sample_argv_shape() {
        let a = golden_sample_argv();
        assert_eq!(a[0], "python3");
        assert!(a.contains(&"--strict".to_string()));
        assert!(a.contains(&GOLDEN_SAMPLE_REPLAY.to_string()));
    }

    #[test]
    fn archive_prune_keeps_last_five() {
        let d = TestDir::new("arch");
        let root = d.path().join("archive");
        fs::create_dir_all(&root).unwrap();
        for i in 0..7 {
            let p = root.join(format!("20260101T00000{}Z-abc123def4567890-pass1", i));
            fs::create_dir_all(&p).unwrap();
            // Stagger mtimes deterministically via filetime-free creation order:
            // prune sorts by mtime; sleep-free approach: touch by rewriting.
            std::thread::sleep(Duration::from_millis(20));
        }
        prune_archives(&root, "abc123def4567890", 5);
        let left: Vec<_> = fs::read_dir(&root).unwrap().flatten().collect();
        assert_eq!(left.len(), 5);
    }
}
