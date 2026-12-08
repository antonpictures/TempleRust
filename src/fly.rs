// Fly grain: a tiny deterministic 30-neuron LIF microcircuit that inhabits Ring-0.
// No floats, no alloc, integer-only. Sensory -> local -> motor.

use crate::console;
use crate::serial;

fn frame_count() -> u64 {
    crate::idt::FRAME_TICK.load(core::sync::atomic::Ordering::Relaxed)
        .wrapping_add(crate::shell::sim_frames())
}

const N: usize = 30;
const SENS: usize = 8;
const MOT: usize = 6;
const L0: usize = 8;
const M0: usize = 24;

// The fly lives on the full 1280x720 framebuffer canvas (x 8..1272,
// y 8..700 above the 20px dock). The old 820 limit was a leftover from the
// split-pane layout and silently clamped every right-side corner target.
const X_MIN: i32 = 12;
const X_MAX: i32 = 1272;
const Y_MIN: i32 = 12;
const Y_MAX: i32 = 700;

// Waypoint flight plan: a fixed ring of points the fly visits in order.
// No heap, no floats; arrival is squared-distance so no square root runs.
const MAX_WAYPOINTS: usize = 32;
const WP_ARRIVE: i32 = 14;

// Interoception: variables, not adjectives. Each one integrates history,
// drives behavior and is logged as a number. None is ever narrated as a
// feeling: the dock shows `E0320 F012 N045`, and the human may feel whatever
// those numbers earn.
const SEEN_RING: usize = 16;
const FEAR_DECAY: i16 = 2;
const NOVELTY_DECAY: i16 = 2;

struct Fly {
    on: bool,
    x: i32,
    y: i32,
    tx: i32,
    ty: i32,
    heading: u8, // 0..255
    mood: u8,    // 0 calm,1 curious,2 alert,3 drowsy
    seed: u32,
    rng: u32,
    tick: u32,
    energy: i16,
    v: [i16; N],
    spike: [u8; N],
    acc: [i16; MOT],
    last_x: i32,
    last_y: i32,
    last_wing: i32,
    has_last: bool,
    seek_on: bool,
    ink_on: bool,
    ink_color: u8,
    ink_brush: u8, // 1..5
    last_ink_tick: u32,
    last_target_tick: u32,
    // Hardware interoception state
    prev_tsc: u64,
    tsc_delta: u32,       // scaled TSC jitter (load proxy)
    prev_canvas_crc: u32,  // previous canvas CRC for motion detection
    canvas_motion: u8,     // 0..255 motion energy
    canvas_luma: u8,       // 0..255 sampled luminance
    sense_on: bool,       // whether hardware sense is active
    last_serial_tx: u32,   // previous serial TX count
    serial_traffic: u8,    // 0..255 serial I/O activity
    // Waypoint flight plan (autopilot over the same motor, no teleporting)
    wp: [[i32; 2]; MAX_WAYPOINTS],
    wp_len: u8,
    wp_idx: u8,
    wp_on: bool,
    wp_loop: bool,
    // Interoception (mechanisms, not adjectives)
    fear: i16,              // 0..255: rises on motion/load/depletion, decays
    novelty: i16,           // 0..255: rises on unseen patches, habituates
    patch_hash: u32,        // hash of the 5x5 view under the fly
    seen: [u32; SEEN_RING],  // recent view hashes for habituation
    seen_idx: u8,
}

static mut F: Fly = Fly {
    on: true, // the fly lives from boot
    x: 400,
    y: 300,
    tx: 400,
    ty: 300,
    heading: 32,
    mood: 1,
    seed: 0x1234,
    rng: 0x1234,
    tick: 0,
    energy: 1000,
    v: [0; N],
    spike: [0; N],
    acc: [0; MOT],
    last_x: 400,
    last_y: 300,
    last_wing: 1,
    has_last: false,
    seek_on: false,
    ink_on: false,
    ink_color: 14, // yellow
    ink_brush: 2,
    last_ink_tick: 0,
    last_target_tick: 0,
    prev_tsc: 0,
    tsc_delta: 0,
    prev_canvas_crc: 0,
    canvas_motion: 0,
    canvas_luma: 0,
    sense_on: true,
    last_serial_tx: 0,
    serial_traffic: 0,
    wp: [[0; 2]; MAX_WAYPOINTS],
    wp_len: 0,
    wp_idx: 0,
    wp_on: false,
    wp_loop: false,
    fear: 0,
    novelty: 0,
    patch_hash: 0,
    seen: [0; SEEN_RING],
    seen_idx: 0,
};

// A spoken reply hides the fly's ink, but never freezes its body again.
static mut WAS_REPLY: bool = false;

const W: [[i8; N]; N] = build_weights();

const fn build_weights() -> [[i8; N]; N] {
    let mut w = [[0i8; N]; N];
    let mut i = 0usize;
    while i < N {
        let mut j = 0usize;
        while j < N {
            let v = ((i * 17 + j * 31 + (i / 3) * 7 + (j / 5) * 13) % 11) as i32;
            let mut val = (v - 5) as i8;
            if val > 4 { val = 4; }
            if val < -4 { val = -4; }
            let keep = ((i * 13 + j * 7 + 3) % 5) != 0;
            let sensory_to_local = j < SENS && i >= L0 && i < M0;
            let local_recur = j >= L0 && j < M0 && i >= L0 && i < M0;
            let local_to_motor = j >= L0 && j < M0 && i >= M0;
            let motor_feedback = j >= M0 && i >= L0 && i < M0;
            let allowed = sensory_to_local || local_recur || local_to_motor || motor_feedback;
            w[i][j] = if keep && allowed { val } else { 0 };
            j += 1;
        }
        i += 1;
    }
    w[M0][L0] = 4;
    w[M0 + 1][L0 + 1] = 4;
    w[M0 + 2][L0 + 2] = 4;
    w[M0 + 3][L0 + 3] = 4;
    w[M0 + 4][L0 + 4] = 3;
    w[M0 + 5][L0 + 5] = 3;
    w
}

// 16-direction unit vectors scaled by 64
const DIR_X: [i32; 16] = [64, 60, 45, 24, 0, -24, -45, -60, -64, -60, -45, -24, 0, 24, 45, 60];
const DIR_Y: [i32; 16] = [0, 24, 45, 60, 64, 60, 45, 24, 0, -24, -45, -60, -64, -60, -45, -24];

