//! CYCLES - Ring-0 light-cycle biology.
//!
//! The grid IS the screen: 79 x 42 cells of 16 px fit strictly inside the
//! canvas above the dock, so there is no backbuffer and no blit. Four bikes
//! deposit pheromone trails, eat manna, and die on contact.
//!
//! Determinism contract: the simulation advances only on `step()`. It reads
//! no wall clock, no TSC and no hardware state. Randomness is a field
//! (`rng: u64`), seeded once. The interactive loop paces itself on
//! `idt::FRAME_TICK`, which is never passed into the simulation.

use crate::console;
use crate::idt;
use crate::keyboard;
use crate::trig::{cos_q8, sin_q8};
use core::sync::atomic::Ordering;

pub const W: usize = 79;
pub const H: usize = 42;
pub const CELL: usize = 16;
pub const ORIGIN: isize = 8;
pub const MAX_BIKES: usize = 4;
pub const MANNA: usize = 8;
pub const SNAP_RING: usize = 60;
pub const REC_MAX: usize = 4096;
pub const CRC_EVERY: usize = 600;
pub const CRC_MAX: usize = 8;

pub const IN_UP: u8 = 1;
pub const IN_DOWN: u8 = 2;
pub const IN_LEFT: u8 = 4;
pub const IN_RIGHT: u8 = 8;
pub const IN_FIRE: u8 = 16;
pub const IN_BOOST: u8 = 32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bike {
    pub pos: [i32; 2],  // Q8.8 cell units
    pub vel: [i32; 2],  // Q8.8 cells/tick
    pub head: u16,     // 0..255 == 0..360 deg
    pub energy: i16,
    pub fear: i16,
    pub alive: u8,
    pub pad: [u8; 3],
}

