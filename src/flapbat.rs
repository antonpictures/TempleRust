//! FLAPBAT — an original single-key integer gravity/obstacle game.
//! Ring-0 Rust: no floats, no allocation, no upstream code.
//! `w` or space flaps, `q` quits. Collision resets the run and the score.

use crate::{console, keyboard, llama};

const BAT_X: isize = 170;
const FLOOR: i64 = 700;
const CEIL: i64 = 16;
const PILLAR_W: isize = 28;
const PILLAR_GAP: usize = 10;
const SPACING: isize = 112;
const GAP_H: i64 = 190;

static mut BAT_Y: i64 = 340;
static mut VY: i64 = 0;
static mut SCROLL: isize = 0;
static mut SCORE: u32 = 0;
static mut SEED: u64 = 0;
static mut GAPS: [i64; 12] = [340; 12];
static mut FLAP_FRAMES: u64 = 0;
static mut FLAP_COLLISIONS: u64 = 0;

pub fn flap_stats() -> (u64, u64) {
    unsafe { (FLAP_FRAMES, FLAP_COLLISIONS) }
}

fn rnd() -> u64 {
    unsafe {
        SEED = SEED
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        SEED >> 33
    }
}

fn init_gaps() {
    unsafe {
        SEED = llama::rdtsc() | 1;
        for i in 0..12 {
            GAPS[i] = 150 + ((rnd() % 361) as i64);
        }
        BAT_Y = 340;
        VY = 0;
        SCROLL = 0;
        SCORE = 0;
    }
}

fn u64_dec(mut v: u64, out: &mut [u8]) -> usize {
    let mut tmp = [0u8; 20];
    let mut t = 0usize;
    if v == 0 { tmp[0] = b'0'; t = 1; }
    while v > 0 { tmp[t] = b'0' + (v % 10) as u8; t += 1; v /= 10; }
    let mut n = 0usize;
    while n < t && n < out.len() { out[n] = tmp[t - 1 - n]; n += 1; }
    n
}

fn draw_hud() {
    console::draw_text(16, 6, "FLAPBAT  w/space flap  q quit", console::YELLOW);
    let mut b = [0u8; 40];
    let mut n = 0usize;
    for &c in b"score " { b[n] = c; n += 1; }
    n += u64_dec(unsafe { SCORE } as u64, &mut b[n..]);
    if let Ok(s) = core::str::from_utf8(&b[..n]) {
        console::draw_text(16, 20, s, console::LIGHT_CYAN);
    }
}

fn draw_pillars() {
    unsafe {
        for k in 0..PILLAR_GAP {
            let px = 620 - SCROLL - (k as isize) * SPACING;
            if px < 8 || px > 624 { continue; }
            let gap = GAPS[(k + (SCROLL as usize / SPACING as usize)) % 12];
            let top_end = gap - GAP_H / 2;
            let bot_start = gap + GAP_H / 2;
            let mut y = 16isize;
            while y < top_end as isize {
                let mut x = px;
                while x < px + PILLAR_W {
                    console::plot(x, y, 10);
                    x += 1;
                }
                y += 2;
            }
            let mut y = bot_start as isize;
            while y < 704 {
                let mut x = px;
                while x < px + PILLAR_W {
                    console::plot(x, y, 10);
                    x += 1;
                }
                y += 2;
            }
        }
    }
}

fn draw_bat(y: i64) {
    let mut x = BAT_X - 14;
    while x <= BAT_X + 14 {
        console::plot(x, y as isize, 14);
        console::plot(x, (y + 2) as isize, 11);
        x += 1;
    }
}

fn collided(y: i64) -> bool {
    if y <= CEIL || y >= FLOOR - 8 { return true; }
    unsafe {
        for k in 0..PILLAR_GAP {
            let px = 620 - SCROLL - (k as isize) * SPACING;
            if BAT_X + 14 < px || BAT_X - 14 > px + PILLAR_W { continue; }
            let gap = GAPS[(k + (SCROLL as usize / SPACING as usize)) % 12];
            if y < gap - GAP_H / 2 || y > gap + GAP_H / 2 { return true; }
        }
    }
    false
}

pub fn flapbat_loop() {
    init_gaps();
    console::puts("FLAPBAT - w/space flap, q quit\n");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'w' | b'W' | b' ' => unsafe { VY = -9; },
                _ => {}
            }
        }
        unsafe {
            FLAP_FRAMES = FLAP_FRAMES.wrapping_add(1);
            VY += 1;
            BAT_Y += VY;
            SCROLL += 3;
            if SCROLL >= SPACING {
                SCROLL -= SPACING;
                // recycle the farthest pillar with a fresh gap
                let idx = ((SCROLL as usize / SPACING as usize) + PILLAR_GAP) % 12;
                GAPS[idx] = 150 + ((rnd() % 361) as i64);
                SCORE = SCORE.wrapping_add(1);
            }
            if collided(BAT_Y) {
                FLAP_COLLISIONS = FLAP_COLLISIONS.wrapping_add(1);
                init_gaps();
            }
        }

        console::clear_canvas();
        draw_pillars();
        draw_bat(unsafe { BAT_Y });
        draw_hud();

        let t0 = llama::rdtsc();
        while llama::rdtsc().wrapping_sub(t0) < 22_000_000 {}
    }
    console::clear_canvas();
    console::puts("flapbat exited\n");
}
