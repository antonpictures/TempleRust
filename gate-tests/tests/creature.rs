#![allow(dead_code)]
//! Living Creature gate: the ring-0 animator is deterministic, reacts to the
//! mouse, stays inside its backbuffer, and parses its control surface.
//!
//! `src/creature.rs` is a Ring-0 module, so this host crate supplies the small
//! kernel surface it touches (console blit, mouse, trig, scratch, serial).

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

pub mod console {
    use std::sync::atomic::{AtomicU32, Ordering};
    pub static BLIT_CALLS: AtomicU32 = AtomicU32::new(0);
    pub static BLIT_PIXELS: AtomicU32 = AtomicU32::new(0);
    pub static BLIT_HASH: AtomicU32 = AtomicU32::new(0xFFFF_FFFF);
    /// Lowest blitted row (y+h) since reset: proves head-only blits.
    pub static BLIT_MAX_Y: AtomicU32 = AtomicU32::new(0);
    pub fn canvas_bottom_px() -> usize { 692 }
    pub fn blit_rect(_x: usize, y: usize, w: usize, h: usize, src: &[u8], stride: usize) {
        BLIT_CALLS.fetch_add(1, Ordering::Relaxed);
        BLIT_MAX_Y.fetch_max((y + h) as u32, Ordering::Relaxed);
        let mut hash = BLIT_HASH.load(Ordering::Relaxed);
        for row in 0..h {
            for &b in &src[row * stride..row * stride + w] {
                hash ^= b as u32;
                hash = hash.wrapping_mul(16_777_619);
            }
        }
        BLIT_HASH.store(hash, Ordering::Relaxed);
        BLIT_PIXELS.fetch_add((w * h) as u32, Ordering::Relaxed);
    }
    pub fn reset() {
        BLIT_CALLS.store(0, Ordering::Relaxed);
        BLIT_PIXELS.store(0, Ordering::Relaxed);
        BLIT_HASH.store(0xFFFF_FFFF, Ordering::Relaxed);
        BLIT_MAX_Y.store(0, Ordering::Relaxed);
    }
}

pub mod mouse {
    use std::sync::atomic::{AtomicI32, Ordering};
    pub static X: AtomicI32 = AtomicI32::new(0);
    pub static Y: AtomicI32 = AtomicI32::new(0);
    pub fn pos() -> (i32, i32, u8) { (X.load(Ordering::Relaxed), Y.load(Ordering::Relaxed), 0) }
}

pub mod jit {
    use std::sync::atomic::{AtomicI64, Ordering};
    pub static SCRATCH5: AtomicI64 = AtomicI64::new(0);
    pub static SCRATCH2: AtomicI64 = AtomicI64::new(0);
    pub fn scratch_get(i: usize) -> i64 {
        match i {
            5 => SCRATCH5.load(Ordering::Relaxed),
            2 => SCRATCH2.load(Ordering::Relaxed),
            _ => 0,
        }
    }
}

pub mod serial {
    pub fn puts(_s: &str) {}
    pub fn put_hex(_v: u64) {}
}

pub mod stigmergy {
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    pub static FACE_ON: AtomicBool = AtomicBool::new(false);
    pub static FACE_X: AtomicI32 = AtomicI32::new(0);
    pub static FACE_Y: AtomicI32 = AtomicI32::new(0);
    pub static REPLY: AtomicBool = AtomicBool::new(false);
    pub fn face_pos() -> Option<(i32, i32)> {
        if FACE_ON.load(Ordering::Relaxed) {
            Some((FACE_X.load(Ordering::Relaxed), FACE_Y.load(Ordering::Relaxed)))
        } else {
            None
        }
    }
    pub fn reply_active() -> bool { REPLY.load(Ordering::Relaxed) }
}

pub mod shell {
    /// Gate tick source is frozen at 0: talk windows are measured from 0.
    pub fn tick_count() -> u64 { 0 }
}

#[path = "../../src/trig.rs"]
mod trig;

#[path = "../../src/creature.rs"]
mod creature;

static LOCK: Mutex<()> = Mutex::new(());
static _UNUSED: AtomicI32 = AtomicI32::new(0);

thread_local! {
    static FRESH_DEPTH: std::cell::Cell<u32> = std::cell::Cell::new(0);
}

