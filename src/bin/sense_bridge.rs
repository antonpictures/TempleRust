//! TempleRust standalone Host Sense bridge (pure Rust port of tools/sense_bridge.py).
//!
//! Laws enforced:
//! 1. Standalone first: works on any Mac without requiring ANTON_SIFTA on disk.
//! 2. Single Owner Eye & Ear: discovers the built-in MacBook camera/mic via
//!    AVFoundation and rejects iPhone/Continuity/Desk View/OBS/Virtual/BlackHole.
//! 3. Zero Data Retention: captures 160x120 RGB24 frames and 0.35 s PCM directly
//!    into RAM via `ffmpeg ... pipe:1`. No image or audio file ever touches disk.
//! 4. Bounded Tail Read: optional SIFTA ledgers are read from the last 16 KB only.
//! 5. Self-Voice Mute Window: HEAR (SCRATCH[5]) is forced to 0 while TTS speaks.
//! 6. Eval Matrix Truth Gate: no fresh frame => SEE=0 and EVAL_HEALTH=0 (RED).
//!
//! Ring-0 SCRATCH[1..7] mapping:
//!   [1] SEE 0=stale/red 1=quiet 2=presence | [2] MOTION 0..1000 | [3] LIGHT 0..80
//!   [4] HUE 0..360 | [5] HEAR 0..100 | [6] ENERGY 0..100 | [7] EVAL_HEALTH 0/1

use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const OPTIONAL_SIFTA_STATE: &str = "/Users/ioanganton/Music/ANTON_SIFTA/.sifta_state";

// 60 FPS Ring-0 Sensory Mirror Frame (SCRATCH[1..7] drive geometry/color/energy).
pub const SENSE_MIRROR_FRAME: &str = "patch frame host(4,0,0,0);t=host(7,0,0,0)/1500;\
s=host(8,1,0,0);m=host(8,2,0,0);l=host(8,3,0,0);u=host(8,4,0,0)/24;\
a=host(8,5,0,0);e=host(8,6,0,0);\
y=16;while(y<680){c=(u+y/32+t)&15;if(c==0){c=1;}w=40+l*4+a*2;\
p=320+host(5,t*2+y,0,0)*(10+m)/128;\
host(3,p-w/2,y,p+w/2,c);y=y+16;}\
host(3,20,695,20+e*5,10+s);0";

// The Living Creature frame: breathing body + arms riding SCRATCH senses.
pub const CREATURE_FRAME: &str = "patch frame host(4,0,0,0);t=host(7,0,0,0)/1000;a=host(5,t*2,0,0)/64;\
w=6+(a*40);host(3,320-w,560,320+w,12);\
host(3,300,545,340,11);host(3,380,545,420,11);0";

static TTS_MUTE_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static SENSE_STOP: AtomicBool = AtomicBool::new(false);
static SENSE_WAVE: AtomicBool = AtomicBool::new(false);
static LAST_SCRATCH: Mutex<[i64; 8]> = Mutex::new([0, 0, 0, 0, 0, 0, 100, 0]);

fn summary_slot() -> &'static Mutex<String> {
    static S: OnceLock<Mutex<String>> = OnceLock::new();
    S.get_or_init(|| Mutex::new("no glance yet".to_string()))
}

pub fn last_summary() -> String {
    summary_slot().lock().map(|s| s.clone()).unwrap_or_default()
}

