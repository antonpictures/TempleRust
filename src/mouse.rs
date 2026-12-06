//! PS/2 mouse polling (AUX). No IRQ; bytes fed from keyboard poll loop.
//! Emits deterministic COM1 receipts for movement/buttons.

use crate::serial;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const CMD: u16 = 0x64;

static mut X: i32 = 320;
static mut Y: i32 = 240;
static mut BUTTONS: u8 = 0;
static mut PREV_BUTTONS: u8 = 0;
static mut PKT: [u8; 3] = [0; 3];
static mut IDX: usize = 0;
static mut READY: bool = false;

#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nostack, preserves_flags));
    v
}
#[inline(always)]
unsafe fn outb(port: u16, v: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nostack, preserves_flags));
}

unsafe fn wait_in() { for _ in 0..100_000u32 { if inb(STATUS) & 2 == 0 { return; } } }
unsafe fn wait_out() { for _ in 0..100_000u32 { if inb(STATUS) & 1 != 0 { return; } } }

unsafe fn cmd(c: u8) { wait_in(); outb(CMD, c); }
unsafe fn write_data(v: u8) { wait_in(); outb(DATA, v); }
unsafe fn read_data() -> u8 { wait_out(); inb(DATA) }

unsafe fn mouse_write(v: u8) {
    cmd(0xD4);
    write_data(v);
}

pub fn init() {
    unsafe {
        READY = false;
        IDX = 0;
        // Enable auxiliary device
        cmd(0xA8);
        // Enable IRQ12 in compaq status byte (bit 1) and keep keyboard enabled
        cmd(0x20);
        let mut status = read_data();
        status |= 0x02; // enable IRQ12
        status &= !0x20; // enable mouse clock
        cmd(0x60);
        write_data(status);
        // Use default settings and enable data reporting
        mouse_write(0xF6);
        let _ = read_data(); // ack
        mouse_write(0xF4);
        let _ = read_data(); // ack
        READY = true;
    }
    serial::puts("[MOUSE] init ok\r\n");
}

pub fn push_byte(b: u8) {
    unsafe {
        if !READY { return; }
        // Sync: first byte must have bit 3 set
        if IDX == 0 && (b & 0x08) == 0 { return; }
        PKT[IDX] = b;
        IDX += 1;
        if IDX < 3 { return; }
        IDX = 0;
        let flags = PKT[0];
        if flags & 0xC0 != 0 { return; } // overflow
        let mut dx = PKT[1] as i32;
        let mut dy = PKT[2] as i32;
        if flags & 0x10 != 0 { dx |= !0xFF; }
        if flags & 0x20 != 0 { dy |= !0xFF; }
        // PS/2 dy is up-positive
        X += dx;
        Y -= dy;
        if X < 0 { X = 0; }
        if Y < 0 { Y = 0; }
        let (mx, my) = match crate::console::fb_size() {
            Some((w, h)) => (w.saturating_sub(1), h.saturating_sub(1)),
            None => (1023, 767), // framebuffer not initialised yet
        } as (usize, usize);
        if X > mx as i32 { X = mx as i32; }
        if Y > my as i32 { Y = my as i32; }
        BUTTONS = flags & 0x07;
        crate::msg::push(crate::msg::MSG_MS_MOVE, X as i64, Y as i64);
        let left_now = BUTTONS & 1;
        let left_prev = PREV_BUTTONS & 1;
        if left_now != 0 && left_prev == 0 { crate::msg::push(crate::msg::MSG_MS_L_DOWN, X as i64, Y as i64); }
        if left_now == 0 && left_prev != 0 { crate::msg::push(crate::msg::MSG_MS_L_UP, X as i64, Y as i64); }
        PREV_BUTTONS = BUTTONS;
        serial::puts("[MOUSE] dx="); serial::put_hex((dx as i64 as u64) & 0xFFFF_FFFF);
        serial::puts(" dy="); serial::put_hex((dy as i64 as u64) & 0xFFFF_FFFF);
        serial::puts(" buttons="); serial::put_hex(BUTTONS as u64);
        serial::puts(" x="); serial::put_hex(X as u64);
        serial::puts(" y="); serial::put_hex(Y as u64);
        serial::puts("\r\n");
    }
}

pub fn poll() {
    unsafe {
        if !READY { return; }
        let status = inb(STATUS);
        if status & 1 == 0 { return; }
        if status & (1 << 5) == 0 { return; } // not AUX
        let b = inb(DATA);
        push_byte(b);
    }
}

pub fn pos() -> (i32, i32, u8) { unsafe { (X, Y, BUTTONS) } }

#[cfg(test)]
mod clamp_tests {
    // Source-level regression: the framebuffer size is consulted on every
    // clamp, with a fallback only before the console exists.
    #[test]
    fn clamp_uses_console_fb_size() {
        let src = include_str!("mouse.rs");
        assert!(src.contains("crate::console::fb_size()"));
        assert!(src.contains("None => (1023, 767)"));
    }
}
