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
pub const CHEM: usize = 5;

pub const CHEM_OWNER: usize = 0;
pub const CHEM_STRANGER: usize = 1;
pub const CHEM_VOICE: usize = 2;
pub const CHEM_SPOOF: usize = 3;
pub const CHEM_FRIEND: usize = 4;

pub const MAX_SLOTS: usize = 4;
pub const LABEL_FRIEND: u8 = 3;

/// Poses per slot. 8 face templates covers front/left/right/tilt/lighting;
/// 4 voice templates covers normal/quiet/loud/far.
pub const FACE_TEMPLATES: usize = 8;
pub const VOICE_TEMPLATES: usize = 4;

/// Online-learning gates. LEARN_DIST is deliberately tighter than the
/// recognition threshold: a stranger is never learned.
pub const LEARN_DIST_FACE: i32 = 1200;
pub const LEARN_DIST_VOICE: i32 = 250;
pub const LEARN_MARGIN_FACE: i32 = 350;
pub const LEARN_MARGIN_VOICE: i32 = 120;
/// DECAY ticks are ~50 ms each, so 20 ticks = one learned update per second.
pub const LEARN_RATE_TICKS: u64 = 20;
pub const EMA_SHIFT_FACE: i32 = 4;  // 1/16
pub const EMA_SHIFT_VOICE: i32 = 5; // 1/32, voice is security-critical

#[derive(Clone, Copy)]
pub struct BioSlot {
    pub enrolled: u8,
    pub authority: u8,
    pub name: [u8; 12],
    pub face: [[i16; FACE_DIM]; FACE_TEMPLATES],
    pub face_n: u8,
    pub voice: [[i16; VOICE_DIM]; VOICE_TEMPLATES],
    pub voice_n: u8,
    pub face_age: [u32; FACE_TEMPLATES],
    pub voice_age: [u32; VOICE_TEMPLATES],
}

pub const EMPTY_SLOT: BioSlot = BioSlot {
    enrolled: 0, authority: 0, name: [0; 12],
    face: [[0; FACE_DIM]; FACE_TEMPLATES], face_n: 0,
    voice: [[0; VOICE_DIM]; VOICE_TEMPLATES], voice_n: 0,
    face_age: [0; FACE_TEMPLATES],
    voice_age: [0; VOICE_TEMPLATES],
};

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

// r19c OWNER lock hysteresis (integer Schmitt trigger, Ring 0).
// Measured live: George's face d1 = 328..1846; a different face/object in
// frame = 3031..4365. Acquire stays strict at FACE_THRESHOLD. Only a NARROW
// band above it is held while locked, so a genuinely different face is never
// mislabelled OWNER. `face none` releases immediately so BATH/SLEEP still work.
pub const OWNER_LOCK_FRAMES: u8 = 3;
pub const OWNER_UNLOCK_FRAMES: u8 = 2;
pub const OWNER_HOLD_DIST: i32 = 2600;

static mut FIELD: [[i32; CHEM]; CELLS] = [[0; CHEM]; CELLS];
static mut SLOTS: [BioSlot; MAX_SLOTS] = [EMPTY_SLOT; MAX_SLOTS];
static mut KIN_PREV_X: i32 = -1;
static mut KIN_PREV_Y: i32 = -1;
static mut KIN_PREV_AREA: i32 = -1;
static mut KIN_VX: i32 = 0;
static mut KIN_VY: i32 = 0;
static mut KIN_DZ: i32 = 0;
static mut LAST_FACE_DIST: i32 = -1;
// Last face centre from the host retina: x 0..160, y 0..120, centre
// (80, 60), y top-down (retina_face.rs). The creature's eyes read this to
// look at the real face when the mouse is idle; presence geometry, not identity.
static mut FACE_CX: i32 = 0;
static mut FACE_CY: i32 = 0;
static mut FACE_AT: i64 = -1;
static mut LAST_VOICE_DIST: i32 = -1;
static mut LAST_LABEL: u8 = 0; // 0 unknown, 1 owner, 2 stranger
static mut TICKS: u64 = 0;
static mut SPOOF_STREAK: i32 = 0;
static mut LAST_DECAY_TSC: u64 = 0;
static mut LAST_DRAW_TSC: u64 = 0;
/// When true, draw_heatmap/fly should not clobber a displayed reply.
static mut REPLY_ACTIVE: bool = false;
static mut REPLY_UNTIL_EPOCH: i64 = 0;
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
// r19 Default Mode Network ("bath") thresholds, driven by the hardware RTC.
pub const BATH_ABSENT_SEC: i64 = 300;
pub const SLEEP_ABSENT_SEC: i64 = 600;
pub const DMN_COOLDOWN_SEC: i64 = 900;
pub const WAKE_MAX_THOUGHTS: i64 = 1;
static mut DMN_DONE_UNTIL: i64 = 0;
static mut ABSENT_FORCED: bool = false;
// r19c: OWNER lock state. Pure integers, no heap, no floats.
static mut OWNER_STREAK: u8 = 0;
static mut OWNER_STRIKES: u8 = 0;
static mut OWNER_LOCKED: bool = false;

