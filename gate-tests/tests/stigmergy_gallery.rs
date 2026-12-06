//! Kernel gallery regressions: multi-template matching, append/replace,
//! learning gates, index-0 immutability.
//!
//! `stigmergy.rs` is a Ring-0 module, so the host test crate supplies the
//! tiny kernel surface it references (serial/console/rtc/fly).

pub mod serial {
    pub fn puts(_s: &str) {}
    pub fn put_hex(_v: u64) {}
}
pub mod rtc {
    pub fn epoch() -> i64 { 0 }
    pub fn now_parts() -> (i64, i64, i64, i64, i64, i64) { (2026, 12, 6, 12, 0, 0) }
    pub fn report() {}
}
pub mod console {
    pub fn clear_canvas() {}
    pub fn plot(_x: isize, _y: isize, _c: u8) {}
    pub fn canvas_width() -> usize { 1280 }
    pub fn canvas_bottom_px() -> usize { 688 }
}
pub mod fly {
    pub fn tick() {}
    pub fn cmd(_s: &str) -> bool { false }
}

#[path = "../../src/stigmergy.rs"]
mod stigmergy;

use stigmergy::*;

fn vec32(first: i16) -> [i16; FACE_DIM] {
    let mut v = [0i16; FACE_DIM];
    for i in 0..FACE_DIM { v[i] = first + i as i16; }
    v
}

#[test]
fn best_template_wins_inside_a_slot() {
    let mut slots = [EMPTY_SLOT; MAX_SLOTS];
    slots[0].enrolled = 1;
    append_template(&mut slots[0], &vec32(0), true);
    append_template(&mut slots[0], &vec32(100), true);
    assert_eq!(template_count(&slots[0], true), 2);

    // Probe nearest template 1 must win, not the older template 0.
    let probe = vec32(105);
    let (slot, d1, _d2) = gallery_best(&slots, &probe, true);
    assert_eq!(slot, 0);
    assert_eq!(d1, 5 * FACE_DIM as i32);
}

#[test]
fn d2_is_runner_up_slot_not_template() {
    let mut slots = [EMPTY_SLOT; MAX_SLOTS];
    slots[0].enrolled = 1;
    slots[0].face_n = 2;
    for i in 0..FACE_DIM { slots[0].face[0][i] = 0; slots[0].face[1][i] = 400; }
    slots[1].enrolled = 1;
    slots[1].face_n = 1;
    for i in 0..FACE_DIM { slots[1].face[0][i] = 200; }

    let probe = [400i16; FACE_DIM];
    let (slot, d1, d2) = gallery_best(&slots, &probe, true);
    assert_eq!(slot, 0);
    assert_eq!(d1, 0); // template 1 exact
    // Runner-up is slot 1 (200 away per dim), not slot 0's other template.
    assert_eq!(d2, 200 * FACE_DIM as i32);
}

#[test]
fn enroll_appends_and_never_overwrites_index_zero() {
    let mut s = EMPTY_SLOT;
    append_template(&mut s, &vec32(0), true);
    assert_eq!(s.face_n, 1);
    let original = s.face[0];

    for k in 1..FACE_TEMPLATES {
        assert!(append_template(&mut s, &vec32((k * 60) as i16), true));
    }
    assert_eq!(s.face_n as usize, FACE_TEMPLATES);

    // Full gallery: replacement happens in 1..n, index 0 is untouched.
    assert!(append_template(&mut s, &vec32(500), true));
    assert_eq!(s.face_n as usize, FACE_TEMPLATES);
    assert_eq!(s.face[0], original);
}

#[test]
fn full_gallery_replaces_most_redundant_not_index_zero() {
    let mut s = EMPTY_SLOT;
    append_template(&mut s, &vec32(0), true);
    // Six near-duplicates plus one rare pose (a side profile).
    for _ in 0..6 {
        append_template(&mut s, &vec32(100), true);
    }
    let outlier = vec32(300);
    append_template(&mut s, &outlier, true);
    let original = s.face[0];

    append_template(&mut s, &vec32(500), true);
    assert_eq!(s.face[0], original);
    // A duplicate was evicted; the rare pose survived.
    assert!((1..FACE_TEMPLATES).any(|i| s.face[i] == outlier));
    assert!((1..FACE_TEMPLATES).any(|i| s.face[i] == vec32(500)));
    let dup_count = (1..FACE_TEMPLATES).filter(|&i| s.face[i] == vec32(100)).count();
    assert_eq!(dup_count, 5);
}

#[test]
fn voice_can_append_novel_template() {
    let mut s = EMPTY_SLOT;
    let mut v0 = [0i16; VOICE_DIM];
    for i in 0..VOICE_DIM { v0[i] = i as i16; }
    append_template(&mut s, &v0, false);
    // 150 is inside LEARN_DIST_VOICE (250) but outside the 90 EMA band:
    // this must append, not EMA, and must not hit the index-0 reject.
    let mut probe = v0;
    probe[0] += 150;
    assert!(learn_into(&mut s, &probe, false, 1));
    assert_eq!(s.voice_n, 2);
}

#[test]
fn learning_gate_rejects_far_frames() {
    // d1 = 1500 is beyond LEARN_DIST_FACE.
    assert!(!learn_allowed(0, 1500, i32::MAX, true, 0, 100, true));
    // Ambiguous margin.
    assert!(!learn_allowed(0, 800, 1000, true, 0, 100, true));
    // Rate limit.
    assert!(!learn_allowed(0, 800, i32::MAX, true, 100, 110, true));
    // Confident frame passes.
    assert!(learn_allowed(0, 800, 1200, true, 0, 100, true));
}

#[test]
fn learning_requires_owner_lock() {
    // Even a perfect frame must not learn while unlocked.
    assert!(!learn_allowed(0, 400, i32::MAX, false, 0, 100, true));
    assert!(!learn_allowed(0, 100, i32::MAX, false, 0, 100, false));
    // Friends never self-update.
    assert!(!learn_allowed(1, 100, i32::MAX, true, 0, 100, true));
}

#[test]
fn learning_never_touches_index_zero() {
    let mut s = EMPTY_SLOT;
    append_template(&mut s, &vec32(0), true);
    append_template(&mut s, &vec32(50), true);
    let original = s.face[0];

    let mut probe = vec32(50);
    probe[0] += 300;
    let before = s.face[1];
    for tick in 0..100u64 {
        learn_into(&mut s, &probe, true, tick);
    }
    assert_eq!(s.face[0], original, "original enrollment must be immutable");
    // The learned template moved toward the recurring probe.
    assert_ne!(s.face[1], before);
}