fn rng_next() -> u32 {
    unsafe {
        let mut x = F.rng;
        if x == 0 { x = 0xA5A5_1234; }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        F.rng = x;
        x
    }
}

fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 { if v < lo { lo } else if v > hi { hi } else { v } }
fn clamp_i16(v: i16, lo: i16, hi: i16) -> i16 { if v < lo { lo } else if v > hi { hi } else { v } }

/// Novelty earned by one look: a fresh view pulls hard, and the response
/// halves as the same view repeats (8, 4, 2, 1). Habituation is arithmetic,
/// not a claim.
pub fn novelty_gain(repeats: u32) -> i16 {
    match repeats {
        0 => 8,
        1..=3 => 4,
        4..=7 => 2,
        _ => 1,
    }
}

/// One fear step from real signals plus decay. Fear is an integrator over
/// canvas motion, serial activity, energy depletion and wall proximity,
/// bounded 0..255. Deliberately not driven by raw TSC delta: that measures
/// elapsed cycles between ticks (constant by design), not jitter.
pub fn fear_step(prev: i16, motion: u8, serial: u8, energy: i16, wall: i16) -> i16 {
    let mut input: i16 = 0;
    if motion > 100 { input += 6; }
    if serial > 40 { input += 2; }
    if energy < 200 { input += 2; }
    if wall > 15 { input += 2; }
    clamp_i16(prev + input - FEAR_DECAY, 0, 255)
}

/// One novelty step: gain from this look minus constant decay. With a repeated
/// view the gain collapses to 1 < decay, so novelty falls back to zero.
pub fn novelty_step(prev: i16, repeats: u32) -> i16 {
    clamp_i16(prev + novelty_gain(repeats) - NOVELTY_DECAY, 0, 255)
}

/// Energy cost or gain of one motor action: darting spends 10, resting
/// recovers 2, everything else is free. Clamped to 0..1200.
pub fn energy_step(energy: i16, motor: usize) -> i16 {
    match motor {
        3 => (energy - 10).max(0),
        5 => (energy + 2).min(1200),
        _ => energy,
    }
}

#[inline(always)]
fn rdtsc() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        let lo: u32; let hi: u32;
        unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack)); }
        ((hi as u64) << 32) | (lo as u64)
    }
    // Host tests on non-x86 build this module too; there the TSC is simply
    // absent and the sense path reads zero jitter.
    #[cfg(not(target_arch = "x86_64"))]
    {
        0
    }
}

/// Sample hardware interoception signals into fly state.
fn sample_hardware(tsc_sample: bool) {
    unsafe {
        if !F.sense_on { return; }
        if tsc_sample {
            let tsc = rdtsc();
            if F.prev_tsc != 0 {
                let delta = tsc.wrapping_sub(F.prev_tsc);
                let scaled = ((delta / 50_000) as u32).min(255) as u8;
                F.tsc_delta = scaled as u32;
            }
            F.prev_tsc = tsc;
        }

        // Canvas luminance: sample a 16x16 grid across the left canvas
        let mut luma_acc: u32 = 0;
        let mut samples = 0u32;
        let mut gy = 8usize;
        while gy < 700 {
            let mut gx = 8usize;
            while gx < 600 {
                let c = console::peek(gx as isize, gy as isize);
                // palette index 0..15 -> approximate brightness
                let b = match c {
                    0 => 0u8, 1 => 3, 2 => 5, 3 => 8, 4 => 4, 5 => 6, 6 => 3, 7 => 10,
                    8 => 2, 9 => 7, 10 => 9, 11 => 12, 12 => 6, 13 => 8, 14 => 13, _ => 15,
                };
                luma_acc += b as u32;
                samples += 1;
                gx += 19;
            }
            gy += 23;
        }
        if samples > 0 {
            F.canvas_luma = ((luma_acc * 255) / (samples * 15)) as u8;
        }

        // Canvas motion: compare CRC to previous
        let crc = console::left_canvas_crc32();
        if F.prev_canvas_crc != 0 && crc != F.prev_canvas_crc {
            // Count changed regions by sampling
            let _changed = 0u32;
            let mut gy2 = 8usize;
            while gy2 < 700 {
                let mut gx2 = 8usize;
                while gx2 < 600 {
                    // We can't easily compare per-pixel without storing, so use CRC delta as proxy
                    gx2 += 37;
                }
                gy2 += 43;
            }
            // Motion energy from CRC difference magnitude
            let diff = crc ^ F.prev_canvas_crc;
            F.canvas_motion = ((diff >> 24) as u8).max(1);
        } else {
            F.canvas_motion = 0;
        }
        F.prev_canvas_crc = crc;

        // Serial traffic: TX/RX byte deltas
        let tx = crate::serial::tx_count();
        let rx = crate::serial::rx_count();
        let tx_delta = tx.wrapping_sub(F.last_serial_tx);
        F.last_serial_tx = tx;
        F.serial_traffic = ((tx_delta + rx) as u8).min(255);
    }
}

fn mood_params() -> (i16, i16, i16, i16) {
    unsafe {
        match F.mood {
            2 => (14, 3, 18, 10), // alert
            3 => (8, 5, 26, 3),   // drowsy
            0 => (10, 4, 24, 4),  // calm
            _ => (12, 4, 20, 7),  // curious
        }
    }
}

