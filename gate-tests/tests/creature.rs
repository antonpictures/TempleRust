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
    pub fn canvas_bottom_px() -> usize { 692 }
    pub fn blit_rect(_x: usize, _y: usize, w: usize, h: usize, src: &[u8], stride: usize) {
        BLIT_CALLS.fetch_add(1, Ordering::Relaxed);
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

#[path = "../../src/trig.rs"]
mod trig;

#[path = "../../src/creature.rs"]
mod creature;

static LOCK: Mutex<()> = Mutex::new(());
static _UNUSED: AtomicI32 = AtomicI32::new(0);

fn fresh(kind: &str) -> std::sync::MutexGuard<'static, ()> {
    let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    creature::exec("creature off");
    creature::exec("creature set kind=face hue=14 mood=curious growth=3 speed=4");
    creature::exec(&format!("creature set kind={}", kind));
    mouse::X.store(0, Ordering::Relaxed);
    mouse::Y.store(0, Ordering::Relaxed);
    jit::SCRATCH5.store(0, Ordering::Relaxed);
    jit::SCRATCH2.store(0, Ordering::Relaxed);
    console::reset();
    creature::exec("creature on");
    g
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
fn source_stays_pure() {
    let src = include_str!("../../src/creature.rs");
    for banned in ["f32", "f64", "rdtsc", "rtc::", "alloc", "std::", "host(7)"] {
        assert!(!src.contains(banned), "creature.rs contains banned token {:?}", banned);
    }
    assert!(src.contains("static mut CANVAS: [u8; W * H]"));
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
