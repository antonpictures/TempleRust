//! CYCLES determinism gate.
//!
//! Proves the simulation is pure: same seed + same input bytes = same state
//! CRC, a rewind replays to the identical state, and the sources contain no
//! wall clock, no floating point, no heap.

pub mod console {
    pub fn clear_canvas() {}
    pub fn plot(_x: isize, _y: isize, _c: u8) {}
    pub fn puts(_s: &str) {}
}
pub mod idt {
    pub static FRAME_TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
}
pub mod keyboard {
    pub fn poll_char() -> Option<u8> { None }
}
pub mod serial {
    pub fn puts(_s: &str) {}
    pub fn put_hex(_v: u64) {}
}

#[path = "../../src/trig.rs"]
mod trig;
#[path = "../../src/cycles.rs"]
mod cycles;

const SEED: u64 = 0x00C0_FFEE_1234_5678;
const BOTS: usize = 2;
const TICKS: usize = 600;
/// Filled from the first deterministic run; any drift is a real regression.
const GOLDEN_CRC: u32 = 0x548a_4c1c;

/// Scripted input: a fixed pattern of turns and boosts, identical every run.
fn script(i: usize) -> u8 {
    let mut v = 0u8;
    if (i / 24) % 5 == 0 { v |= cycles::IN_RIGHT; }
    if (i / 37) % 4 == 0 { v |= cycles::IN_LEFT; }
    if i % 97 == 0 { v |= cycles::IN_BOOST; }
    v
}

fn run(ticks: usize) -> u32 {
    let mut s = cycles::reset(SEED, BOTS);
    for i in 0..ticks {
        cycles::step(&mut s, script(i));
    }
    cycles::state_crc(&s)
}

#[test]
fn fixed_seed_scripted_input_is_stable() {
    let a = run(TICKS);
    let b = run(TICKS);
    assert_eq!(a, b, "two runs of the same script diverged");
    assert_eq!(a, GOLDEN_CRC, "golden CRC drifted: got 0x{:08x}", a);
}

#[test]
fn rewind_thirty_replays_to_identical_state() {
    let mut s = cycles::reset(SEED, BOTS);
    let mut ring = [cycles::EMPTY_STATE; cycles::SNAP_RING];
    let mut pos = 0usize;
    let mut len = 0usize;
    for i in 0..TICKS {
        cycles::step(&mut s, script(i));
        ring[pos] = s;
        pos = (pos + 1) % cycles::SNAP_RING;
        if len < cycles::SNAP_RING { len += 1; }
    }
    let full = cycles::state_crc(&s);

    // Restore the snapshot 30 ticks back, then replay the same 30 inputs.
    let back = 30usize;
    assert!(len >= back);
    let idx = (pos + cycles::SNAP_RING - back - 1) % cycles::SNAP_RING;
    let mut r = ring[idx];
    for i in (TICKS - back)..TICKS {
        cycles::step(&mut r, script(i));
    }
    assert_eq!(cycles::state_crc(&r), full, "rewind+replay diverged from the uninterrupted run");
}

#[test]
fn rules_hash_is_stable() {
    let s = cycles::reset(SEED, BOTS);
    assert_eq!(cycles::rules_hash(&s.rules), cycles::rules_hash(&cycles::DEFAULT_RULES));
}

#[test]
fn sources_stay_pure() {
    let banned = ["f32", "f64", "rdtsc", "rtc::", "alloc", "std::", "host(7)"];
    for (name, src) in [
        ("cycles.rs", include_str!("../../src/cycles.rs")),
        ("replay.rs", include_str!("../../src/replay.rs")),
    ] {
        for b in banned {
            assert!(!src.contains(b), "{} contains banned token {:?}", name, b);
        }
    }
}
