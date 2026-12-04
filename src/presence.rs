// Presence / trial logic — pure, host-only, shared by the bridge and the
// rustc gate (`tools/presence_gate.rs`).
//
// No clock reads, no sockets, no files: the caller supplies `now_ms` and does
// all I/O. This file is deliberately NOT declared in `src/main.rs`, so the
// ring-0 kernel image (`63b6c58…`) is untouched by changes here.
// Plain comments (not `//!`) so this file can be `include!`d after items.

/// One `face none` per absence, re-armed only by the next successful capture.
///
/// Live hardware measured the first `face none` at 35.8-35.9 s after the last
/// OWNER frame in three independent trials — four capture cycles at ~9 s.
/// The old comment claimed "~12 s at the 3 s cadence", which was wrong by 3x.
#[derive(Clone, Copy, Debug)]
pub struct AbsenceGate {
    last_seen_ms: u64,
    has_baseline: bool,
    tripped: bool,
}

impl AbsenceGate {
    /// Wall-clock grace. ~4 missed captures at the measured 9 s cadence.
    pub const DEFAULT_GRACE_MS: u64 = 40_000;

    pub const fn new() -> Self {
        Self { last_seen_ms: 0, has_baseline: false, tripped: false }
    }

    /// A face was seen: re-arm and move the baseline forward.
    pub fn seen(&mut self, now_ms: u64) {
        self.last_seen_ms = now_ms;
        self.has_baseline = true;
        self.tripped = false;
    }

    /// Returns `true` exactly once per absence, on the first miss at or after
    /// the grace window. Subsequent misses stay silent until `seen()` re-arms.
    pub fn miss(&mut self, now_ms: u64, grace_ms: u64) -> bool {
        if !self.has_baseline || self.tripped {
            return false;
        }
        if now_ms.saturating_sub(self.last_seen_ms) >= grace_ms {
            self.tripped = true;
            return true;
        }
        false
    }

    pub fn tripped(&self) -> bool {
        self.tripped
    }

    pub fn armed(&self) -> bool {
        self.has_baseline && !self.tripped
    }
}

/// A timed trial step: wait `delay_ms` from script start, then run `command`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoStep {
    pub delay_ms: u64,
    pub command: String,
}

fn pair(start_label: &str, end_label: &str, out_ms: u64) -> Vec<AutoStep> {
    vec![
        AutoStep { delay_ms: 0, command: format!("mark {}", start_label) },
        AutoStep { delay_ms: out_ms, command: format!("mark {}", end_label) },
    ]
}

fn is_mark_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 40
        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `auto <spec>` -> a machine-timed mark script.
///
/// Built-ins: `T4b` (22 s), `subgrace`/`T4c` (15 s), `T5` (48 s),
/// `T6` (360 s), `gate` (200 ms CI fixture).
/// Generic form: `auto <label> <seconds>` emits `<label>-start` then
/// `<label>-end` after the given number of seconds.
pub fn auto_script(spec: &str) -> Option<Vec<AutoStep>> {
    let s = spec.trim();
    let low = s.to_ascii_lowercase();
    match low.as_str() {
        "t4b" => return Some(pair("T4b-start", "T4b-end", 22_000)),
        "t4c" | "subgrace" => return Some(pair("T4c-start", "T4c-end", 15_000)),
        "t5" => return Some(pair("T5-start", "T5-end", 48_000)),
        "t6" => return Some(pair("T6-start", "T6-end", 360_000)),
        "gate" => return Some(pair("gate-start", "gate-end", 200)),
        _ => {}
    }

    let mut it = s.split_whitespace();
    let label = it.next()?;
    let secs: f64 = it.next()?.parse().ok()?;
    if it.next().is_some() || !is_mark_label(label) || !secs.is_finite() || secs < 0.0 {
        return None;
    }
    let ms = (secs * 1000.0).round() as u64;
    Some(pair(&format!("{}-start", label), &format!("{}-end", label), ms))
}

/// Host-only trial marker. Accepts `mark <label>` and bare
/// `T<n>[a-z]?-(start|end)` (e.g. `t4c-start`, `T12-END`).
/// Returns the label with its original case. Never reaches Ring-0 or Bonsai.
pub fn classify_mark(line: &str) -> Option<String> {
    let t = line.trim();
    if t.len() <= 5 {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("mark ") {
        let label = t[5..].trim();
        return if is_mark_label(label) {
            Some(label.to_string())
        } else {
            None
        };
    }
    if is_bare_trial(&lower) {
        return Some(t.to_string());
    }
    None
}

fn is_bare_trial(lower: &str) -> bool {
    let b = lower.as_bytes();
    if b.first() != Some(&b't') {
        return false;
    }
    let mut i = 1usize;
    let mut digits = 0usize;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if digits == 0 || digits > 2 {
        return false;
    }
    if i < b.len() && b[i].is_ascii_lowercase() {
        i += 1;
    }
    matches!(&lower[i..], "-start" | "-end")
}
