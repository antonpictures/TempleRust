//! Computational Homeostasis Spec 1 — integer drives, no heap, no floats.
//!
//! Drives (0..=1000 milli-units): energy, safety, curiosity.
//! Deterministic tick update. All receipts on COM1.

use crate::serial;

pub const MAX: i32 = 1000;
pub const LOW_ENERGY: i32 = 200;
pub const LOW_CURIOSITY: i32 = 200;

#[derive(Clone, Copy)]
pub struct Drives {
    pub energy: i32,
    pub safety: i32,
    pub curiosity: i32,
    pub ticks: u64,
}

static mut D: Drives = Drives { energy: 800, safety: 800, curiosity: 700, ticks: 0 };

#[inline(always)]
fn clamp(v: i32) -> i32 { if v < 0 { 0 } else if v > MAX { MAX } else { v } }

pub fn snapshot() -> Drives { unsafe { D } }

pub fn reset() {
    unsafe { D = Drives { energy: 800, safety: 800, curiosity: 700, ticks: 0 }; }
    serial::puts("[HOMEOSTASIS] reset energy=800 safety=800 curiosity=700\r\n");
}

/// Deterministic one-tick update. Called at a low frequency from shell tick.
pub fn tick() {
    unsafe {
        D.ticks = D.ticks.wrapping_add(1);
        // Slow decay: every tick call drains a small fixed amount.
        D.energy = clamp(D.energy - 1);
        D.safety = clamp(D.safety - 1);
        // Curiosity slowly recovers when safe, decays when unsafe.
        if D.safety >= 400 { D.curiosity = clamp(D.curiosity + 1); }
        else { D.curiosity = clamp(D.curiosity - 1); }
    }
}

/// Advance N deterministic ticks (for tests/receipts).
pub fn tick_n(n: u32) {
    let mut i = 0u32;
    while i < n { tick(); i += 1; }
    emit_state("tick_n");
}

pub fn feed(amount: i32) {
    unsafe { D.energy = clamp(D.energy + amount); }
    emit_state("feed");
}

pub fn reassure(amount: i32) {
    unsafe { D.safety = clamp(D.safety + amount); }
    emit_state("reassure");
}

pub fn explore(amount: i32) {
    // Exploring spends energy, increases curiosity.
    unsafe {
        D.energy = clamp(D.energy - amount / 2);
        D.curiosity = clamp(D.curiosity + amount);
    }
    emit_state("explore");
}

pub fn poke(name: &str, value: i32) -> bool {
    unsafe {
        match name {
            "energy" => D.energy = clamp(value),
            "safety" => D.safety = clamp(value),
            "curiosity" => D.curiosity = clamp(value),
            _ => return false,
        }
    }
    emit_state("poke");
    true
}

pub fn low_energy() -> bool { unsafe { D.energy < LOW_ENERGY } }

pub fn emit_state(reason: &str) {
    let d = snapshot();
    serial::puts("[HOMEOSTASIS] reason="); serial::puts(reason);
    serial::puts(" energy="); serial::put_hex(d.energy as u64);
    serial::puts(" safety="); serial::put_hex(d.safety as u64);
    serial::puts(" curiosity="); serial::put_hex(d.curiosity as u64);
    serial::puts(" ticks="); serial::put_hex(d.ticks);
    if d.energy < LOW_ENERGY { serial::puts(" low_energy=1"); } else { serial::puts(" low_energy=0"); }
    serial::puts("\r\n");
}
