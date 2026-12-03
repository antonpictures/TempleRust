//! Ring-0 stigmergic pheromone arena — integer-only, no heap, no floats.
//!
//! Two-timescale architecture:
//!   slow (host, ~1-4s): LLM/cortex writes programs;
//!   fast (ring 0, 60 FPS): this module matches quantized biometric vectors,
//!   deposits pheromones into a flat spatial grid, evaporates/diffuses them,
//!   and exposes them to HolyRust JIT frames via host(11, chem, cell, 0).
//!
//! Pixels and audio never enter the guest. Only tiny quantized vectors do.

use crate::serial;

pub const GRID_W: usize = 16;
pub const GRID_H: usize = 12;
pub const CELLS: usize = GRID_W * GRID_H;
pub const CHEM: usize = 4;

pub const CHEM_OWNER: usize = 0;
pub const CHEM_STRANGER: usize = 1;
pub const CHEM_VOICE: usize = 2;
pub const CHEM_SPOOF: usize = 3;

pub const FACE_DIM: usize = 32;
pub const VOICE_DIM: usize = 26;
pub const FACE_THRESHOLD: i32 = 2200;
// Variance-normalized 26-dim voice vector: owner deviation is small, other
// speakers score 900+ (measured live). 500 separates them; 1400 did not.
pub const VOICE_THRESHOLD: i32 = 500;
// Open-set guard: a face this far from every template is not a stranger,
// it is an unrecognized object/partial detection (CVPR open-set finding).
pub const MAX_STRANGER_DIST: i32 = 8000;
pub const DEPOSIT: i32 = 1600;

static mut FIELD: [[i32; CHEM]; CELLS] = [[0; CHEM]; CELLS];
static mut FACE_TEMPLATE: [i16; FACE_DIM] = [0; FACE_DIM];
static mut VOICE_TEMPLATE: [i16; VOICE_DIM] = [0; VOICE_DIM];
static mut FACE_ENROLLED: bool = false;
static mut VOICE_ENROLLED: bool = false;
static mut LAST_FACE_DIST: i32 = -1;
static mut LAST_VOICE_DIST: i32 = -1;
static mut LAST_LABEL: u8 = 0; // 0 unknown, 1 owner, 2 stranger
static mut TICKS: u64 = 0;
static mut SPOOF_STREAK: i32 = 0;
static mut LAST_DECAY_TSC: u64 = 0;
static mut LAST_DRAW_TSC: u64 = 0;
static mut HEATMAP_ON: bool = false;
// mood: [decay_delta, deposit_gain, aura, voice_shield]
static mut MOOD: [i32; 4] = [0, 100, 0, 1];
// Kernel-enforced JIT lease is opt-in at boot so host-side gates can still
// exercise save/patch without a face in the room.
static mut LEASE_ENFORCE: bool = false;
// Wall-clock temporal state (CMOS RTC), all i64 seconds.
static mut LAST_SEEN_EPOCH: i64 = 0;
static mut SEEN_EVER: bool = false;
static mut DWELL_START: i64 = 0;
static mut ABSENT_SEC: i64 = 0;

// ~50 ms between evaporation steps. RDTSC must be read as a full 64-bit
// counter; reading only EDX (high word) makes this interval ~28 minutes.
const DECAY_INTERVAL_TSC: u64 = 20_000_000;
const DRAW_INTERVAL_TSC: u64 = 16_000_000; // ~60 FPS chemical heatmap

#[inline(always)]
fn rdtsc64() -> u64 {
    let lo: u32; let hi: u32;
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack)); }
    ((hi as u64) << 32) | (lo as u64)
}

#[inline(always)]
fn clamp_field(v: i32) -> i32 { if v > 10000 { 10000 } else if v < 0 { 0 } else { v } }

#[inline(always)]
fn cell_index(x: i32, y: i32) -> usize {
    let cx = (x.clamp(0, 159) / 10) as usize;
    let cy = (y.clamp(0, 119) / 10) as usize;
    cy * GRID_W + cx
}

fn parse_next_int(bytes: &[u8], pos: &mut usize) -> Option<i64> {
    while *pos < bytes.len() && (bytes[*pos] as char).is_whitespace() { *pos += 1; }
    if *pos >= bytes.len() { return None; }
    let start = *pos;
    if bytes[*pos] == b'-' || bytes[*pos] == b'+' { *pos += 1; }
    let mut any = false;
    while *pos < bytes.len() && (bytes[*pos] as char).is_ascii_digit() {
        *pos += 1; any = true;
    }
    if !any { return None; }
    let s = core::str::from_utf8(&bytes[start..*pos]).ok()?;
    s.parse::<i64>().ok()
}

