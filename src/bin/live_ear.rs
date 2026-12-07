//! Continuous live ear — pure Rust port of tools/live_ear.py +
//! tools/silero_vad_sidecar.py, using an energy/spectral VAD in place of ONNX.
//!
//! Modes:
//!   live_ear [--input RAW_F32] [--frames N] [--gain G] [--guarded]
//!       Continuous listener. stdout line protocol (the one temple_bridge reads):
//!         READY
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

/// Python live_ear callback gain/auto-normalize, verbatim math.
fn condition(frame: &[f32], gain: f64) -> Vec<f32> {
    let mut audio: Vec<f32> = frame.iter().map(|&x| (x as f64 * gain) as f32).collect();
    let sum_sq: f64 = audio.iter().map(|&x| (x as f64) * (x as f64)).sum();
    let rms = (sum_sq / audio.len() as f64).sqrt();
    if rms > 0.0 && rms < 0.05 {
        let mul = 0.1 / rms.max(1e-6);
        for x in &mut audio {
            *x = ((*x as f64) * mul).clamp(-1.0, 1.0) as f32;
        }
    }
    for x in &mut audio {
        *x = (*x).clamp(-1.0, 1.0);
    }
    audio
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
    let mut windowed = vec![0.0f32; WINDOW];
    let mut seg_counter = 0usize;
    let mut rms_counter = 0usize;
    let mut count = 0usize;

    loop {
        if let Some(n) = frames { if count >= n { break; } }
        let Some(frame) = source.next_frame() else { break; };
        if frame.len() != FRAME { break; }
        count += 1;

        let audio = condition(&frame, gain);
        rms_counter += 1;
        if rms_counter % 31 == 0 {
            let sum: f64 = audio.iter().map(|&x| (x as f64) * (x as f64)).sum();
            eprintln!("[LIVE_EAR] mic RMS={:.4} gain={}", (sum / FRAME as f64).sqrt(), gain);
        }

        windowed.copy_within(FRAME..WINDOW, 0);
        windowed[CONTEXT..].copy_from_slice(&audio);
        let prob = speech_probability(&windowed[CONTEXT..]);

        let file_guarded = !ignore_guard_file && std::path::Path::new("/tmp/temple-live-guarded").exists();
        if file_guarded {
            seg.guarded = true;
        } else {
            seg.guarded = guarded_at_start;
        }

        match seg.push(&audio, prob) {
            Some(vad_segment::VadEvent::Start) => {
                eprintln!("[LIVE_EAR] speech start");
                println!("SPEECH_START");
                let _ = std::io::stdout().flush();
            }
            Some(vad_segment::VadEvent::Misfire) => {
                eprintln!("[LIVE_EAR] misfire (too short)");
            }
            Some(vad_segment::VadEvent::End { samples }) => {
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

    #[test]
    fn conditioner_matches_python_math() {
        let frame = vec![0.001f32; FRAME];
        let out = condition(&frame, 8.0);
        let sum: f64 = out.iter().map(|&x| (x as f64) * (x as f64)).sum();
        let rms = (sum / FRAME as f64).sqrt();
        assert!((rms - 0.1).abs() < 1e-3, "auto-normalize target 0.1, got {}", rms);
        assert!(out.iter().all(|&x| x <= 1.0 && x >= -1.0));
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
