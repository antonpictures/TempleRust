//! GOD DOODLE — an original RDTSC-seeded procedural sprite generator.
//! Ring-0 Rust: no floats, no allocation, no upstream code.
//! One-shot render: seeds an LCG from RDTSC and draws a symmetric mandala
//! directly onto the left canvas. Inspired by Terry Davis's Shift+F6 doodle.

use crate::console;
use crate::llama::rdtsc;

static mut SEED: u64 = 0x1234_5678_9ABC_DEF0;

fn next_rand() -> u64 {
    unsafe {
        SEED = SEED
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        SEED >> 33
    }
}

fn sin_cos_q8(angle: i32) -> (i32, i32) {
    const S: [i16; 256] = [
        0,6,13,19,25,31,38,44,50,56,62,68,74,80,86,92,
        98,104,109,115,121,126,132,137,142,147,152,157,162,167,172,177,
        181,185,190,194,198,202,206,209,213,216,220,223,226,229,231,234,
        237,239,241,243,245,247,248,250,251,252,253,254,255,255,256,256,
        256,256,256,255,255,254,253,252,251,250,248,247,245,243,241,239,
        237,234,231,229,226,223,220,216,213,209,206,202,198,194,190,185,
        181,177,172,167,162,157,152,147,142,137,132,126,121,115,109,104,
        98,92,86,80,74,68,62,56,50,44,38,31,25,19,13,6,
        0,-6,-13,-19,-25,-31,-38,-44,-50,-56,-62,-68,-74,-80,-86,-92,
        -98,-104,-109,-115,-121,-126,-132,-137,-142,-147,-152,-157,-162,-167,-172,-177,
        -181,-185,-190,-194,-198,-202,-206,-209,-213,-216,-220,-223,-226,-229,-231,-234,
        -237,-239,-241,-243,-245,-247,-248,-250,-251,-252,-253,-254,-255,-255,-256,-256,
        -256,-256,-256,-255,-255,-254,-253,-252,-251,-250,-248,-247,-245,-243,-241,-239,
        -237,-234,-231,-229,-226,-223,-220,-216,-213,-209,-206,-202,-198,-194,-190,-185,
        -181,-177,-172,-167,-162,-157,-152,-147,-142,-137,-132,-126,-121,-115,-109,-104,
        -98,-92,-86,-80,-74,-68,-62,-56,-50,-44,-38,-31,-25,-19,-13,-6,
    ];
    let a = (angle.rem_euclid(256)) as usize;
    (S[a] as i32, S[(a + 64) & 255] as i32)
}

pub fn doodle_run() {
    doodle_run_seeded(rdtsc() | 1);
    // Wait for q
    loop {
        if let Some(ch) = crate::keyboard::poll_char() {
            if ch == b'q' || ch == b'Q' { break; }
        }
    }
    console::clear_canvas();
}

/// Non-interactive seeded render used by the stranger channel (`god doodle`).
/// Draws the mandala for `seed` and returns immediately without clearing.
pub fn doodle_run_seeded(seed: u64) {
    unsafe { SEED = seed | 1; }
    console::clear_canvas();

    // Border across the full canvas
    let w = console::canvas_width() as isize;
    let bottom = console::canvas_bottom_px() as isize;
    let cx = w / 2;
    let cy = bottom / 2;
    let mut x = 10isize;
    while x < w - 10 {
        console::plot(x, 10, 6);
        console::plot(x, bottom - 10, 6);
        x += 1;
    }
    let mut y = 10isize;
    while y < bottom - 10 {
        console::plot(10, y, 6);
        console::plot(w - 11, y, 6);
        y += 1;
    }

    // Seed determines ring count, colors, and symmetry
    let rings = 3 + ((next_rand() % 4) as i32);
    let mut ring = 0;
    while ring < rings {
        let radius = 40 + ((next_rand() % 120) as i32);
        let color = (4 + (next_rand() % 11)) as u8;
        let mut angle = 0;
        while angle < 256 {
            let (sa, ca) = sin_cos_q8(angle);
            let (_sa2, _ca2) = sin_cos_q8((angle * 2) & 255);
            let r = radius + ((next_rand() % 15) as i32) - 7;
            let px = cx + ((ca * r) >> 8) as isize;
            let py = cy + ((sa * r) >> 8) as isize;
            if px >= 12 && px < w - 12 && py >= 12 && py < bottom - 12 {
                console::plot(px, py, color);
                // 4-fold symmetry
                console::plot(w - px, py, color);
                console::plot(px, bottom - py, color);
                console::plot(w - px, bottom - py, color);
            }
            // Draw connecting lines between adjacent points for a solid look
            let next_a = (angle + 2) & 255;
            let (nsa, nca) = sin_cos_q8(next_a);
            let npx = cx + ((nca * r) >> 8) as isize;
            let npy = cy + ((nsa * r) >> 8) as isize;
            if npx >= 12 && npx < w - 12 && npy >= 12 && npy < bottom - 12 {
                console::plot(npx, npy, color);
            }
            angle += 2;
        }
        ring += 1;
    }

    // Central cross
    let c = (10 + (next_rand() % 5)) as u8;
    let mut i = -30isize;
    while i <= 30 {
        console::plot(cx + i, cy, c);
        console::plot(cx, cy + i, c);
        i += 1;
    }

    console::draw_text(16, 4, "GOD DOODLE - seeded", console::YELLOW);
    console::puts("GOD DOODLE rendered (seeded).\n");
}