fn sample_sensory() -> [i16; SENS] {
    unsafe {
        let mut s = [0i16; SENS];
        // S0/S1: local 5x5 pixel neighborhood around (x,y)
        // S0 = local edge contrast (max-min brightness in patch)
        // S1 = horizontal gradient (right - left)
        let mut min_b: i16 = 15;
        let mut max_b: i16 = 0;
        let mut left_sum: i16 = 0;
        let mut right_sum: i16 = 0;
        // FNV-1a over the 5x5 brightness patch: the fly's view fingerprint,
        // used by habituation (a repeated fingerprint earns less novelty).
        let mut hash: u32 = 2_166_136_261;
        let mut i = -2i32;
        while i <= 2 {
            let mut j = -2i32;
            while j <= 2 {
                let px = F.x + j;
                let py = F.y + i;
                let b: i16 = if px >= 8 && py >= 8 && px < X_MAX && py < Y_MAX {
                    let c = console::peek(px as isize, py as isize);
                    match c { 0=>0, 1=>3, 2=>5, 3=>8, 4=>4, 5=>6, 6=>3, 7=>10,
                              8=>2, 9=>7, 10=>9, 11=>12, 12=>6, 13=>8, 14=>13, _=>15 }
                } else { 0 };
                hash = (hash ^ b as u32).wrapping_mul(16_777_619);
                if b < min_b { min_b = b; }
                if b > max_b { max_b = b; }
                if j < 0 { left_sum += b; } else if j > 0 { right_sum += b; }
                j += 1;
            }
            i += 1;
        }
        F.patch_hash = hash;
        s[0] = clamp_i16(max_b - min_b, 0, 20);
        s[1] = clamp_i16((right_sum - left_sum) / 3, -20, 20);
        // S2/S3 pheromone gradient
        let gw = crate::stigmergy::grid_w();
        let gh = crate::stigmergy::grid_h();
        let gx = (((F.x - X_MIN) as usize) * gw) / ((X_MAX - X_MIN + 1) as usize);
        let gy = (((F.y - Y_MIN) as usize) * gh) / ((Y_MAX - Y_MIN + 1) as usize);
        let gx = if gx >= gw { gw - 1 } else { gx };
        let gy = if gy >= gh { gh - 1 } else { gy };
        let here = crate::stigmergy::field_at(gx, gy, 0);
        let right = crate::stigmergy::field_at(if gx + 1 < gw { gx + 1 } else { gx }, gy, 0);
        let down = crate::stigmergy::field_at(gx, if gy + 1 < gh { gy + 1 } else { gy }, 0);
        s[2] = clamp_i16(((right - here) / 8) as i16, -20, 20);
        s[3] = clamp_i16(((down - here) / 8) as i16, -20, 20);
        // S4 wall proximity
        let wd = [F.x - X_MIN, X_MAX - F.x, F.y - Y_MIN, Y_MAX - F.y];
        let mut minw = wd[0];
        let mut i = 1usize; while i < 4 { if wd[i] < minw { minw = wd[i]; } i += 1; }
        s[4] = if minw < 30 { ((30 - minw) as i16).min(20) } else { 0 };
        // S5: hardware load pacemaker (TSC jitter -> stress)
        s[5] = if F.tsc_delta > 120 { 18 } else if F.tsc_delta > 60 { 8 } else { -2 };
        // S6: serial traffic stimulation
        if F.serial_traffic > 10 {
            s[5] += (F.serial_traffic as i16 / 8).min(8);
        }
        // S6 target pull + local gradient bias
        let tdx = (F.tx - F.x).clamp(-200, 200) / 16;
        let tdy = (F.ty - F.y).clamp(-200, 200) / 16;
        s[6] = (tdx as i16 + tdy as i16 + s[1] / 4).clamp(-20, 20);
        // S7 energy
        s[7] = (F.energy / 64).clamp(-10, 20);
        s
    }
}

/// Advance the interoceptive variables from the freshly sampled body state.
/// Habituation is a ring of recent view hashes: a repeated view earns less.
fn update_interoception() {
    unsafe {
        let mut repeats = 0u32;
        let mut i = 0usize;
        while i < SEEN_RING {
            if F.seen[i] == F.patch_hash { repeats += 1; }
            i += 1;
        }
        F.seen[F.seen_idx as usize] = F.patch_hash;
        F.seen_idx = (((F.seen_idx as usize) + 1) % SEEN_RING) as u8;
        F.novelty = novelty_step(F.novelty, repeats);
        // Wall proximity in the same 0..20 units the retina uses.
        let wd = [F.x - X_MIN, X_MAX - F.x, F.y - Y_MIN, Y_MAX - F.y];
        let mut minw = wd[0];
        let mut w = 1usize;
        while w < 4 { if wd[w] < minw { minw = wd[w]; } w += 1; }
        let wall = if minw < 30 { ((30 - minw) as i16).min(20) } else { 0 };
        F.fear = fear_step(F.fear, F.canvas_motion, F.serial_traffic, F.energy, wall);
    }
}

fn reset_state(seed: u32) {
    unsafe {
        F.x = 400;
        F.y = 300;
        F.tx = 400;
        F.ty = 300;
        F.heading = 32;
        F.mood = 1;
        F.seed = seed;
        F.rng = if seed == 0 { 0xA5A5_1234 } else { seed };
        F.tick = 0;
        F.energy = 1000;
        F.v = [0; N];
        F.spike = [0; N];
        F.acc = [0; MOT];
        F.last_x = 400;
        F.last_y = 300;
        F.last_wing = 1;
        F.has_last = false;
        F.seek_on = false;
        F.ink_on = false;
        F.last_ink_tick = 0;
        F.last_target_tick = 0;
        F.ink_color = 14;
        F.ink_brush = 2;
        F.prev_tsc = 0;
        F.tsc_delta = 0;
        F.prev_canvas_crc = 0;
        F.canvas_motion = 0;
        F.canvas_luma = 0;
        F.last_serial_tx = 0;
        F.serial_traffic = 0;
        F.wp = [[0; 2]; MAX_WAYPOINTS];
        F.wp_len = 0;
        F.wp_idx = 0;
        F.wp_on = false;
        F.wp_loop = false;
        F.fear = 0;
        F.novelty = 0;
        F.patch_hash = 0;
        F.seen = [0; SEEN_RING];
        F.seen_idx = 0;
    }
}

/// Point the heading at a coordinate. Heading is a 0..255 byte with 16
/// directions; the motor's forward/dart steps travel along it.
fn aim_heading(x: i32, y: i32) {
    unsafe {
        let dx = x - F.x;
        let dy = y - F.y;
        F.heading = if dx.abs() > dy.abs() {
            if dx > 0 { 0 } else { 128 }
        } else if dy >= 0 { 64 } else { 192 };
    }
}

/// Aim at the current waypoint and keep a forward drive in the motor window.
/// This uses the same motor path as `fly target` (which nudges acc[0]); the
/// fly still moves stepwise under its own LIF dynamics, so a path is flown,
/// not teleported.
fn wp_aim_current() {
    unsafe {
        if F.wp_idx as usize >= F.wp_len as usize { return; }
        let x = F.wp[F.wp_idx as usize][0];
        let y = F.wp[F.wp_idx as usize][1];
        F.tx = x;
        F.ty = y;
        aim_heading(x, y);
        F.last_target_tick = F.tick;
        if F.acc[0] < 4 { F.acc[0] = 4; }
    }
}

