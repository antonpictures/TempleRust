//! Continuous live ear — pure Rust port of tools/live_ear.py +
//! tools/silero_vad_sidecar.py, using an energy/spectral VAD in place of ONNX.
//!
//! Modes:
//!   live_ear [--input RAW_F32] [--frames N] [--gain G] [--guarded]
//!       Continuous listener. stdout line protocol (the one temple_bridge reads):
//!         READY
//!         SPEECH_START
//!         SPEECH_ACTIVE <elapsed_ms>   (once per second while in speech)
//!         SEGMENT /tmp/temple-live-utterance-N.wav
//!         ERROR <msg>
//!       stderr carries `[LIVE_EAR]` diagnostics.
//!   live_ear --sidecar [--input RAW_F32] [--frames N]
//!       Silero-sidecar equivalent: one f32 speech probability per 512-frame
//!       block read from stdin (or --input), `{:.6}` per line, flushed.
//!
//! PCM source in live mode: ffmpeg avfoundation or sox, 16 kHz mono f32le.
//! No model weights, no Python, no QEMU.

#[path = "../vad_segment.rs"]
mod vad_segment;

use std::f64::consts::PI;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::process::{Command, Stdio};

const FRAME: usize = vad_segment::FRAME_SAMPLES; // 512
const SR: u32 = 16_000;
const CONTEXT: usize = 64;
const WINDOW: usize = CONTEXT + FRAME;

fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn clamp01(v: f64) -> f64 {
    if v < 0.0 { 0.0 } else if v > 1.0 { 1.0 } else { v }
}

// ---------------------------------------------------------------------------
// Radix-2 FFT (f64) — magnitude spectrum for the spectral VAD feature.
// ---------------------------------------------------------------------------

fn fft_in_place(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let mut k = 0usize;
        while k < half {
            let ang = -2.0 * PI * k as f64 / len as f64;
            let (wr, wi) = (ang.cos(), ang.sin());
            let mut i = 0usize;
            while i < n {
                let (ur, ui) = (re[i + k], im[i + k]);
                let (xr, xi) = (re[i + k + half], im[i + k + half]);
                let vr = xr * wr - xi * wi;
                let vi = xr * wi + xi * wr;
                re[i + k] = ur + vr;
                im[i + k] = ui + vi;
                re[i + k + half] = ur - vr;
                im[i + k + half] = ui - vi;
                i += len;
            }
            k += 1;
        }
        len <<= 1;
    }
}

