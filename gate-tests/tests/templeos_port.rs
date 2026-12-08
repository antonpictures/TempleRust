//! TempleOS → Rust conversion gate: faithful-port tests for modules
//! converted from Terry Davis's HolyC (public domain).
//! Sources: `extracted_templeos/Kernel/QSort.HC`, `Kernel/KDate.HC`
//! (+ `KernelA.HH` types/constants). Expected values are computed from
//! Terry's formulas by hand — see `TEMPLEOS_RUST_PORT.md`.

#[path = "../../src/templeos/qsort.rs"]
mod qsort;
#[path = "../../src/templeos/kdate.rs"]
mod kdate;

use kdate::*;
use qsort::*;

// ---- QSort.HC ----

fn asc_i64(a: i64, b: i64) -> i64 {
    a.cmp(&b) as i64
}
fn desc_i64(a: i64, b: i64) -> i64 {
    b.cmp(&a) as i64
}

#[test]
fn qsort_i64_ascending_and_descending() {
    let mut v = [9i64, 3, 7, 1, 8, 2, 6, 5, 4, 0];
    unsafe { qsort_i64(v.as_mut_ptr(), v.len() as i64, asc_i64) };
    assert_eq!(v, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    unsafe { qsort_i64(v.as_mut_ptr(), v.len() as i64, desc_i64) };
    assert_eq!(v, [9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
}

#[test]
fn qsort_i64_duplicates_edges() {
    let mut v = [5i64, 5, 1, 5, 1, -3, 0];
    unsafe { qsort_i64(v.as_mut_ptr(), v.len() as i64, asc_i64) };
    assert_eq!(v, [-3, 0, 1, 1, 5, 5, 5]);
    let mut one = [42i64];
    unsafe { qsort_i64(one.as_mut_ptr(), 1, asc_i64) };
    assert_eq!(one, [42]);
    let mut empty: [i64; 0] = [];
    unsafe { qsort_i64(empty.as_mut_ptr(), 0, asc_i64) };
    let mut sorted = [1i64, 2, 3, 4];
    unsafe { qsort_i64(sorted.as_mut_ptr(), 4, asc_i64) };
    assert_eq!(sorted, [1, 2, 3, 4]);
    let mut rev = [4i64, 3, 2, 1];
    unsafe { qsort_i64(rev.as_mut_ptr(), 4, asc_i64) };
    assert_eq!(rev, [1, 2, 3, 4]);
}

fn cmp_cstr_ref(a: &*mut u8, b: &*mut u8) -> i64 {
    let sa = unsafe { std::ffi::CStr::from_ptr(*a as *const std::os::raw::c_char) };
    let sb = unsafe { std::ffi::CStr::from_ptr(*b as *const std::os::raw::c_char) };
    match sa.cmp(sb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

#[test]
fn qsort2a_strings_by_ref() {
    let words: Vec<&'static mut std::ffi::CString> = ["pear", "apple", "kiwi", "banana"]
        .iter()
        .map(|s| Box::leak(Box::new(std::ffi::CString::new(*s).unwrap())))
        .collect();
    let mut v: Vec<*mut u8> = words.iter().map(|c| c.as_ptr() as *mut u8).collect();
    unsafe { qsort2a(v.as_mut_ptr(), v.len() as i64, cmp_cstr_ref) };
    let got: Vec<String> = v
        .iter()
        .map(|p| unsafe { std::ffi::CStr::from_ptr(*p as *const std::os::raw::c_char) }.to_string_lossy().into_owned())
        .collect();
    assert_eq!(got, ["apple", "banana", "kiwi", "pear"]);
}

fn cmp_byte(a: *const u8, b: *const u8) -> i64 {
    unsafe { (*a).cmp(&*b) as i64 }
}

#[test]
fn qsort_generic_width1() {
    let mut v = [5u8, 2, 9, 1, 2, 8];
    let mut tmp = [0u8; 2];
    unsafe { qsort(v.as_mut_ptr(), v.len() as i64, 1, cmp_byte, tmp.as_mut_ptr()) };
    assert_eq!(v, [1, 2, 2, 5, 8, 9]);
}

fn cmp_i32le(a: *const u8, b: *const u8) -> i64 {
    let x = unsafe { i32::from_le_bytes([*a, *a.add(1), *a.add(2), *a.add(3)]) };
    let y = unsafe { i32::from_le_bytes([*b, *b.add(1), *b.add(2), *b.add(3)]) };
    x.cmp(&y) as i64
}

#[test]
fn qsort_generic_width4() {
    let vals = [30i32, 10, 20, -5, 10];
    let mut v = vec![0u8; vals.len() * 4];
    for (i, x) in vals.iter().enumerate() {
        v[i * 4..i * 4 + 4].copy_from_slice(&x.to_le_bytes());
    }
    let mut tmp = vec![0u8; 8];
    unsafe { qsort(v.as_mut_ptr(), vals.len() as i64, 4, cmp_i32le, tmp.as_mut_ptr()) };
    let got: Vec<i32> = v.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    assert_eq!(got, [-5, 10, 10, 20, 30]);
}

// ---- KDate.HC ----

#[test]
fn year_start_date_matches_terrys_formula() {
    // Values computed from the HC formula by hand.
    assert_eq!(year_start_date(0), 0);
    assert_eq!(year_start_date(1), 365);
    // 2000*365 + 1999/4 - 1999/100 + 1999/400 - 1999/4000
    assert_eq!(year_start_date(2000), 730_484);
    // 2026*365 + 2025/4 - 2025/100 + 2025/400 - 0 = 739490+506-20+5
    assert_eq!(year_start_date(2026), 739_981);
}

fn ds(year: i32, mon: u8, day: u8, hour: u8, min: u8, sec: u8, sec100: u8, sec10000: u8) -> CDateStruct {
    CDateStruct { sec10000, sec100, sec, min, hour, day_of_week: 0, day_of_mon: day, mon, year }
}

#[test]
fn struct2date_date_part() {
    assert_eq!(struct2date(&ds(2000, 1, 1, 0, 0, 0, 0, 0)).date, 730_484);
    // 2026-12-07: 739981 + 334 (Dec 1, non-leap) + 6
    assert_eq!(struct2date(&ds(2026, 12, 7, 0, 0, 0, 0, 0)).date, 740_321);
    // 2000 is a leap year by Terry's formula (2000-1999... year length
    // 366): Feb 29 = Jan1 + 31 + 28.
    assert_eq!(struct2date(&ds(2000, 2, 29, 0, 0, 0, 0, 0)).date, 730_484 + 31 + 28);
    assert_eq!(struct2date(&ds(2000, 1, 1, 0, 0, 0, 0, 0)).time, 0);
}

#[test]
fn date_round_trip() {
    for (y, mo, d, h, mi, s) in [
        (2000, 1, 1u8, 0u8, 0u8, 0u8),
        (2026, 12, 7, 23, 19, 5),
        (2000, 2, 29, 12, 0, 0),
        (1999, 12, 31, 23, 59, 59),
        (2024, 2, 29, 6, 30, 15),
    ] {
        let orig = ds(y, mo, d, h, mi, s, 0, 0);
        let back = date2struct(struct2date(&orig));
        assert_eq!((back.year, back.mon, back.day_of_mon), (y, mo, d), "date {:?}", orig);
        assert_eq!((back.hour, back.min, back.sec), (h, mi, s), "time {:?}", orig);
        // sec10000 carries Terry's +1 decode bias; pin within one unit.
        assert!((back.sec10000 as i32 - orig.sec10000 as i32).abs() <= 1);
    }
}

#[test]
fn day_of_week_and_month_bounds() {
    assert_eq!(day_of_week(0), 0); // CDATE_BASE_DAY_OF_WEEK = 0
    assert_eq!(day_of_week(740_321), 740_321 % 7);
    assert_eq!(first_day_of_mon(740_321), 740_315); // 2026-12-01
    assert_eq!(last_day_of_mon(740_321), 740_345); // 2026-12-31
    assert_eq!(first_day_of_year(740_321), 739_981); // 2026-01-01
    assert_eq!(last_day_of_year(740_321), 740_345); // 2026-12-31 (non-leap)
    // LastDayOfMon across a year boundary (December -> January wrap).
    assert_eq!(last_day_of_mon(739_981), 739_981 + 30); // 2026-01-31
    assert_eq!(last_day_of_mon(740_345), 740_345); // Dec 31 itself
    // Leap February: 2000-02-29's month ends Feb 29.
    let feb29 = struct2date(&ds(2000, 2, 29, 0, 0, 0, 0, 0)).date as i64;
    assert_eq!(last_day_of_mon(feb29), feb29);
    assert_eq!(first_day_of_mon(feb29), feb29 - 28);
}

#[test]
fn bcd2bin_matches_holyC_loop() {
    assert_eq!(bcd2bin(0x1234), 1234);
    assert_eq!(bcd2bin(0x59), 59);
    assert_eq!(bcd2bin(0x2026), 2026);
    assert_eq!(bcd2bin(0), 0);
    assert_eq!(bcd2bin(0x99), 99);
}