pub fn last_scratch() -> [i64; 8] {
    LAST_SCRATCH.lock().map(|s| *s).unwrap_or([0; 8])
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn note_tts_speaking(text: &str) {
    let words = text.split_whitespace().count().max(1) as f64;
    let duration_ms = ((f64::max(1.2, words * 0.38) + 0.8) * 1000.0) as u64;
    let until = now_ms() + duration_ms;
    let mut cur = TTS_MUTE_UNTIL_MS.load(Ordering::Relaxed);
    while until > cur {
        match TTS_MUTE_UNTIL_MS.compare_exchange(cur, until, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(v) => cur = v,
        }
    }
}

pub fn is_tts_muted() -> bool {
    now_ms() < TTS_MUTE_UNTIL_MS.load(Ordering::Relaxed)
}

pub fn is_owner_eye_name(name: &str) -> bool {
    let t = name.to_lowercase();
    if ["iphone", "ipad", "continuity", "desk view", "virtual", "obs", "capture screen"]
        .iter()
        .any(|b| t.contains(b))
    {
        return false;
    }
    ["macbook", "facetime", "built-in", "built in"].iter().any(|o| t.contains(o))
}

pub fn is_owner_ear_name(name: &str) -> bool {
    let t = name.to_lowercase();
    if ["iphone", "ipad", "continuity", "blackhole", "virtual", "teams", "zoom"]
        .iter()
        .any(|b| t.contains(b))
    {
        return false;
    }
    ["macbook", "built-in", "built in", "internal"].iter().any(|o| t.contains(o))
}

pub fn ffmpeg_bin() -> String {
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            let p = Path::new(dir).join("ffmpeg");
            if p.is_file() {
                return p.to_string_lossy().to_string();
            }
        }
    }
    "/opt/homebrew/bin/ffmpeg".to_string()
}

/// Return (video_idx, audio_idx, video_name, audio_name) enforcing Single Owner Eye/Ear.
pub fn discover_owner_av_indices() -> (Option<u32>, Option<u32>, String, String) {
    let ff = ffmpeg_bin();
    if !Path::new(&ff).is_file() {
        return (None, None, String::new(), String::new());
    }
    let out = match Command::new(&ff)
        .args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""])
        .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stderr).to_string(),
        Err(_) => return (Some(0), Some(2), "MacBook Pro Camera".into(), "MacBook Pro Microphone".into()),
    };
    let mut mode = "";
    let mut v_idx: Option<u32> = None;
    let mut a_idx: Option<u32> = None;
    let mut v_name = String::new();
    let mut a_name = String::new();
    for line in out.lines() {
        if line.contains("AVFoundation video devices") {
            mode = "v";
            continue;
        }
        if line.contains("AVFoundation audio devices") {
            mode = "a";
            continue;
        }
        // "[0] MacBook Pro Camera" style entries.
        let trimmed = line.trim();
        // ffmpeg prefixes every line with "[AVFoundation indev @ 0x...] ", so
        // the device index is the LAST "[N]" pair on the line.
        let Some(open) = trimmed.rfind('[') else { continue };
        let Some(close_rel) = trimmed[open..].find(']') else { continue };
        let idx = &trimmed[open + 1..open + close_rel];
        let name = trimmed[open + close_rel + 1..].trim().to_string();
        let Ok(i) = idx.trim().parse::<u32>() else { continue };
        if mode == "v" && v_idx.is_none() && is_owner_eye_name(&name) {
            v_idx = Some(i);
            v_name = name;
        } else if mode == "a" && a_idx.is_none() && is_owner_ear_name(&name) {
            a_idx = Some(i);
            a_name = name;
        }
    }
    (v_idx, a_idx, v_name, a_name)
}

/// Bounded O(1) tail reader: never loads multi-MB files.
pub fn read_tail_jsonl(path: &Path, max_bytes: u64) -> serde_json::Value {
    let Ok(mut f) = std::fs::File::open(path) else { return serde_json::Value::Object(Default::default()) };
    let Ok(size) = f.seek(SeekFrom::End(0)) else { return serde_json::Value::Object(Default::default()) };
    let start = size.saturating_sub(max_bytes);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return serde_json::Value::Object(Default::default());
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return serde_json::Value::Object(Default::default());
    }
    if size > max_bytes {
        if let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            buf.drain(..=pos);
        }
    }
    let text = String::from_utf8_lossy(&buf);
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            if v.is_object() {
                return v;
            }
        }
    }
    serde_json::Value::Object(Default::default())
}

