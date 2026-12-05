//! ROC calibration for the r20 voice descriptor — pure Rust port of
//! tools/voice_calibrate.py. Reuses the existing host-side descriptor code.
//!
//! Usage:
//!   voice_calibrate --owner wav[,wav...] --neg wav[,wav...] [--apply] [--out P]
//!   voice_calibrate --selftest
//!
//! Output is the same compact JSON report as the Python tool. `--apply` writes
//! the report atomically with mode 0600 (default ~/.sifta-logs/voice_calibration.json).
//! NOTE: this is the calibration file, not the `voiceprint.json` enrollment
//! profile; temple_bridge reads `scale` from voice_calibration.json.

#[path = "engine_voiceprint.rs"]
mod engine_voiceprint;

use engine_voiceprint as vp;
use std::path::{Path, PathBuf};

const RING0_THRESHOLD: i32 = 500;

fn default_out() -> String {
    if let Ok(p) = std::env::var("TEMPLE_VOICE_CALIBRATION") {
        return p;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    format!("{}/.sifta-logs/voice_calibration.json", home)
}

/// Python `round(x, ndigits)` — round half to even at the target decimal.
fn py_round(x: f64, ndigits: i32) -> f64 {
    let f = 10f64.powi(ndigits);
    let scaled = x * f;
    let fl = scaled.floor();
    let diff = scaled - fl;
    let r = if diff > 0.5 {
        fl + 1.0
    } else if diff < 0.5 {
        fl
    } else if (fl as i64) % 2 == 0 {
        fl
    } else {
        fl + 1.0
    };
    r / f
}

/// json.dumps renders 1.0 as `1.0`, Rust's Display as `1`.
fn fmt_float(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

fn fmt_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn roc_auc(pos: &[i32], neg: &[i32]) -> f64 {
    if pos.is_empty() || neg.is_empty() { return 0.0; }
    let mut wins = 0.0;
    for p in pos {
        for n in neg {
            wins += if p < n { 1.0 } else if p == n { 0.5 } else { 0.0 };
        }
    }
    wins / (pos.len() as f64 * neg.len() as f64)
}

/// Max Youden J; returns (threshold, tpr, fpr, j).
fn best_threshold(pos: &[i32], neg: &[i32]) -> (i32, f64, f64, f64) {
    let mut cand: Vec<i32> = pos.iter().chain(neg.iter()).copied().collect();
    cand.sort_unstable();
    cand.dedup();
    if cand.is_empty() { return (0, 0.0, 0.0, -1.0); }
    let mut best = (cand[0], 0.0f64, 0.0f64, -1.0f64);
    for t in &cand {
        let tpr = pos.iter().filter(|p| **p <= *t).count() as f64 / pos.len() as f64;
        let fpr = neg.iter().filter(|n| **n <= *t).count() as f64 / neg.len() as f64;
        let j = tpr - fpr;
        if j > best.3 {
            best = (*t, tpr, fpr, j);
        }
    }
    best
}

fn l1(a: &[i32], b: &[i32]) -> i32 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).sum()
}

/// Leave-one-out owner scores, nearest-template negative scores.
fn sample_distances(owner: &[Vec<i32>], other: &[Vec<i32>]) -> (Vec<i32>, Vec<i32>) {
    let pos = if owner.len() < 2 {
        vec![0]
    } else {
        owner.iter().enumerate().map(|(i, x)| {
            owner.iter().enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, o)| l1(o, x))
                .min().unwrap_or(0)
        }).collect()
    };
    let neg = other.iter().map(|x| owner.iter().map(|o| l1(o, x)).min().unwrap_or(0)).collect();
    (pos, neg)
}

fn vec_of_wav(path: &Path) -> Result<Vec<i32>, String> {
    let y = vp::load_wav_16k(path)?;
    let fs = vp::frame_stats(&y, vp::SR)?;
    Ok(vp::scaled_vec(&fs.mean, vp::voice_scale()))
}

fn from_wavs(owner: &[String], neg: &[String]) -> Result<((Vec<i32>, Vec<i32>), usize, usize), String> {
    let scale = vp::voice_scale();
    let mut owner_vecs = Vec::new();
    for p in owner {
        let y = vp::load_wav_16k(Path::new(p))?;
        for part in vp::split_chunks(&y, vp::SR, 3, 3) {
            let fs = vp::frame_stats(&part, vp::SR)?;
            owner_vecs.push(vp::scaled_vec(&fs.mean, scale));
        }
    }
    let mut neg_vecs = Vec::new();
    for p in neg {
        neg_vecs.push(vec_of_wav(Path::new(p))?);
    }
    Ok((sample_distances(&owner_vecs, &neg_vecs), owner_vecs.len(), neg_vecs.len()))
}

