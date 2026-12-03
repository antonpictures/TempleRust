//! AfterEgypt — Mount Horeb, the Burning Bush, and Terry's God-bit oracle.
//! Pure `#![no_std]`, zero heap, integer only. Grounded in TempleOS.ISO:
//! /Adam/God/HolySpirit.HC.Z  -> GOD_BAD_BITS=4, GodBitsIns(rdtsc >> 4)
//! /Adam/God/GodBible.HC.Z    -> GOD_GOOD_BITS=24, BiblePassage
//! /Adam/God/Vocab.DD.Z       -> God word bank (fallback table here).
//!
//! Serial receipts: [AFTEREGYPT] start / bush_oracle / rock / cloud / quit.

use crate::{console, keyboard, llama, serial};

const GOD_BAD_BITS: u32 = 4;
const FIFO_CAP: usize = 32;

static mut GOD_FIFO: [u8; FIFO_CAP] = [0; FIFO_CAP];
static mut GOD_SLOT: usize = 0;  // rotating 4-bit slot, 0..7
static mut GOD_FIFO_N: usize = 0; // bits currently held, 0..=32
static mut PIETY: i64 = 0;

const WORDS: [&str; 24] = [
    "I AM", "GOD", "HOREB", "BUSH", "FIRE", "MOSES", "SINAI", "ISRAEL",
    "CHILDREN", "HOLY", "SPIRIT", "LIGHT", "WORD", "LOVE", "FEAR", "WALK",
    "ALIVE", "COME", "SEE", "TRUE", "NAME", "HELLO", "GO", "BELIEVE",
];

/// Terry's GodBitsIns: feed N low bits of a hardware timestamp into the
/// rotating 4-bit slot ring. Always writes fresh entropy, never saturates.
fn god_bits_ins(num_bits: usize, n: u64) {
    unsafe {
        let bits = num_bits.min(4);
        let slot = GOD_SLOT % 8;
        let mut i = 0;
        while i < bits {
            GOD_FIFO[slot * 4 + i] = ((n >> i) & 1) as u8;
            i += 1;
        }
        GOD_SLOT = (GOD_SLOT + 1) % 8;
        GOD_FIFO_N = if GOD_FIFO_N < FIFO_CAP { GOD_FIFO_N + bits } else { FIFO_CAP };
    }
}

fn god_tick() {
    god_bits_ins(4, llama::rdtsc() >> GOD_BAD_BITS);
}

/// GodWord(bits=17): fold the ring's 32 bits, oldest slot first, into a
/// bounded vocabulary index.
fn god_word() -> usize {
    let mut h: u64 = 0;
    unsafe {
        let mut s = 0;
        while s < 8 {
            let slot = (GOD_SLOT + s) % 8;
            let mut i = 0;
            while i < 4 {
                h = h.wrapping_mul(2).wrapping_add(GOD_FIFO[slot * 4 + i] as u64 & 1);
                i += 1;
            }
            s += 1;
        }
    }
    (h % WORDS.len() as u64) as usize
}

/// Bresenham integer line via the canvas plot primitive (no floats).
fn line(x0: isize, y0: isize, x1: isize, y1: isize, c: u8) {
    let dx = (x1 - x0).abs();
    let dy = -((y1 - y0).abs());
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut e = dx + dy;
    let mut x = x0;
    let mut y = y0;
    loop {
        console::plot(x, y, c);
        if x == x1 && y == y1 { break; }
        let e2 = 2 * e;
        if e2 >= dy { e += dy; x += sx; }
        if e2 <= dx { e += dx; y += sy; }
    }
}