/// Reentrant suite guard: nested `fresh()` calls on the same thread bump
/// the depth instead of re-locking the non-reentrant LOCK. (A double
/// `fresh()` without an intervening drop deadlocked the whole suite for
/// 22 minutes once — this shape can never hang again.) The real mutex is
/// released only when the outermost guard drops.
pub struct FreshGuard {
    held: Option<std::sync::MutexGuard<'static, ()>>,
}

impl Drop for FreshGuard {
    fn drop(&mut self) {
        FRESH_DEPTH.with(|d| {
            let n = d.get().saturating_sub(1);
            d.set(n);
            if n == 0 {
                drop(self.held.take());
            }
        });
    }
}

fn fresh(kind: &str) -> FreshGuard {
    let held = FRESH_DEPTH.with(|d| {
        if d.get() > 0 {
            d.set(d.get() + 1);
            None
        } else {
            d.set(1);
            Some(LOCK.lock().unwrap_or_else(|e| e.into_inner()))
        }
    });
    creature::exec("creature reset");
    creature::exec("creature set kind=face hue=14 mood=curious growth=3 speed=4");
    creature::exec(&format!("creature set kind={}", kind));
    mouse::X.store(0, Ordering::Relaxed);
    mouse::Y.store(0, Ordering::Relaxed);
    stigmergy::FACE_ON.store(false, Ordering::Relaxed);
    stigmergy::REPLY.store(false, Ordering::Relaxed);
    jit::SCRATCH5.store(0, Ordering::Relaxed);
    jit::SCRATCH2.store(0, Ordering::Relaxed);
    console::reset();
    creature::exec("creature on");
    FreshGuard { held }
}

fn run(n: usize) {
    for _ in 0..n { creature::tick(); }
}

#[test]
fn render_is_deterministic_per_kind() {
    for kind in ["face", "tunnel", "reef", "mandala"] {
        let g = fresh(kind);
        run(120);
        let a = console::BLIT_HASH.load(Ordering::Relaxed);
        drop(g);
        let _g = fresh(kind);
        run(120);
        let b = console::BLIT_HASH.load(Ordering::Relaxed);
        assert_eq!(a, b, "{} render drifted between identical runs", kind);
        assert!(console::BLIT_CALLS.load(Ordering::Relaxed) > 0, "{} never blitted", kind);
    }
}

#[test]
fn different_kinds_render_different_scenes() {
    let mut hashes = Vec::new();
    for kind in ["face", "tunnel", "reef", "mandala"] {
        let _g = fresh(kind);
        run(60);
        hashes.push(console::BLIT_HASH.load(Ordering::Relaxed));
    }
    for i in 0..hashes.len() {
        for j in i + 1..hashes.len() {
            assert_ne!(hashes[i], hashes[j], "scenes {} and {} render identically", i, j);
        }
    }
}

#[test]
fn blit_only_touches_the_dirty_rectangle() {
    let _g = fresh("face");
    run(10);
    console::reset();
    run(1); // every 2nd phase renders; run one more to be sure
    run(1);
    let px = console::BLIT_PIXELS.load(Ordering::Relaxed) as usize;
    // A face is a small part of the 1264x684 body: never a full-canvas copy.
    assert!(px > 0);
    assert!(px < creature::W * creature::H, "blit covered the whole canvas ({} px)", px);
}

#[test]
fn eyes_track_the_mouse_within_bounds() {
    let _g = fresh("face");
    mouse::X.store(8 + creature::W as i32 / 2 + 10_000, Ordering::Relaxed);
    mouse::Y.store(8 + creature::H as i32 / 2 + 10_000, Ordering::Relaxed);
    run(2);
    let (gx, gy) = creature::gaze();
    assert_eq!(gx, 44, "gaze x must clamp to the eye bound");
    assert_eq!(gy, 34, "gaze y must clamp to the eye bound");

    mouse::X.store(8 + creature::W as i32 / 2 - 10_000, Ordering::Relaxed);
    run(2);
    assert_eq!(creature::gaze().0, -44);
}

#[test]
fn set_parses_and_clamps_every_field() {
    let _g = fresh("face");
    creature::exec("creature set kind=mandala hue=99 mood=alert growth=0 speed=99");
    let (on, kind, hue, mood, growth, speed, _, _, _) = creature::state();
    assert!(on);
    assert_eq!(kind, creature::KIND_MANDALA);
    assert_eq!(hue, 15);
    assert_eq!(mood, 2);
    assert_eq!(growth, 1);
    assert_eq!(speed, 12);

    // Unknown keys or bad values change nothing.
    creature::exec("creature set kind=dragon hue=abc nope=1");
    let (_, kind, _, _, _, _, _, _, _) = creature::state();
    assert_eq!(kind, creature::KIND_MANDALA);
}