pub fn probe_battery_percent() -> i64 {
    if let Ok(out) = Command::new("pmset").args(["-g", "batt"]).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(pos) = text.find('%') {
            let digits: String = text[..pos].chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect();
            if let Ok(v) = digits.parse::<i64>() {
                return v.clamp(0, 100);
            }
        }
    }
    let heart = read_tail_jsonl(Path::new(OPTIONAL_SIFTA_STATE).join("hardware_heart.jsonl").as_path(), 16384);
    heart
        .get("battery_metabolism")
        .and_then(|b| b.get("battery"))
        .and_then(|b| b.get("percent"))
        .and_then(|p| p.as_f64())
        .map(|p| (p as i64).clamp(0, 100))
        .unwrap_or(100)
}

pub fn get_owner_name() -> String {
    for env in ["USER", "LOGNAME", "USERNAME"] {
        if let Ok(v) = std::env::var(env) {
            let v = v.trim().to_string();
            if !v.is_empty() && !["root", "admin", "user"].contains(&v.to_lowercase().as_str()) {
                return v.to_uppercase();
            }
        }
    }
    if let Ok(out) = Command::new("id").arg("-un").output() {
        if out.status.success() {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !name.is_empty() && !["root", "admin", "user"].contains(&name.to_lowercase().as_str()) {
                return name.to_uppercase();
            }
        }
    }
    "OWNER".to_string()
}

fn boot_count_file() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".temple_rust_boot_count")
}

pub fn record_boot() -> u32 {
    let path = boot_count_file();
    let mut count: u32 = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    count += 1;
    let _ = std::fs::write(&path, count.to_string());
    count
}

#[derive(Default, Clone)]
pub struct Meta {
    pub eye_device: String,
    pub ear_device: String,
    pub luma_pct: i64,
    pub light_word: String,
    pub see_word: String,
    pub tts_muted: bool,
    pub summary: String,
}