fn read_vec<const N: usize>(bytes: &[u8], pos: &mut usize, out: &mut [i16; N]) -> bool {
    for i in 0..N {
        match parse_next_int(bytes, pos) {
            Some(v) => out[i] = v.clamp(-512, 511) as i16,
            None => { serial::puts("[STIGMERGY] short vector\r\n"); return false; }
        }
    }
    true
}

fn l1<const N: usize>(a: &[i16; N], b: &[i16; N]) -> i32 {
    let mut d = 0i32;
    for i in 0..N {
        d += ((a[i] as i32) - (b[i] as i32)).abs().min(512);
    }
    d
}

/// Enroll George's quantized face descriptor (32 x i16) into the ring-0 vault.
pub fn enroll_face(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; FACE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        FACE_TEMPLATE = v;
        FACE_ENROLLED = true;
    }
    serial::puts("[STIGMERGY] enrolled face dim=32\r\n");
}

/// Enroll George's quantized voice descriptor (26 x i16) into the ring-0 vault.
pub fn enroll_voice(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; VOICE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        VOICE_TEMPLATE = v;
        VOICE_ENROLLED = true;
    }
    serial::puts("[STIGMERGY] enrolled voice dim=26\r\n");
}

/// Host pushes a face observation: `face <x> <y> <jitter> <32 ints>`.
pub fn observe_face(bytes: &[u8]) {
    let mut pos = 0usize;
    let x = match parse_next_int(bytes, &mut pos) { Some(v) => v as i32, None => return };
    let y = match parse_next_int(bytes, &mut pos) { Some(v) => v as i32, None => return };
    let jitter = match parse_next_int(bytes, &mut pos) { Some(v) => v as i32, None => return };
    let mut v = [0i16; FACE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    let ci = cell_index(x, y);
    unsafe {
        let mut label = 0u8;
        if FACE_ENROLLED {
            LAST_FACE_DIST = l1(&v, &FACE_TEMPLATE);
            let gain = MOOD[1].clamp(10, 400);
            let deposit = (DEPOSIT * gain) / 100;
            if LAST_FACE_DIST <= FACE_THRESHOLD {
                label = 1;
                FIELD[ci][CHEM_OWNER] = clamp_field(FIELD[ci][CHEM_OWNER] + deposit);
            } else if LAST_FACE_DIST <= MAX_STRANGER_DIST {
                label = 2;
                FIELD[ci][CHEM_STRANGER] = clamp_field(FIELD[ci][CHEM_STRANGER] + deposit);
            } else {
                // Open-set reject: junk/partial face, not a person to greet.
                label = 0;
            }
            // Temporal state from the hardware RTC. Sitting still is NOT a
            // spoof — cross-modal contradiction is (handled in observe_voice).
            let now = crate::rtc::epoch();
            if label == 1 {
                if !SEEN_EVER {
                    DWELL_START = now;
                    SEEN_EVER = true;
                }
                if ABSENT_SEC >= 60 && LAST_SEEN_EPOCH != 0 {
                    serial::puts("[STIGMERGY] WELCOME BACK GEORGE absent_sec=");
                    serial::put_hex(ABSENT_SEC as u64);
                    serial::puts("\r\n");
                    DWELL_START = now;
                }
                LAST_SEEN_EPOCH = now;
                ABSENT_SEC = 0;
            }
            LAST_LABEL = label;
            let _ = jitter;
        }
        serial::puts("[STIGMERGY] face label=");
        serial::puts(match label { 1 => "OWNER", 2 => "STRANGER", _ => "NO_TEMPLATE" });
        serial::puts(" dist="); serial::put_hex(LAST_FACE_DIST.max(0) as u64);
        serial::puts(" cell="); serial::put_hex(ci as u64);
        serial::puts("\r\n");
    }
}

/// No face in frame: clear the identity label but let the field evaporate.
/// Without this, `stigmergy` would keep reporting OWNER after George leaves.
pub fn observe_none() {
    unsafe {
        LAST_LABEL = 0;
        SPOOF_STREAK = 0;
    }
    serial::puts("[STIGMERGY] face label=UNKNOWN no_face\r\n");
}

/// Host pushes a voice observation: `voice <26 ints>`.
pub fn observe_voice(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; VOICE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        if VOICE_ENROLLED {
            LAST_VOICE_DIST = l1(&v, &VOICE_TEMPLATE);
            if LAST_VOICE_DIST <= VOICE_THRESHOLD {
                FIELD[0][CHEM_VOICE] = clamp_field(FIELD[0][CHEM_VOICE] + DEPOSIT);
                // Cross-modal contradiction: stranger face + owner voice.
                if LAST_LABEL == 2 {
                    FIELD[0][CHEM_SPOOF] = clamp_field(FIELD[0][CHEM_SPOOF] + DEPOSIT);
                }
            }
            // NOTE: owner face + background TV voice is NOT a spoof — that is
            // normal room life. Only stranger face + owner voice is.
        }
        serial::puts("[STIGMERGY] voice dist="); serial::put_hex(LAST_VOICE_DIST.max(0) as u64);
        serial::puts(" verdict=");
        serial::puts(if LAST_VOICE_DIST >= 0 && LAST_VOICE_DIST <= VOICE_THRESHOLD { "OWNER" } else { "OTHER" });
        serial::puts("\r\n");
    }
}