pub const EMPTY_BIKE: Bike = Bike {
    pos: [0; 2], vel: [0; 2], head: 0, energy: 0, fear: 0, alive: 0, pad: [0; 3],
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GameState {
    pub tick: u64,
    pub seed: u64,
    pub rng: u64,
    pub bikes: [Bike; MAX_BIKES],
    pub trail: [[u8; W]; H],
    pub manna: [(u8, u8); MANNA],
    pub rules: [i32; 16],
}

pub const EMPTY_STATE: GameState = GameState {
    tick: 0, seed: 0, rng: 0,
    bikes: [EMPTY_BIKE; MAX_BIKES],
    trail: [[0; W]; H],
    manna: [(0, 0); MANNA],
    rules: [0; 16],
};

// Rule indices.
pub const R_DECAY: usize = 0;
pub const R_TURN: usize = 1;
pub const R_SPEED: usize = 2;
pub const R_DRAIN: usize = 3;
pub const R_MANNA: usize = 4;
pub const R_PROBE: usize = 5;
pub const R_BOTS: usize = 6;
pub const R_ARENA: usize = 7;

pub const DEFAULT_RULES: [i32; 16] = [
    0,   // trail decay ticks (0 = permanent)
    3,   // turn step
    64,  // max speed Q8.8
    1,   // energy drain per tick
    32,  // manna gain
    3,   // bot probe cells
    2,   // bot count
    0,   // arena seed (unused; the replay header carries the seed)
    0, 0, 0, 0, 0, 0, 0, 0,
];

// ---- Deterministic RNG ----

pub fn next_rand(s: &mut GameState) -> u64 {
    s.rng = s.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    s.rng >> 33
}

// ---- Reset ----

pub fn reset(seed: u64, bots: usize) -> GameState {
    let mut s = EMPTY_STATE;
    s.seed = seed | 1;
    s.rng = s.seed;
    s.rules = DEFAULT_RULES;
    s.rules[R_BOTS] = (bots.min(MAX_BIKES - 1)) as i32;
    // Arena walls: the outer ring is permanent wall (255).
    for x in 0..W {
        s.trail[0][x] = 255;
        s.trail[H - 1][x] = 255;
    }
    for y in 0..H {
        s.trail[y][0] = 255;
        s.trail[y][W - 1] = 255;
    }
    // Player at center, facing +x.
    let cx = W / 2;
    let cy = H / 2;
    s.bikes[0] = Bike {
        pos: [((cx as i32) << 8) + 128, ((cy as i32) << 8) + 128],
        vel: [0; 2], head: 0, energy: 255, fear: 0, alive: 1, pad: [0; 3],
    };
    // Bots fan out around the center, facing away.
    for i in 1..MAX_BIKES {
        let h = (64 * i) as u16;
        s.bikes[i] = Bike {
            pos: [((cx as i32) << 8) + 128, ((cy as i32) << 8) + 128],
            vel: [0; 2], head: h, energy: 255, fear: 0,
            alive: if i <= bots.min(MAX_BIKES - 1) { 1 } else { 0 },
            pad: [0; 3],
        };
    }
    // Manna scattered by the seed.
    for m in 0..MANNA {
        let r = next_rand(&mut s);
        s.manna[m] = (1 + (r % (W as u64 - 2)) as u8, 1 + ((r >> 8) % (H as u64 - 2)) as u8);
    }
    s
}

// ---- One tick ----

fn bot_input(s: &mut GameState, i: usize) -> u8 {
    let b = s.bikes[i];
    let h = b.head as i32;
    let probe = s.rules[R_PROBE].clamp(1, 8) as i32;
    let dirs = [h, (h + 32) & 255, (h - 32) & 255];
    let cx = b.pos[0] >> 8;
    let cy = b.pos[1] >> 8;
    let mut best_k = 0usize;
    let mut best_fear = i32::MAX;
    for k in 0..3 {
        let d = dirs[k];
        let dx = cos_q8(d);
        let dy = sin_q8(d);
        let mut fear = 0i32;
        for step in 1..=probe {
            let px = cx + ((dx * step) >> 8);
            let py = cy + ((dy * step) >> 8);
            if px < 0 || py < 0 || px >= W as i32 || py >= H as i32 { fear += 4; break; }
            if s.trail[py as usize][px as usize] != 0 { fear += 4; }
        }
        // Hungry bots lean toward the nearest manna.
        if b.energy < 64 {
            let mut nearest = 0usize;
            let mut nd = i32::MAX;
            for (m, &(mx, my)) in s.manna.iter().enumerate() {
                let d2 = (mx as i32 - cx).abs() + (my as i32 - cy).abs();
                if d2 < nd { nd = d2; nearest = m; }
            }
            let (mx, my) = s.manna[nearest];
            let ddx = mx as i32 - cx;
            let ddy = my as i32 - cy;
            let desired = if ddx.abs() > ddy.abs() {
                if ddx > 0 { 0 } else { 128 }
            } else if ddy > 0 { 64 } else { 192 };
            let mut diff = (desired - d) & 255;
            if diff > 128 { diff = 256 - diff; }
            fear -= (128 - diff) / 8;
        }
        let tie = (next_rand(s) & 1) == 0;
        if fear < best_fear || (fear == best_fear && tie) {
            best_fear = fear;
            best_k = k;
        }
    }
    s.bikes[i].fear = best_fear.clamp(-32768, 32767) as i16;
    match best_k { 1 => IN_RIGHT, 2 => IN_LEFT, _ => 0 }
}

pub fn step(s: &mut GameState, input: u8) {
    s.tick = s.tick.wrapping_add(1);
    let bots = (s.rules[R_BOTS].max(0) as usize).min(MAX_BIKES - 1);
    let mut ins = [0u8; MAX_BIKES];
    ins[0] = input;
    for i in 1..=bots {
        ins[i] = if s.bikes[i].alive != 0 { bot_input(s, i) } else { 0 };
    }
    let turn = s.rules[R_TURN].clamp(0, 64);
    for i in 0..MAX_BIKES {
        if s.bikes[i].alive == 0 { continue; }
        let mut head = s.bikes[i].head as i32;
        if ins[i] & IN_LEFT != 0 { head = (head - turn) & 255; }
        if ins[i] & IN_RIGHT != 0 { head = (head + turn) & 255; }
        s.bikes[i].head = head as u16;
        let speed = if ins[i] & IN_BOOST != 0 { s.rules[R_SPEED] * 2 } else { s.rules[R_SPEED] };
        let vx = (cos_q8(head) * speed) >> 8;
        let vy = (sin_q8(head) * speed) >> 8;
        s.bikes[i].vel = [vx, vy];
        let old_x = s.bikes[i].pos[0] >> 8;
        let old_y = s.bikes[i].pos[1] >> 8;
        s.bikes[i].pos[0] = s.bikes[i].pos[0].wrapping_add(vx);
        s.bikes[i].pos[1] = s.bikes[i].pos[1].wrapping_add(vy);
        s.bikes[i].energy = s.bikes[i].energy.saturating_sub(s.rules[R_DRAIN] as i16);
        if s.bikes[i].energy <= 0 { s.bikes[i].alive = 0; continue; }
        let cx = s.bikes[i].pos[0] >> 8;
        let cy = s.bikes[i].pos[1] >> 8;
        if cx == old_x && cy == old_y { continue; }
        if cx < 0 || cy < 0 || cx >= W as i32 || cy >= H as i32 {
            s.bikes[i].alive = 0;
            continue;
        }
        let (ux, uy) = (cx as usize, cy as usize);
        if s.trail[uy][ux] != 0 {
            s.bikes[i].alive = 0;
            continue;
        }
        s.trail[uy][ux] = i as u8 + 1;
    }
    // Manna: eating respawns the pellet from the deterministic stream.
    for m in 0..MANNA {
        let mx = s.manna[m].0 as i32;
        let my = s.manna[m].1 as i32;
        for i in 0..MAX_BIKES {
            if s.bikes[i].alive != 0
                && (s.bikes[i].pos[0] >> 8) == mx
                && (s.bikes[i].pos[1] >> 8) == my
            {
                s.bikes[i].energy = s.bikes[i].energy.saturating_add(s.rules[R_MANNA] as i16);
                let r = next_rand(s);
                s.manna[m] = (
                    1 + (r % (W as u64 - 2)) as u8,
                    1 + ((r >> 8) % (H as u64 - 2)) as u8,
                );
            }
        }
    }
    // Optional trail decay (0 = permanent).
    let decay = s.rules[R_DECAY];
    if decay > 0 && s.tick % decay as u64 == 0 {
        for y in 0..H {
            for x in 0..W {
                let v = s.trail[y][x];
                if v != 0 && v != 255 { s.trail[y][x] = v - 1; }
            }
        }
    }
}

// ---- CRC ----

fn crc_byte(crc: &mut u32, b: u8) {
    *crc ^= b as u32;
    for _ in 0..8 {
        let lsb = *crc & 1;
        *crc >>= 1;
        if lsb != 0 { *crc ^= 0xEDB8_8320; }
    }
}

fn crc_u32(crc: &mut u32, v: u32) {
    for k in 0..4 { crc_byte(crc, ((v >> (8 * k)) & 0xff) as u8); }
}

fn crc_u64(crc: &mut u32, v: u64) {
    for k in 0..8 { crc_byte(crc, ((v >> (8 * k)) & 0xff) as u8); }
}

pub fn rules_hash(rules: &[i32; 16]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for r in rules.iter() { crc_u32(&mut c, *r as u32); }
    !c
}

pub fn state_crc(s: &GameState) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    crc_u64(&mut c, s.tick);
    crc_u64(&mut c, s.seed);
    crc_u64(&mut c, s.rng);
    for b in s.bikes.iter() {
        crc_u32(&mut c, b.pos[0] as u32);
        crc_u32(&mut c, b.pos[1] as u32);
        crc_u32(&mut c, b.vel[0] as u32);
        crc_u32(&mut c, b.vel[1] as u32);
        crc_u32(&mut c, b.head as u32);
        crc_u32(&mut c, b.energy as i32 as u32);
        crc_u32(&mut c, b.fear as i32 as u32);
        crc_byte(&mut c, b.alive);
    }
    for y in 0..H {
        for x in 0..W { crc_byte(&mut c, s.trail[y][x]); }
    }
    for m in s.manna.iter() {
        crc_byte(&mut c, m.0);
        crc_byte(&mut c, m.1);
    }
    for r in s.rules.iter() { crc_u32(&mut c, *r as u32); }
    !c
}