pub fn owner_locked() -> bool { unsafe { OWNER_LOCKED } }

// ~50 ms between evaporation steps. RDTSC must be read as a full 64-bit
// counter; reading only EDX (high word) makes this interval ~28 minutes.
const DECAY_INTERVAL_TSC: u64 = 20_000_000;
const DRAW_INTERVAL_TSC: u64 = 16_000_000; // ~60 FPS chemical heatmap

#[inline(always)]
fn rdtsc64() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        let lo: u32; let hi: u32;
        unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack)); }
        ((hi as u64) << 32) | (lo as u64)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // Host test builds (e.g. aarch64) only exercise the pure gallery
        // logic; there is no Ring-0 TSC to read.
        0
    }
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

fn l1(a: &[i16], b: &[i16]) -> i32 {
    let mut d = 0i32;
    for i in 0..a.len().min(b.len()) {
        d += ((a[i] as i32) - (b[i] as i32)).abs().min(512);
    }
    d
}

// ---- Gallery primitives (pure, testable without hardware) ----

#[inline]
fn tmpl(slot: &BioSlot, i: usize, face: bool) -> &[i16] {
    if face { &slot.face[i][..] } else { &slot.voice[i][..] }
}

pub fn template_count(slot: &BioSlot, face: bool) -> usize {
    (if face { slot.face_n } else { slot.voice_n }) as usize
}

/// Min L1 over a slot's templates. `i32::MAX` when nothing is enrolled.
pub fn template_dist(slot: &BioSlot, probe: &[i16], face: bool) -> i32 {
    let n = template_count(slot, face);
    let mut best = i32::MAX;
    for i in 0..n {
        let d = l1(probe, tmpl(slot, i, face));
        if d < best { best = d; }
    }
    best
}

/// `(slot, d1, d2)`. d1 is the best template over all slots; d2 is the best
/// of the *other* slots, so the margin is about identity, not pose.
pub fn gallery_best(slots: &[BioSlot; MAX_SLOTS], probe: &[i16], face: bool) -> (usize, i32, i32) {
    let bit: u8 = if face { 1 } else { 2 };
    let mut best = MAX_SLOTS;
    let mut d1 = i32::MAX;
    let mut d2 = i32::MAX;
    for i in 0..MAX_SLOTS {
        if slots[i].enrolled & bit == 0 { continue; }
        let d = template_dist(&slots[i], probe, face);
        if d < d1 { d2 = d1; d1 = d; best = i; }
        else if d < d2 { d2 = d; }
    }
    (best, d1, d2)
}

/// Append a template. When the gallery is full, replace the most redundant
/// template among indices 1..n. Index 0 (the original enrollment) is never
/// replaced here.
pub fn append_template(slot: &mut BioSlot, v: &[i16], face: bool) -> bool {
    let cap = if face { FACE_TEMPLATES } else { VOICE_TEMPLATES };
    let dim = if face { FACE_DIM } else { VOICE_DIM };
    if v.len() < dim { return false; }
    let n = template_count(slot, face);
    if n < cap {
        if face {
            for i in 0..FACE_DIM { slot.face[n][i] = v[i]; }
            slot.face_n += 1;
            slot.face_age[n] = 0;
        } else {
            for i in 0..VOICE_DIM { slot.voice[n][i] = v[i]; }
            slot.voice_n += 1;
            slot.voice_age[n] = 0;
        }
        return true;
    }
    if n < 2 { return false; }
    // Evict the most redundant learned template: the one with the SMALLEST
    // total distance to its peers. (Largest would evict a rare pose such as
    // the only side profile.) Index 0 is excluded.
    let mut worst = 1usize;
    let mut best_sum = i64::MAX;
    for j in 1..n {
        let mut sum = 0i64;
        for k in 0..n {
            if k != j { sum += l1(tmpl(slot, j, face), tmpl(slot, k, face)) as i64; }
        }
        if sum < best_sum { best_sum = sum; worst = j; }
    }
    if face {
        for i in 0..FACE_DIM { slot.face[worst][i] = v[i]; }
        slot.face_age[worst] = 0;
    } else {
        for i in 0..VOICE_DIM { slot.voice[worst][i] = v[i]; }
        slot.voice_age[worst] = 0;
    }
    true
}