/// Ring-0 physics: evaporation + 4-neighbor diffusion. Integer only.
pub fn tick() {
    let tsc = rdtsc64();
    unsafe {
        // Chemical heatmap: throttled to ~60 Hz regardless of shell loop rate.
        if HEATMAP_ON && tsc.wrapping_sub(LAST_DRAW_TSC) >= DRAW_INTERVAL_TSC {
            LAST_DRAW_TSC = tsc;
            draw_heatmap();
        }
        if tsc.wrapping_sub(LAST_DECAY_TSC) < DECAY_INTERVAL_TSC { return; }
        LAST_DECAY_TSC = tsc;
        TICKS = TICKS.wrapping_add(1);
        // Wall-clock absence, independent of evaporation.
        if SEEN_EVER && LAST_LABEL != 1 {
            ABSENT_SEC = (crate::rtc::epoch() - LAST_SEEN_EPOCH).max(0);
        }
        let decay = 251 + MOOD[0].clamp(-20, 4);
        let mut next = FIELD;
        for y in 0..GRID_H {
            for x in 0..GRID_W {
                let i = y * GRID_W + x;
                for c in 0..CHEM {
                    let p = FIELD[i][c];
                    let up = if y > 0 { FIELD[i - GRID_W][c] } else { p };
                    let dn = if y + 1 < GRID_H { FIELD[i + GRID_W][c] } else { p };
                    let lf = if x > 0 { FIELD[i - 1][c] } else { p };
                    let rt = if x + 1 < GRID_W { FIELD[i + 1][c] } else { p };
                    let diff = (up + dn + lf + rt - 4 * p) >> 5;
                    next[i][c] = clamp_field(((p * decay) >> 8) + diff);
                }
            }
        }
        FIELD = next;
    }
}

/// JIT accessor: host(11, chem, cell, 0) -> field value (0..10000).
pub fn query(chem: usize, cell: usize) -> i32 {
    unsafe {
        FIELD[(cell % CELLS)][(chem % CHEM)]
    }
}

pub fn label() -> u8 { unsafe { LAST_LABEL } }

/// host(12, what, 0, 0): 0 epoch, 1 hour, 2 min, 3 sec,
/// 4 dwell_sec, 5 absent_sec, 6 owner_seen.
pub fn temporal(what: usize) -> i64 {
    let (_y, _mo, _d, h, mi, s) = crate::rtc::now_parts();
    unsafe {
        match what {
            0 => crate::rtc::epoch(),
            1 => h, 2 => mi, 3 => s,
            4 => if SEEN_EVER && LAST_LABEL == 1 { crate::rtc::epoch() - DWELL_START } else { 0 },
            5 => ABSENT_SEC,
            6 => if SEEN_EVER { 1 } else { 0 },
            _ => 0,
        }
    }
}

pub fn report() {
    let mut owner = 0i32; let mut stranger = 0i32; let mut voice = 0i32; let mut spoof = 0i32;
    for i in 0..CELLS {
        owner += unsafe { FIELD[i][CHEM_OWNER] };
        stranger += unsafe { FIELD[i][CHEM_STRANGER] };
        voice += unsafe { FIELD[i][CHEM_VOICE] };
        spoof += unsafe { FIELD[i][CHEM_SPOOF] };
    }
    let tsc = rdtsc64();
    serial::puts("[STIGMERGY] label=");
    serial::puts(match unsafe { LAST_LABEL } { 1 => "OWNER", 2 => "STRANGER", _ => "UNKNOWN" });
    serial::puts(" face_dist="); serial::put_hex(unsafe { LAST_FACE_DIST }.max(0) as u64);
    serial::puts(" voice_dist="); serial::put_hex(unsafe { LAST_VOICE_DIST }.max(0) as u64);
    serial::puts(" owner="); serial::put_hex(owner as u64);
    serial::puts(" stranger="); serial::put_hex(stranger as u64);
    serial::puts(" voice="); serial::put_hex(voice as u64);
    serial::puts(" spoof="); serial::put_hex(spoof as u64);
    serial::puts(" ticks="); serial::put_hex(unsafe { TICKS });
    serial::puts(" cycles="); serial::put_hex(tsc);
    serial::puts(" dwell="); serial::put_hex(temporal(4) as u64);
    serial::puts(" absent="); serial::put_hex(temporal(5) as u64);
    serial::puts("\r\n");
}

