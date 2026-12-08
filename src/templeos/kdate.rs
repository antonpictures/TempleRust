//! Converted from TempleOS `Kernel/KDate.HC` (public domain, Terry A. Davis),
//! with types/constants from `Kernel/KernelA.HH` (`CDate`, `CDateStruct`,
//! `CDATE_YEAR_DAYS_INT`, `CDATE_BASE_DAY_OF_WEEK`).
//!
//! Faithful port of the pure conversions:
//!   `YearStartDate`   → [`year_start_date`]
//!   `Struct2Date`     → [`struct2date`]
//!   `DayOfWeek`       → [`day_of_week`]
//!   `Date2Struct`     → [`date2struct`]
//!   `FirstDayOfMon`   → [`first_day_of_mon`]
//!   `LastDayOfMon`    → [`last_day_of_mon`]
//!   `FirstDayOfYear`  → [`first_day_of_year`]
//!   `LastDayOfYear`   → [`last_day_of_year`]
//!   `Bcd2Bin`         → [`bcd2bin`]
//!
//! Deviations, all forced and documented:
//! - HolyC out-params (`Date2Struct(CDateStruct *_ds, CDate)`) return the
//!   struct in Rust. Values identical.
//! - HolyC operator precedence: `Struct2Date`'s time packing
//!   `total<<21/(15*15*3*625)` is `(total << 21) / 421875` in Terry's
//!   grammar (the inverse expression in `Date2Struct` confirms it:
//!   `(421875 * time) >> 21`). Rust writes it explicitly.
//! - `LastDayOfMon` in HolyC sets `mon = 0` for January-next-year and
//!   indexes `mon_start_days1[-1]` — an out-of-bounds read whose value
//!   depends on binary layout. The Rust port maps month 0 to January
//!   (index 0), which is the evident intent (first day of next month).
//!   All other month indexing requires `mon` in 1..=12, as in HolyC.
//! - `NowDateTimeStruct`/`Now` (RTC CMOS reads via ports 0x70/0x71 with
//!   a struct byte overlay and `sys_semas` locking) are NOT ported yet;
//!   they are hardware/semaphore coupled and tracked in
//!   `TEMPLEOS_RUST_PORT.md`. `Bcd2Bin` (used by it) is ported.

/// `CDATE_YEAR_DAYS_INT` (KernelA.HH): days per year × 100000.
pub const CDATE_YEAR_DAYS_INT: i64 = 36_524_225;
/// `CDATE_BASE_DAY_OF_WEEK` (KernelA.HH).
pub const CDATE_BASE_DAY_OF_WEEK: i64 = 0;

/// `mon_start_days1` — cumulative month-start days, non-leap year.
pub const MON_START_DAYS1: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
/// `mon_start_days2` — cumulative month-start days, leap year.
pub const MON_START_DAYS2: [u16; 12] = [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335];

/// `public I64 class CDate { U32 time; I32 date; }` — `time` is the
/// day fraction scaled by `(total_10000ths << 21) / 421875`, `date` is
/// days since AD 0 (YearStartDate(0) == 0).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CDate {
    pub time: u32,
    pub date: i32,
}

/// `public class CDateStruct` (KernelA.HH), field order preserved:
/// eight `U8` fields then `I32 year` — the exact layout
/// `NowDateTimeStruct`'s byte overlay writes into.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CDateStruct {
    pub sec10000: u8,
    pub sec100: u8,
    pub sec: u8,
    pub min: u8,
    pub hour: u8,
    pub day_of_week: u8,
    pub day_of_mon: u8,
    pub mon: u8,
    pub year: i32,
}

impl CDateStruct {
    pub const ZERO: Self = Self {
        sec10000: 0,
        sec100: 0,
        sec: 0,
        min: 0,
        hour: 0,
        day_of_week: 0,
        day_of_mon: 0,
        mon: 0,
        year: 0,
    };
}

/// `YearStartDate`: 32-bit day since AD 0, given year number.
pub fn year_start_date(year: i64) -> i64 {
    let y1 = year - 1;
    let yd4000 = y1 / 4000;
    let yd400 = y1 / 400;
    let yd100 = y1 / 100;
    let yd4 = y1 / 4;
    year * 365 + yd4 - yd100 + yd400 - yd4000
}

/// `Struct2Date`: convert `CDateStruct` to `CDate`.
/// `mon` must be in 1..=12, except the `LastDayOfMon` January-wrap
/// (month 0, mapped to January — see module docs).
pub fn struct2date(ds: &CDateStruct) -> CDate {
    let i1 = year_start_date(ds.year as i64);
    let i2 = year_start_date(ds.year as i64 + 1);
    let mon_idx = if ds.mon == 0 { 0 } else { (ds.mon - 1) as usize };
    let i1 = if i2 - i1 == 365 {
        i1 + MON_START_DAYS1[mon_idx] as i64
    } else {
        i1 + MON_START_DAYS2[mon_idx] as i64
    };
    let total10000: i64 = ds.sec10000 as i64
        + 100 * (ds.sec100 as i64
            + 100 * (ds.sec as i64 + 60 * (ds.min as i64 + 60 * ds.hour as i64)));
    CDate {
        date: (i1 + ds.day_of_mon as i64 - 1) as i32,
        // HolyC: total<<21/(15*15*3*625) — shift binds first in Terry's
        // grammar; see module docs.
        time: ((total10000 << 21) / (15 * 15 * 3 * 625)) as u32,
    }
}

