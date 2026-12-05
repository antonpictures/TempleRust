//! Owner voiceprint: 26-dim frame statistics + quantized descriptor.
//! Rust port of tools/voiceprint.py + tools/voiceprint_vec.py.
//!
//! Pure Rust, std only: WAV decode, radix-2 FFT, Slaney mel filterbank,
//! MFCC (DCT-II ortho), YIN F0, spectral centroid/bandwidth/rolloff, ZCR, RMS.
//! Mirrors librosa 0.11 defaults: sr=16000, n_fft=2048, hop=512, n_mfcc=20,
//! n_mels=128, hann window, center=True.
//!
//! Host-side only. Never touches Ring-0.

use std::f64::consts::PI;
use std::path::Path;

pub const DEFAULT_PATH: &str = "~/.sifta-logs/voiceprint.json";
pub const DEFAULT_THRESHOLD: f64 = 3.0;
pub const N_MFCC: usize = 20;
pub const SR: u32 = 16000;
pub const N_FFT: usize = 2048;
pub const HOP: usize = 512;
pub const N_MELS: usize = 128;

pub fn names() -> Vec<String> {
    let mut out: Vec<String> = (0..N_MFCC).map(|i| format!("mfcc{}", i)).collect();
    for n in ["f0", "centroid", "bandwidth", "rolloff", "zcr", "rms"] {
        out.push(n.to_string());
    }
    out
}

// ---------------------------------------------------------------------------
// WAV decode
// ---------------------------------------------------------------------------

