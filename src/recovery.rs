//! Crash flight recorder stored in CMOS/RTC NVRAM (survives warm reset).
//! 16 bytes at NVRAM offsets 0x80..0x8F.
//! Layout: [0]=magic 0xA5, [1]=state (0=CLEAN,1=EXECUTING_JIT),
//! [2]=slot index, [3]=fault vector, [4..12]=source hash prefix, [12..16]=reserved.

use core::arch::asm;

const CMOS_INDEX_PORT: u16 = 0x70;
const CMOS_DATA_PORT: u16 = 0x71;
const BASE: u8 = 0x40; // RTC NVRAM general-purpose area (bit 7 of index = NMI mask)
const MAGIC: u8 = 0xA5;

#[inline(always)]
unsafe fn read_cmos(off: u8) -> u8 {
    crate::serial::outb(CMOS_INDEX_PORT, off);
    crate::serial::inb(CMOS_DATA_PORT)
}

#[inline(always)]
unsafe fn write_cmos(off: u8, val: u8) {
    crate::serial::outb(CMOS_INDEX_PORT, off);
    crate::serial::outb(CMOS_DATA_PORT, val);
}

/// Raw 16-byte snapshot.
pub fn read_all() -> [u8; 16] {
    let mut b = [0u8; 16];
    unsafe {
        for i in 0..16 {
            b[i] = read_cmos(BASE + i as u8);
        }
    }
    b
}

/// Mark that a JIT slot is about to execute.
pub fn mark_executing(slot: u8, hash: &[u8; 8]) {
    unsafe {
        write_cmos(BASE, MAGIC);
        write_cmos(BASE + 1, 0);
        write_cmos(BASE + 2, if slot == 0 { 1 } else { slot });
        write_cmos(BASE + 3, 0);
        for i in 0..8 {
            write_cmos(BASE + 4 + i as u8, hash[i]);
        }
    }
}

/// Mark clean after a successful frame.
pub fn mark_clean() {
    unsafe {
        write_cmos(BASE + 2, 0);
        write_cmos(BASE + 3, 0);
    }
}

/// Record a fault vector (called from IDT handler).
pub fn record_fault(vec: u8) {
    unsafe {
        write_cmos(BASE, MAGIC);
        write_cmos(BASE + 3, vec);
    }
}

/// Clear the recorder entirely.
pub fn clear() {
    unsafe {
        for i in 0..16 {
            write_cmos(BASE + i as u8, 0);
        }
    }
}

/// Returns (slot, fault_vector, hash_prefix) if a crash was recorded.
pub fn check_recovery() -> Option<(u8, u8, [u8; 8])> {
    let b = read_all();
    if b[0] != MAGIC || b[2] == 0 { return None; }
    let mut h = [0u8; 8];
    h.copy_from_slice(&b[4..12]);
    Some((b[2], b[3], h))
}

/// Hex of the 8-byte hash prefix.
pub fn hex8(h: &[u8; 8]) -> [u8; 16] {
    let tbl = b"0123456789abcdef";
    let mut out = [0u8; 16];
    for i in 0..8 {
        out[i * 2] = tbl[(h[i] >> 4) as usize];
        out[i * 2 + 1] = tbl[(h[i] & 15) as usize];
    }
    out
}