/// Gate every learned write. `locked` is OWNER_LOCKED (face AND voice agreed
/// this session); the host additionally requires a matching label.
pub fn learn_allowed(slot: usize, d1: i32, d2: i32, locked: bool,
                     last_tick: u64, now_tick: u64, face: bool) -> bool {
    if slot != 0 { return false; }
    let max_d = if face { LEARN_DIST_FACE } else { LEARN_DIST_VOICE };
    let margin = if face { LEARN_MARGIN_FACE } else { LEARN_MARGIN_VOICE };
    if d1 > max_d { return false; }
    if d2 != i32::MAX && d2 - d1 < margin { return false; }
    if !locked { return false; }
    if now_tick.saturating_sub(last_tick) < LEARN_RATE_TICKS { return false; }
    true
}

/// Apply one gated learned frame. Very close frames EMA the nearest template
/// (never index 0); novel poses append; a full gallery replaces the most
/// redundant learned template.
pub fn learn_into(slot: &mut BioSlot, probe: &[i16], face: bool, now_tick: u64) -> bool {
    if template_count(slot, face) == 0 { return false; }
    let n = template_count(slot, face);
    let mut k = 0usize;
    let mut best = i32::MAX;
    for i in 0..n {
        let d = l1(probe, tmpl(slot, i, face));
        if d < best { best = d; k = i; }
    }
    // EMA only for near-duplicates. The band must stay below the learning
    // distance: voice learns up to 250, so a 400 band would swallow every
    // accepted voice frame and never append a novel voice template.
    let ema_band = if face { 400 } else { 90 };
    if best <= ema_band {
        if k == 0 { return false; } // index 0 is the immutable original
        let shift = if face { EMA_SHIFT_FACE } else { EMA_SHIFT_VOICE };
        let div = 1i32 << shift;
        if face {
            for i in 0..FACE_DIM {
                let t = slot.face[k][i] as i32;
                slot.face[k][i] = (t + (probe[i] as i32 - t) / div).clamp(-512, 511) as i16;
            }
            slot.face_age[k] = now_tick as u32;
        } else {
            for i in 0..VOICE_DIM {
                let t = slot.voice[k][i] as i32;
                slot.voice[k][i] = (t + (probe[i] as i32 - t) / div).clamp(-512, 511) as i16;
            }
            slot.voice_age[k] = now_tick as u32;
        }
        return true;
    }
    append_template(slot, probe, face)
}

fn parse_name(bytes: &[u8], pos: &mut usize) -> [u8; 12] {
    let mut name = [0u8; 12];
    while *pos < bytes.len() && (bytes[*pos] as char).is_whitespace() { *pos += 1; }
    let mut n = 0usize;
    while *pos < bytes.len() && n < 12 && !(bytes[*pos] as char).is_whitespace() {
        name[n] = bytes[*pos].to_ascii_uppercase();
        n += 1; *pos += 1;
    }
    name
}