struct Report {
    scale: f64,
    auc: f64,
    best_threshold: i32,
    best_tpr: f64,
    best_fpr: f64,
    youden_j: f64,
    ring0_separates: bool,
    owner_max: i32,
    other_min: i32,
    n_owner: usize,
    n_other: usize,
}

impl Report {
    fn from(pos: &[i32], neg: &[i32], n_pos: usize, n_neg: usize) -> Self {
        let auc = roc_auc(pos, neg);
        let (thr, tpr, fpr, j) = best_threshold(pos, neg);
        let owner_max = pos.iter().copied().max().unwrap_or(0);
        let other_min = neg.iter().copied().min().unwrap_or(0);
        Self {
            scale: vp::voice_scale(),
            auc: py_round(auc, 4),
            best_threshold: thr,
            best_tpr: py_round(tpr, 4),
            best_fpr: py_round(fpr, 4),
            youden_j: py_round(j, 4),
            ring0_separates: owner_max < RING0_THRESHOLD && other_min > RING0_THRESHOLD,
            owner_max,
            other_min,
            n_owner: n_pos,
            n_other: n_neg,
        }
    }

    fn json(&self, scores: Option<(&[i32], &[i32])>, written: Option<&str>, ok: Option<bool>) -> String {
        let mut out = format!(
            "{{\"scale\":{},\"ring0_threshold\":{},\"auc\":{},\"best_threshold\":{},\"best_tpr\":{},\"best_fpr\":{},\"youden_j\":{},\"ring0_separates\":{},\"owner_max\":{},\"other_min\":{},\"n_owner\":{},\"n_other\":{}",
            fmt_float(self.scale),
            RING0_THRESHOLD,
            fmt_float(self.auc),
            self.best_threshold,
            fmt_float(self.best_tpr),
            fmt_float(self.best_fpr),
            fmt_float(self.youden_j),
            self.ring0_separates,
            self.owner_max,
            self.other_min,
            self.n_owner,
            self.n_other,
        );
        if let Some((pos, neg)) = scores {
            let p: Vec<String> = pos.iter().map(i32::to_string).collect();
            let n: Vec<String> = neg.iter().map(i32::to_string).collect();
            out.push_str(&format!(",\"owner_scores\":[{}],\"other_scores\":[{}]", p.join(","), n.join(",")));
        }
        if let Some(p) = written {
            out.push_str(&format!(",\"written\":{}", fmt_str(p)));
        }
        if let Some(v) = ok {
            out.push_str(&format!(",\"ok\":{}", v));
        }
        out.push('}');
        out
    }
}

fn selftest() -> i32 {
    let pos = [402, 413, 485];
    let neg = [595, 653, 655, 665, 872, 984, 2184, 2462];
    let r = Report::from(&pos, &neg, pos.len(), neg.len());
    let mut ok = r.auc == 1.0 && r.ring0_separates
        && r.owner_max < RING0_THRESHOLD
        && r.other_min > RING0_THRESHOLD;
    ok = ok && roc_auc(&[1, 2], &[3, 4]) == 1.0;
    ok = ok && roc_auc(&[3, 4], &[1, 2]) == 0.0;
    ok = ok && roc_auc(&[2], &[2]) == 0.5;
    ok = ok && best_threshold(&[1, 2], &[3, 4]).0 == 2;
    println!("{}", r.json(None, None, Some(ok)));
    if ok { 0 } else { 1 }
}

fn split_list(s: &str) -> Vec<String> {
    s.split(',').filter(|p| !p.is_empty()).map(str::to_string).collect()
}