fn rfft_mag(frame: &[f32]) -> Vec<f64> {
    let n = frame.len();
    let mut re: Vec<f64> = frame.iter().map(|&x| x as f64).collect();
    let mut im = vec![0.0f64; n];
    fft_in_place(&mut re, &mut im);
    (0..=n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect()
}

/// Energy + spectral-flatness + ZCR proxy for Silero's speech probability.
fn speech_probability(frame: &[f32]) -> f32 {
    if frame.is_empty() { return 0.0; }
    let n = frame.len() as f64;
    let sum_sq: f64 = frame.iter().map(|&x| (x as f64) * (x as f64)).sum();
    let rms = (sum_sq / n).sqrt();
    let db = 20.0 * (rms + 1e-7).log10();
    let e_score = clamp01((db + 55.0) / 35.0);

    let mags = rfft_mag(frame);
    let bins = &mags[1..mags.len().saturating_sub(1)];
    let mut lin = 0.0f64;
    let mut log = 0.0f64;
    for &m in bins {
        lin += m;
        log += (m + 1e-10).ln();
    }
    let k = bins.len() as f64;
    let flatness = if k > 0.0 && lin > 0.0 {
        clamp01((log / k).exp() / (lin / k))
    } else {
        1.0
    };
    let s_score = clamp01((0.6 - flatness) / 0.5);

    let crossings = frame.windows(2)
        .filter(|w| (w[0] < 0.0 && w[1] >= 0.0) || (w[0] >= 0.0 && w[1] < 0.0))
        .count() as f64;
    let zcr = crossings / n;
    let z_score = clamp01((0.45 - zcr) / 0.4);

    (0.65 * e_score + 0.2 * s_score + 0.15 * z_score) as f32
}

/// --- Noise-floor gate -----------------------------------------------------
/// Python live_ear callback gain/auto-normalize, verbatim math, plus a gate:
/// a gained frame under 0.05 RMS used to be boosted to exactly 0.1 RMS, which
/// pins the energy score in `speech_probability` at 1.0 — so steady room
/// noise alone cleared the VAD start threshold (0.65 weight) forever, and
/// every utterance ran into the 250-frame (8 s) cap
/// (128000-sample, RMS=0.1000 segments). Now a running noise floor is tracked
/// from the gained RMS and normalization is skipped while the frame sits
/// within `NOISE_FLOOR_FACTOR`x of that floor; real speech above the floor
/// still gets the full boost to 0.1. `TEMPLE_LIVE_NOISE_FLOOR_FACTOR=0`
/// disables the gate (pre-fix behaviour) for A/B debugging.
const NORMALIZE_BELOW_RMS: f64 = 0.05;
const NORMALIZE_TARGET_RMS: f64 = 0.1;
const NOISE_FLOOR_FACTOR_DEFAULT: f64 = 2.0;
/// Frames before the gate engages. Kept below the segmenter's default
/// start_frames (4) so even boosted warm-up noise can never open an
/// utterance on its own; 3x512 samples is already a stable RMS estimate
/// for stationary room noise.
const NOISE_FLOOR_WARMUP_FRAMES: usize = 3;
/// Only learn the floor from frames at most this far above it; louder frames
/// are speech/transients and must not drag the floor up behind them.
const NOISE_FLOOR_TRACK_MAX_FACTOR: f64 = 3.0;
const NOISE_FLOOR_ALPHA_DOWN: f64 = 0.1;
/// Slow upward adaptation (~200 frames): a genuinely louder room is learned
/// in seconds, a speech burst is not learned at all (alpha is this small and
/// learning is frozen outright while in speech).
const NOISE_FLOOR_ALPHA_UP: f64 = 0.01;
/// Effective floor never drops below this: boosting -60 dBFS hiss up to
/// 0.1 RMS is exactly the flood this gate exists to stop.
const NOISE_FLOOR_MIN_EPS: f64 = 1e-3;
/// At-floor frames are room noise by definition (SNR < ~6 dB, unintelligible
/// to STT anyway), so cap their speech probability below the VAD end
/// threshold regardless of the un-boosted level. Guarantees at-floor audio
/// neither opens an utterance nor extends one.
const MAX_PROB_AT_NOISE_FLOOR: f32 = 0.30;

struct Conditioned {
    audio: Vec<f32>,
    at_noise_floor: bool,
}

struct Conditioner {
    noise_floor: Option<f64>,
    seen: usize,
    factor: f64,
}

impl Conditioner {
    fn new() -> Self {
        Self {
            noise_floor: None,
            seen: 0,
            factor: env_f64("TEMPLE_LIVE_NOISE_FLOOR_FACTOR", NOISE_FLOOR_FACTOR_DEFAULT),
        }
    }

    fn noise_floor(&self) -> Option<f64> {
        self.noise_floor
    }

    fn effective_floor(&self) -> f64 {
        self.noise_floor.unwrap_or(0.0).max(NOISE_FLOOR_MIN_EPS)
    }

    fn condition(&mut self, frame: &[f32], gain: f64, in_speech: bool) -> Conditioned {
        let mut audio: Vec<f32> = frame.iter().map(|&x| (x as f64 * gain) as f32).collect();
        if audio.is_empty() {
            return Conditioned { audio, at_noise_floor: false };
        }
        let sum_sq: f64 = audio.iter().map(|&x| (x as f64) * (x as f64)).sum();
        let rms = (sum_sq / audio.len() as f64).sqrt();

        let at_noise_floor = self.factor > 0.0
            && self.seen >= NOISE_FLOOR_WARMUP_FRAMES
            && rms <= self.factor * self.effective_floor();
        self.seen += 1;
        if !in_speech {
            self.update_floor(rms);
        }

        if !at_noise_floor && rms > 0.0 && rms < NORMALIZE_BELOW_RMS {
            let mul = NORMALIZE_TARGET_RMS / rms.max(1e-6);
            for x in &mut audio {
                *x = ((*x as f64) * mul).clamp(-1.0, 1.0) as f32;
            }
        }
        for x in &mut audio {
            *x = (*x).clamp(-1.0, 1.0);
        }
        Conditioned { audio, at_noise_floor }
    }

    fn update_floor(&mut self, rms: f64) {
        match self.noise_floor {
            None => self.noise_floor = Some(rms.max(1e-6)),
            Some(f) => {
                let eff = f.max(1e-6);
                if rms <= NOISE_FLOOR_TRACK_MAX_FACTOR * eff {
                    let alpha = if rms < f { NOISE_FLOOR_ALPHA_DOWN } else { NOISE_FLOOR_ALPHA_UP };
                    self.noise_floor = Some(f * (1.0 - alpha) + rms * alpha);
                }
            }
        }
    }
}

fn write_wav(path: &str, samples: &[f32], sr: u32) -> Result<(), String> {
    let mut f = File::create(path).map_err(|e| e.to_string())?;
    let data_len = samples.len() * 2;
    let riff = (36 + data_len) as u32;
    let byte_rate = sr * 2;
    let header = [
        b'R', b'I', b'F', b'F',
        (riff & 0xff) as u8, (riff >> 8) as u8, (riff >> 16) as u8, (riff >> 24) as u8,
        b'W', b'A', b'V', b'E',
        b'f', b'm', b't', b' ', 16, 0, 0, 0,
        1, 0, // PCM
        1, 0, // mono
        (sr & 0xff) as u8, (sr >> 8) as u8, (sr >> 16) as u8, (sr >> 24) as u8,
        (byte_rate & 0xff) as u8, (byte_rate >> 8) as u8, (byte_rate >> 16) as u8, (byte_rate >> 24) as u8,
        2, 0, // block align
        16, 0, // bits
        b'd', b'a', b't', b'a',
        (data_len as u32 & 0xff) as u8, ((data_len as u32) >> 8) as u8,
        ((data_len as u32) >> 16) as u8, ((data_len as u32) >> 24) as u8,
    ];
    f.write_all(&header).map_err(|e| e.to_string())?;
    for &s in samples {
        let pcm = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        f.write_all(&pcm.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn ffmpeg_bin() -> String {
    let preferred = "/opt/homebrew/bin/ffmpeg";
    if std::path::Path::new(preferred).exists() {
        preferred.to_string()
    } else {
        "ffmpeg".to_string()
    }
}

fn is_owner_ear_name(name: &str) -> bool {
    let t = name.to_lowercase();
    if ["iphone", "ipad", "continuity", "blackhole", "virtual", "teams", "zoom"]
        .iter()
        .any(|b| t.contains(b))
    {
        return false;
    }
    ["macbook", "built-in", "built in", "internal"]
        .iter()
        .any(|o| t.contains(o))
}

/// Parse ffmpeg's AVFoundation device listing and return the first built-in
/// microphone. The device index is the last `[N]` pair on each line because
/// ffmpeg prefixes lines with `[AVFoundation indev @ 0x...]`.
fn parse_builtin_microphone(listing: &str) -> Option<(u32, String)> {
    let mut in_audio = false;
    for line in listing.lines() {
        if line.contains("AVFoundation audio devices") {
            in_audio = true;
            continue;
        }
        if line.contains("AVFoundation video devices") {
            in_audio = false;
            continue;
        }
        if !in_audio {
            continue;
        }
        let trimmed = line.trim();
        let Some(open) = trimmed.rfind('[') else { continue };
        let Some(close_rel) = trimmed[open..].find(']') else { continue };
        let Ok(idx) = trimmed[open + 1..open + close_rel].trim().parse::<u32>() else { continue };
        let name = trimmed[open + close_rel + 1..].trim().to_string();
        if is_owner_ear_name(&name) {
            return Some((idx, name));
        }
    }
    None
}

fn discover_builtin_microphone() -> Option<(u32, String)> {
    let out = Command::new(ffmpeg_bin())
        .args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""])
        .output()
        .ok()?;
    parse_builtin_microphone(&String::from_utf8_lossy(&out.stderr))
}

struct FrameSource {
    reader: Box<dyn Read>,
    _child: Option<std::process::Child>,
}

impl FrameSource {
    fn from_file(path: &str) -> Result<Self, String> {
        let f = File::open(path).map_err(|e| format!("open {}: {}", path, e))?;
        Ok(Self { reader: Box::new(BufReader::new(f)), _child: None })
    }

    fn from_stdin() -> Self {
        Self { reader: Box::new(BufReader::new(std::io::stdin())), _child: None }
    }

fn from_mic() -> Result<Self, String> {
        // macOS: built-in mic only. Never silently fall back to AVFoundation
        // :0 (which may be BlackHole/system audio) or a Continuity/iPhone mic.
        let (idx, name) = discover_builtin_microphone()
            .ok_or_else(|| "no built-in microphone found".to_string())?;
        eprintln!("[LIVE_EAR] mic=built-in idx={} name={}", idx, name);
        let device = format!(":{}", idx);
        let mut child = Command::new(ffmpeg_bin())
            .args([
                "-hide_banner", "-loglevel", "error", "-f", "avfoundation",
                "-i", &device, "-ar", "16000", "-ac", "1", "-f", "f32le",
                "-acodec", "pcm_f32le", "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn built-in mic capture: {}", e))?;
        let stdout = child.stdout.take().ok_or_else(|| "built-in mic capture has no stdout".to_string())?;
        Ok(Self { reader: Box::new(BufReader::new(stdout)), _child: Some(child) })
    }

    fn next_frame(&mut self) -> Option<Vec<f32>> {
        let mut buf = vec![0u8; FRAME * 4];
        let mut got = 0usize;
        while got < buf.len() {
            match self.reader.read(&mut buf[got..]) {
                Ok(0) => return None,
                Ok(n) => got += n,
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        }
        Some(buf.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }
}

fn sidecar(source: &mut FrameSource, frames: Option<usize>) {
    let mut count = 0usize;
    loop {
        if let Some(n) = frames { if count >= n { break; } }
        let Some(frame) = source.next_frame() else { break; };
        if frame.len() != FRAME { break; }
        let prob = speech_probability(&frame);
        println!("{:.6}", prob);
        let _ = std::io::stdout().flush();
        count += 1;
    }
}

fn live(source: &mut FrameSource, frames: Option<usize>, gain: f64, guarded_at_start: bool, ignore_guard_file: bool) {
    let model = std::env::var("TEMPLE_SILERO_MODEL").unwrap_or_else(|_| "energy+spectral".into());
    eprintln!("[LIVE_EAR] VAD ready: {} (energy+spectral, no ONNX)", model);
    println!("READY");
    let _ = std::io::stdout().flush();

    let mut seg = vad_segment::VadSegmenter::new(vad_segment::VadConfig::default());
    seg.guarded = guarded_at_start;
    let mut conditioner = Conditioner::new();
    let mut in_speech = false;
    let mut speech_frames = 0usize;
    let mut windowed = vec![0.0f32; WINDOW];
    let mut seg_counter = 0usize;
    let mut rms_counter = 0usize;
    let mut count = 0usize;

    loop {
        if let Some(n) = frames { if count >= n { break; } }
        let Some(frame) = source.next_frame() else { break; };
        if frame.len() != FRAME { break; }
        count += 1;

        // Floor frozen while in speech so the talker's own level can never
        // be learned as "noise" and then gated out mid-utterance.
        let conditioned = conditioner.condition(&frame, gain, in_speech);
        let audio = conditioned.audio;
        rms_counter += 1;
        if rms_counter % 31 == 0 {
            let sum: f64 = audio.iter().map(|&x| (x as f64) * (x as f64)).sum();
            eprintln!(
                "[LIVE_EAR] mic RMS={:.4} gain={} noise_floor={:.4}",
                (sum / FRAME as f64).sqrt(), gain,
                conditioner.noise_floor().unwrap_or(0.0)
            );
        }

        windowed.copy_within(FRAME..WINDOW, 0);
        windowed[CONTEXT..].copy_from_slice(&audio);
        let mut prob = speech_probability(&windowed[CONTEXT..]);
        if conditioned.at_noise_floor {
            prob = prob.min(MAX_PROB_AT_NOISE_FLOOR);
        }

        let file_guarded = !ignore_guard_file && std::path::Path::new("/tmp/temple-live-guarded").exists();
        if file_guarded {
            seg.guarded = true;
        } else {
            seg.guarded = guarded_at_start;
        }

        match seg.push(&audio, prob) {
            Some(vad_segment::VadEvent::Start) => {
                in_speech = true;
                speech_frames = 0;
                eprintln!("[LIVE_EAR] speech start");
                println!("SPEECH_START");
                let _ = std::io::stdout().flush();
            }
            Some(vad_segment::VadEvent::Misfire) => {
                in_speech = false;
                speech_frames = 0;
                eprintln!("[LIVE_EAR] misfire (too short)");
            }
            Some(vad_segment::VadEvent::End { samples }) => {
                in_speech = false;
                speech_frames = 0;
                seg_counter += 1;
                let path = format!("/tmp/temple-live-utterance-{}.wav", seg_counter);
                match write_wav(&path, &samples, SR) {
                    Ok(()) => {
                        eprintln!("[LIVE_EAR] segment {}: {} samples -> {}", seg_counter, samples.len(), path);
                        println!("SEGMENT {}", path);
                        let _ = std::io::stdout().flush();
                    }
                    Err(e) => {
                        eprintln!("[LIVE_EAR] write error: {}", e);
                        println!("ERROR {}", e);
                        let _ = std::io::stdout().flush();
                    }
                }
            }
            None => {}
        }

        // Mid-speech heartbeat for the bridge's back-channel policy:
        // SPEECH_ACTIVE <elapsed_ms> once per second of continuous speech
        // (31 frames x 32 ms). The bridge decides what to do with it.
        if in_speech {
            speech_frames += 1;
            if speech_frames % 31 == 0 {
                println!("SPEECH_ACTIVE {}", speech_frames * 32);
                let _ = std::io::stdout().flush();
            }
        }
    }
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
    let sidecar_mode = args.iter().any(|a| a == "--sidecar");
    let frames = arg(&args, "--frames").and_then(|v| v.parse().ok());
    let gain = arg(&args, "--gain").and_then(|v| v.parse().ok())
        .unwrap_or_else(|| env_f64("TEMPLE_LIVE_GAIN", 8.0));
    let guarded = args.iter().any(|a| a == "--guarded")
        || std::env::var("TEMPLE_LIVE_GUARDED").map(|v| v == "1").unwrap_or(false);
    let ignore_guard_file = args.iter().any(|a| a == "--ignore-guard-file");

    let mut source = match arg(&args, "--input") {
        Some(p) => match FrameSource::from_file(&p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[LIVE_EAR] {}", e);
                println!("ERROR {}", e);
                let _ = std::io::stdout().flush();
                std::process::exit(1);
            }
        },
        None if sidecar_mode => FrameSource::from_stdin(),
        None => match FrameSource::from_mic() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[LIVE_EAR] stream error: {}", e);
                println!("ERROR {}", e);
                let _ = std::io::stdout().flush();
                std::process::exit(1);
            }
        },
    };

    if sidecar_mode {
        sidecar(&mut source, frames);
    } else {
        live(&mut source, frames, gain, guarded, ignore_guard_file);
    }
}

const USAGE: &str = "live_ear — continuous mic VAD + utterance segmenter\n\
  --sidecar           stdin f32le frames -> one probability per 512-frame block\n\
  --input RAW_F32     read frames from a file instead of mic/stdin\n\
  --frames N          process N frames then exit\n\
  --gain G            mic gain (default TEMPLE_LIVE_GAIN or 8.0)\n\
  --guarded           start in guarded mode (TEMPLE_LIVE_GUARDED=1)\n\
  --ignore-guard-file ignore a stale /tmp/temple-live-guarded (test/offline use)";

#[cfg(test)]
mod tests {
    use super::*;

    fn silence() -> Vec<f32> { vec![0.0; FRAME] }
    fn tone(amp: f32) -> Vec<f32> {
        (0..FRAME).map(|i| amp * (2.0 * PI * 180.0 * i as f64 / SR as f64).sin() as f32).collect()
    }

    #[test]
    fn energy_spectral_vad_separates_silence_from_voice() {
        let quiet = speech_probability(&silence());
        let voice = speech_probability(&tone(0.15));
        assert!(quiet < 0.35, "silence prob {} too high", quiet);
        assert!(voice > 0.5, "voice prob {} too low", voice);
    }

    #[test]
    fn write_wav_header_and_pcm() {
        let p = std::env::temp_dir().join(format!("live-ear-test-{}.wav", std::process::id()));
        let samples = vec![0.0f32, 0.5, -0.5];
        write_wav(p.to_str().unwrap(), &samples, 16_000).unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(&b[8..12], b"WAVE");
        assert_eq!(&b[36..40], b"data");
        assert_eq!(u32::from_le_bytes([b[40], b[41], b[42], b[43]]) as usize, samples.len() * 2);
        assert_eq!(b.len(), 44 + samples.len() * 2);
        std::fs::remove_file(p).unwrap();
    }

    fn rms_of(samples: &[f32]) -> f64 {
        let sum: f64 = samples.iter().map(|&x| (x as f64) * (x as f64)).sum();
        (sum / samples.len() as f64).sqrt()
    }

    #[test]
    fn conditioner_matches_python_math() {
        // First frames: floor not yet warmed up, so the verbatim Python
        // auto-normalize still applies — 0.001 * gain 8 must land on 0.1.
        let frame = vec![0.001f32; FRAME];
        let mut c = Conditioner::new();
        let out = c.condition(&frame, 8.0, false);
        assert!(!out.at_noise_floor);
        let rms = rms_of(&out.audio);
        assert!((rms - 0.1).abs() < 1e-3, "auto-normalize target 0.1, got {}", rms);
        assert!(out.audio.iter().all(|&x| x <= 1.0 && x >= -1.0));
    }

    #[test]
    fn conditioner_skips_boost_at_noise_floor() {
        // Steady room noise: gained RMS 0.008. Once the floor is learned the
        // boost must stop — this is the RMS=0.1000 flood from the bug report.
        let frame = vec![0.001f32; FRAME];
        let mut c = Conditioner::new();
        let mut last = c.condition(&frame, 8.0, false);
        for _ in 0..24 {
            last = c.condition(&frame, 8.0, false);
        }
        assert!(last.at_noise_floor, "steady noise should reach the floor gate");
        let rms = rms_of(&last.audio);
        assert!(rms < 0.02, "at-floor frame must not be boosted to 0.1, got {}", rms);
        let floor = c.noise_floor().expect("floor learned");
        assert!((floor - 0.008).abs() < 0.002, "floor should track gained noise, got {}", floor);
    }

    #[test]
    fn conditioner_still_boosts_quiet_speech_above_floor() {
        let mut c = Conditioner::new();
        let room = vec![0.001f32; FRAME]; // gained RMS 0.008
        for _ in 0..16 { let _ = c.condition(&room, 8.0, false); }
        // Quiet speech above 2x floor but under the 0.05 normalize ceiling:
        // gained RMS 0.03 -> still boosted to the 0.1 target, not gated.
        let speech = tone(0.03 * std::f64::consts::SQRT_2 as f32 / 8.0);
        let out = c.condition(&speech, 8.0, false);
        assert!(!out.at_noise_floor, "speech above 2x floor must not be gated");
        let rms = rms_of(&out.audio);
        assert!((rms - 0.1).abs() < 0.01, "quiet speech should normalize to 0.1, got {}", rms);
    }

    #[test]
    fn conditioner_floor_not_dragged_up_by_loud_speech() {
        let mut c = Conditioner::new();
        let room = vec![0.001f32; FRAME];
        for _ in 0..16 { let _ = c.condition(&room, 8.0, false); }
        let floor_before = c.noise_floor().unwrap();
        let loud = tone(0.3);
        for _ in 0..16 { let _ = c.condition(&loud, 8.0, false); }
        let floor_after = c.noise_floor().unwrap();
        assert!(
            floor_after < floor_before * 1.5,
            "loud speech dragged floor {} -> {}",
            floor_before, floor_after
        );
    }

    #[test]
    fn room_noise_no_longer_floods_segmenter() {
        // Deterministic white noise at room level (gained RMS ~0.01). Before
        // the gate it was boosted to RMS 0.1, prob pinned >=0.65, and the
        // segmenter emitted a capped 128000-sample segment every 8 s.
        let mut state: u32 = 0x1234_5678;
        let next_noise = |state: &mut u32| -> Vec<f32> {
            (0..FRAME).map(|_| {
                *state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let u = ((*state >> 16) & 0x7fff) as f32 / 32767.0; // 0..1
                (u * 2.0 - 1.0) * 0.002
            }).collect()
        };
        let mut c = Conditioner::new();
        let mut seg = vad_segment::VadSegmenter::new(vad_segment::VadConfig::default());
        for _ in 0..600 {
            let frame = next_noise(&mut state);
            let conditioned = c.condition(&frame, 8.0, false);
            let mut prob = speech_probability(&conditioned.audio);
            if conditioned.at_noise_floor {
                prob = prob.min(MAX_PROB_AT_NOISE_FLOOR);
            }
            match seg.push(&conditioned.audio, prob) {
                Some(vad_segment::VadEvent::Start) => {
                    panic!("room noise opened an utterance at the noise floor");
                }
                Some(vad_segment::VadEvent::End { samples }) => {
                    panic!("room noise emitted a {}-sample segment", samples.len());
                }
                _ => {}
            }
        }
    }

    #[test]
    fn segmenter_emits_start_and_end() {
        let mut seg = vad_segment::VadSegmenter::new(vad_segment::VadConfig::default());
        let frame = tone(0.2);
        let mut started = false;
        let mut ended = false;
        for _ in 0..4 {
            if let Some(vad_segment::VadEvent::Start) = seg.push(&frame, 0.9) { started = true; }
        }
        for _ in 0..8 { let _ = seg.push(&frame, 0.9); }
        for _ in 0..20 {
            if let Some(vad_segment::VadEvent::End { samples }) = seg.push(&silence(), 0.0) {
                // 4 preroll + 8 speech + 17 quiet, minus 11 dropped tail = 18 frames.
                assert_eq!(samples.len(), 18 * FRAME);
                ended = true;
            }
        }
        assert!(started && ended);
    }

    #[test]
    fn builtin_mic_discovery_skips_loopback_and_continuity() {
        let listing = "\
[AVFoundation indev @ 0x1234] AVFoundation video devices:\n\
[AVFoundation indev @ 0x1234] [0] MacBook Pro Camera\n\
[AVFoundation indev @ 0x1234] AVFoundation audio devices:\n\
[AVFoundation indev @ 0x1234] [0] BlackHole 2ch\n\
[AVFoundation indev @ 0x1234] [1] iPhone Microphone\n\
[AVFoundation indev @ 0x1234] [2] MacBook Pro Microphone\n";
        assert_eq!(
            parse_builtin_microphone(listing),
            Some((2, "MacBook Pro Microphone".to_string()))
        );
        assert_eq!(parse_builtin_microphone("[x] [0] BlackHole 2ch\n"), None);
    }
}
