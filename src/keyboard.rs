//! PS/2 scancode set 1 polling keyboard. No IDT yet: poll port 0x64 bit 0.
//! Ignores mouse packets (0x64 bit 5) and handles 0xE0 extended prefix.

use core::arch::asm;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;

#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", in("dx") port, out("al") v, options(nostack, preserves_flags));
    v
}

/// Set by F12; consumed by the shell frame tick.
pub static TERM_TOGGLE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub fn take_term_toggle() -> bool { TERM_TOGGLE.swap(false, core::sync::atomic::Ordering::Relaxed) }

pub fn poll_char() -> Option<u8> {
    static mut SHIFT: bool = false;
    static mut EXTENDED: bool = false;

    unsafe {
        // COM1 debug bridge: accept serial input too (makes QEMU -serial stdio usable)
        let com1_lsr = inb(0x3FD);
        if com1_lsr & 1 != 0 {
            let b = inb(0x3F8);
            let b = if b == b'\r' { b'\n' } else { b };
            crate::msg::push(crate::msg::MSG_KEY_DOWN, b as i64, 0);
            return Some(b);
        }

        let status = inb(STATUS);
        if status & 1 == 0 { return None; }      // output buffer empty
        if status & (1 << 5) != 0 {               // mouse/AUX packet
            let b = inb(DATA);
            crate::mouse::push_byte(b);
            return None;
        }
        let sc = inb(DATA);
        if sc == 0xE0 { EXTENDED = true; return None; }
        let extended = EXTENDED;
        EXTENDED = false;

        let released = sc & 0x80 != 0;
        let code = sc & 0x7F;
        match code {
            0x2A | 0x36 => { SHIFT = !released; return None; }
            // F12 (extended 0x58) toggles the terminal drawer.
            0x58 if extended => { if !released { TERM_TOGGLE.store(true, core::sync::atomic::Ordering::Relaxed); } return None; }
            _ if released => return None,
            _ if extended => {
                // Paint-mode arrows arrive as control bytes so the shell input
                // loop can steer the cursor; other extended keys are ignored.
                if !released {
                    match code {
                        0x48 => return Some(0x11), // up
                        0x50 => return Some(0x12), // down
                        0x4B => return Some(0x13), // left
                        0x4D => return Some(0x14), // right
                        _ => return None,
                    }
                }
                return None;
            }
            _ => {}
        }

        let shift = SHIFT;
        let ch = match (code, shift) {
            (0x02, false) => b'1', (0x02, true) => b'!',
            (0x03, false) => b'2', (0x03, true) => b'@',
            (0x04, false) => b'3', (0x04, true) => b'#',
            (0x05, false) => b'4', (0x05, true) => b'$',
            (0x06, false) => b'5', (0x06, true) => b'%',
            (0x07, false) => b'6', (0x07, true) => b'^',
            (0x08, false) => b'7', (0x08, true) => b'&',
            (0x09, false) => b'8', (0x09, true) => b'*',
            (0x0A, false) => b'9', (0x0A, true) => b'(',
            (0x0B, false) => b'0', (0x0B, true) => b')',
            (0x0C, false) => b'-', (0x0C, true) => b'_',
            (0x0D, false) => b'=', (0x0D, true) => b'+',
            (0x0E, _) => 0x08, // backspace
            (0x0F, _) => b'\t',
            (0x10, false) => b'q', (0x10, true) => b'Q',
            (0x11, false) => b'w', (0x11, true) => b'W',
            (0x12, false) => b'e', (0x12, true) => b'E',
            (0x13, false) => b'r', (0x13, true) => b'R',
            (0x14, false) => b't', (0x14, true) => b'T',
            (0x15, false) => b'y', (0x15, true) => b'Y',
            (0x16, false) => b'u', (0x16, true) => b'U',
            (0x17, false) => b'i', (0x17, true) => b'I',
            (0x18, false) => b'o', (0x18, true) => b'O',
            (0x19, false) => b'p', (0x19, true) => b'P',
            (0x1A, false) => b'[', (0x1A, true) => b'{',
            (0x1B, false) => b']', (0x1B, true) => b'}',
            (0x1C, _) => b'\n',
            (0x1E, false) => b'a', (0x1E, true) => b'A',
            (0x1F, false) => b's', (0x1F, true) => b'S',
            (0x20, false) => b'd', (0x20, true) => b'D',
            (0x21, false) => b'f', (0x21, true) => b'F',
            (0x22, false) => b'g', (0x22, true) => b'G',
            (0x23, false) => b'h', (0x23, true) => b'H',
            (0x24, false) => b'j', (0x24, true) => b'J',
            (0x25, false) => b'k', (0x25, true) => b'K',
            (0x26, false) => b'l', (0x26, true) => b'L',
            (0x27, false) => b';', (0x27, true) => b':',
            (0x28, false) => b'\'', (0x28, true) => b'"',
            (0x29, false) => b'`', (0x29, true) => b'~',
            (0x2B, false) => b'\\', (0x2B, true) => b'|',
            (0x2C, false) => b'z', (0x2C, true) => b'Z',
            (0x2D, false) => b'x', (0x2D, true) => b'X',
            (0x2E, false) => b'c', (0x2E, true) => b'C',
            (0x2F, false) => b'v', (0x2F, true) => b'V',
            (0x30, false) => b'b', (0x30, true) => b'B',
            (0x31, false) => b'n', (0x31, true) => b'N',
            (0x32, false) => b'm', (0x32, true) => b'M',
            (0x33, false) => b',', (0x33, true) => b'<',
            (0x34, false) => b'.', (0x34, true) => b'>',
            (0x35, false) => b'/', (0x35, true) => b'?',
            (0x39, _) => b' ',
            (0x49, _) => 0x0B, // PgUp -> scrollback up
            (0x51, _) => 0x0C, // PgDn -> scrollback down
            _ => return None,
        };
        crate::msg::push(crate::msg::MSG_KEY_DOWN, ch as i64, 0);
        Some(ch)
    }
}