// ---- Recording (the replay module reads these) ----

static mut REC_IN: [u8; REC_MAX] = [0; REC_MAX];
static mut REC_LEN: usize = 0;
static mut REC_CRC: [u32; 8] = [0; 8];
static mut REC_CRC_N: usize = 0;
static mut REC_SEED: u64 = 0;
static mut REC_RULES: u32 = 0;
static mut REC_FINAL: u32 = 0;

pub fn rec_reset(seed: u64, rules_hash: u32) {
    unsafe {
        REC_LEN = 0; REC_CRC_N = 0;
        REC_SEED = seed; REC_RULES = rules_hash; REC_FINAL = 0;
    }
}

pub fn rec_tick(s: &GameState, input: u8) {
    unsafe {
        if REC_LEN < REC_MAX {
            REC_IN[REC_LEN] = input;
            REC_LEN += 1;
        }
        if REC_LEN % CRC_EVERY == 0 && REC_CRC_N < CRC_MAX {
            REC_CRC[REC_CRC_N] = state_crc(s);
            REC_CRC_N += 1;
        }
        REC_FINAL = state_crc(s);
        REC_SEED = s.seed;
        REC_RULES = rules_hash(&s.rules);
    }
}

pub fn rec_len() -> usize { unsafe { REC_LEN } }
pub fn rec_input(i: usize) -> u8 { unsafe { if i < REC_LEN { REC_IN[i] } else { 0 } } }
pub fn rec_crc_count() -> usize { unsafe { REC_CRC_N } }
pub fn rec_crc(i: usize) -> u32 { unsafe { if i < REC_CRC_N { REC_CRC[i] } else { 0 } } }
pub fn rec_seed() -> u64 { unsafe { REC_SEED } }
pub fn rec_rules_hash() -> u32 { unsafe { REC_RULES } }
pub fn rec_final_crc() -> u32 { unsafe { REC_FINAL } }

