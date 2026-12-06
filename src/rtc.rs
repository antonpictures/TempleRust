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

/// Decode MC146818 BCD registers into (year, month, day-of-month, hour, minute, second).
/// Register 0x06 is DAY OF WEEK (1..7), not day of month; 0x07 is day of month.
fn parts_from_cmos(r: &[u8; 10]) -> (i64, i64, i64, i64, i64, i64) {
    (
        2000 + bcd(r[0x09]),
        bcd(r[0x08]),
        bcd(r[0x07]), // day of month (NOT 0x06, which is weekday)
        bcd(r[0x04]),
        bcd(r[0x02]),
        bcd(r[0x00]),
    )
}

/// (year, month, day, hour, minute, second) in local guest time.
pub fn now_parts() -> (i64, i64, i64, i64, i64, i64) {
    unsafe {
        let mut r = [0u8; 10];
        for (i, v) in r.iter_mut().enumerate() {
            *v = read_cmos(i as u8);
        }
        parts_from_cmos(&r)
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


#[cfg(test)]
mod rtc_tests {
    use super::*;

    #[test]
    fn day_of_month_comes_from_0x07_not_0x06() {
        // Sun 06 Dec 2026 12:18:26: weekday=1 at 0x06, day=6 at 0x07.
        let r = [
            0x26, 0x00, 0x18, 0x00, 0x12, 0x00, 0x01, 0x06, 0x12, 0x26,
        ];
        assert_eq!(parts_from_cmos(&r), (2026, 12, 6, 12, 18, 26));
        // The old bug produced day 1 and a backwards jump at Saturday->Sunday.
        assert_eq!(bcd(r[0x06]), 1);
        assert_eq!(bcd(r[0x07]), 6);
    }

    #[test]
    fn epoch_uses_day_of_month() {
        let r = [0x00, 0, 0x00, 0, 0x00, 0, 0x07, 0x01, 0x01, 0x26];
        let (y, mo, d, h, mi, s) = parts_from_cmos(&r);
        assert_eq!((y, mo, d, h, mi, s), (2026, 1, 1, 0, 0, 0));
        let e = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s;
        assert_eq!(e, 1_767_225_600); // 2026-01-01T00:00:00Z
    }
}