/// `enroll slot <0..3> <NAME> face|voice <ints>` — explicit named slot.
pub fn enroll_slot(bytes: &[u8]) {
    let mut pos = 0usize;
    let slot = match parse_next_int(bytes, &mut pos) { Some(v) => v as usize, None => return };
    if slot >= MAX_SLOTS { serial::puts("[STIGMERGY] bad slot\r\n"); return; }
    let name = parse_name(bytes, &mut pos);
    while pos < bytes.len() {
        let w = parse_name(bytes, &mut pos);
        let is_face = &w[..4] == b"FACE";
        let is_voice = &w[..5] == b"VOICE";
        if is_face {
            let mut v = [0i16; FACE_DIM];
            if !read_vec(bytes, &mut pos, &mut v) { return; }
            unsafe {
                let mut s = SLOTS[slot];
                append_template(&mut s, &v, true);
                s.name = name;
                s.enrolled |= 1;
                if slot == 0 { s.authority = 1; }
                SLOTS[slot] = s;
            }
            serial::puts("[STIGMERGY] enrolled slot face\r\n");
            return;
        } else if is_voice {
            let mut v = [0i16; VOICE_DIM];
            if !read_vec(bytes, &mut pos, &mut v) { return; }
            unsafe {
                let mut s = SLOTS[slot];
                append_template(&mut s, &v, false);
                s.name = name;
                s.enrolled |= 2;
                if slot == 0 { s.authority = 1; }
                SLOTS[slot] = s;
            }
            serial::puts("[STIGMERGY] enrolled slot voice\r\n");
            return;
        }
    }
}

pub fn forget_slot(bytes: &[u8]) {
    let mut pos = 0usize;
    let slot = match parse_next_int(bytes, &mut pos) { Some(v) => v as usize, None => return };
    if slot == 0 || slot >= MAX_SLOTS { serial::puts("[STIGMERGY] slot 0 is OWNER\r\n"); return; }
    unsafe { SLOTS[slot] = EMPTY_SLOT; }
    serial::puts("[STIGMERGY] slot forgotten\r\n");
}

/// Legacy aliases: `enroll face` / `enroll voice` always target OWNER slot 0.
/// Repeated enrollment appends poses to the gallery (index 0 stays the first).
pub fn enroll_face(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; FACE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        let mut s = SLOTS[0];
        append_template(&mut s, &v, true);
        s.enrolled |= 1; s.authority = 1;
        let mut n = 0; for c in b"GEORGE" { s.name[n] = *c; n += 1; }
        SLOTS[0] = s;
    }
    serial::puts("[STIGMERGY] enrolled face dim=32 slot=0 OWNER n=");
    serial::put_hex(unsafe { SLOTS[0].face_n } as u64);
    serial::puts("\r\n");
}

pub fn enroll_voice(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; VOICE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        let mut s = SLOTS[0];
        append_template(&mut s, &v, false);
        s.enrolled |= 2; s.authority = 1;
        let mut n = 0; for c in b"GEORGE" { s.name[n] = *c; n += 1; }
        SLOTS[0] = s;
    }
    serial::puts("[STIGMERGY] enrolled voice dim=26 slot=0 OWNER n=");
    serial::put_hex(unsafe { SLOTS[0].voice_n } as u64);
    serial::puts("\r\n");
}

/// Open-set best/second-best matcher over all enrolled slots.
fn best_slot(probe: &[i16], face: bool) -> (usize, i32, i32) {
    unsafe {
        // Copy out to avoid creating a shared reference into `static mut`.
        let mut snap = [EMPTY_SLOT; MAX_SLOTS];
        for i in 0..MAX_SLOTS { snap[i] = SLOTS[i]; }
        gallery_best(&snap, probe, face)
    }
}

/// One learned update per second at most.
static mut LAST_LEARN_TICK: u64 = 0;

fn learn_face(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; FACE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        let (slot, d1, d2) = best_slot(&v, true);
        let ok = learn_allowed(slot, d1, d2, OWNER_LOCKED, LAST_LEARN_TICK, TICKS, true);
        let mut wrote = false;
        if ok {
            let mut s = SLOTS[0];
            wrote = learn_into(&mut s, &v, true, TICKS);
            if wrote { SLOTS[0] = s; LAST_LEARN_TICK = TICKS; }
        }
        serial::puts("[STIGMERGY] face learn ok="); serial::put_hex(wrote as u64);
        serial::puts(" d1="); serial::put_hex(d1.max(0) as u64);
        serial::puts(" d2="); serial::put_hex(d2.max(0) as u64);
        serial::puts(" n="); serial::put_hex(SLOTS[0].face_n as u64);
        serial::puts("\r\n");
    }
}