fn option_value(args: &[String], name: &str) -> Option<String> {
    if let Some(v) = args.iter().find_map(|a| a.strip_prefix(&format!("{}=", name))) {
        return Some(v.to_string());
    }
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") {
        std::process::exit(selftest());
    }
    let owner = option_value(&args, "--owner").unwrap_or_default();
    let neg = option_value(&args, "--neg").unwrap_or_default();
    if owner.is_empty() || neg.is_empty() {
        println!("{}", serde_json::json!({"error": "--owner and --neg required"}));
        std::process::exit(2);
    }
    let owner = split_list(&owner);
    let neg = split_list(&neg);
    let ((pos, negd), n_pos, n_neg) = match from_wavs(&owner, &neg) {
        Ok(v) => v,
        Err(e) => {
            println!("{}", serde_json::json!({"error": e}));
            std::process::exit(1);
        }
    };
    let r = Report::from(&pos, &negd, n_pos, n_neg);
    let out = option_value(&args, "--out").unwrap_or_else(default_out);
    let mut written = None;
    if args.iter().any(|a| a == "--apply") {
        let p = PathBuf::from(&out);
        if let Some(parent) = p.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                eprintln!("voice_calibrate: cannot create {}", parent.display());
                std::process::exit(1);
            }
        }
        let tmp = format!("{}.tmp", out);
        let payload = r.json(Some((&pos, &negd)), None, None);
        if std::fs::write(&tmp, &payload).is_err() {
            eprintln!("voice_calibrate: cannot write {}", tmp);
            std::process::exit(1);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if std::fs::rename(&tmp, &out).is_err() {
            eprintln!("voice_calibrate: cannot replace {}", out);
            std::process::exit(1);
        }
        written = Some(out.as_str());
    }
    println!("{}", r.json(Some((&pos, &negd)), written, None));
    if !r.ring0_separates { std::process::exit(1); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selftest_fixture_report() {
        let pos = [402, 413, 485];
        let neg = [595, 653, 655, 665, 872, 984, 2184, 2462];
        let r = Report::from(&pos, &neg, pos.len(), neg.len());
        assert_eq!(r.auc, 1.0);
        assert_eq!(r.best_threshold, 485);
        assert_eq!(r.best_tpr, 1.0);
        assert_eq!(r.best_fpr, 0.0);
        assert_eq!(r.youden_j, 1.0);
        assert_eq!(r.owner_max, 485);
        assert_eq!(r.other_min, 595);
        assert!(r.ring0_separates);
        assert_eq!(
            r.json(Some((&pos, &neg)), None, None),
            "{\"scale\":2.5,\"ring0_threshold\":500,\"auc\":1.0,\"best_threshold\":485,\"best_tpr\":1.0,\"best_fpr\":0.0,\"youden_j\":1.0,\"ring0_separates\":true,\"owner_max\":485,\"other_min\":595,\"n_owner\":3,\"n_other\":8,\"owner_scores\":[402,413,485],\"other_scores\":[595,653,655,665,872,984,2184,2462]}"
        );
    }

    #[test]
    fn helpers_match_python() {
        assert_eq!(roc_auc(&[1, 2], &[3, 4]), 1.0);
        assert_eq!(roc_auc(&[3, 4], &[1, 2]), 0.0);
        assert_eq!(roc_auc(&[2], &[2]), 0.5);
        assert_eq!(roc_auc(&[], &[1]), 0.0);
        assert_eq!(best_threshold(&[1, 2], &[3, 4]).0, 2);
        assert_eq!(l1(&[1, 2, 3], &[4, 1, 1]), 6);
        assert_eq!(py_round(2.0 / 3.0, 4), 0.6667);
        assert_eq!(py_round(0.5, 0), 0.0); // banker's rounding
        assert_eq!(py_round(1.5, 0), 2.0);
        assert_eq!(fmt_float(1.0), "1.0");
        assert_eq!(split_list("a,,b,"), vec!["a", "b"]);
    }

    #[test]
    fn leave_one_out_distances() {
        let owner = vec![vec![0, 0], vec![3, 4], vec![6, 8]];
        let other = vec![vec![100, 100], vec![3, 4]];
        let (pos, neg) = sample_distances(&owner, &other);
        assert_eq!(pos, vec![7, 7, 7]);
        assert_eq!(neg, vec![186, 0]);
    }

    #[test]
    fn descriptor_matches_voiceprint_vec() {
        // engine_voiceprint's quantizer is the same math as voiceprint_vec.py.
        assert_eq!(vp::apply_scale(&[511; 26], 2.5), vec![511; 26]);
        let mut mean = vec![0.0; 26];
        mean[20] = 300.0;
        assert_eq!(vp::quantize_raw(&mean)[20], 200);
        assert_eq!(vp::DEFAULT_SCALE, 2.5);
    }
}