// ---- Interactive session ----

static mut GAME: GameState = EMPTY_STATE;
static mut SNAP: [GameState; SNAP_RING] = [EMPTY_STATE; SNAP_RING];
static mut SNAP_POS: usize = 0;
static mut SNAP_LEN: usize = 0;
static mut STEER: i8 = 0;
static mut STEER_TICKS: u8 = 0;
static mut BOOST_TICKS: u8 = 0;
static mut HEAD_PREV: [(usize, usize); MAX_BIKES] = [(usize::MAX, usize::MAX); MAX_BIKES];

const SESSION_SEED: u64 = 0x5EED_C1C1_0000_0001;
const PACE_SPINS: u32 = 1_500_000;

/// Wait for one 60 Hz frame when the PIT is running, else a bounded delay.
fn pace() {
    let f = idt::FRAME_TICK.load(Ordering::Relaxed);
    let mut n = 0u32;
    while n < PACE_SPINS {
        if idt::FRAME_TICK.load(Ordering::Relaxed) != f { return; }
        core::hint::spin_loop();
        n += 1;
    }
}

fn snap_push(s: &GameState) {
    unsafe {
        SNAP[SNAP_POS] = *s;
        SNAP_POS = (SNAP_POS + 1) % SNAP_RING;
        if SNAP_LEN < SNAP_RING { SNAP_LEN += 1; }
    }
}

fn trail_color(v: u8) -> u8 {
    match v {
        1 => 11, 2 => 10, 3 => 13, 4 => 14, 255 => 8, _ => 0,
    }
}

fn fill_cell(x: usize, y: usize, color: u8) {
    let x0 = ORIGIN + (x * CELL) as isize;
    let y0 = ORIGIN + (y * CELL) as isize;
    let mut dy = 0isize;
    while dy < CELL as isize {
        let mut dx = 0isize;
        while dx < CELL as isize {
            console::plot(x0 + dx, y0 + dy, color);
            dx += 1;
        }
        dy += 1;
    }
}

fn draw_all(s: &GameState) {
    console::clear_canvas();
    for y in 0..H {
        for x in 0..W {
            let c = trail_color(s.trail[y][x]);
            if c != 0 { fill_cell(x, y, c); }
        }
    }
    for i in 0..MAX_BIKES {
        if s.bikes[i].alive != 0 {
            let x = ((s.bikes[i].pos[0] >> 8).max(0) as usize).min(W - 1);
            let y = ((s.bikes[i].pos[1] >> 8).max(0) as usize).min(H - 1);
            fill_cell(x, y, 15);
            unsafe { HEAD_PREV[i] = (x, y); }
        } else {
            unsafe { HEAD_PREV[i] = (usize::MAX, usize::MAX); }
        }
    }
}