pub fn read_char_blocking() -> u8 {
    loop {
        if let Some(ch) = poll_char() { return ch; }
        unsafe { asm!("pause", options(nostack)) };
    }
}

/// PS/2-only poll (no COM1 serial). Use during games so background bridge
/// traffic doesn't inject paddle moves or quit commands.
pub fn poll_char_ps2() -> Option<u8> {
    unsafe {
        let status = inb(STATUS);
        if status & 1 == 0 { return None; }      // output buffer empty
        if status & (1 << 5) != 0 {               // mouse/AUX packet
            let b = inb(DATA);
            crate::mouse::push_byte(b);
            return None;
        }
        let sc = inb(DATA);
        // (simplified: reuse the same scancode table via a static extended flag)
        static mut SHIFT: bool = false;
        static mut EXTENDED: bool = false;
/// Set by F12; consumed by the shell frame tick.
pub static TERM_TOGGLE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub fn take_term_toggle() -> bool { TERM_TOGGLE.swap(false, core::sync::atomic::Ordering::Relaxed) }
        if sc == 0xE0 { EXTENDED = true; return None; }
        let extended = EXTENDED;
        EXTENDED = false;
        let released = sc & 0x80 != 0;
        let code = sc & 0x7F;
        match code {
            0x2A | 0x36 => { SHIFT = !released; return None; }
            _ if released => return None,
            _ if extended => {
                // Paint-mode arrows arrive as control bytes so the shell input
                // loop can steer the cursor; other extended keys are ignored.
                if !released {
                    match code {
                        0x48 => return Some(0x11), // up
                        0x50 => return Some(0x12), // down
                        0x4B => return Some(0x13), // left
                        0x4D => return Some(0x14), // right
                        _ => return None,
                    }
                }
                return None;
            }
            _ => {}
        }
        let shift = SHIFT;
        let ch = match (code, shift) {
            (0x10, false) => b'q', (0x10, true) => b'Q',
            (0x11, false) => b'w', (0x11, true) => b'W',
            (0x1F, false) => b's', (0x1F, true) => b'S',
            (0x17, false) => b'i', (0x17, true) => b'I',
            (0x25, false) => b'k', (0x25, true) => b'K',
            (0x1C, _) => b'\n',
            (0x39, _) => b' ',
            _ => return None,
        };
        crate::msg::push(crate::msg::MSG_KEY_DOWN, ch as i64, 0);
        Some(ch)
    }
}