/// Advance the flight plan when the fly reaches the current waypoint and
/// re-aim every tick. Arrival is squared distance (no sqrt) inside WP_ARRIVE.
fn wp_advance() {
    unsafe {
        if !F.wp_on { return; }
        let dx = F.tx - F.x;
        let dy = F.ty - F.y;
        if dx * dx + dy * dy <= WP_ARRIVE * WP_ARRIVE {
            F.wp_idx += 1;
            if F.wp_idx as usize >= F.wp_len as usize {
                if F.wp_loop && F.wp_len > 0 {
                    F.wp_idx = 0;
                } else {
                    F.wp_on = false;
                    serial::puts("[FLY] path done\r\n");
                    return;
                }
            }
        }
        wp_aim_current();
    }
}

fn wp_push(x: i32, y: i32) -> bool {
    unsafe {
        if F.wp_len as usize >= MAX_WAYPOINTS { return false; }
        F.wp[F.wp_len as usize] = [clamp_i32(x, X_MIN, X_MAX), clamp_i32(y, Y_MIN, Y_MAX)];
        F.wp_len += 1;
        true
    }
}

fn draw_fly_shape(x: i32, y: i32, wing: i32, c_body: u8, c_wing: u8, c_eye: u8) {
    // Body 13x9 at 2x: the old 7x5 fly was a 2px dot on a 1280-wide canvas,
    // invisible unless you knew where to look. Erase uses the same shape
    // extents (see erase_footprint bounds).
    let mut dy = -4i32;
    while dy <= 4 {
        let mut dx = -6i32;
        while dx <= 6 {
            console::plot((x + dx) as isize, (y + dy) as isize, c_body);
            dx += 1;
        }
        dy += 1;
    }
    // head
    let mut dy2 = -4i32;
    while dy2 <= 4 {
        let mut dx2 = 7i32;
        while dx2 <= 12 {
            console::plot((x + dx2) as isize, (y + dy2) as isize, c_body);
            dx2 += 1;
        }
        dy2 += 1;
    }
    // wings (big)
    let wy = wing * 12;
    let mut wy0 = 0i32;
    while wy0 != wy + wing {
        let yy = y - 6 + wy0;
        let mut dx = -4i32;
        while dx <= 4 {
            console::plot((x + dx - 4) as isize, yy as isize, c_wing);
            console::plot((x + dx + 2) as isize, (y + 6 - wy0) as isize, c_wing);
            dx += 1;
        }
        wy0 += wing;
    }
    // eye
    console::plot((x + 10) as isize, (y - 2) as isize, c_eye);
    console::plot((x + 10) as isize, (y - 1) as isize, c_eye);
    console::plot((x + 10) as isize, y as isize, c_eye);
    console::plot((x + 10) as isize, (y + 1) as isize, c_eye);
}

pub fn erase_footprint() {
    unsafe {
        if !F.has_last { return; }
        // erase a bounding box around last fly
        let x = F.last_x;
        let y = F.last_y;
        let mut dy = -18i32;
        while dy <= 18 {
            let mut dx = -14i32;
            while dx <= 16 {
                console::plot((x + dx) as isize, (y + dy) as isize, 0);
                dx += 1;
            }
            dy += 1;
        }
        F.has_last = false;
    }
}

fn draw_fly() {
    unsafe {
        if !F.on || crate::stigmergy::reply_active() { return; }
        let wing = if (F.tick & 2) == 0 { 1i32 } else { -1i32 };
        F.last_x = F.x;
        F.last_y = F.y;
        F.last_wing = wing;
        F.has_last = true;
        let (body, wingc, eye) = match F.mood {
            2 => (12, 14, 15), // alert: red/yellow
            3 => (8, 7, 15),   // drowsy: gray
            0 => (10, 11, 15), // calm: green/cyan
            _ => (14, 15, 0),  // curious: yellow/white
        };
        draw_fly_shape(F.x, F.y, wing, body, wingc, eye);
    }
}

fn flush_motor_window() {
    unsafe {
        let mut best = 0usize;
        let mut i = 1usize;
        while i < MOT { if F.acc[i] > F.acc[best] { best = i; } i += 1; }
        let strength = F.acc[best];
        i = 0usize; while i < MOT { F.acc[i] = 0; i += 1; }
        if strength <= 0 { return; }
        // Fear adds drive: a bounded +0..+1 step on top of the mood gait.
        let step = match F.mood { 2 => 5, 3 => 1, 0 => 2, _ => 3 } + (F.fear / 128) as i32;
        let dir = ((F.heading >> 4) & 0x0F) as usize;
        match best {
            0 => { // forward
                F.x += (DIR_X[dir] * step) / 64;
                F.y += (DIR_Y[dir] * step) / 64;
            }
            1 => { F.heading = F.heading.wrapping_sub(16); } // left
            2 => { F.heading = F.heading.wrapping_add(16); } // right
            3 => { // dart
                let d = step * 2;
                F.x += (DIR_X[dir] * d) / 64;
                F.y += (DIR_Y[dir] * d) / 64;
            }
            4 => { /* wingbeat visual only */ }
            _ => {} // rest
        }
        F.energy = energy_step(F.energy, best);
        F.x = clamp_i32(F.x, X_MIN, X_MAX);
        F.y = clamp_i32(F.y, Y_MIN, Y_MAX);
    }
}

fn draw_ink_or_fly() {
    unsafe {
        if F.ink_on {
            let b = F.ink_brush as i32;
            let half = b / 2;
            let mut dy = -half;
            while dy <= half {
                let mut dx = -half;
                while dx <= half {
                    let px = F.x + dx;
                    let py = F.y + dy;
                    if px >= 8 && py >= 8 && px < X_MAX && py < Y_MAX {
                        console::plot(px as isize, py as isize, F.ink_color);
                    }
                    dx += 1;
                }
                dy += 1;
            }
        } else {
            draw_fly();
        }
    }
}

/// In BODY_ALL the fly buzzes the body band (over the fractal, the table
/// and the drawing), never the head or the reply text.
fn fly_clamp_to_body_all() {
    unsafe {
        if crate::creature::body() == crate::creature::BODY_ALL {
            let lo = (crate::console::BODY_BAND_Y0 + 8) as i32;
            let hi = (crate::console::BODY_BAND_Y1 - 8) as i32;
            F.y = F.y.clamp(lo, hi);
            F.ty = F.ty.clamp(lo, hi);
        }
    }
}

