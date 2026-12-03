//! Ring-0 wall clock via the x86 MC146818 CMOS/RTC (ports 0x70 / 0x71).
//!
//! QEMU must be launched with `-rtc base=localtime` so the guest RTC is set
//! to the Mac's local time. `recovery.rs` already uses the same ports for the
//! crash flight recorder, so this is a proven hardware path in this kernel.
//!
//! No host calls, no syscalls, no floats — just BCD registers in Ring 0.

const CMOS_INDEX: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;

#[inline(always)]
unsafe fn read_cmos(off: u8) -> u8 {
    crate::serial::outb(CMOS_INDEX, off);
    crate::serial::inb(CMOS_DATA)
}

#[inline(always)]
fn bcd(v: u8) -> i64 { ((v >> 4) as i64) * 10 + ((v & 0x0f) as i64) }

/// (year, month, day, hour, minute, second) in local guest time.
pub fn now_parts() -> (i64, i64, i64, i64, i64, i64) {
    unsafe {
        let sec = bcd(read_cmos(0x00));
        let min = bcd(read_cmos(0x02));
        let hour = bcd(read_cmos(0x04));
        let day = bcd(read_cmos(0x06));
        let month = bcd(read_cmos(0x08));
        let year = 2000 + bcd(read_cmos(0x09));
        (year, month, day, hour, min, sec)
    }
}

/// Days from 1970-01-01 (Howard Hinnant's civil calendar algorithm, all i64).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Unix epoch seconds — a real hardware timestamp available in Ring 0.
pub fn epoch() -> i64 {
    let (y, mo, d, h, mi, s) = now_parts();
    days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s
}

pub fn report() {
    let (y, mo, d, h, mi, s) = now_parts();
    crate::serial::puts("[TIME] ");
    crate::serial::put_hex(y as u64); crate::serial::puts("-");
    crate::serial::put_hex(mo as u64); crate::serial::puts("-");
    crate::serial::put_hex(d as u64); crate::serial::puts(" ");
    crate::serial::put_hex(h as u64); crate::serial::puts(":");
    crate::serial::put_hex(mi as u64); crate::serial::puts(":");
    crate::serial::put_hex(s as u64);
    crate::serial::puts(" epoch="); crate::serial::put_hex(epoch() as u64);
    crate::serial::puts("\r\n");
}

