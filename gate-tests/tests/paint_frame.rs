//! Paint mode (functional) + TSC frame / fly reply regressions.
//! `src/paint.rs` is included verbatim against tiny mock console + mouse
//! modules, so the real drawing and undo code is exercised, not re-implemented.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

mod console {
    const W: usize = 1280;
    const H: usize = 720;
    static mut FB: [u8; W * H] = [0; W * H];

    fn idx(x: isize, y: isize) -> Option<usize> {
        if x >= 8 && y >= 8 && x < (W as isize - 8) && y < (H as isize - 8) {
            Some(y as usize * W + x as usize)
        } else {
            None
        }
    }
    pub fn plot(x: isize, y: isize, c: u8) {
        unsafe {
            if let Some(i) = idx(x, y) { FB[i] = c; }
        }
    }
    pub fn peek(x: isize, y: isize) -> u8 {
        unsafe { idx(x, y).map(|i| FB[i]).unwrap_or(0) }
    }
    pub fn clear_canvas() {
        unsafe {
            let mut i = 0;
            while i < FB.len() { FB[i] = 0; i += 1; }
        }
    }
}

mod mouse {
    static mut X: i32 = 640;
    static mut Y: i32 = 350;
    static mut B: u8 = 0;
    pub fn pos() -> (i32, i32, u8) { unsafe { (X, Y, B) } }
    pub fn set(x: i32, y: i32, b: u8) { unsafe { X = x; Y = y; B = b; } }
}

mod paint_under_test {
    include!("../../src/paint.rs");
}
use paint_under_test::*;

#[test]
fn circle_drag_draws_and_undo_restores_pixels() {
    let _g = TEST_LOCK.lock().unwrap();
    reset_for_test();
    console::clear_canvas();
    assert!(exec("paint on"));
    assert!(exec("paint tool circle"));
    assert!(exec("paint color 10"));
    assert!(exec("paint size 2"));
    let before = console::peek(140, 100);

    mouse::set(100, 100, 1);
    tick();
    mouse::set(140, 100, 1);
    tick();
    mouse::set(140, 100, 0);
    tick();

    assert_eq!(console::peek(140, 100), 10, "drag did not paint the circle edge");
    assert_eq!(undo_depth(), 1);
    assert!(undo());
    assert_eq!(console::peek(140, 100), before, "undo did not restore the pixel");
    assert_eq!(undo_depth(), 0);
    set_active(false);
}

#[test]
fn brush_drag_and_fill_are_undoable() {
    let _g = TEST_LOCK.lock().unwrap();
    reset_for_test();
    console::clear_canvas();
    assert!(exec("paint on"));
    assert!(exec("paint tool brush"));
    assert!(exec("paint color 12"));
    assert!(exec("paint size 3"));
    let before = console::peek(200, 200);
    mouse::set(200, 200, 1);
    tick();
    mouse::set(240, 200, 1);
    tick();
    mouse::set(240, 200, 0);
    tick();
    assert_eq!(console::peek(220, 200), 12, "brush drag left a gap");
    assert!(undo());
    assert_eq!(console::peek(220, 200), before);

    assert!(exec("paint tool fill"));
    assert!(exec("paint color 7"));
    let b2 = console::peek(300, 300);
    mouse::set(300, 300, 1);
    tick();
    mouse::set(300, 300, 0);
    tick();
    assert_eq!(console::peek(300, 300), 7, "fill did not paint the seed");
    assert!(undo());
    assert_eq!(console::peek(300, 300), b2);
    set_active(false);
}

#[test]
fn eraser_uses_black_and_arrows_move_the_cursor() {
    let _g = TEST_LOCK.lock().unwrap();
    reset_for_test();
    console::clear_canvas();
    assert!(exec("paint on"));
    assert!(exec("paint tool erase"));
    assert!(exec("paint color 15"));
    mouse::set(400, 400, 1);
    tick();
    mouse::set(400, 400, 0);
    tick();
    assert_eq!(console::peek(400, 400), 0, "erase must paint black");
    assert!(undo());

    let (x, y, _) = pos();
    assert!(key(0x14, true), "right arrow should be consumed in paint mode");
    let (x2, y2, _) = pos();
    assert!(x2 > x || x2 == X_MAX, "right arrow did not move the cursor");
    assert_eq!(y2, y);
    assert!(!key(b'p', true), "printable chars must reach the shell");
    set_active(false);
}

#[test]
fn tsc_fallback_drives_frames_without_irq0() {
    let shell = fs::read_to_string(repo_root().join("src/shell.rs")).unwrap();
    assert!(shell.contains("calibrate_tsc_frame"), "no PIT-ch2 TSC calibration");
    assert!(shell.contains("TSC_PER_FRAME"), "no calibrated frame period");
    assert!(shell.contains("let d = now.wrapping_sub(unsafe { TSC_LAST });"), "no TSC fallback delta");
    assert!(shell.contains("crate::paint::tick();"), "frame loop does not drive paint mode");
    assert!(shell.contains("SIM_FRAMES.fetch_add"), "TSC frames not counted for status");
    assert!(!shell.contains("% 2000 != 0"), "old sparse fallback still present");
    assert!(shell.contains("cmd if cmd.starts_with(\"paint\")"), "paint commands not routed");
    assert!(shell.contains("if cmd == \"paint save\""), "paint save hex dump missing");
}

#[test]
fn fly_keeps_moving_during_a_reply() {
    let fly = fs::read_to_string(repo_root().join("src/fly.rs")).unwrap();
    assert!(
        !fly.contains("reply_active() { erase_footprint(); return; }"),
        "tick_once still freezes on reply_active"
    );
    assert!(fly.contains("let reply = crate::stigmergy::reply_active();"));
    assert!(fly.contains("if WAS_REPLY && !reply { erase_footprint(); }"));
    assert!(fly.contains("if !F.ink_on && !reply { erase_footprint(); }"));
    assert!(fly.contains("crate::paint::set_color(c)"), "ink color not unified with paint");
    assert!(fly.contains("crate::paint::set_size(b)"), "ink brush not unified with paint");
    assert!(fly.contains("fn frame_count()"), "status does not report TSC-driven frames");
    assert!(fly.contains("const X_MAX: i32 = 1272;"), "fly still clamped to the old pane");
}

#[test]
fn keyboard_exposes_arrows_to_paint_mode() {
    let kb = fs::read_to_string(repo_root().join("src/keyboard.rs")).unwrap();
    for (sc, byte) in [(0x48u32, 0x11u32), (0x50, 0x12), (0x4B, 0x13), (0x4D, 0x14)] {
        assert!(
            kb.contains(&format!("0x{:02X} => return Some(0x{:02X})", sc, byte)),
            "arrow scancode {:#X} missing",
            sc
        );
    }
}