fn tick_once() {
    unsafe {
        if !F.on { return; }
        fly_clamp_to_body_all();
        // Replies used to freeze the creature entirely. Motion now continues;
        // only ink deposition and footprint erase are suppressed while the
        // reply is on screen, with one cleanup erase when it ends.
        let reply = crate::stigmergy::reply_active();
        if WAS_REPLY && !reply { erase_footprint(); }
        WAS_REPLY = reply;

        // Flight plan runs before sensing so the target pull sees the waypoint.
        wp_advance();

        // Sample hardware interoception before sensory processing
        sample_hardware(true);

        // Sense first, then update the inner variables from what was sensed.
        let sens = sample_sensory();
        update_interoception();

        // Moods are read off the numbers, never asserted: fear alerts,
        // novelty curioises, drowsy needs quiet AND low energy.
        if F.sense_on {
            if F.fear > 120 || F.tsc_delta > 150 {
                F.mood = 2; // alert
            } else if F.novelty > 96 {
                F.mood = 1; // curious
            } else if F.tsc_delta < 30 && F.canvas_motion == 0 && F.energy < 400 && F.tick % 100 == 0 {
                F.mood = 3; // drowsy
            } else if F.canvas_motion > 100 {
                F.mood = 1;
            }
        }

        let (gain, leak, thr, noise_amp) = mood_params();
        let mut next_spike = [0u8; N];
        let mut i = 0usize;
        while i < N {
            let mut acc: i16 = 0;
            if i < SENS { acc += sens[i]; }
            let mut j = 0usize;
            while j < N {
                let w = W[i][j] as i16;
                if w != 0 && F.spike[j] != 0 { acc += (w * gain) / 4; }
                j += 1;
            }
            let noise = (((rng_next() & 0xFF) as i16) - 128) * noise_amp / 128;
            let mut v = F.v[i] + acc + noise - leak;
            if v < -40 { v = -40; }
            if v > 80 { v = 80; }
            if v >= thr { next_spike[i] = 1; v = 0; }
            F.v[i] = v;
            i += 1;
        }
        F.spike = next_spike;
        let mut m = 0usize;
        while m < MOT { if F.spike[M0 + m] != 0 { F.acc[m] += 1; } m += 1; }
        F.tick = F.tick.wrapping_add(1);
        // Novelty steers exploration: a fresh view earns a heading turn every
        // 8 ticks; a habituated one earns none. Fear already shortens the beat
        // through mood_params and adds motor step, not a louder color alone.
        if F.novelty > 64 && (F.tick % 8) == 0 {
            let turn: u8 = if (rng_next() & 1) == 0 { 16 } else { 240 };
            F.heading = F.heading.wrapping_add(turn);
        }
        if !F.ink_on && !reply { erase_footprint(); }
        if (F.tick % 4) == 0 { flush_motor_window(); }
        // Pixel seek: snap target to nearest bright pixels and orbit
        if F.seek_on && !F.wp_on {
            let dx = (F.tx - F.x).abs();
            let dy = (F.ty - F.y).abs();
            if dx < 80 && dy < 80 {
                // Scan a window around current position for non-black pixels
                let mut cx_sum: i32 = 0;
                let mut cy_sum: i32 = 0;
                let mut weight: u32 = 0;
                let mut dy2 = -24i32;
                while dy2 <= 24 {
                    let mut dx2 = -24i32;
                    while dx2 <= 24 {
                        let px = F.x + dx2;
                        let py = F.y + dy2;
                        if px >= 8 && py >= 8 && px < X_MAX && py < Y_MAX {
                            let c = console::peek(px as isize, py as isize);
                            if c != 0 {
                                let b: u32 = match c { 14|15 => 4, 10|11|12|13 => 3, 7|9 => 2, _ => 1 };
                                cx_sum += px * (b as i32);
                                cy_sum += py * (b as i32);
                                weight += b;
                            }
                        }
                        dx2 += 3;
                    }
                    dy2 += 3;
                }
                if weight > 0 {
                    let cx = cx_sum / (weight as i32);
                    let cy = cy_sum / (weight as i32);
                    // Blend target toward bright centroid
                    F.tx = (F.tx * 2 + cx) / 3;
                    F.ty = (F.ty * 2 + cy) / 3;
                    // Small orbit jitter so fly doesn't lock on one pixel
                    let jx = ((rng_next() & 0x7) as i32) - 3;
                    let jy = ((rng_next() & 0x7) as i32) - 3;
                    F.tx = (F.tx + jx).clamp(X_MIN, X_MAX);
                    F.ty = (F.ty + jy).clamp(Y_MIN, Y_MAX);
                }
            }
        }
        if reply {
            // Motion/heading/seeking already ran above; leave the reply text
            // unobscured until it clears.
        } else {
            draw_ink_or_fly();
            if F.ink_on { F.last_ink_tick = F.tick; }
        }
    }
}

pub fn tick() { tick_once(); }