/// `DayOfWeek`: day of week given day since AD 0.
pub fn day_of_week(i: i64) -> i64 {
    let i = i + CDATE_BASE_DAY_OF_WEEK;
    if i >= 0 {
        i % 7
    } else {
        6 - (6 - i) % 7
    }
}

/// TempleOS `ModU64(I64 *num, I64 div)`: returns `*num % div` and
/// stores the quotient back through `num`.
fn mod_u64(num: &mut i64, div: i64) -> i64 {
    let r = *num % div;
    *num /= div;
    r
}

/// `Date2Struct`: convert `CDate` to `CDateStruct` (out-param in HolyC,
/// return value here).
pub fn date2struct(cdt: CDate) -> CDateStruct {
    let mut ds = CDateStruct::ZERO;
    let date = cdt.date as i64;
    ds.day_of_week = day_of_week(date) as u8;
    ds.year = ((date + 1) * 100000 / CDATE_YEAR_DAYS_INT) as i32;
    let mut i = year_start_date(ds.year as i64);
    while i > date {
        ds.year -= 1;
        i = year_start_date(ds.year as i64);
    }
    let mut date = date - i;
    let mut k: i64;
    if year_start_date(ds.year as i64 + 1) - i == 365 {
        k = 0;
        // HolyC tests the table first (`date>=t[k+1] && k<11`); the
        // reorder is behavior-identical for in-year dates and avoids
        // the out-of-bounds read at k == 11.
        while k < 11 && date >= MON_START_DAYS1[(k + 1) as usize] as i64 {
            k += 1;
        }
        date -= MON_START_DAYS1[k as usize] as i64;
    } else {
        k = 0;
        while k < 11 && date >= MON_START_DAYS2[(k + 1) as usize] as i64 {
            k += 1;
        }
        date -= MON_START_DAYS2[k as usize] as i64;
    }
    ds.mon = (k + 1) as u8;
    ds.day_of_mon = (date + 1) as u8;
    // HolyC: k=(625*15*15*3*cdt.time)>>21+1; — in HolyC the shift binds
    // tighter than `+` here (the inverse packing requires ((..)>>21)+1);
    // in Rust `>>` binds LOOSER than `+`, so transliterating literally
    // would shift by 22 and halve the time. Parenthesized explicitly.
    k = (((625 * 15 * 15 * 3) * cdt.time as i64) >> 21) + 1;
    ds.sec10000 = mod_u64(&mut k, 100) as u8;
    ds.sec100 = mod_u64(&mut k, 100) as u8;
    ds.sec = mod_u64(&mut k, 60) as u8;
    ds.min = mod_u64(&mut k, 60) as u8;
    ds.hour = k as u8;
    ds
}

/// `FirstDayOfMon`: first day of month, given day since AD 0.
pub fn first_day_of_mon(i: i64) -> i64 {
    let cdt = CDate { time: 0, date: i as i32 };
    let mut ds = date2struct(cdt);
    ds.day_of_mon = 1;
    struct2date(&ds).date as i64
}

/// `LastDayOfMon`: last day of month, given day since AD 0.
/// (January-wrap deviation documented at module level.)
pub fn last_day_of_mon(i: i64) -> i64 {
    let cdt = CDate { time: 0, date: i as i32 };
    let mut ds = date2struct(cdt);
    ds.mon += 1;
    if ds.mon == 13 {
        ds.mon = 0;
        ds.year += 1;
    }
    ds.day_of_mon = 1;
    struct2date(&ds).date as i64 - 1
}

/// `FirstDayOfYear`: first day of year, given day since AD 0.
pub fn first_day_of_year(i: i64) -> i64 {
    let cdt = CDate { time: 0, date: i as i32 };
    let mut ds = date2struct(cdt);
    ds.day_of_mon = 1;
    ds.mon = 1;
    struct2date(&ds).date as i64
}

/// `LastDayOfYear`: last day of year, given day since AD 0.
pub fn last_day_of_year(i: i64) -> i64 {
    let cdt = CDate { time: 0, date: i as i32 };
    let mut ds = date2struct(cdt);
    ds.day_of_mon = 1;
    ds.mon = 1;
    ds.year += 1;
    struct2date(&ds).date as i64 - 1
}

/// `Bcd2Bin`: packed-BCD `u64` to binary, Terry's exact loop
/// (16 nibbles, most-significant first).
pub fn bcd2bin(mut b: u64) -> i64 {
    let mut res: i64 = 0;
    for _ in 0..16 {
        res = res * 10 + (b >> 60) as i64;
        b <<= 4;
    }
    res
}
