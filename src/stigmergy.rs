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
pub const VOICE_THRESHOLD: i32 = 1400;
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
// ~50 ms between evaporation steps on a ~3 GHz guest TSC. The shell loop
// calls tick() far faster than that; without this throttle a 3 s deposit
// evaporates in milliseconds and `owner=` always reads zero.
const DECAY_INTERVAL_TSC: u64 = 150_000_000;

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
            if LAST_FACE_DIST <= FACE_THRESHOLD {
                label = 1;
                FIELD[ci][CHEM_OWNER] = clamp_field(FIELD[ci][CHEM_OWNER] + DEPOSIT);
            } else {
                label = 2;
                FIELD[ci][CHEM_STRANGER] = clamp_field(FIELD[ci][CHEM_STRANGER] + DEPOSIT);
            }
            // A perfectly static face with no micro-jitter is a photo candidate.
            if jitter <= 1 && LAST_FACE_DIST <= FACE_THRESHOLD {
                SPOOF_STREAK += 1;
                if SPOOF_STREAK >= 3 {
                    FIELD[ci][CHEM_SPOOF] = clamp_field(FIELD[ci][CHEM_SPOOF] + DEPOSIT);
                }
            } else { SPOOF_STREAK = 0; }
            LAST_LABEL = label;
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
            } else if LAST_LABEL == 1 {
                // Owner face + stranger voice is also a contradiction.
                FIELD[0][CHEM_SPOOF] = clamp_field(FIELD[0][CHEM_SPOOF] + DEPOSIT);
            }
        }
        serial::puts("[STIGMERGY] voice dist="); serial::put_hex(LAST_VOICE_DIST.max(0) as u64);
        serial::puts(" verdict=");
        serial::puts(if LAST_VOICE_DIST >= 0 && LAST_VOICE_DIST <= VOICE_THRESHOLD { "OWNER" } else { "OTHER" });
        serial::puts("\r\n");
    }
}

/// Ring-0 physics: evaporation + 4-neighbor diffusion. Integer only.
pub fn tick() {
    let tsc: u64;
    unsafe { core::arch::asm!("rdtsc", out("eax") _, out("edx") tsc, options(nostack)); }
    unsafe {
        if tsc.wrapping_sub(LAST_DECAY_TSC) < DECAY_INTERVAL_TSC { return; }
        LAST_DECAY_TSC = tsc;
        TICKS = TICKS.wrapping_add(1);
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
                    next[i][c] = clamp_field(((p * 251) >> 8) + diff);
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

pub fn report() {
    let mut owner = 0i32; let mut stranger = 0i32; let mut voice = 0i32; let mut spoof = 0i32;
    for i in 0..CELLS {
        owner += unsafe { FIELD[i][CHEM_OWNER] };
        stranger += unsafe { FIELD[i][CHEM_STRANGER] };
        voice += unsafe { FIELD[i][CHEM_VOICE] };
        spoof += unsafe { FIELD[i][CHEM_SPOOF] };
    }
    let tsc: u64;
    unsafe { core::arch::asm!("rdtsc", out("eax") _, out("edx") tsc, options(nostack)); }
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
    serial::puts("\r\n");
}

/// Shell command dispatcher. Returns true if the command was consumed.
pub fn cmd(line: &str) -> bool {
    let b = line.as_bytes();
    if line == "stigmergy" { report(); return true; }
    if line == "face none" { observe_none(); return true; }
    if let Some(rest) = line.strip_prefix("enroll face") { enroll_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("enroll voice") { enroll_voice(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("face ") { observe_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("voice ") { observe_voice(rest.as_bytes()); return true; }
    let _ = b;
    false
}