pub fn tick_forced() {
    // Tick ignoring reply_active (for games)
    unsafe {
        if !F.on { return; }
        fly_clamp_to_body_all();
        wp_advance();
        sample_hardware(true);
        // Sense, then update the inner variables (same path as tick_once).
        let sens = sample_sensory();
        update_interoception();
        // Hardware-driven mood
        if F.sense_on {
            if F.fear > 120 || F.tsc_delta > 150 { F.mood = 2; }
            else if F.novelty > 96 || F.canvas_motion > 100 { F.mood = 1; }
        }
        let (gain, leak, thr, noise_amp) = mood_params();
        let mut next_spike = [0u8; N];
        let mut i = 0usize;
        while i < N {
            let mut acc: i16 = 0;
            if i < SENS { acc += sens[i]; }
            let mut j = 0usize;
            while j < N {
                let w = W[i][j] as i16;
                if w != 0 && F.spike[j] != 0 { acc += (w * gain) / 4; }
                j += 1;
            }
            let noise = (((rng_next() & 0xFF) as i16) - 128) * noise_amp / 128;
            let mut v = F.v[i] + acc + noise - leak;
            if v < -40 { v = -40; }
            if v > 80 { v = 80; }
            if v >= thr { next_spike[i] = 1; v = 0; }
            F.v[i] = v;
            i += 1;
        }
        F.spike = next_spike;
        let mut m = 0usize;
        while m < MOT { if F.spike[M0 + m] != 0 { F.acc[m] += 1; } m += 1; }
        F.tick = F.tick.wrapping_add(1);
        erase_footprint();
        if (F.tick % 4) == 0 { flush_motor_window(); }
        // Pixel seek
        if F.seek_on && !F.wp_on {
            let dx = (F.tx - F.x).abs();
            let dy = (F.ty - F.y).abs();
            if dx < 80 && dy < 80 {
                let mut cx_sum: i32 = 0;
                let mut cy_sum: i32 = 0;
                let mut weight: u32 = 0;
                let mut dy2 = -24i32;
                while dy2 <= 24 {
                    let mut dx2 = -24i32;
                    while dx2 <= 24 {
                        let px = F.x + dx2;
                        let py = F.y + dy2;
                        if px >= 8 && py >= 8 && px < X_MAX && py < Y_MAX {
                            let c = console::peek(px as isize, py as isize);
                            if c != 0 {
                                let b: u32 = match c { 14|15 => 4, 10|11|12|13 => 3, 7|9 => 2, _ => 1 };
                                cx_sum += px * (b as i32);
                                cy_sum += py * (b as i32);
                                weight += b;
                            }
                        }
                        dx2 += 3;
                    }
                    dy2 += 3;
                }
                if weight > 0 {
                    let cx = cx_sum / (weight as i32);
                    let cy = cy_sum / (weight as i32);
                    F.tx = (F.tx * 2 + cx) / 3;
                    F.ty = (F.ty * 2 + cy) / 3;
                    let jx = ((rng_next() & 0x7) as i32) - 3;
                    let jy = ((rng_next() & 0x7) as i32) - 3;
                    F.tx = (F.tx + jx).clamp(X_MIN, X_MAX);
                    F.ty = (F.ty + jy).clamp(Y_MIN, Y_MAX);
                }
            }
        }
        draw_ink_or_fly();
    }
}

pub fn pos() -> (i32, i32) {
    unsafe { (F.x, F.y) }
}
pub fn ticks() -> u32 { unsafe { F.tick } }

/// The three inner variables as numbers, for the dock and for tests:
/// (energy, fear, novelty). They are mechanisms, not mood words.
pub fn interoception() -> (i16, i16, i16) {
    unsafe { (F.energy, F.fear, F.novelty) }
}

pub fn set_target(x: i32, y: i32) {
    unsafe {
        F.wp_on = false;
        F.tx = x.clamp(X_MIN, X_MAX);
        F.ty = y.clamp(Y_MIN, Y_MAX);
        aim_heading(F.tx, F.ty);
        F.last_target_tick = F.tick;
    }
}

/// Test/bridge view of the flight plan: (on, len, idx, loop).
pub fn path_state() -> (bool, u8, u8, bool) {
    unsafe { (F.wp_on, F.wp_len, F.wp_idx, F.wp_loop) }
}

/// One waypoint, if `i` is inside the plan. Used by tests and the bridge.
pub fn path_point(i: usize) -> Option<(i32, i32)> {
    unsafe {
        if i < F.wp_len as usize { Some((F.wp[i][0], F.wp[i][1])) } else { None }
    }
}

pub fn set_on(on: bool) { unsafe { F.on = on; } }
pub fn draw_fly_pub() { draw_fly(); }

pub fn tick_n(n: u32) {
    let mut i = 0u32;
    while i < n { tick_once(); i += 1; }
}

fn crc32_update(mut crc: u32, byte: u8) -> u32 {
    crc ^= byte as u32;
    let mut k = 0;
    while k < 8 {
        let mask = if (crc & 1) != 0 { 0xEDB8_8320u32 } else { 0u32 };
        crc = (crc >> 1) ^ mask;
        k += 1;
    }
    crc
}

fn status_crc() -> u32 {
    unsafe {
        let mut crc: u32 = 0xFFFF_FFFF;
        crc = crc32_update(crc, 0xF1);
        let mut b = 0usize; let sb = F.seed.to_le_bytes(); while b < 4 { crc = crc32_update(crc, sb[b]); b += 1; }
        b = 0; let tb = F.tick.to_le_bytes(); while b < 4 { crc = crc32_update(crc, tb[b]); b += 1; }
        b = 0; let xb = F.x.to_le_bytes(); while b < 4 { crc = crc32_update(crc, xb[b]); b += 1; }
        b = 0; let yb = F.y.to_le_bytes(); while b < 4 { crc = crc32_update(crc, yb[b]); b += 1; }
        crc = crc32_update(crc, F.mood);
        b = 0; let eb = F.energy.to_le_bytes(); while b < 2 { crc = crc32_update(crc, eb[b]); b += 1; }
        b = 0; let fb = F.fear.to_le_bytes(); while b < 2 { crc = crc32_update(crc, fb[b]); b += 1; }
        b = 0; let nb = F.novelty.to_le_bytes(); while b < 2 { crc = crc32_update(crc, nb[b]); b += 1; }
        crc = crc32_update(crc, F.heading);
        b = 0; let txb = F.tx.to_le_bytes(); while b < 4 { crc = crc32_update(crc, txb[b]); b += 1; }
        b = 0; let tyb = F.ty.to_le_bytes(); while b < 4 { crc = crc32_update(crc, tyb[b]); b += 1; }
        let mut m = 0usize; while m < MOT { let ab = F.acc[m].to_le_bytes(); crc = crc32_update(crc, ab[0]); crc = crc32_update(crc, ab[1]); m += 1; }
        let mut i = 0usize; while i < N { crc = crc32_update(crc, F.spike[i]); i += 1; }
        !crc
    }
}

fn print_status() {
    unsafe {
        serial::puts("[FLY] on="); serial::puts(if F.on { "1" } else { "0" });
        serial::puts(" x="); serial::put_hex(F.x as u64);
        serial::puts(" y="); serial::put_hex(F.y as u64);
        serial::puts(" tx="); serial::put_hex(F.tx as u64);
        serial::puts(" ty="); serial::put_hex(F.ty as u64);
        serial::puts(" mood=");
        serial::puts(match F.mood { 0 => "calm", 2 => "alert", 3 => "drowsy", _ => "curious" });
        serial::puts(" energy="); serial::put_hex(F.energy as u64);
        serial::puts(" fear="); serial::put_hex(F.fear as u64);
        serial::puts(" novelty="); serial::put_hex(F.novelty as u64);
        serial::puts(" tick="); serial::put_hex(F.tick as u64);
        serial::puts(" frames="); serial::put_hex(frame_count());
        serial::puts(" age="); serial::put_hex(F.tick as u64);
        serial::puts(" ink_age="); serial::put_hex(F.tick.wrapping_sub(F.last_ink_tick) as u64);
        serial::puts(" target_age="); serial::put_hex(F.tick.wrapping_sub(F.last_target_tick) as u64);
        serial::puts(" crc=0x"); serial::put_hex(status_crc() as u64);
        serial::puts(" sense=tsc:"); serial::put_hex(F.tsc_delta as u64);
        serial::puts(" luma:"); serial::put_hex(F.canvas_luma as u64);
        serial::puts(" motion:"); serial::put_hex(F.canvas_motion as u64);
        serial::puts("\r\n");
    }
}

