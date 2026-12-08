#![allow(dead_code)]
//! Fly waypoint executor: build a plan, fly it, arrive in order.
//!
//! `src/fly.rs` is a Ring-0 module, so this host crate supplies the kernel
//! surface it touches (console/serial/stigmergy/paint/idt/shell). The fly is a
//! process-wide static, so every test takes the same lock instead of racing.

use std::sync::Mutex;

pub mod console {
    pub const BODY_BAND_Y0: usize = 308;
    pub const BODY_BAND_Y1: usize = 676;
    /// Host-controlled pixel value: tests change the view between ticks.
    pub static PIX: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
    pub fn peek(_x: isize, _y: isize) -> u8 { PIX.load(core::sync::atomic::Ordering::Relaxed) }
    pub fn plot(_x: isize, _y: isize, _c: u8) {}
    pub fn left_canvas_crc32() -> u32 { 0 }
}
pub mod serial {
    pub fn puts(_s: &str) {}
    pub fn put_hex(_v: u64) {}
    pub fn tx_count() -> u32 { 0 }
    pub fn rx_count() -> u32 { 0 }
}
pub mod stigmergy {
    pub fn reply_active() -> bool { false }
    pub fn grid_w() -> usize { 16 }
    pub fn grid_h() -> usize { 16 }
    pub fn field_at(_x: usize, _y: usize, _c: usize) -> i32 { 0 }
}
pub mod paint {
    pub fn set_size(_s: u8) {}
    pub fn set_color(_c: u8) {}
}
pub mod idt {
    pub static FRAME_TICK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
}
pub mod shell {
    pub fn sim_frames() -> u64 { 0 }
}
pub mod creature {
    pub const BODY_ALL: u8 = 3;
    /// Gate tests never run in all mode.
    pub fn body() -> u8 { 0 }
}

#[path = "../../src/fly.rs"]
mod fly;

static LOCK: Mutex<()> = Mutex::new(());

fn fresh() -> std::sync::MutexGuard<'static, ()> {
    let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    fly::cmd("fly seed 1");
    fly::cmd("fly on");
    g
}

#[test]
fn plan_builds_from_shapes_within_the_ring() {
    let _g = fresh();
    fly::cmd("fly path clear");
    fly::cmd("fly path add 100 120");
    fly::cmd("fly path add 300 120");
    assert_eq!(fly::path_state(), (false, 2, 0, false));
    assert_eq!(fly::path_point(0), Some((100, 120)));
    assert_eq!(fly::path_point(1), Some((300, 120)));
    assert_eq!(fly::path_point(2), None);

    // A circle appends exactly 16 points, starting east and going clockwise.
    fly::cmd("fly path circle 640 350 100");
    let (_, len, _, _) = fly::path_state();
    assert_eq!(len, 2 + 16);
    assert_eq!(fly::path_point(2), Some((740, 350)));
    assert_eq!(fly::path_point(6), Some((640, 450)));

    // A rect appends its four corners plus the closing point.
    fly::cmd("fly path rect 100 100 50 40");
    let (_, len, _, _) = fly::path_state();
    assert_eq!(len, 2 + 16 + 5);
    assert_eq!(fly::path_point(len as usize - 5), Some((100, 100)));
    assert_eq!(fly::path_point(len as usize - 1), Some((100, 100)));

    // The ring is fixed at 32: fill it, then later points are refused.
    while fly::path_state().1 < 32 {
        fly::cmd("fly path add 900 900");
    }
    assert_eq!(fly::path_state().1, 32);
    fly::cmd("fly path add 901 901");
    assert_eq!(fly::path_state().1, 32);
}

#[test]
fn plan_is_clamped_to_the_canvas() {
    let _g = fresh();
    fly::cmd("fly path clear");
    fly::cmd("fly path add -500 5000");
    assert_eq!(fly::path_point(0), Some((12, 700)));
}

#[test]
fn start_flies_the_plan_and_stops_on_arrival() {
    let _g = fresh();
    fly::cmd("fly path clear");
    // The fly starts at (400,300); these are short hops.
    fly::cmd("fly path add 430 300");
    fly::cmd("fly path add 460 300");
    fly::cmd("fly path start");
    assert_eq!(fly::path_state().0, true);

    fly::tick_n(4000);
    let (on, len, idx, _) = fly::path_state();
    assert!(!on, "plan should finish");
    assert_eq!(len, 2);
    assert_eq!(idx, 2);
    let (x, y) = fly::pos();
    assert!((x - 460).abs() <= 14 && (y - 300).abs() <= 14, "ended at {},{} not near the last waypoint", x, y);
}

#[test]
fn loop_wraps_and_keeps_flying() {
    let _g = fresh();
    fly::cmd("fly path clear");
    fly::cmd("fly path add 430 300");
    fly::cmd("fly path loop on");
    fly::cmd("fly path start");
    fly::tick_n(4000);
    let (on, _, _, _) = fly::path_state();
    assert!(on, "looping plan must stay active");
}

#[test]
fn manual_target_takes_the_stick_back() {
    let _g = fresh();
    fly::cmd("fly path clear");
    fly::cmd("fly path add 430 300");
    fly::cmd("fly path start");
    assert!(fly::path_state().0);
    fly::cmd("fly target 100 100");
    assert!(!fly::path_state().0, "manual target should cancel the plan");
    assert_eq!(fly::path_state().1, 1, "cancel keeps the plan for a later start");
}