/// One ephemeral in-RAM camera + mic glance (zero disk writes).
pub fn glance_ram(capture_audio: bool) -> ([i64; 8], Meta) {
    let now = now_ms();
    let mut scratch = [0i64; 8];
    scratch[6] = probe_battery_percent();

    let (v_idx, a_idx, v_name, a_name) = discover_owner_av_indices();
    let ff = ffmpeg_bin();
    let (w, h) = (160usize, 120usize);
    let fsize = w * h * 3;
    let mut eye_ok = false;
    let mut entropy_bits = 0.0f64;
    let mut motion_mean = 0.0f64;
    let mut hue_deg = 0i64;
    let mut luma_pct = 0i64;
    let mut v_name = v_name;

    if let Some(v) = v_idx {
        if Path::new(&ff).is_file() {
            let out = Command::new(&ff)
                .args([
                    "-hide_banner", "-loglevel", "error",
                    "-f", "avfoundation", "-framerate", "30", "-video_size", "640x480",
                    "-i", &format!("{}:none", v), "-frames:v", "3",
                    "-vf", &format!("scale={}:{}", w, h),
                    "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
                ])
                .output();
            if let Ok(o) = out {
                let raw = o.stdout;
                if raw.len() >= fsize {
                    eye_ok = true;
                    let last_frame = &raw[raw.len() - fsize..];
                    let first_frame = &raw[..fsize];
                    if raw.len() >= fsize * 2 {
                        let mut diff: u64 = 0;
                        for (a, b) in first_frame.iter().zip(last_frame.iter()) {
                            diff += (*a as i64 - *b as i64).unsigned_abs();
                        }
                        motion_mean = diff as f64 / (fsize as f64 * 255.0);
                    }
                    let mut hist = [0u32; 256];
                    let mut r_s: u64 = 0;
                    let mut g_s: u64 = 0;
                    let mut b_s: u64 = 0;
                    let npix = (w * h) as f64;
                    for px in last_frame.chunks_exact(3) {
                        let (r, g, b) = (px[0] as u64, px[1] as u64, px[2] as u64);
                        r_s += r;
                        g_s += g;
                        b_s += b;
                        let y = ((77 * r + 150 * g + 29 * b) >> 8) as usize;
                        hist[y] += 1;
                    }
                    for c in hist.iter() {
                        if *c > 0 {
                            let p = *c as f64 / npix;
                            entropy_bits -= p * p.log2();
                        }
                    }
                    let (rm, gm, bm) = (r_s as f64 / npix / 255.0, g_s as f64 / npix / 255.0, b_s as f64 / npix / 255.0);
                    let max = rm.max(gm).max(bm);
                    let min = rm.min(gm).min(bm);
                    let d = max - min;
                    let hue = if d == 0.0 {
                        0.0
                    } else if (max - rm).abs() < f64::EPSILON {
                        60.0 * (((gm - bm) / d) % 6.0)
                    } else if (max - gm).abs() < f64::EPSILON {
                        60.0 * ((bm - rm) / d + 2.0)
                    } else {
                        60.0 * ((rm - gm) / d + 4.0)
                    };
                    hue_deg = (hue.round() as i64).rem_euclid(360);
                    luma_pct = (max * 100.0) as i64;
                }
            }
        }
    }

    // Optional fallback to bounded .sifta_state/visual_stigmergy.jsonl only if fresh.
    if !eye_ok {
        let vis = read_tail_jsonl(Path::new(OPTIONAL_SIFTA_STATE).join("visual_stigmergy.jsonl").as_path(), 16384);
        let ts = vis.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let vis_age = if vis.is_object() { (now as f64 / 1000.0) - ts } else { 99999.0 };
        if vis.is_object() && vis_age <= 30.0 {
            eye_ok = true;
            v_name = vis.get("camera_name").and_then(|v| v.as_str()).unwrap_or("SIFTA visual_stigmergy").to_string();
            entropy_bits = vis.get("entropy_bits").and_then(|v| v.as_f64()).unwrap_or(0.0);
            motion_mean = vis.get("motion_mean").and_then(|v| v.as_f64()).unwrap_or(0.0);
            hue_deg = vis.get("hue_deg").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64 % 360;
            luma_pct = ((entropy_bits * 12.5) as i64).min(100);
        }
    }

    if !eye_ok {
        scratch[1] = 0;
        scratch[2] = 0;
        scratch[3] = 0;
        scratch[4] = 0;
        scratch[7] = 0;
    } else {
        scratch[2] = ((motion_mean * 1000.0) as i64).clamp(0, 1000);
        scratch[3] = ((entropy_bits * 10.0) as i64).clamp(0, 80);
        scratch[4] = hue_deg.clamp(0, 360);
        scratch[1] = if scratch[2] >= 12 || scratch[3] >= 45 { 2 } else { 1 };
        scratch[7] = 1;
    }

    // Ear glance (zeroed during the Self-Voice Mute Window).
    let mut hear_val = 0i64;
    if capture_audio && !is_tts_muted() {
        if let Some(a) = a_idx {
            if Path::new(&ff).is_file() {
                let out = Command::new(&ff)
                    .args([
                        "-hide_banner", "-loglevel", "error",
                        "-f", "avfoundation", "-i", &format!(":{}", a), "-t", "0.35",
                        "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1",
                    ])
                    .output();
                if let Ok(o) = out {
                    let pcm = o.stdout;
                    if pcm.len() >= 200 {
                        let n = pcm.len() / 2;
                        let mut sum: f64 = 0.0;
                        for i in 0..n {
                            let s = i16::from_le_bytes([pcm[2 * i], pcm[2 * i + 1]]) as f64;
                            sum += s * s;
                        }
                        let rms = (sum / n as f64).sqrt() / 32768.0;
                        hear_val = ((rms.sqrt() * 220.0) as i64).clamp(0, 100);
                    }
                }
            }
        }
    }
    scratch[5] = hear_val;

    let light_word = if luma_pct < 15 { "DARK" } else if luma_pct < 45 { "DIM" } else { "BRIGHT" };
    let see_word = if scratch[1] == 0 { "RED/BLIND" } else if scratch[1] == 2 { "PRESENCE" } else { "QUIET" };
    let summary = format!(
        "SEE={}({}) MOTION={} LIGHT={}({},{}) HUE={}deg HEAR={} ENERGY={}% HEALTH={}",
        scratch[1], see_word, scratch[2], scratch[3], light_word, luma_pct,
        scratch[4], scratch[5], scratch[6], if scratch[7] != 0 { "GREEN" } else { "RED" }
    );
    if let Ok(mut s) = LAST_SCRATCH.lock() {
        *s = scratch;
    }
    if let Ok(mut s) = summary_slot().lock() {
        *s = summary.clone();
    }
    let meta = Meta {
        eye_device: if v_name.is_empty() { "none".into() } else { v_name },
        ear_device: if a_name.is_empty() { "none".into() } else { a_name },
        luma_pct,
        light_word: light_word.into(),
        see_word: see_word.into(),
        tts_muted: is_tts_muted(),
        summary,
    };
    (scratch, meta)
}