#[test]
fn off_stops_animating_and_on_resumes() {
    let _g = fresh("face");
    creature::exec("creature off");
    console::reset();
    run(30);
    assert_eq!(console::BLIT_CALLS.load(Ordering::Relaxed), 0, "off still draws");
    creature::exec("creature on");
    run(30);
    assert!(console::BLIT_CALLS.load(Ordering::Relaxed) > 0, "on does not draw");
}

#[test]
fn hear_widens_the_face_mouth() {
    // The mouth width is hear-driven; a louder room must change the render.
    let g = fresh("face");
    jit::SCRATCH5.store(0, Ordering::Relaxed);
    run(20);
    let quiet = console::BLIT_HASH.load(Ordering::Relaxed);
    drop(g);
    let _g = fresh("face");
    jit::SCRATCH5.store(90, Ordering::Relaxed);
    run(20);
    let loud = console::BLIT_HASH.load(Ordering::Relaxed);
    assert_ne!(quiet, loud, "HEAR does not change the face");
}

#[test]
fn wandering_face_blit_covers_previous_bounds() {
    // Regression (erase_old must not clear has_dirty, or blit_union would
    // blit only the NEW bounds and ghost the previous frame's edges).
    // The small face's mouth no longer extends past the sockets, so the
    // wander drift is what changes bounds between renders: when the
    // wander steps, the fixed blit covers the UNION (old bounds included),
    // which is strictly larger than any single frame's bounds. With the
    // bug every render blits exactly its own bounds (constant area).
    let _g = fresh("face");
    run(2); // first render: no previous frame, blit = own bounds
    let first_px = console::BLIT_PIXELS.load(Ordering::Relaxed) as usize;
    assert!(first_px > 0);
    let mut max_px = first_px;
    for _ in 0..40 {
        console::reset();
        run(2); // one render per 2 ticks
        let px = console::BLIT_PIXELS.load(Ordering::Relaxed) as usize;
        if px > max_px { max_px = px; }
    }
    assert!(max_px > first_px,
        "no render ever covered the previous bounds (first={} max={}) — erase/blit union broken",
        first_px, max_px);
}

#[test]
fn wander_stays_on_screen() {
    // Sway around the anchor: ±20 x / ±6 y (the tc head-band sway).
    for phase in (0u16..4000).step_by(37) {
        let (wx, wy) = creature::wander(phase);
        assert!(wx.abs() <= 20, "wander x {} out of range", wx);
        assert!(wy.abs() <= 6, "wander y {} out of range", wy);
    }
}

#[test]
fn body_all_renders_head_only() {
    // Even with a full-screen scene kind, BODY_ALL renders only the face in
    // the head band, so fractal/poker/draw layers below survive untouched.
    let _g = fresh("reef");
    assert!(creature::exec("creature body all"));
    assert_eq!(creature::body(), creature::BODY_ALL);
    console::BLIT_MAX_Y.store(0, Ordering::Relaxed);
    run(120);
    let max_y = console::BLIT_MAX_Y.load(Ordering::Relaxed);
    // The stub records framebuffer coords: creature canvas row r lands at
    // console row r+8, so the head band (console y 8..136, text band from
    // 144) allows blits down to 144. The face bottom is creature row 128
    // (mouth at cy+43+7 with cy<=78), i.e. console 136.
    assert!(max_y <= 144, "all-mode blits reached y={} (text band starts 144)", max_y);
    assert!(max_y > 0, "the head must still blit");
    // Contrast: the same kind without ALL paints into the body band.
    creature::exec("creature body fractal");
    console::BLIT_MAX_Y.store(0, Ordering::Relaxed);
    run(120);
    assert!(console::BLIT_MAX_Y.load(Ordering::Relaxed) > 136, "reef scene should reach the body band");
}