fn draw_diff(before: &GameState, after: &GameState) {
    // Restore the cells the heads are leaving to their trail color.
    unsafe {
        for i in 0..MAX_BIKES {
            let (ox, oy) = HEAD_PREV[i];
            if ox != usize::MAX {
                let c = trail_color(after.trail[oy][ox]);
                fill_cell(ox, oy, c);
            }
        }
    }
    for y in 0..H {
        for x in 0..W {
            if before.trail[y][x] != after.trail[y][x] {
                fill_cell(x, y, trail_color(after.trail[y][x]));
            }
        }
    }
    for i in 0..MAX_BIKES {
        if after.bikes[i].alive != 0 {
            let x = ((after.bikes[i].pos[0] >> 8).max(0) as usize).min(W - 1);
            let y = ((after.bikes[i].pos[1] >> 8).max(0) as usize).min(H - 1);
            fill_cell(x, y, 15);
            unsafe { HEAD_PREV[i] = (x, y); }
        } else {
            unsafe { HEAD_PREV[i] = (usize::MAX, usize::MAX); }
        }
    }
}

pub fn cycles_loop(bots: usize) {
    let g = reset(SESSION_SEED, bots);
    unsafe {
        GAME = g;
        SNAP_POS = 0; SNAP_LEN = 0; STEER = 0; STEER_TICKS = 0; BOOST_TICKS = 0;
    }
    rec_reset(g.seed, rules_hash(&g.rules));
    draw_all(&g);
    console::puts("CYCLES - a/d turn, space boost, q quit. Bots: ");
    console::puts(match bots { 0 => "none", 1 => "1", 2 => "2", _ => "3" });
    console::puts("\n");
    play_loop(g);
}

fn play_loop(mut g: GameState) {
    loop {
        let mut quit = false;
        while let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => { quit = true; }
                b'a' | b'A' => { unsafe { STEER = -1; STEER_TICKS = 6; } }
                b'd' | b'D' => { unsafe { STEER = 1; STEER_TICKS = 6; } }
                b' ' => { unsafe { BOOST_TICKS = 4; } }
                _ => {}
            }
        }
        if quit { break; }
        let mut input = 0u8;
        unsafe {
            if STEER_TICKS > 0 {
                input |= if STEER < 0 { IN_LEFT } else { IN_RIGHT };
                STEER_TICKS -= 1;
            }
            if BOOST_TICKS > 0 { input |= IN_BOOST; BOOST_TICKS -= 1; }
        }
        let before = g;
        step(&mut g, input);
        unsafe { GAME = g; }
        snap_push(&g);
        rec_tick(&g, input);
        draw_diff(&before, &g);
        // Pace on the IRQ frame counter only; never fed into the simulation.
        // Bounded: some boots run without PIT frames, and the loop must not
        // hang waiting for one that will never arrive.
        pace();
    }
    console::clear_canvas();
    console::puts("cycles exited\n");
}

pub fn cycles_crc() {
    let g = unsafe { GAME };
    crate::serial::puts("[CYCLES] tick=");
    crate::serial::put_hex(g.tick);
    crate::serial::puts(" crc=");
    crate::serial::put_hex(state_crc(&g) as u64);
    crate::serial::puts(" rules=");
    crate::serial::put_hex(rules_hash(&g.rules) as u64);
    crate::serial::puts("\r\n");
}

/// Restore the snapshot `n` ticks back and keep playing from there.
pub fn rewind(n: usize) -> bool {
    unsafe {
        if n == 0 || n > SNAP_LEN { return false; }
        // SNAP_POS is the next write slot; the newest snapshot is one back.
        let idx = (SNAP_POS + SNAP_RING - n - 1) % SNAP_RING;
        GAME = SNAP[idx];
        let g = GAME;
        draw_all(&g);
        crate::serial::puts("[CYCLES] rewound ");
        crate::serial::put_hex(n as u64);
        crate::serial::puts(" ticks\r\n");
        play_loop(g);
        true
    }
}
