//! PC speaker / 8254 PIT channel 2 — bare-metal square-wave tone path.
//!
//! This is a PC-speaker tone path (PIT mode 3 square wave), NOT a PCM/HDA
//! audio stack. Deterministic receipts are emitted on COM1.

use crate::serial;

const PIT_CH2: u16 = 0x42;
const PIT_CMD: u16 = 0x43;
const SPEAKER_PORT: u16 = 0x61;
const PIT_HZ: u32 = 1_193_182;

#[inline(always)]
unsafe fn outb(port: u16, v: u8) {
    serial::outb(port, v);
}

#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    serial::inb(port)
}

/// Program PIT channel 2 to square-wave at `hz`. `hz==0` silences.
pub fn snd(hz: u32) {
    unsafe {
        if hz < 20 {
            nosnd();
            return;
        }
        let mut div = PIT_HZ / hz;
        if div == 0 { div = 1; }
        if div > 0xFFFF { div = 0xFFFF; }
        // Channel 2, lobyte/hibyte, mode 3 (square wave), binary.
        outb(PIT_CMD, 0xB6);
        outb(PIT_CH2, (div & 0xFF) as u8);
        outb(PIT_CH2, ((div >> 8) & 0xFF) as u8);
        let gate = inb(SPEAKER_PORT);
        outb(SPEAKER_PORT, gate | 0x03);
    }
}

/// Disable PC speaker output (channel 2 gate off).
pub fn nosnd() {
    unsafe {
        let gate = inb(SPEAKER_PORT) & 0xFC;
        outb(SPEAKER_PORT, gate);
    }
}

/// Coarse busy delay. Not calibrated to wall-clock ms; sufficient for
/// deterministic "speaker was on" receipts under QEMU. `ms` is scaled by a
/// fixed spin count.
pub fn delay_ms(ms: u32) {
    // ~4000 pause iterations per ms is a coarse QEMU-era heuristic; the gate
    // only requires non-silence, not exact duration.
    let iters = (ms as u64).saturating_mul(4000);
    let mut i: u64 = 0;
    while i < iters {
        unsafe { core::arch::asm!("pause", options(nomem, nostack, preserves_flags)); }
        i += 1;
    }
}

/// Beep: set frequency, hold for `ms`, silence. Emits COM1 receipt.
pub fn beep(hz: u32, ms: u32) {
    serial::puts("[SND] beep hz=");
    serial::put_hex(hz as u64);
    serial::puts(" ms=");
    serial::put_hex(ms as u64);
    serial::puts("\r\n");
    snd(hz);
    delay_ms(ms);
    nosnd();
    serial::puts("[SND] off\r\n");
}

/// TempleOS-style GodSong: a small deterministic ascending/descending motif.
/// Frequencies are integer Hz; durations are coarse ms.
pub fn godsong() {
    // C4 D4 E4 G4 A4 G4 E4 D4 C4 - simple, deterministic, no floats.
    const NOTES: &[(u32, u32)] = &[
        (262, 120), (294, 120), (330, 120), (392, 120), (440, 180),
        (392, 120), (330, 120), (294, 120), (262, 240),
    ];
    serial::puts("[SND] godsong begin notes=");
    serial::put_hex(NOTES.len() as u64);
    serial::puts("\r\n");
    let mut i = 0usize;
    while i < NOTES.len() {
        let (hz, ms) = NOTES[i];
        snd(hz);
        delay_ms(ms);
        i += 1;
    }
    nosnd();
    serial::puts("[SND] godsong end\r\n");
}