#[test]
fn body_is_its_own_field_defaulting_to_poker() {
    let _g = fresh("face");
    // `fresh()` resets, so this is the true boot default.
    assert_eq!(creature::body(), creature::BODY_POKER, "poker is the default body");
    assert!(creature::exec("creature body fractal"));
    assert_eq!(creature::body(), creature::BODY_FRACTAL);
    assert!(creature::exec("creature body draw"));
    assert_eq!(creature::body(), creature::BODY_DRAW);
    assert!(creature::exec("creature set body=poker"));
    assert_eq!(creature::body(), creature::BODY_POKER);
    // Mask combinations: fractal+poker is bits 0+1, all is 7.
    assert!(creature::exec("creature set body=fractal+poker"));
    assert_eq!(creature::body(), 3);
    assert!(creature::exec("creature body poker"));
    assert_eq!(creature::body(), creature::BODY_POKER);
    assert!(creature::exec("creature body bogus"), "unknown body is handled, not a crash");
    assert_eq!(creature::body(), creature::BODY_POKER, "bogus body leaves the field alone");
    // KIND stays the face style: changing body never changes kind.
    creature::exec("creature set kind=reef");
    let kind_before = creature::kind();
    creature::exec("creature body fractal");
    assert_eq!(creature::kind(), kind_before, "body switch must not touch kind");
}

#[test]
fn top_centre_anchor_is_default_and_stays_in_head_band() {
    let _g = fresh("face");
    assert_eq!(creature::anchor(), 4, "default anchor must be top-centre (tc)");
    // Anchor command round-trip (serial stub discards output; state is the proof).
    assert!(creature::exec("creature anchor br"));
    assert_eq!(creature::anchor(), 0);
    assert!(creature::exec("creature anchor tc"));
    assert_eq!(creature::anchor(), 4);
    // Visual extent at tc: socket top cy-19, mouth bottom cy+58 (cy+43 + max
    // talking height 15). Both must stay inside the head band y 8..136.
    for phase in (0u16..4000).step_by(53) {
        let (wx, wy) = creature::wander(phase);
        let (cx, cy) = creature::anchor_centre(4, wx, wy);
        assert!(cy - 19 >= 8, "phase {}: socket top {} above head band", phase, cy - 19);
        assert!(cy + 58 <= 136, "phase {}: mouth bottom {} below head band", phase, cy + 58);
        assert!((1054..=1094).contains(&cx), "phase {}: cx {} outside right-30% sway", phase, cx);
        assert!(cx > 884, "phase {}: cx {} left the right 30% of the canvas", phase, cx);
    }
    for &(wx, wy) in &[(20, 6), (-20, -6), (20, -6), (-20, 6)] {
        let (cx, cy) = creature::anchor_centre(4, wx, wy);
        assert!(cy - 19 >= 8 && cy + 58 <= 136, "extreme sway ({},{}) -> ({},{})", wx, wy, cx, cy);
    }
}

#[test]
fn anchor_keeps_face_out_of_central_canvas() {
    // bbox half-extent 62 must never enter the central 60% rect
    // (x 253..1011, y 137..547) for any anchor at any wander offset.
    for anchor in 0..=3u8 {
        for phase in (0u16..4000).step_by(53) {
            let (wx, wy) = creature::wander(phase);
            let (cx, cy) = creature::anchor_centre(anchor, wx, wy);
            let overlaps_x = cx + 62 > 253 && cx - 62 < 1011;
            let overlaps_y = cy + 62 > 137 && cy - 62 < 547;
            assert!(!(overlaps_x && overlaps_y),
                "anchor {} phase {} centre ({},{}) intrudes on central rect", anchor, phase, cx, cy);
            assert!(cx >= 62 && cx <= 1264 - 62 && cy >= 62 && cy <= 684 - 62);
        }
        // Extreme wander corners too.
        for &(wx, wy) in &[(20, 10), (-20, -10), (20, -10), (-20, 10)] {
            let (cx, cy) = creature::anchor_centre(anchor, wx, wy);
            let overlaps_x = cx + 62 > 253 && cx - 62 < 1011;
            let overlaps_y = cy + 62 > 137 && cy - 62 < 547;
            assert!(!(overlaps_x && overlaps_y), "anchor {} extreme wander ({},{})", anchor, wx, wy);
        }
    }
}

#[test]
fn face_colours_stay_in_range() {
    for hue in 0..=15u8 {
        for phase in (0u16..2000).step_by(29) {
            let (l, r, i, m) = creature::face_colours(hue, phase);
            for c in [l, r, i, m] {
                assert!((1..=15).contains(&c), "colour {} out of 1..=15 (hue {} phase {})", c, hue, phase);
            }
        }
    }
}