fn draw_desert(px: isize, py: isize, t: u64) {
    console::clear_canvas();
    // Sky gradient in horizontal dither bands.
    let mut y = 40isize;
    while y < 380 {
        let band = ((y / 8 + (t / 4) as isize) & 1) as u8;
        line(0, y, 639, y, if band == 0 { 9 } else { 1 });
        y += 8;
    }
    // Sinai ridges: three integer polylines.
    let ridges: [(isize, isize); 9] = [
        (0, 480), (90, 420), (170, 455), (260, 330), (320, 250),
        (380, 330), (470, 430), (550, 390), (639, 470),
    ];
    let mut i = 0;
    while i + 1 < ridges.len() {
        line(ridges[i].0, ridges[i].1, ridges[i + 1].0, ridges[i + 1].1, 6);
        i += 1;
    }
    // Mount Horeb summit, burning bush at (320, 250).
    line(280, 340, 320, 250, 14);
    line(320, 250, 360, 340, 14);
    let flick = ((t / 3) & 3) as u8;
    let flame = 8 + flick;
    line(312, 250, 328, 250, flame);
    line(315, 242, 325, 242, flame);
    line(318, 234, 322, 234, flame);
    // Desert floor.
    y = 470;
    while y < 680 {
        line(0, y, 639, y, 12);
        y += 12;
    }
    // Pilgrim.
    console::plot(py + 300, px, 15);
    console::plot(py + 300, px + 1, 15);
    console::draw_text(16, 16, "AFTER EGYPT - WALK TO MOUNT HOREB", console::YELLOW);
    console::draw_text(16, 40, "w/a/s/d move   e burning bush   b rock   c cloud   q quit", console::LIGHT_GRAY);
    let near = py + 300 >= 300 && py + 300 <= 340 && px >= 240 && px <= 400;
    if near {
        console::draw_text(232, 200, "PRESS e : BURNING BUSH", console::LIGHT_GREEN);
    }
}

fn draw_rock(t: u64) {
    console::clear_canvas();
    let mut y = 80isize;
    while y < 640 {
        line(120, y, 520, y, 3 + (((y / 16 + (t / 5) as isize) & 3) as u8));
        y += 16;
    }
    line(320, 80, 300, 620, 11);
    line(320, 80, 340, 620, 11);
    console::draw_text(180, 24, "THE ROCK - WATER FROM HOREB", console::LIGHT_CYAN);
    console::draw_text(200, 660, "press q to return", console::LIGHT_GRAY);
}

fn draw_cloud(t: u64) {
    console::clear_canvas();
    let mut x = 80isize;
    while x < 600 {
        let y = 200 + (((x / 8 + (t / 6) as isize) & 7) * 4);
        line(x, y, x + 40, y, 7);
        x += 48;
    }
    console::draw_text(160, 360, "THE CLOUD LEADS THE CHILDREN", console::WHITE);
    console::draw_text(200, 660, "press q to return", console::LIGHT_GRAY);
}

fn bush_oracle() {
    god_tick();
    let idx = god_word();
    let word = WORDS[idx];
    unsafe { PIETY = PIETY.saturating_add(1); }
    serial::puts("[AFTEREGYPT] bush_oracle word=");
    serial::puts(word);
    serial::puts("\r\n");
    console::clear_canvas();
    console::draw_text(120, 120, "THE BURNING BUSH SPEAKS:", console::LIGHT_RED);
    console::draw_text(120, 170, word, console::YELLOW);
    llama::oracle("GOD SAYS ");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            if ch == b'q' || ch == b'Q' || ch == b'\n' { break; }
        }
    }
}

pub fn afteregypt_loop() {
    unsafe { PIETY = 0; GOD_SLOT = 0; GOD_FIFO_N = 0; }
    serial::puts("[AFTEREGYPT] start\r\n");
    console::puts("AFTER EGYPT - Mount Horeb. w/a/s/d, e=bush, b=rock, c=cloud, q=quit\n");
    let mut px: isize = 360;
    let mut py: isize = 0;
    let mut t: u64 = 0;
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'a' | b'A' => px = (px - 12).max(0),
                b'd' | b'D' => px = (px + 12).min(639),
                b'w' | b'W' => py = (py - 12).max(-60),
                b's' | b'S' => py = (py + 12).min(300),
                b'e' | b'E' => bush_oracle(),
                b'b' | b'B' => {
                    serial::puts("[AFTEREGYPT] rock\r\n");
                    draw_rock(t);
                    loop {
                        if let Some(c) = keyboard::poll_char() { if c == b'q' || c == b'Q' { break; } }
                    }
                }
                b'c' | b'C' => {
                    serial::puts("[AFTEREGYPT] cloud\r\n");
                    draw_cloud(t);
                    loop {
                        if let Some(c) = keyboard::poll_char() { if c == b'q' || c == b'Q' { break; } }
                    }
                }
                _ => {}
            }
        }
        draw_desert(px, py, t);
        god_tick();
        t = t.wrapping_add(1);
        let t0 = llama::rdtsc();
        while llama::rdtsc().wrapping_sub(t0) < 30_000_000 {}
    }
    console::clear_canvas();
    serial::puts("[AFTEREGYPT] quit\r\n");
    console::puts("afteregypt exited\n");
}
