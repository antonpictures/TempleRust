#![allow(dead_code)]
//! Fly waypoint executor: build a plan, fly it, arrive in order.
//!
//! `src/fly.rs` is a Ring-0 module, so this host crate supplies the kernel
//! surface it touches (console/serial/stigmergy/paint/idt/shell). The fly is a
//! process-wide static, so every test takes the same lock instead of racing.

use std::sync::Mutex;

pub mod console {
    pub fn peek(_x: isize, _y: isize) -> u8 { 0 }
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