#[test]
fn clear_and_seed_reset_the_plan() {
    let _g = fresh();
    fly::cmd("fly path clear");
    fly::cmd("fly path add 430 300");
    fly::cmd("fly path start");
    fly::cmd("fly path clear");
    assert_eq!(fly::path_state(), (false, 0, 0, false));

    fly::cmd("fly path add 500 300");
    fly::cmd("fly path loop on");
    fly::cmd("fly seed 7");
    assert_eq!(fly::path_state(), (false, 0, 0, false));
}

#[test]
fn start_on_an_empty_plan_is_refused() {
    let _g = fresh();
    fly::cmd("fly path clear");
    fly::cmd("fly path start");
    assert!(!fly::path_state().0);
}

#[test]
fn waypoints_are_bounded_static_storage() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../src/fly.rs")).unwrap();
    assert!(src.contains("const MAX_WAYPOINTS: usize = 32;"));
    assert!(src.contains("wp: [[i32; 2]; MAX_WAYPOINTS]"));
    for banned in ["Vec<", "Box<", "alloc::", "f32", "f64"] {
        assert!(!src.contains(banned), "fly.rs contains banned token {:?}", banned);
    }
}

// ---- Interoception: variables, not adjectives -------------------------------

#[test]
fn novelty_gain_halves_with_familiarity() {
    assert_eq!(fly::novelty_gain(0), 8);
    assert_eq!(fly::novelty_gain(1), 4);
    assert_eq!(fly::novelty_gain(3), 4);
    assert_eq!(fly::novelty_gain(4), 2);
    assert_eq!(fly::novelty_gain(7), 2);
    assert_eq!(fly::novelty_gain(8), 1);
    assert_eq!(fly::novelty_gain(1000), 1);
}

#[test]
fn novelty_habituates_to_zero_on_a_repeated_view() {
    let _g = fresh();
    console::PIX.store(0, std::sync::atomic::Ordering::Relaxed);
    fly::cmd("fly tick 1");
    let after_one = fly::interoception().2;
    assert!(after_one > 0, "a first look should earn novelty, got {}", after_one);

    fly::cmd("fly tick 64");
    let after_many = fly::interoception().2;
    assert_eq!(after_many, 0, "a repeated view must habituate, got {}", after_many);
    assert!(after_many < after_one);
}

#[test]
fn novelty_returns_when_the_view_changes() {
    let _g = fresh();
    console::PIX.store(0, std::sync::atomic::Ordering::Relaxed);
    fly::cmd("fly tick 64");
    assert_eq!(fly::interoception().2, 0, "baseline view must be habituated");

    // A different view is a different patch hash: the response must return,
    // which is what makes this a sensor and not a counter.
    console::PIX.store(9, std::sync::atomic::Ordering::Relaxed);
    fly::cmd("fly tick 1");
    assert!(fly::interoception().2 > 0, "a changed view must earn novelty again");
}

#[test]
fn fear_integrates_real_signals_and_decays() {
    // Quiet, rested body away from walls: nothing to fear, decay floors at zero.
    assert_eq!(fly::fear_step(0, 0, 0, 1000, 0), 0);
    // Sudden canvas motion alone raises fear.
    assert!(fly::fear_step(0, 200, 0, 1000, 0) > 0);
    // Serial bursts, depletion and a wall each add to it.
    assert!(fly::fear_step(0, 200, 100, 100, 20) > fly::fear_step(0, 200, 0, 1000, 0));
    // Bounded, never negative.
    assert_eq!(fly::fear_step(250, 200, 100, 100, 20), 255);
    assert_eq!(fly::fear_step(1, 0, 0, 1000, 0), 0);
}

#[test]
fn energy_depletes_on_dart_and_recovers_on_rest() {
    assert_eq!(fly::energy_step(1000, 3), 990, "a dart must cost");
    assert_eq!(fly::energy_step(1000, 5), 1002, "rest must recover");
    assert_eq!(fly::energy_step(1000, 0), 1000, "forward is free");
    assert_eq!(fly::energy_step(1000, 4), 1000, "wingbeat is free");
    // Bounded both ways.
    assert_eq!(fly::energy_step(5, 3), 0);
    assert_eq!(fly::energy_step(1199, 5), 1200);
}

#[test]
fn energy_stays_bounded_live() {
    let _g = fresh();
    fly::cmd("fly tick 2000");
    let (energy, fear, novelty) = fly::interoception();
    assert!((0..=1200).contains(&energy), "energy out of bounds: {}", energy);
    assert!((0..=255).contains(&fear));
    assert!((0..=255).contains(&novelty));
}

#[test]
fn interoception_is_logged_as_numbers_not_narrated() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../src/fly.rs")).unwrap();
    for required in ["pub fn interoception", "pub fn novelty_gain", "pub fn fear_step", "fear=", "novelty="] {
        assert!(src.contains(required), "fly.rs missing interoception receipt {:?}", required);
    }
    for adjective_claim in ["I feel", "i feel", "my soul", "I am conscious"] {
        assert!(!src.contains(adjective_claim), "fly.rs narrates a feeling: {:?}", adjective_claim);
    }
}