fn learn_voice(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; VOICE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        let (slot, d1, d2) = best_slot(&v, false);
        let ok = learn_allowed(slot, d1, d2, OWNER_LOCKED, LAST_LEARN_TICK, TICKS, false);
        let mut wrote = false;
        if ok {
            let mut s = SLOTS[0];
            wrote = learn_into(&mut s, &v, false, TICKS);
            if wrote { SLOTS[0] = s; LAST_LEARN_TICK = TICKS; }
        }
        serial::puts("[STIGMERGY] voice learn ok="); serial::put_hex(wrote as u64);
        serial::puts(" d1="); serial::put_hex(d1.max(0) as u64);
        serial::puts(" d2="); serial::put_hex(d2.max(0) as u64);
        serial::puts(" n="); serial::put_hex(SLOTS[0].voice_n as u64);
        serial::puts("\r\n");
    }
}

/// `face templates` / `voice templates` read-back for the host vault snapshot.
fn templates(face: bool) {
    unsafe {
        let s = SLOTS[0];
        let n = template_count(&s, face);
        let dim = if face { FACE_DIM } else { VOICE_DIM };
        for i in 0..n {
            serial::puts("[TPL] ");
            serial::puts(if face { "face" } else { "voice" });
            serial::puts(" "); serial::put_hex(i as u64);
            serial::puts(" age=");
            serial::put_hex(if face { s.face_age[i] as u64 } else { s.voice_age[i] as u64 });
            serial::puts(" ");
            for j in 0..dim {
                let v = if face { s.face[i][j] } else { s.voice[i][j] };
                serial::put_hex(v as u16 as u64);
                serial::puts(" ");
            }
            serial::puts("\r\n");
        }
    }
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
        FACE_CX = x;
        FACE_CY = y;
        FACE_AT = crate::rtc::epoch();
        let mut label = 0u8;
        let (slot, d1, d2) = best_slot(&v, true);
        if slot < MAX_SLOTS {
            LAST_FACE_DIST = d1;
            let gain = MOOD[1].clamp(10, 400);
            let deposit = (DEPOSIT * gain) / 100;
            // Open-set margin: a confident match must beat the runner-up.
            let confident = d1 <= FACE_THRESHOLD && (d2 == i32::MAX || d2 - d1 >= 350);
            let owner_core = slot == 0 && confident;

            // r19c hysteresis. A strict owner frame builds the lock; a narrow
            // marginal band (d1 <= OWNER_HOLD_DIST) keeps it warm without a
            // deposit; anything farther needs OWNER_UNLOCK_FRAMES consecutive
            // frames before it is allowed to flash STRANGER.
            if owner_core {
                OWNER_STREAK = OWNER_STREAK.saturating_add(1);
                OWNER_STRIKES = 0;
                if OWNER_STREAK >= OWNER_LOCK_FRAMES { OWNER_LOCKED = true; }
            } else if OWNER_LOCKED && slot == 0 && d1 <= OWNER_HOLD_DIST {
                OWNER_STREAK = 0;
                OWNER_STRIKES = 0;   // bad head angle, not a different person
            } else if OWNER_LOCKED {
                OWNER_STREAK = 0;
                OWNER_STRIKES = OWNER_STRIKES.saturating_add(1);
                if OWNER_STRIKES >= OWNER_UNLOCK_FRAMES { OWNER_LOCKED = false; }
            }

            // A frame in the narrow hold band, or a still-locked strike, keeps
            // the previous OWNER label with NO pheromone deposit: the gold
            // trail evaporates naturally, no red scar appears for one bad frame.
            let holding = OWNER_LOCKED && !owner_core && d1 <= MAX_STRANGER_DIST;
            if owner_core {
                label = 1;
                FIELD[ci][CHEM_OWNER] = clamp_field(FIELD[ci][CHEM_OWNER] + deposit);
            } else if confident {
                label = LABEL_FRIEND;
                FIELD[ci][CHEM_FRIEND] = clamp_field(FIELD[ci][CHEM_FRIEND] + deposit);
            } else if holding {
                label = 1;
            } else if d1 <= MAX_STRANGER_DIST {
                label = 2;
                FIELD[ci][CHEM_STRANGER] = clamp_field(FIELD[ci][CHEM_STRANGER] + deposit);
            }
            // Ring-0 spatial kinematics (robotics state estimation).
            if KIN_PREV_X >= 0 {
                KIN_VX = x - KIN_PREV_X;
                KIN_VY = y - KIN_PREV_Y;
                KIN_DZ = (x.abs() + y.abs()) as i32 - KIN_PREV_AREA;
            }
            KIN_PREV_X = x; KIN_PREV_Y = y; KIN_PREV_AREA = (x.abs() + y.abs()) as i32;
            // Temporal state from the hardware RTC. Sitting still is NOT a
            // spoof — cross-modal contradiction is (handled in observe_voice).
            let now = crate::rtc::epoch();
            if label == 1 {
                if !SEEN_EVER { DWELL_START = now; SEEN_EVER = true; }
                if ABSENT_SEC >= 60 && LAST_SEEN_EPOCH != 0 {
                    serial::puts("[STIGMERGY] WELCOME BACK absent_sec=");
                    serial::put_hex(ABSENT_SEC as u64);
                    serial::puts("\r\n");
                    DWELL_START = now;
                }
                LAST_SEEN_EPOCH = now;
                ABSENT_SEC = 0;
                ABSENT_FORCED = false;
            }
            LAST_LABEL = label;
            let _ = jitter;
        }
        serial::puts("[STIGMERGY] face label=");
        serial::puts(match label {
            1 => "OWNER", 2 => "STRANGER", LABEL_FRIEND => "FRIEND", _ => "NO_TEMPLATE"
        });
        serial::puts(" slot="); serial::put_hex(slot as u64);
        serial::puts(" dist="); serial::put_hex(LAST_FACE_DIST.max(0) as u64);
        serial::puts(" d2="); serial::put_hex(d2.max(0) as u64);
        serial::puts(" cell="); serial::put_hex(ci as u64);
        serial::puts(" lock="); serial::put_hex(OWNER_LOCKED as u64);
        serial::puts("\r\n");
    }
}

