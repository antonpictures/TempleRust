#![allow(dead_code)]
//! Fractal gate: deterministic renders for fixed params, fade bounds,
//! and a pinned CRC for the canonical mandelbrot frame.

use std::sync::Mutex;

pub mod console {
    use std::sync::Mutex;
    pub static FRAME: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    fn frame() -> std::sync::MutexGuard<'static, Vec<u8>> {
        let mut g = FRAME.lock().unwrap();
        if g.is_empty() { *g = vec![0u8; 1264 * 684]; }
        g
    }
    pub fn width() -> usize { 1264 }
    pub fn canvas_bottom_px() -> usize { 684 }
    pub fn plot(x: isize, y: isize, color: u8) {
        if x < 0 || y < 0 { return; }
        let (xu, yu) = (x as usize, y as usize);
        if xu >= 1264 || yu >= 684 { return; }
        frame()[yu * 1264 + xu] = color;
    }
    pub fn peek(x: isize, y: isize) -> u8 {
        if x < 0 || y < 0 { return 0; }
        let (xu, yu) = (x as usize, y as usize);
        if xu >= 1264 || yu >= 684 { return 0; }
        frame()[yu * 1264 + xu]
    }
    pub fn reset() {
        for v in frame().iter_mut() { *v = 0; }
    }
    pub fn snapshot() -> Vec<u8> { frame().clone() }
    pub fn nonzero() -> usize { frame().iter().filter(|&&v| v != 0).count() }
    pub fn hash() -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in frame().iter() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
}

#[path = "../../src/trig.rs"]
mod trig;

#[path = "../../src/fractal.rs"]
mod fractal;

static LOCK: Mutex<()> = Mutex::new(());

#[test]
fn mandelbrot_is_deterministic_and_nonempty() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    console::reset();
    fractal::draw_fractal("mandelbrot", 632, 342, 320, 32, 9);
    let h1 = console::hash();
    let n1 = console::nonzero();
    assert!(n1 > 1000, "mandelbrot drew almost nothing: {} px", n1);
    console::reset();
    fractal::draw_fractal("mandelbrot", 632, 342, 320, 32, 9);
    assert_eq!(console::hash(), h1, "same params must render bit-identically");
    // Pinned CRC for this exact frame (regenerate deliberately on change).
    assert_eq!(h1, 0x0eca_e5b0_ab4a_09f1u64, "mandelbrot CRC drifted");
}

#[test]
fn every_kind_draws_something() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for kind in ["julia", "fern", "tree", "sierpinski", "koch", "dragon", "ziggurat"] {
        console::reset();
        fractal::draw_fractal(kind, 632, 342, 320, 8, 9);
        let n = console::nonzero();
        assert!(n > 50, "{} drew only {} px", kind, n);
    }
}

#[test]
fn fade_decrements_and_respects_black() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    console::reset();
    fractal::draw_fractal("mandelbrot", 632, 342, 320, 32, 9);
    let before = console::snapshot();
    fractal::fade(1);
    let after = console::snapshot();
    for (b, a) in before.iter().zip(after.iter()) {
        assert_eq!(*a, b.saturating_sub(1), "fade must decrement by exactly 1 (black stays black)");
    }
    fractal::fade(20);
    assert_eq!(console::nonzero(), 0, "fade 20 must erase everything to black");
}

#[test]
fn clipped_fractal_cannot_spill_into_neighbour_panels() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    console::reset();
    let (x0, y0, x1, y1) = (50i32, 300i32, 300i32, 600i32);
    fractal::draw_fractal_clipped("sierpinski", 175, 450, 180, 5, 9, x0, y0, x1, y1);
    let frame = console::snapshot();
    let width = 1264usize;
    let mut inside = 0usize;
    for y in 0..684i32 {
        for x in 0..1264i32 {
            let px = frame[(y * 1264 + x) as usize];
            if x >= x0 && x < x1 && y >= y0 && y < y1 {
                if px != 0 { inside += 1; }
            } else {
                assert_eq!(px, 0, "panel-local fractal spilled at ({x},{y})");
            }
        }
    }
    assert!(inside > 50, "clipped fractal drew nothing inside: {inside}");
    assert_eq!(frame.len(), width * 684);
}

#[test]
fn fractal_source_stays_pure() {
    let src = include_str!("../../src/fractal.rs");
    for banned in ["f32", "f64", "std::", "alloc", "rdtsc"] {
        assert!(!src.contains(banned), "fractal.rs contains banned token {:?}", banned);
    }
}