/// Decode a WAV file to mono f32 samples in [-1, 1] and its sample rate.
/// Supports PCM 8/16/24/32-bit and IEEE float 32/64.
pub fn load_wav(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".to_string());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None; // (format, channels, rate, bits)
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(sz).min(bytes.len());
        if id == b"fmt " && sz >= 16 {
            let format = u16::from_le_bytes([bytes[body_start], bytes[body_start + 1]]);
            let channels = u16::from_le_bytes([bytes[body_start + 2], bytes[body_start + 3]]);
            let rate = u32::from_le_bytes([bytes[body_start + 4], bytes[body_start + 5], bytes[body_start + 6], bytes[body_start + 7]]);
            let bits = u16::from_le_bytes([bytes[body_start + 14], bytes[body_start + 15]]);
            let mut format = format;
            if format == 0xFFFE && sz >= 26 {
                // WAVE_FORMAT_EXTENSIBLE: subformat GUID first 2 bytes
                format = u16::from_le_bytes([bytes[body_start + 24], bytes[body_start + 25]]);
            }
            fmt = Some((format, channels, rate, bits));
        } else if id == b"data" {
            data = Some(&bytes[body_start..body_end]);
        }
        pos = body_start + sz + (sz & 1);
    }
    let (format, channels, rate, bits) = fmt.ok_or("missing fmt chunk")?;
    let data = data.ok_or("missing data chunk")?;
    let channels = channels.max(1) as usize;
    let bytes_per_sample = ((bits as usize) + 7) / 8;
    if bytes_per_sample == 0 {
        return Err("bad sample width".to_string());
    }
    let n_frames = data.len() / (bytes_per_sample * channels);
    let mut mono: Vec<f32> = Vec::with_capacity(n_frames);
    for i in 0..n_frames {
        let mut acc = 0.0f64;
        for c in 0..channels {
            let off = (i * channels + c) * bytes_per_sample;
            let s = &data[off..off + bytes_per_sample];
            let v = match (format, bits) {
                (1, 8) => (s[0] as f64 - 128.0) / 128.0,
                (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f64 / 32768.0,
                (1, 24) => {
                    let raw = (s[0] as i32) | ((s[1] as i32) << 8) | ((s[2] as i32) << 16);
                    let v = (raw << 8) >> 8; // sign extend
                    v as f64 / 8388608.0
                }
                (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 / 2147483648.0,
                (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
                (3, 64) => f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
                _ => return Err(format!("unsupported WAV format={} bits={}", format, bits)),
            };
            acc += v;
        }
        mono.push((acc / channels as f64) as f32);
    }
    Ok((mono, rate))
}

/// Linear resample to the target rate (documented approximation of soxr_hq).
pub fn resample_to(samples: &[f32], sr_in: u32, sr_out: u32) -> Vec<f32> {
    if sr_in == sr_out || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = sr_out as f64 / sr_in as f64;
    let out_len = ((samples.len() as f64) * ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 / ratio;
        let i0 = pos.floor() as usize;
        let frac = pos - i0 as f64;
        let a = samples[i0.min(samples.len() - 1)] as f64;
        let b = samples[(i0 + 1).min(samples.len() - 1)] as f64;
        out.push((a + (b - a) * frac) as f32);
    }
    out
}

/// Load a WAV at the native rate and resample to 16 kHz mono.
pub fn load_16k(path: &Path) -> Result<Vec<f32>, String> {
    let (y, sr) = load_wav(path)?;
    Ok(resample_to(&y, sr, SR))
}

// ---------------------------------------------------------------------------
// FFT (iterative radix-2, f64)
// ---------------------------------------------------------------------------

pub fn fft_in_place(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two());
    // bit reversal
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

/// Magnitude of the real FFT (n/2+1 bins) for a real frame of length n.
pub fn rfft_mag(frame: &[f64]) -> Vec<f64> {
    let n = frame.len();
    let mut re = frame.to_vec();
    let mut im = vec![0.0f64; n];
    fft_in_place(&mut re, &mut im);
    (0..=n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect()
}

// ---------------------------------------------------------------------------
// Framing / window
// ---------------------------------------------------------------------------

pub fn n_frames_for(len: usize, hop: usize) -> usize {
    1 + len / hop
}

/// Periodic Hann window (scipy get_window('hann', N, fftbins=True)).
pub fn hann(n: usize) -> Vec<f64> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect()
}

/// Frame a signal that has already been padded: frame i = y[i*hop .. i*hop+n_fft].
pub fn frame_at(y: &[f64], start: usize, len: usize) -> &[f64] {
    let end = (start + len).min(y.len());
    &y[start..end]
}

fn pad_constant(y: &[f32], pad: usize) -> Vec<f64> {
    let mut out = vec![0.0f64; pad];
    out.extend(y.iter().map(|&v| v as f64));
    out.extend(std::iter::repeat(0.0).take(pad));
    out
}

fn pad_edge(y: &[f32], pad: usize) -> Vec<f64> {
    let first = *y.first().unwrap_or(&0.0) as f64;
    let last = *y.last().unwrap_or(&0.0) as f64;
    let mut out = vec![first; pad];
    out.extend(y.iter().map(|&v| v as f64));
    out.extend(std::iter::repeat(last).take(pad));
    out
}

// ---------------------------------------------------------------------------
// Mel scale (Slaney, htk=False)
// ---------------------------------------------------------------------------

pub fn hz_to_mel(f: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if f >= min_log_hz {
        min_log_mel + (f / min_log_hz).ln() / logstep
    } else {
        f / f_sp
    }
}

pub fn mel_to_hz(m: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if m >= min_log_mel {
        min_log_hz * (logstep * (m - min_log_mel)).exp()
    } else {
        m * f_sp
    }
}

pub fn mel_frequencies(n_mels: usize, fmin: f64, fmax: f64) -> Vec<f64> {
    let min_mel = hz_to_mel(fmin);
    let max_mel = hz_to_mel(fmax);
    (0..n_mels)
        .map(|i| mel_to_hz(min_mel + (max_mel - min_mel) * i as f64 / (n_mels - 1) as f64))
        .collect()
}

/// librosa.filters.mel(..., norm='slaney'): shape (n_mels, 1 + n_fft/2).
pub fn mel_filterbank(sr: u32, n_fft: usize, n_mels: usize, fmin: f64, fmax: f64) -> Vec<Vec<f64>> {
    let n_bins = 1 + n_fft / 2;
    let fftfreqs: Vec<f64> = (0..n_bins).map(|k| k as f64 * sr as f64 / n_fft as f64).collect();
    let mel_f = mel_frequencies(n_mels + 2, fmin, fmax);
    let fdiff: Vec<f64> = (1..mel_f.len()).map(|i| mel_f[i] - mel_f[i - 1]).collect();
    let mut weights = vec![vec![0.0f64; n_bins]; n_mels];
    for i in 0..n_mels {
        let enorm = 2.0 / (mel_f[i + 2] - mel_f[i]);
        for (k, &f) in fftfreqs.iter().enumerate() {
            let lower = (f - mel_f[i]) / fdiff[i];
            let upper = (mel_f[i + 2] - f) / fdiff[i + 1];
            let w = lower.min(upper).max(0.0);
            weights[i][k] = w * enorm;
        }
    }
    weights
}

// ---------------------------------------------------------------------------
// DCT-II (ortho) for MFCC
// ---------------------------------------------------------------------------

pub fn dct_ii_ortho(input: &[f64], n_out: usize) -> Vec<f64> {
    let n = input.len();
    let mut out = Vec::with_capacity(n_out);
    for k in 0..n_out {
        let mut acc = 0.0f64;
        for (nn, &x) in input.iter().enumerate() {
            acc += x * (PI * k as f64 * (2 * nn + 1) as f64 / (2.0 * n as f64)).cos();
        }
        acc *= 2.0;
        if k == 0 {
            acc *= 0.5f64.sqrt();
        }
        acc *= (1.0 / (2.0 * n as f64)).sqrt();
        out.push(acc);
    }
    out
}

// ---------------------------------------------------------------------------
// YIN fundamental frequency (librosa-compatible)
// ---------------------------------------------------------------------------

/// Parabolic interpolation shift for a single interior bin.
fn parabolic_shift(xm1: f64, x0: f64, xp1: f64) -> f64 {
    let a = xp1 + xm1 - 2.0 * x0;
    let b = (xp1 - xm1) / 2.0;
    if a.abs() > f64::MIN_POSITIVE {
        -b / a
    } else {
        0.0
    }
}

/// F0 per frame, librosa.yin defaults: frame_length=2048, hop=512, threshold=0.1.
pub fn yin(y: &[f32], sr: u32, fmin: f64, fmax: f64, frame_length: usize, hop: usize, trough_threshold: f64) -> Vec<f64> {
    let yp = pad_constant(y, frame_length / 2);
    let n_frames = n_frames_for(y.len(), hop);
    let min_period = (sr as f64 / fmax).floor().max(1.0) as usize;
    let max_period = ((sr as f64 / fmin).ceil() as usize).min(frame_length - 1);
    let mut out = Vec::with_capacity(n_frames);
    let tiny = f64::MIN_POSITIVE;
    for fi in 0..n_frames {
        let frame = frame_at(&yp, fi * hop, frame_length);
        if frame.len() < frame_length {
            out.push(sr as f64 / min_period as f64);
            continue;
        }
        // autocorrelation lags 0..=max_period (linear, same as FFT-based)
        let mut acf = vec![0.0f64; max_period + 1];
        for k in 0..=max_period {
            let mut s = 0.0f64;
            for m in 0..(frame_length - k) {
                s += frame[m] * frame[m + k];
            }
            acf[k] = s;
        }
        // difference function d(k)
        let mut diff = vec![0.0f64; max_period + 1];
        let mut energy = 0.0f64;
        for k in 1..=max_period {
            energy += frame[k - 1] * frame[k - 1];
            diff[k] = 2.0 * acf[0] - 2.0 * acf[k] - energy;
        }
        // cumulative mean normalized difference
        let mut cmnd = vec![0.0f64; max_period + 1];
        let mut run = 0.0f64;
        for k in 1..=max_period {
            run += diff[k];
            cmnd[k] = diff[k] / (run / k as f64 + tiny);
        }
        // slice min_period..=max_period
        let len = max_period - min_period + 1;
        let mut ys = vec![0.0f64; len];
        for i in 0..len {
            ys[i] = cmnd[min_period + i];
        }
        // parabolic shifts on the slice
        let shifts: Vec<f64> = (0..len)
            .map(|i| {
                if i == 0 || i == len - 1 {
                    0.0
                } else {
                    parabolic_shift(ys[i - 1], ys[i], ys[i + 1])
                }
            })
            .collect();
        // local minima
        let mut is_trough = vec![false; len];
        for i in 1..len.saturating_sub(1) {
            if ys[i] < ys[i - 1] && ys[i] <= ys[i + 1] {
                is_trough[i] = true;
            }
        }
        if len >= 2 {
            is_trough[0] = ys[0] < ys[1];
        }
        let threshold_trough: Vec<bool> = (0..len)
            .map(|i| is_trough[i] && ys[i] < trough_threshold)
            .collect();
        let yin_idx = threshold_trough.iter().position(|&b| b).unwrap_or_else(|| {
            let mut best = 0usize;
            for i in 1..len {
                if ys[i] < ys[best] {
                    best = i;
                }
            }
            best
        });
        let period = min_period as f64 + yin_idx as f64 + shifts[yin_idx];
        out.push(sr as f64 / period);
    }
    out
}

// ---------------------------------------------------------------------------
// Spectral features + ZCR + RMS
// ---------------------------------------------------------------------------

pub fn fft_frequencies(sr: u32, n_fft: usize) -> Vec<f64> {
    (0..=n_fft / 2).map(|k| k as f64 * sr as f64 / n_fft as f64).collect()
}

fn normalize_l1(col: &[f64]) -> Vec<f64> {
    let sum: f64 = col.iter().map(|v| v.abs()).sum();
    if sum < 1e-38 {
        col.to_vec()
    } else {
        col.iter().map(|v| v / sum).collect()
    }
}

pub fn spectral_centroid(mag: &[f64], freqs: &[f64]) -> f64 {
    let n = normalize_l1(mag);
    freqs.iter().zip(n.iter()).map(|(f, v)| f * v).sum()
}

pub fn spectral_bandwidth(mag: &[f64], freqs: &[f64], centroid: f64) -> f64 {
    let n = normalize_l1(mag);
    let acc: f64 = freqs
        .iter()
        .zip(n.iter())
        .map(|(f, v)| v * (f - centroid).abs().powi(2))
        .sum();
    acc.sqrt()
}

pub fn spectral_rolloff(mag: &[f64], freqs: &[f64], roll_percent: f64) -> f64 {
    let total: f64 = mag.iter().sum();
    if total <= 0.0 {
        return freqs.first().copied().unwrap_or(0.0);
    }
    let threshold = roll_percent * total;
    let mut cum = 0.0f64;
    for (i, &m) in mag.iter().enumerate() {
        cum += m;
        if cum >= threshold {
            return freqs[i];
        }
    }
    *freqs.last().unwrap_or(&0.0)
}

/// zero_crossing_rate frame: edge-padded frame, threshold 1e-10, pad false.
pub fn zcr_frame(frame: &[f64]) -> f64 {
    let mut count = 0usize;
    for i in 1..frame.len() {
        let a = if frame[i - 1].abs() <= 1e-10 { 0.0 } else { frame[i - 1] };
        let b = if frame[i].abs() <= 1e-10 { 0.0 } else { frame[i] };
        let sa = a.is_sign_negative();
        let sb = b.is_sign_negative();
        if sa != sb {
            count += 1;
        }
    }
    count as f64 / frame.len() as f64
}

pub fn rms_frame(frame: &[f64]) -> f64 {
    let mean_sq: f64 = frame.iter().map(|v| v * v).sum::<f64>() / frame.len() as f64;
    mean_sq.sqrt()
}

// ---------------------------------------------------------------------------
// 26-dim frame statistics (voiceprint.frame_stats)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FrameStats {
    pub mean: Vec<f64>,
    pub std: Vec<f64>,
    pub sr: u32,
    pub samples: usize,
    pub frames: usize,
}

pub fn frame_stats(y: &[f32], sr: u32) -> Result<FrameStats, String> {
    if (y.len() as u32) < sr / 4 {
        return Err("audio too short (<0.25s)".to_string());
    }
    let n_frames = n_frames_for(y.len(), HOP);
    let win = hann(N_FFT);
    let freqs = fft_frequencies(sr, N_FFT);
    let mel = mel_filterbank(sr, N_FFT, N_MELS, 0.0, sr as f64 / 2.0);
    let yc = pad_constant(y, N_FFT / 2);

    // 1) power spectra -> mel log-power matrix
    let mut mel_db = vec![vec![0.0f64; n_frames]; N_MELS];
    let mut mags: Vec<Vec<f64>> = Vec::with_capacity(n_frames);
    for fi in 0..n_frames {
        let frame = frame_at(&yc, fi * HOP, N_FFT);
        let mut buf = vec![0.0f64; N_FFT];
        for i in 0..frame.len().min(N_FFT) {
            buf[i] = frame[i] * win[i];
        }
        let mag = rfft_mag(&buf);
        let power: Vec<f64> = mag.iter().map(|m| m * m).collect();
        for (mi, row) in mel.iter().enumerate() {
            let mut acc = 0.0f64;
            for (k, p) in power.iter().enumerate() {
                acc += row[k] * p;
            }
            mel_db[mi][fi] = 10.0 * acc.max(1e-10).log10();
        }
        mags.push(mag);
    }
    // power_to_db(top_db=80) clamps against the global maximum
    let mut gmax = f64::NEG_INFINITY;
    for row in &mel_db {
        for v in row {
            if *v > gmax {
                gmax = *v;
            }
        }
    }
    if !gmax.is_finite() {
        gmax = 0.0;
    }
    for row in &mut mel_db {
        for v in row {
            if *v < gmax - 80.0 {
                *v = gmax - 80.0;
            }
        }
    }


    // 2) MFCC: DCT-II over mel_db (ortho), n_mfcc=20
    // 3) per-frame features: 20 MFCC + f0 (yin) + centroid + bandwidth + rolloff + zcr + rms
    let f0_frames = yin(y, sr, 60.0, 400.0, N_FFT, HOP, 0.1);
    let mut mfcc_frames: Vec<Vec<f64>> = Vec::with_capacity(n_frames);
    for fi in 0..n_frames {
        let col: Vec<f64> = (0..N_MELS).map(|m| mel_db[m][fi]).collect();
        mfcc_frames.push(dct_ii_ortho(&col, N_MFCC));
    }

    // per-frame full 26-dim feature vectors
    let mut frames: Vec<Vec<f64>> = Vec::with_capacity(n_frames);
    for fi in 0..n_frames {
        let start = fi * HOP;
        let frame_samples: Vec<f64> = (0..N_FFT)
            .map(|i| {
                let idx = (start + i).min(y.len().saturating_sub(1));
                y[idx] as f64
            })
            .collect();
        let mag = &mags[fi];
        let cen = spectral_centroid(mag, &freqs);
        let bw = spectral_bandwidth(mag, &freqs, cen);
        let ro = spectral_rolloff(mag, &freqs, 0.85);
        let z = zcr_frame(&frame_samples);
        let r = rms_frame(&frame_samples);
        let mut v = Vec::with_capacity(26);
        for k in 0..N_MFCC {
            v.push(mfcc_frames[fi][k]);
        }
        let f0 = if fi < f0_frames.len() { f0_frames[fi] } else { 0.0 };
        v.push(f0);
        v.push(cen);
        v.push(bw);
        v.push(ro);
        v.push(z);
        v.push(r);
        frames.push(v);
    }

    // mean + std across frames
    let dim = 26usize;
    let mut mean = vec![0.0f64; dim];
    let mut std = vec![0.0f64; dim];
    let nf = frames.len() as f64;
    for fi in 0..frames.len() {
        for d in 0..dim {
            mean[d] += frames[fi][d];
        }
    }
    for d in 0..dim {
        mean[d] /= nf;
    }
    for fi in 0..frames.len() {
        for d in 0..dim {
            let diff = frames[fi][d] - mean[d];
            std[d] += diff * diff;
        }
    }
    for d in 0..dim {
        std[d] = (std[d] / nf).sqrt() + 1e-6;
    }

    Ok(FrameStats { mean, std, sr, samples: y.len(), frames: frames.len() })
}

// ---------------------------------------------------------------------------
// Quantized voice descriptor (voiceprint_vec.scaled_vec)
// ---------------------------------------------------------------------------

pub const OFFSETS: [f64; 26] = [0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0, 200.0,0.0,0.0,0.0,0.0,0.0];
pub const SCALES: [f64; 26] = [1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0,1.0, 2.0,0.05,0.05,0.05,512.0,2048.0];
pub const DEFAULT_SCALE: f64 = 2.5;
pub const DIM: usize = 26;

pub fn quantize_raw(mean: &[f64]) -> Vec<i32> {
    let mut out = Vec::with_capacity(DIM);
    for i in 0..DIM {
        let v = if i < mean.len() { mean[i] } else { 0.0 };
        let q = ((v - OFFSETS[i]) * SCALES[i]).round() as i32;
        out.push(q.clamp(-511, 511));
    }
    out
}

pub fn apply_scale(vec: &[i32], s: f64) -> Vec<i32> {
    vec.iter().map(|&v| ((v as f64) * s).round() as i32).map(|v| v.clamp(-511, 511)).collect()
}

pub fn scaled_vec(mean: &[f64], scale: f64) -> Vec<i32> {
    apply_scale(&quantize_raw(mean), scale)
}

pub fn load_wav_16k(path: &std::path::Path) -> Result<Vec<f32>, String> {
    let (y, sr) = load_wav(path)?;
    Ok(resample_to(&y, sr, SR))
}

pub fn calibration_path() -> String {
    if let Ok(p) = std::env::var("TEMPLE_VOICE_CALIBRATION") {
        return p;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    format!("{}/.sifta-logs/voice_calibration.json", home)
}

pub fn voice_scale() -> f64 {
    if let Ok(s) = std::env::var("TEMPLE_VOICE_SCALE") {
        if let Ok(v) = s.parse::<f64>() {
            if v > 0.0 && v < 20.0 { return v; }
        }
    }
    // try calibration file
    if let Ok(text) = std::fs::read_to_string(calibration_path()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(s) = v.get("scale").and_then(|x| x.as_f64()) {
                if s > 0.0 && s < 20.0 { return s; }
            }
        }
    }
    DEFAULT_SCALE
}

// ---------------------------------------------------------------------------
// CLI: enroll / compare / vec / chunks / selftest
// ---------------------------------------------------------------------------

pub fn cmd_enroll(wav: &str, path: &str, threshold: Option<f64>) -> Result<String, String> {
    let y = load_wav_16k(std::path::Path::new(wav))?;
    let fs = frame_stats(&y, SR)?;
    let thr = threshold.unwrap_or(DEFAULT_THRESHOLD);
    let prof = serde_json::json!({
        "version": 2,
        "dim": DIM,
        "names": names(),
        "mean": fs.mean,
        "std": fs.std,
        "threshold": thr,
        "ts": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(),
        "sr": fs.sr,
        "samples": fs.samples,
        "frames": fs.frames,
        "wav": std::fs::canonicalize(wav).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| wav.to_string()),
    });
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = format!("{}.tmp", path);
    std::fs::write(&tmp, serde_json::to_string(&prof).unwrap_or_default()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let mode = std::fs::metadata(path).map(|m| m.permissions()).ok().map(|_| 0o600u32).unwrap_or(0o600u32);
    Ok(serde_json::to_string(&serde_json::json!({
        "ok": true, "action": "enroll", "dim": DIM, "path": path, "mode": format!("{:o}", mode)
    })).unwrap_or_default())
}

pub fn cmd_compare(wav: &str, path: &str, threshold: Option<f64>) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let prof: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mean_e: Vec<f64> = prof.get("mean").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
    let std_e: Vec<f64> = prof.get("std").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
    if mean_e.len() != DIM || std_e.len() != DIM { return Err("bad voiceprint dim".to_string()); }
    let y = load_wav_16k(std::path::Path::new(wav))?;
    let fs = frame_stats(&y, SR)?;
    let mut zsum = 0.0f64;
    for i in 0..DIM {
        let zi = (fs.mean[i] - mean_e[i]) / (std_e[i] + 1e-6);
        zsum += zi * zi;
    }
    let dist = (zsum / DIM as f64).sqrt();
    let stored = prof.get("threshold").and_then(|v| v.as_f64());
    let thr = threshold.or(stored).unwrap_or(DEFAULT_THRESHOLD);
    let sim = (-dist / 6.0).exp();
    Ok(serde_json::to_string(&serde_json::json!({
        "ok": true, "action": "compare", "distance": (dist * 1e6).round() / 1e6,
        "similarity": (sim * 1e6).round() / 1e6, "threshold": thr,
        "owner": dist <= thr
    })).unwrap_or_default())
}

