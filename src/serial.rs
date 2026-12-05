//! COM1 serial logger — the ring-0 black box.
//! QEMU wiring: `-serial mon:stdio` (or `-serial unix:/tmp/temple-com1.sock,server,nowait`).

use core::arch::asm;
use core::fmt::{self, Write};

pub const COM1: u16 = 0x3F8;
const LSR: u16 = COM1 + 5;
const THR_EMPTY: u8 = 1 << 5;

#[inline(always)]
pub unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", out("al") value, in("dx") port, options(nostack, preserves_flags));
    value
}

/// 115200 8N1, no interrupts, FIFO off. Safe to call more than once.
pub fn init() {
    unsafe {
        outb(COM1 + 1, 0x00); // disable interrupts
        outb(COM1 + 3, 0x80); // DLAB on
        outb(COM1 + 0, 0x01); // divisor low  -> 115200 (115200 baud @ 1.8432MHz)
        outb(COM1 + 1, 0x00); // divisor high
        outb(COM1 + 3, 0x03); // 8 bits, 1 stop, no parity
        outb(COM1 + 2, 0xC7); // FIFO enabled, clear
        outb(COM1 + 4, 0x0B); // DTR + RTS, out2
    }
}

static mut SERIAL_TX_BYTES: u32 = 0;
static mut SERIAL_RX_BYTES: u32 = 0;

pub fn put_byte(byte: u8) {
    unsafe {
        while inb(LSR) & THR_EMPTY == 0 {
            core::hint::spin_loop();
        }
        outb(COM1, byte);
        SERIAL_TX_BYTES = SERIAL_TX_BYTES.wrapping_add(1);
    }
}

pub fn tx_count() -> u32 { unsafe { SERIAL_TX_BYTES } }
pub fn rx_count() -> u32 { unsafe { SERIAL_RX_BYTES } }
pub fn rx_byte_count_inc() { unsafe { SERIAL_RX_BYTES = SERIAL_RX_BYTES.wrapping_add(1); } }

pub fn puts(text: &str) {
    for byte in text.bytes() {
        put_byte(byte);
    }
}

pub fn put_hex(value: u64) {
    puts("0x");
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for shift in (0..64).step_by(4).rev() {
        put_byte(DIGITS[((value >> shift) & 0xF) as usize]);
    }
}

/// Tiny `core::fmt::Write` sink so `write!`/`writeln!` work without alloc.
pub struct SerialWriter;

impl Write for SerialWriter {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        puts(s);
        Ok(())
    }
}

#[macro_export]
macro_rules! slog {
    ($($arg:tt)*) => {{
        use core::fmt::Write as _;
        let _ = write!($crate::serial::SerialWriter, $($arg)*);
    }};
}

#[macro_export]
macro_rules! slogln {
    ($($arg:tt)*) => {{
        $crate::slog!($($arg)*);
        $crate::serial::puts("\r\n");
    }};
}