/// Single Ring-0 JIT command writing SCRATCH[1..7] (leaves SCRATCH[0] intact).
pub fn scratch_jit_command(scratch: &[i64; 8]) -> String {
    let parts: Vec<String> = (1..8).map(|i| format!("host(9,{},{},0)", i, scratch[i])).collect();
    format!("jit {};0", parts.join(";"))
}

pub fn push_scratch_to_ring0(sock: &mut UnixStream, capture_audio: bool) -> std::io::Result<([i64; 8], Meta, String)> {
    let (scratch, meta) = glance_ram(capture_audio);
    let cmd = scratch_jit_command(&scratch);
    sock.write_all(format!("{}\r\n", cmd).as_bytes())?;
    Ok((scratch, meta, cmd))
}

// ---------------------------------------------------------------------------
// Continuous in-memory sensory daemon: every `interval` s, capture a glance
// and push SCRATCH[1..7] into Ring 0 through the COM1 socket.
// ---------------------------------------------------------------------------
static SENSE_RUNNING: AtomicBool = AtomicBool::new(false);
static SENSE_INTERVAL_MS: AtomicU64 = AtomicU64::new(2000);

pub fn start_sense_daemon(sock: UnixStream, interval: f64) -> bool {
    if SENSE_RUNNING.swap(true, Ordering::SeqCst) {
        return true;
    }
    SENSE_STOP.store(false, Ordering::SeqCst);
    SENSE_INTERVAL_MS.store((interval.max(0.5) * 1000.0) as u64, Ordering::SeqCst);
    std::thread::spawn(move || {
        let mut sock = sock;
        while !SENSE_STOP.load(Ordering::SeqCst) {
            let (sc, meta) = glance_ram(!is_tts_muted());
            let _ = sock.write_all(format!("{}\r\n", scratch_jit_command(&sc)).as_bytes());
            if sc[7] != 0 && sc[2] >= 60 && !is_tts_muted() {
                SENSE_WAVE.store(true, Ordering::SeqCst);
            }
            let _ = meta;
            let step = 100u64;
            let total = SENSE_INTERVAL_MS.load(Ordering::SeqCst);
            let mut waited = 0;
            while waited < total && !SENSE_STOP.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(step));
                waited += step;
            }
        }
        SENSE_RUNNING.store(false, Ordering::SeqCst);
    });
    true
}

pub fn stop_sense_daemon() {
    SENSE_STOP.store(true, Ordering::SeqCst);
    for _ in 0..60 {
        if !SENSE_RUNNING.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn sense_daemon_running() -> bool {
    SENSE_RUNNING.load(Ordering::SeqCst)
}

/// Consume (and clear) a wave event flagged by the sense daemon.
pub fn take_wave_event() -> bool {
    SENSE_WAVE.swap(false, Ordering::SeqCst)
}

fn main() {
    let mut audio = true;
    for a in std::env::args().skip(1) {
        if a == "--no-audio" {
            audio = false;
        }
    }
    let (sc, info) = glance_ram(audio);
    println!("[SENSE] {}", info.summary);
    println!("[SENSE] devices: {} | {}", info.eye_device, info.ear_device);
    println!("[SENSE] ring0 cmd: {}", scratch_jit_command(&sc));
}