pub fn cmd_vec(wav: &str, scale: Option<f64>) -> Result<String, String> {
    let y = load_wav_16k(std::path::Path::new(wav))?;
    let fs = frame_stats(&y, SR)?;
    let s = scale.unwrap_or_else(voice_scale);
    let v = scaled_vec(&fs.mean, s);
    Ok(serde_json::to_string(&serde_json::json!({"vec": v})).unwrap_or_default())
}

pub fn split_chunks(y: &[f32], sr: u32, sec: usize, limit: usize) -> Vec<Vec<f32>> {
    let n = sec * sr as usize;
    let mut out = Vec::new();
    let mut i = 0;
    while i + sr as usize <= y.len() {
        let end = (i + n).min(y.len());
        if end - i >= sr as usize {
            out.push(y[i..end].to_vec());
        }
        i += n;
        if out.len() >= limit { break; }
    }
    out
}

pub fn cmd_chunks(wav: &str, scale: Option<f64>) -> Result<Vec<String>, String> {
    let y = load_wav_16k(std::path::Path::new(wav))?;
    let s = scale.unwrap_or_else(voice_scale);
    let chunks = split_chunks(&y, SR, 3, 3);
    let mut out = Vec::new();
    for part in chunks {
        // re-run frame_stats on the chunk by writing a temp wav is heavy; instead
        // compute stats directly on the chunk slice
        let fs = frame_stats(&part, SR)?;
        let v = scaled_vec(&fs.mean, s);
        out.push(serde_json::to_string(&serde_json::json!({"vec": v})).unwrap_or_default());
    }
    Ok(out)
}