fn parse_i32(s: &str) -> Option<i32> {
    let bytes = s.as_bytes();
    if bytes.is_empty() { return None; }
    let mut i = 0usize;
    let mut sign: i32 = 1;
    if bytes[i] == b'-' { sign = -1; i += 1; } else if bytes[i] == b'+' { i += 1; }
    if i >= bytes.len() { return None; }
    let mut v: i32 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < b'0' || b > b'9' { return None; }
        v = v.saturating_mul(10).saturating_add((b - b'0') as i32);
        i += 1;
    }
    Some(v.saturating_mul(sign))
}

fn path_status() {
    unsafe {
        serial::puts("[FLY] path on="); serial::puts(if F.wp_on { "1" } else { "0" });
        serial::puts(" len="); serial::put_hex(F.wp_len as u64);
        serial::puts(" idx="); serial::put_hex(F.wp_idx as u64);
        serial::puts(" loop="); serial::puts(if F.wp_loop { "1" } else { "0" });
        if (F.wp_idx as usize) < F.wp_len as usize {
            serial::puts(" next="); serial::put_hex(F.wp[F.wp_idx as usize][0] as u64);
            serial::puts(","); serial::put_hex(F.wp[F.wp_idx as usize][1] as u64);
        }
        serial::puts("\r\n");
    }
}

/// `fly path ...`: build and fly a waypoint plan. Shapes append to the plan
/// so `circle` + `rect` can be composed, and `start` flies it in order.
fn path_cmd(rest: &str) {
    unsafe {
        if rest == "status" { path_status(); return; }
        if rest == "clear" {
            F.wp_len = 0; F.wp_idx = 0; F.wp_on = false;
            serial::puts("[FLY] path cleared\r\n"); return;
        }
        if rest == "start" {
            if F.wp_len == 0 { serial::puts("[FLY] path empty\r\n"); return; }
            F.wp_on = true; F.wp_idx = 0; wp_aim_current();
            serial::puts("[FLY] path start\r\n"); return;
        }
        if rest == "stop" { F.wp_on = false; serial::puts("[FLY] path stop\r\n"); return; }
        if rest == "loop on" { F.wp_loop = true; serial::puts("[FLY] path loop on\r\n"); return; }
        if rest == "loop off" { F.wp_loop = false; serial::puts("[FLY] path loop off\r\n"); return; }
        if let Some(args) = rest.strip_prefix("add ") {
            let mut p = args.split_whitespace();
            let x = p.next().and_then(parse_i32);
            let y = p.next().and_then(parse_i32);
            if let (Some(x), Some(y)) = (x, y) {
                if wp_push(x, y) { serial::puts("[FLY] path add\r\n"); }
                else { serial::puts("[FLY] path full\r\n"); }
            } else {
                serial::puts("[FLY] path add x y\r\n");
            }
            return;
        }
        if let Some(args) = rest.strip_prefix("circle ") {
            let mut p = args.split_whitespace();
            let cx = p.next().and_then(parse_i32).unwrap_or(640);
            let cy = p.next().and_then(parse_i32).unwrap_or(350);
            let r = p.next().and_then(parse_i32).unwrap_or(80).clamp(1, 600);
            // 16-gon from the same direction table the motor uses.
            let mut i = 0usize;
            while i < 16 {
                let px = cx + (DIR_X[i] * r) / 64;
                let py = cy + (DIR_Y[i] * r) / 64;
                if !wp_push(px, py) { break; }
                i += 1;
            }
            serial::puts("[FLY] path circle\r\n"); return;
        }
        if let Some(args) = rest.strip_prefix("rect ") {
            let mut p = args.split_whitespace();
            let x = p.next().and_then(parse_i32).unwrap_or(0);
            let y = p.next().and_then(parse_i32).unwrap_or(0);
            let w = p.next().and_then(parse_i32).unwrap_or(0);
            let h = p.next().and_then(parse_i32).unwrap_or(0);
            let pts = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
            let mut i = 0usize;
            while i < 5 {
                if !wp_push(pts[i][0], pts[i][1]) { break; }
                i += 1;
            }
            serial::puts("[FLY] path rect\r\n"); return;
        }
        if let Some(args) = rest.strip_prefix("line ") {
            let mut p = args.split_whitespace();
            let x1 = p.next().and_then(parse_i32).unwrap_or(0);
            let y1 = p.next().and_then(parse_i32).unwrap_or(0);
            let x2 = p.next().and_then(parse_i32).unwrap_or(0);
            let y2 = p.next().and_then(parse_i32).unwrap_or(0);
            let dx = x2 - x1;
            let dy = y2 - y1;
            let span = if dx.abs() > dy.abs() { dx.abs() } else { dy.abs() }.max(1);
            let n = (span / 32) + 1;
            let mut k = 0i32;
            while k <= n {
                let px = x1 + dx * k / n;
                let py = y1 + dy * k / n;
                if !wp_push(px, py) { break; }
                k += 1;
            }
            serial::puts("[FLY] path line\r\n"); return;
        }
        serial::puts("[FLY] path status|add x y|circle cx cy r|rect x y w h|line x1 y1 x2 y2|start|stop|loop on|off|clear\r\n");
    }
}