/// No face in frame: clear the identity label but let the field evaporate.
/// Without this, `stigmergy` would keep reporting OWNER after George leaves.
pub fn observe_none() {
    unsafe {
        LAST_LABEL = 0;
        SPOOF_STREAK = 0;
        // r19c: absence always releases the lock immediately, otherwise
        // ABSENT_SEC could never grow and BATH/SLEEP would never fire.
        OWNER_LOCKED = false;
        OWNER_STREAK = 0;
        OWNER_STRIKES = 0;
    }
    serial::puts("[STIGMERGY] face label=UNKNOWN no_face lock=0\r\n");
}

/// Host pushes a voice observation: `voice <26 ints>`.
pub fn observe_voice(bytes: &[u8]) {
    let mut pos = 0usize;
    let mut v = [0i16; VOICE_DIM];
    if !read_vec(bytes, &mut pos, &mut v) { return; }
    unsafe {
        let (slot, d1, d2) = best_slot(&v, false);
        if slot < MAX_SLOTS {
            LAST_VOICE_DIST = d1;
            let confident = d1 <= VOICE_THRESHOLD && (d2 == i32::MAX || d2 - d1 >= 120);
            if confident {
                if slot == 0 {
                    FIELD[0][CHEM_VOICE] = clamp_field(FIELD[0][CHEM_VOICE] + DEPOSIT);
                    // Cross-modal contradiction: stranger face + owner voice.
                    if LAST_LABEL == 2 {
                        FIELD[0][CHEM_SPOOF] = clamp_field(FIELD[0][CHEM_SPOOF] + DEPOSIT);
                    }
                } else {
                    FIELD[0][CHEM_FRIEND] = clamp_field(FIELD[0][CHEM_FRIEND] + DEPOSIT / 2);
                }
            }
            // NOTE: owner face + background TV voice is NOT a spoof — that is
            // normal room life. Only stranger face + owner voice is.
        }
        serial::puts("[STIGMERGY] voice slot="); serial::put_hex(slot as u64);
        serial::puts(" dist="); serial::put_hex(LAST_VOICE_DIST.max(0) as u64);
        serial::puts(" d2="); serial::put_hex(d2.max(0) as u64);
        serial::puts(" verdict=");
        serial::puts(if slot < MAX_SLOTS && LAST_VOICE_DIST <= VOICE_THRESHOLD { "OWNER" } else { "OTHER" });
        serial::puts("\r\n");
    }
}