/// 60 FPS Chemical Heatmap: paint the 16x12 x 4 pheromone field on the
/// 832x480 left canvas. Sparse dithering keeps the ring-0 cost tiny.
fn draw_heatmap() {
    // Solid clear: sparse clearing left 15/16ths of old `say` text behind,
    // which is why "I SEE YOU WAVING" stayed frozen on the canvas.
    crate::console::clear_canvas();
    let cw = 816usize / GRID_W; // 51
    let ch = 704usize / GRID_H; // 58
    unsafe {
        for cy in 0..GRID_H {
            for cx in 0..GRID_W {
                let i = cy * GRID_W + cx;
                let x0 = 8 + cx * cw;
                let y0 = 8 + cy * ch;
                // Precedence: spoof > stranger > owner > voice.
                const ORDER: [(usize, u8); 4] = [
                    (CHEM_SPOOF, 13), (CHEM_STRANGER, 12),
                    (CHEM_OWNER, 14), (CHEM_VOICE, 11),
                ];
                for (chem, color) in ORDER.iter() {
                    let v = FIELD[i][*chem];
                    if v < 100 { continue; }
                    let density = ((v * 15) / 10000).max(1) as usize;
                    let mut py = y0;
                    while py < y0 + ch {
                        let mut px = x0;
                        while px < x0 + cw {
                            if (((px / 4) * 7 + (py / 4) * 11) & 15) < density {
                                crate::console::plot(px as isize, py as isize, *color);
                            }
                            px += 4;
                        }
                        py += 4;
                    }
                }
            }
        }
    }
}

pub fn toggle_heatmap(on: bool) {
    unsafe {
        HEATMAP_ON = on;
        if on { crate::console::clear_canvas(); }
    }
    serial::puts("[STIGMERGY] heatmap=");
    serial::puts(if on { "ON" } else { "OFF" });
    serial::puts("\r\n");
}

pub fn set_mood(decay: i32, gain: i32, aura: i32, shield: i32) {
    unsafe { MOOD = [decay.clamp(-20, 4), gain.clamp(10, 400), aura, shield]; }
    serial::puts("[STIGMERGY] mood applied\r\n");
}

/// The nucleus of the architecture: Ring-0 self-modification is permitted
/// only while the owner pheromone is warm and no spoof scar is active.
pub fn mutation_lease_ok() -> bool {
    unsafe {
        if !LEASE_ENFORCE { return true; }
        if MOOD[3] == 0 { return false; }
        let mut owner = 0i32; let mut spoof = 0i32;
        for i in 0..CELLS {
            owner += FIELD[i][CHEM_OWNER];
            spoof += FIELD[i][CHEM_SPOOF];
        }
        owner >= 600 && spoof == 0
    }
}

pub fn set_lease(on: bool) {
    unsafe { LEASE_ENFORCE = on; }
    serial::puts("[RING0_LEASE] ");
    serial::puts(if on { "ENFORCED" } else { "OPEN" });
    serial::puts("\r\n");
}

/// Shell command dispatcher. Returns true if the command was consumed.
pub fn cmd(line: &str) -> bool {
    let b = line.as_bytes();
    if line == "stigmergy" { report(); return true; }
    if line == "time" { crate::rtc::report(); return true; }
    if line == "face none" { observe_none(); return true; }
    if line == "heatmap on" { toggle_heatmap(true); return true; }
    if line == "heatmap off" || line == "heatmap" { toggle_heatmap(false); return true; }
    if line == "lease on" { set_lease(true); return true; }
    if line == "lease off" { set_lease(false); return true; }
    if line == "lease" {
        serial::puts("[RING0_LEASE] ");
        serial::puts(if unsafe { LEASE_ENFORCE } { "ENFORCED" } else { "OPEN" });
        serial::puts(" ok=");
        serial::puts(if mutation_lease_ok() { "1" } else { "0" });
        serial::puts("\r\n");
        return true;
    }
    if let Some(rest) = line.strip_prefix("mood ") {
        let mut p = 0usize; let bytes = rest.as_bytes();
        let d = parse_next_int(bytes, &mut p).unwrap_or(0) as i32;
        let g = parse_next_int(bytes, &mut p).unwrap_or(100) as i32;
        let a = parse_next_int(bytes, &mut p).unwrap_or(0) as i32;
        let s = parse_next_int(bytes, &mut p).unwrap_or(1) as i32;
        set_mood(d, g, a, s);
        return true;
    }
    if let Some(rest) = line.strip_prefix("enroll face") { enroll_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("enroll voice") { enroll_voice(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("face ") { observe_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("voice ") { observe_voice(rest.as_bytes()); return true; }
    let _ = b;
    false
}