pub fn cmd(line: &str) {
    // Strip trailing comments
    let line = line.split('#').next().unwrap_or(line).trim();
    if line == "fly time" {
        unsafe {
            serial::puts("[FLY] time tick=0x"); serial::put_hex(F.tick as u64);
            serial::puts(" frames=0x"); serial::put_hex(frame_count());
            serial::puts(" ink_age=0x"); serial::put_hex(F.tick.wrapping_sub(F.last_ink_tick) as u64);
            serial::puts(" target_age=0x"); serial::put_hex(F.tick.wrapping_sub(F.last_target_tick) as u64);
            serial::puts("\r\n");
        }
        return;
    }
    if line == "fly" || line == "fly status" { print_status(); return; }
    if line == "fly on" { unsafe { F.on = true; } serial::puts("[FLY] on\r\n"); return; }
    if line == "fly off" { erase_footprint(); unsafe { F.on = false; } serial::puts("[FLY] off\r\n"); return; }
    if line == "fly sense" {
        sample_hardware(false);
        unsafe {
            serial::puts("[FLY] sense tsc_delta="); serial::put_hex(F.tsc_delta as u64);
            serial::puts(" luma="); serial::put_hex(F.canvas_luma as u64);
            serial::puts(" motion="); serial::put_hex(F.canvas_motion as u64);
            serial::puts(" serial="); serial::put_hex(F.serial_traffic as u64);
            serial::puts(" sense_on="); serial::puts(if F.sense_on { "1" } else { "0" });
        serial::puts(" seek_on="); serial::puts(if F.seek_on { "1" } else { "0" });
            serial::puts("\r\n");
        }
        return;
    }
    if line == "fly sense on" { unsafe { F.sense_on = true; } serial::puts("[FLY] sense on\r\n"); return; }
    if line == "fly sense off" { unsafe { F.sense_on = false; } serial::puts("[FLY] sense off\r\n"); return; }
    if line == "fly ink on" { unsafe { F.ink_on = true; F.last_ink_tick = F.tick; crate::paint::set_size(F.ink_brush); crate::paint::set_color(F.ink_color); } serial::puts("[FLY] ink on\r\n"); return; }
    if line == "fly ink off" { unsafe { F.ink_on = false; } serial::puts("[FLY] ink off\r\n"); return; }
    if let Some(rest) = line.strip_prefix("fly ink color ") {
        let c = rest.trim().parse::<u8>().unwrap_or(14).min(15);
        unsafe { F.ink_color = c; }
        crate::paint::set_color(c); // one palette for fly + paint mode
        serial::puts("[FLY] ink color="); serial::put_hex(c as u64); serial::puts("\r\n");
        return;
    }
    if let Some(rest) = line.strip_prefix("fly ink brush ") {
        let b = rest.trim().parse::<u8>().unwrap_or(2).clamp(1, 5);
        unsafe { F.ink_brush = b; }
        crate::paint::set_size(b); // one brush size for fly + paint mode
        serial::puts("[FLY] ink brush="); serial::put_hex(b as u64); serial::puts("\r\n");
        return;
    }
    if line == "fly seek on" { unsafe { F.seek_on = true; } serial::puts("[FLY] seek on\r\n"); return; }
    if line == "fly seek off" { unsafe { F.seek_on = false; } serial::puts("[FLY] seek off\r\n"); return; }
    if line == "fly mood calm" { unsafe { F.mood = 0; } serial::puts("[FLY] mood=calm\r\n"); return; }
    if line == "fly mood curious" { unsafe { F.mood = 1; } serial::puts("[FLY] mood=curious\r\n"); return; }
    if line == "fly mood alert" { unsafe { F.mood = 2; } serial::puts("[FLY] mood=alert\r\n"); return; }
    if line == "fly mood drowsy" { unsafe { F.mood = 3; } serial::puts("[FLY] mood=drowsy\r\n"); return; }
    if let Some(rest) = line.strip_prefix("fly target ") {
        let mut parts = rest.split_whitespace();
        let x = parts.next().and_then(parse_i32).unwrap_or(400);
        let y = parts.next().and_then(parse_i32).unwrap_or(300);
        unsafe {
            // A manual target takes the stick back from the flight plan.
            F.wp_on = false;
            F.tx = clamp_i32(x, X_MIN, X_MAX);
            F.ty = clamp_i32(y, Y_MIN, Y_MAX);
            aim_heading(F.tx, F.ty);
            F.acc[0] = (F.acc[0] + 2).min(8);
            F.last_target_tick = F.tick;
        }
        serial::puts("[FLY] target set\r\n");
        return;
    }
    if line == "fly path" || line == "fly path status" {
        path_cmd("status");
        return;
    }
    if let Some(rest) = line.strip_prefix("fly path ") {
        path_cmd(rest.trim());
        return;
    }
    if let Some(rest) = line.strip_prefix("fly seed ") {
        let seed = rest.trim().parse::<u32>().unwrap_or(0x1234);
        erase_footprint();
        reset_state(seed);
        serial::puts("[FLY] seed=0x"); serial::put_hex(seed as u64); serial::puts("\r\n");
        return;
    }
    if let Some(rest) = line.strip_prefix("fly tick ") {
        let n = rest.trim().parse::<u32>().unwrap_or(1).min(100000);
        tick_n(n);
        print_status();
        return;
    }
    if line == "fly retina" {
        let s = sample_sensory();
        serial::puts("[FLY] retina");
        let mut i = 0usize; while i < SENS { serial::puts(" 0x"); serial::put_hex(s[i] as u64); i += 1; }
        serial::puts("\r\n");
        return;
    }
    if line == "fly dump" {
        unsafe {
            serial::puts("[FLY] dump seed=0x"); serial::put_hex(F.seed as u64);
            serial::puts(" tick=0x"); serial::put_hex(F.tick as u64);
            serial::puts(" x=0x"); serial::put_hex(F.x as u64);
            serial::puts(" y=0x"); serial::put_hex(F.y as u64);
            serial::puts(" h=0x"); serial::put_hex(F.heading as u64);
            serial::puts(" mood=0x"); serial::put_hex(F.mood as u64);
            serial::puts(" e=0x"); serial::put_hex(F.energy as u64);
            serial::puts(" fear=0x"); serial::put_hex(F.fear as u64);
            serial::puts(" novelty=0x"); serial::put_hex(F.novelty as u64);
            serial::puts(" patch=0x"); serial::put_hex(F.patch_hash as u64);
            serial::puts("\r\n");
        }
        return;
    }
    serial::puts("[FLY] usage: fly on|off|status|time|mood calm|curious|alert|drowsy|target x y|path add x y|path circle cx cy r|path rect x y w h|path line x1 y1 x2 y2|path start|path stop|path loop on|off|path clear|path status|seed N|tick N|retina|dump|sense|sense on|sense off|seek on|seek off|ink on|ink off|ink color N|ink brush N\r\n");
}