#[test]
fn canvas_provenance_and_fill_cap_present() {
    let shell = include_str!("../../src/shell.rs");
    assert!(shell.contains("[CANVAS] op="), "draw provenance logging missing");
    assert!(shell.contains("[FRACTAL] kind="), "fractal params dump missing");
    let gr = include_str!("../../src/gr/mod.rs");
    assert!(gr.contains("fill capped area=200000"), "flood fill cap missing");
}

#[test]
fn source_stays_pure() {
    let src = include_str!("../../src/creature.rs");
    for banned in ["f32", "f64", "rdtsc", "rtc::", "alloc", "std::", "host(7)"] {
        assert!(!src.contains(banned), "creature.rs contains banned token {:?}", banned);
    }
    assert!(src.contains("static mut CANVAS: [u8; W * H]"));
    // The creature is the screen: it starts on, and `creature off` stops it.
    assert!(src.contains("on: true"), "creature no longer starts on by default");
}

#[test]
fn motion_and_hear_steer_the_scenes() {
    // Tunnel speed follows room motion.
    let quiet = {
        let _g = fresh("tunnel");
        jit::SCRATCH2.store(0, Ordering::Relaxed);
        run(20);
        console::BLIT_HASH.load(Ordering::Relaxed)
    };
    let busy = {
        let _g = fresh("tunnel");
        jit::SCRATCH2.store(90, Ordering::Relaxed);
        run(20);
        console::BLIT_HASH.load(Ordering::Relaxed)
    };
    assert_ne!(quiet, busy, "motion does not steer the tunnel");

    // Reef growth follows HEAR.
    let hush = {
        let _g = fresh("reef");
        jit::SCRATCH5.store(0, Ordering::Relaxed);
        run(30);
        console::BLIT_HASH.load(Ordering::Relaxed)
    };
    let loud = {
        let _g = fresh("reef");
        jit::SCRATCH5.store(90, Ordering::Relaxed);
        run(30);
        console::BLIT_HASH.load(Ordering::Relaxed)
    };
    assert_ne!(hush, loud, "HEAR does not steer the reef");
}

#[test]
fn eyes_follow_the_real_face_when_the_mouse_rests() {
    let _g = fresh("face");
    stigmergy::FACE_ON.store(true, Ordering::Relaxed);
    // Real retina ranges: x 0..160, y 0..120, both top-down, centre (80,60).
    stigmergy::FACE_X.store(160, Ordering::Relaxed);
    stigmergy::FACE_Y.store(120, Ordering::Relaxed);
    // The mouse sits far left; while it moves it owns the gaze.
    mouse::X.store(8 + creature::W as i32 / 2 - 10_000, Ordering::Relaxed);
    mouse::Y.store(300, Ordering::Relaxed);
    run(2);
    assert_eq!(creature::gaze().0, -44, "moving mouse should own the gaze");
    // Rest the mouse: the face at the bottom-right takes over, eased in.
    run(200);
    assert_eq!(creature::gaze(), (44, 34), "face at the bottom-right should be followed");
    // Retina y is already top-down: a face at the top looks up.
    stigmergy::FACE_X.store(0, Ordering::Relaxed);
    stigmergy::FACE_Y.store(0, Ordering::Relaxed);
    run(200);
    assert_eq!(creature::gaze(), (-44, -34), "face at the top-left should look up-left");
    // Centre is neutral.
    stigmergy::FACE_X.store(80, Ordering::Relaxed);
    stigmergy::FACE_Y.store(60, Ordering::Relaxed);
    run(200);
    assert_eq!(creature::gaze(), (0, 0), "centred face should look straight ahead");
    // A mouse move takes the gaze back immediately.
    mouse::X.store(8 + creature::W as i32 / 2 + 10_000, Ordering::Relaxed);
    mouse::Y.store(8 + (creature::H as i32 / 2 - 40) + 10_000, Ordering::Relaxed);
    run(2);
    assert_eq!(creature::gaze(), (44, 34));
}

#[test]
fn gaze_eases_toward_the_target() {
    assert_eq!(creature::ease_toward(0, 44), 8);
    assert_eq!(creature::ease_toward(40, 44), 44);
    assert_eq!(creature::ease_toward(44, 0), 36);
    assert_eq!(creature::ease_toward(-2, 0), 0);
    assert_eq!(creature::ease_toward(7, 7), 7);
}