/// Set/clear the reply-active flag (called by shell `say` command).
pub fn set_reply_active(active: bool) {
    unsafe {
        REPLY_ACTIVE = active;
        REPLY_UNTIL_EPOCH = if active { crate::rtc::epoch().saturating_add(3) } else { 0 };
    }
}
pub fn reply_active() -> bool {
    unsafe {
        if REPLY_ACTIVE && REPLY_UNTIL_EPOCH != 0 && crate::rtc::epoch() >= REPLY_UNTIL_EPOCH {
            REPLY_ACTIVE = false;
            REPLY_UNTIL_EPOCH = 0;
        }
        REPLY_ACTIVE
    }
}

pub fn field_at(x: usize, y: usize, chem: usize) -> i32 { unsafe { FIELD[y * GRID_W + x][chem] } }
pub fn grid_w() -> usize { GRID_W }
pub fn grid_h() -> usize { GRID_H }

/// Ring-0 physics: evaporation + 4-neighbor diffusion. Integer only.
pub fn tick() {
    let tsc = rdtsc64();
    unsafe {
        // Chemical heatmap: throttled to ~60 Hz regardless of shell loop rate.
        if HEATMAP_ON && tsc.wrapping_sub(LAST_DRAW_TSC) >= DRAW_INTERVAL_TSC {
            LAST_DRAW_TSC = tsc;
            draw_heatmap();
        }
        // Fly grain: small deterministic creature pulse.
        crate::fly::tick();
        if tsc.wrapping_sub(LAST_DECAY_TSC) < DECAY_INTERVAL_TSC { return; }
        LAST_DECAY_TSC = tsc;
        TICKS = TICKS.wrapping_add(1);
        // Wall-clock absence, independent of evaporation.
        if !ABSENT_FORCED && SEEN_EVER && LAST_LABEL != 1 {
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
        FIELD[cell % CELLS][chem % CHEM]
    }
}

pub fn label() -> u8 { unsafe { LAST_LABEL } }

/// Fresh face centre in [-256, 256] per axis, if a face was seen in the last
/// few seconds. Used by the creature to look at the owner; it carries no
/// identity, only presence geometry.
pub fn face_pos() -> Option<(i32, i32)> {
    unsafe {
        if FACE_AT >= 0 && crate::rtc::epoch() - FACE_AT <= 4 {
            Some((FACE_CX, FACE_CY))
        } else {
            None
        }
    }
}

/// r19: 0 REFLEX, 2 BATH (reflection due), 3 SLEEP (already reflected).
pub fn dmn_state() -> u8 {
    let now = crate::rtc::epoch();
    unsafe {
        if ABSENT_SEC >= BATH_ABSENT_SEC {
            if now < DMN_DONE_UNTIL { 3 } else { 2 }
        } else { 0 }
    }
}

pub fn dmn_done() {
    unsafe { DMN_DONE_UNTIL = crate::rtc::epoch() + DMN_COOLDOWN_SEC; }
    serial::puts("[DMN] done until=");
    serial::put_hex(unsafe { DMN_DONE_UNTIL } as u64);
    serial::puts("\r\n");
}

pub fn dmn_status() {
    serial::puts("[DMN] state=");
    serial::puts(match dmn_state() { 2 => "BATH", 3 => "SLEEP", _ => "REFLEX" });
    serial::puts(" absent="); serial::put_hex(unsafe { ABSENT_SEC } as u64);
    serial::puts(" done_until="); serial::put_hex(unsafe { DMN_DONE_UNTIL } as u64);
    serial::puts("\r\n");
}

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
            7 => KIN_VX as i64, 8 => KIN_VY as i64, 9 => KIN_DZ as i64,
            10 => dmn_state() as i64,
            _ => 0,
        }
    }
}

pub fn report() {
    let mut owner = 0i32; let mut stranger = 0i32; let mut voice = 0i32;
    let mut spoof = 0i32; let mut friend = 0i32;
    for i in 0..CELLS {
        owner += unsafe { FIELD[i][CHEM_OWNER] };
        stranger += unsafe { FIELD[i][CHEM_STRANGER] };
        voice += unsafe { FIELD[i][CHEM_VOICE] };
        spoof += unsafe { FIELD[i][CHEM_SPOOF] };
        friend += unsafe { FIELD[i][CHEM_FRIEND] };
    }
    let tsc = rdtsc64();
    serial::puts("[STIGMERGY] label=");
    serial::puts(match unsafe { LAST_LABEL } {
        1 => "OWNER", 2 => "STRANGER", LABEL_FRIEND => "FRIEND", _ => "UNKNOWN"
    });
    serial::puts(" face_dist="); serial::put_hex(unsafe { LAST_FACE_DIST }.max(0) as u64);
    serial::puts(" voice_dist="); serial::put_hex(unsafe { LAST_VOICE_DIST }.max(0) as u64);
    serial::puts(" owner="); serial::put_hex(owner as u64);
    serial::puts(" stranger="); serial::put_hex(stranger as u64);
    serial::puts(" voice="); serial::put_hex(voice as u64);
    serial::puts(" spoof="); serial::put_hex(spoof as u64);
    serial::puts(" friend="); serial::put_hex(friend as u64);
    serial::puts(" ticks="); serial::put_hex(unsafe { TICKS });
    serial::puts(" cycles="); serial::put_hex(tsc);
    serial::puts(" dwell="); serial::put_hex(temporal(4) as u64);
    serial::puts(" absent="); serial::put_hex(temporal(5) as u64);
    serial::puts(" lock="); serial::put_hex(owner_locked() as u64);
    serial::puts("\r\n");
}

/// 60 FPS Chemical Heatmap: paint the 16x12 x 4 pheromone field on the
/// 832x480 left canvas. Sparse dithering keeps the ring-0 cost tiny.
fn draw_heatmap() {
    // Don't clobber a displayed reply.
    if unsafe { REPLY_ACTIVE } { return; }
    // Solid clear: sparse clearing left 15/16ths of old `say` text behind,
    // which is why "I SEE YOU WAVING" stayed frozen on the canvas.
    crate::console::clear_canvas();
    let cw = crate::console::canvas_width() / GRID_W;
    let ch = crate::console::canvas_bottom_px().saturating_sub(8) / GRID_H;
    unsafe {
        for cy in 0..GRID_H {
            for cx in 0..GRID_W {
                let i = cy * GRID_W + cx;
                let x0 = 8 + cx * cw;
                let y0 = 8 + cy * ch;
                // Precedence: spoof > stranger > owner > voice.
                const ORDER: [(usize, u8); 5] = [
                    (CHEM_SPOOF, 13), (CHEM_STRANGER, 12),
                    (CHEM_OWNER, 14), (CHEM_VOICE, 11), (CHEM_FRIEND, 10),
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

/// Clear all pheromone fields (removes yellow face dots).
pub fn clear_field() {
    unsafe {
        for i in 0..(GRID_W * GRID_H) {
            for c in 0..CHEM { FIELD[i][c] = 0; }
        }
    }
    serial::puts("[STIGMERGY] field cleared\r\n");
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
        if MOOD[3] == 0 || LAST_LABEL != 1 { return false; }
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
    if line == "dmn status" { dmn_status(); return true; }
    if line == "dmn done" { dmn_done(); return true; }
    if let Some(rest) = line.strip_prefix("dmn force") {
        let mut p = 0usize;
        if let Some(v) = parse_next_int(rest.as_bytes(), &mut p) {
            unsafe { ABSENT_SEC = v.max(0) as i64; ABSENT_FORCED = true; }
        }
        dmn_status();
        return true;
    }
    if line == "face none" { observe_none(); return true; }
    if line == "heatmap on" || line == "dots on" { toggle_heatmap(true); return true; }
    if line == "heatmap off" || line == "heatmap" || line == "dots" || line == "dots off" { toggle_heatmap(false); return true; }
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
    if let Some(rest) = line.strip_prefix("enroll slot") { enroll_slot(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("forget slot") { forget_slot(rest.as_bytes()); return true; }
    if line == "face templates" { templates(true); return true; }
    if line == "voice templates" { templates(false); return true; }
    if let Some(rest) = line.strip_prefix("face learn ") { learn_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("voice learn ") { learn_voice(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("enroll face") { enroll_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("enroll voice") { enroll_voice(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("face ") { observe_face(rest.as_bytes()); return true; }
    if let Some(rest) = line.strip_prefix("voice ") { observe_voice(rest.as_bytes()); return true; }
    if line == "fly" || line.starts_with("fly ") { crate::fly::cmd(line); return true; }
    let _ = b;
    false
}