#[test]
fn saccade_is_small_and_moves() {
    let a = creature::saccade(0);
    assert!(a.0.abs() <= 2 && a.1.abs() <= 1, "saccade too large: {:?}", a);
    assert_ne!(creature::saccade(0), creature::saccade(45), "saccade never moves");
    assert_eq!(creature::saccade(0), creature::saccade(0), "saccade must be deterministic");
}

#[test]
fn talk_window_drives_mouth_deterministically_and_expires() {
    let _g = fresh("face");
    // Pure envelope: deterministic, varies with phase, inside face bounds.
    assert_eq!(creature::talk_mouth(10, 7), creature::talk_mouth(10, 7));
    let mut halves = std::collections::HashSet::new();
    for phase in (0u16..400).step_by(3) {
        let (half, height) = creature::talk_mouth(phase, 7);
        assert!((30..=50).contains(&half), "talk half-width {} out of 30..=50", half);
        assert!((4..=15).contains(&height), "talk height {} out of 4..=15", height);
        halves.insert(half);
    }
    assert!(halves.len() > 4, "talk envelope must move, only {} widths sampled", halves.len());
    // Expiry predicate: open strictly before the deadline, closed at/after.
    assert!(creature::talk_active(5, 10));
    assert!(!creature::talk_active(10, 10), "window must expire at its deadline");
    assert!(!creature::talk_active(11, 10));
    // The command surface: talk <ms> opens the window, talk 0 closes it.
    assert!(!creature::talking(), "fresh creature must not be talking");
    assert!(creature::exec("creature talk 1600"));
    assert!(creature::talking(), "talk 1600 must open the window");
    assert!(creature::exec("creature talk 0"));
    assert!(!creature::talking(), "talk 0 must expire immediately");
}

#[test]
fn reply_active_fallback_animates_mouth() {
    // Pure fallback envelope: gentle oscillation inside mouth bounds.
    let mut halves = std::collections::HashSet::new();
    for phase in (0u16..600).step_by(7) {
        let (half, height) = creature::reply_mouth(phase);
        assert!((15..=50).contains(&half), "reply half-width {} out of bounds", half);
        assert!((4..=12).contains(&height), "reply height {} out of bounds", height);
        halves.insert(half);
    }
    assert!(halves.len() > 3, "reply fallback must animate, only {} widths", halves.len());
    // Rendered: reply-active frames differ from idle and stay deterministic.
    let g = fresh("face");
    run(60);
    let idle = console::BLIT_HASH.load(Ordering::Relaxed);
    drop(g);
    let _g = fresh("face");
    stigmergy::REPLY.store(true, Ordering::Relaxed);
    run(60);
    let a = console::BLIT_HASH.load(Ordering::Relaxed);
    assert_ne!(a, idle, "reply-active fallback must change the mouth");
    drop(_g);
    let _g2 = fresh("face");
    stigmergy::REPLY.store(true, Ordering::Relaxed);
    run(60);
    assert_eq!(a, console::BLIT_HASH.load(Ordering::Relaxed), "fallback render must be deterministic");
}

#[test]
fn talk_code_is_pure_and_present() {
    let src = include_str!("../../src/creature.rs");
    for banned in ["f32", "f64", "alloc", "rdtsc"] {
        assert!(!src.contains(banned), "creature.rs must stay integer-only, found {:?}", banned);
    }
    for required in [
        "static mut TALK_UNTIL: u64 = 0;",
        "static mut TALK_SEED: u32 = 0;",
        "pub fn talk_mouth(phase: u16, seed: u32) -> (i32, i32)",
        "pub fn reply_mouth(phase: u16) -> (i32, i32)",
        "pub fn talk_active(now: u64, until: u64) -> bool",
        "strip_prefix(\"talk \")",
    ] {
        assert!(src.contains(required), "creature.rs missing talk surface {:?}", required);
    }
}

#[test]
fn gaze_breaks_contact_when_nobody_is_there() {
    let _g = fresh("face");
    stigmergy::FACE_ON.store(true, Ordering::Relaxed);
    stigmergy::FACE_X.store(160, Ordering::Relaxed);
    stigmergy::FACE_Y.store(60, Ordering::Relaxed);
    run(200);
    assert_eq!(creature::gaze().0, 44);
    // Face leaves and the mouse rests: look away (centre, slightly down).
    stigmergy::FACE_ON.store(false, Ordering::Relaxed);
    run(200);
    assert_eq!(creature::gaze(), (0, 8), "gaze should break contact, not freeze");
}
