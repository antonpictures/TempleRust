//! Milestone 5 Slice 2 Gate: HolyC string & memory runtime.
//! Hand-computed truth vectors derived from Terry's actual source/assembly:
//!   Kernel/StrA.HC `_STRCMP::`(85) `_STRCPY::`(64) `_STRNCMP::`(153)
//!   Kernel/KernelB.HH `_intern IC_STRLEN`, `_extern _MEMCPY/_MEMSET/_MEMCMP/_MEMSET_I64`
//!   Kernel/KUtils.HC `_MEMCPY::`(54) `_MEMSET::`(2) `_MEMCMP::`(69) `_MEMSET_I64::`(41)
//! NOT differential vs running TempleOS; truth read from disk. `#![no_std]`-safe module.

#[path = "../src/holyc/string.rs"]
mod string;

use string::{mem_cmp, mem_cpy, mem_set, mem_set_i64, mem_set as mem_set_fn, str_cmp, str_cpy, str_len, str_ncmp, HolyCStrErr};

fn main() {
    let mut passed = 0;
    let mut failed = 0;

    // ---------- StrLen : _intern IC_STRLEN, NUL-scan ----------
    check("len empty", str_len(b"\0"), 0, &mut passed, &mut failed);
    check("len A", str_len(b"A\0"), 1, &mut passed, &mut failed);
    check("len Hello", str_len(b"Hello\0"), 5, &mut passed, &mut failed);
    check("len stops at NUL", str_len(b"A\0B\0"), 1, &mut passed, &mut failed);
    check("len unterminated safe slice", str_len(&[1u8, 2, 3]), 3, &mut passed, &mut failed);

    // ---------- StrCmp : _STRCMP, INVERTED + st2-NUL quirk, ±1 ----------
    check("cmp eq", str_cmp(b"a\0", b"a\0"), 0, &mut passed, &mut failed);
    check("cmp st1<st2 -> +1", str_cmp(b"a\0", b"b\0"), 1, &mut passed, &mut failed);
    check("cmp st1>st2 -> -1", str_cmp(b"b\0", b"a\0"), -1, &mut passed, &mut failed);
    check("cmp st1 shorter -> +1", str_cmp(b"a\0", b"ab\0"), 1, &mut passed, &mut failed);
    check("cmp st1 longer prefix -> +1 quirk", str_cmp(b"ab\0", b"a\0"), 1, &mut passed, &mut failed);
    check("cmp abc<abd -> +1", str_cmp(b"abc\0", b"abd\0"), 1, &mut passed, &mut failed);
    check("cmp abd>abc -> -1", str_cmp(b"abd\0", b"abc\0"), -1, &mut passed, &mut failed);
    check("cmp case A(0x41)<a(0x61) -> +1", str_cmp(b"A\0", b"a\0"), 1, &mut passed, &mut failed);
    check("cmp empty vs x -> +1", str_cmp(b"\0", b"x\0"), 1, &mut passed, &mut failed);
    check("cmp x vs empty -> +1 quirk", str_cmp(b"x\0", b"\0"), 1, &mut passed, &mut failed);
    check("cmp both empty -> 0", str_cmp(b"\0", b"\0"), 0, &mut passed, &mut failed);

    // ---------- StrNCmp : _STRNCMP, n-cap + inversion + quirk ----------
    check("ncmp n=0 -> 0", str_ncmp(b"a\0", b"b\0", 0), 0, &mut passed, &mut failed);
    check("ncmp eq n=1", str_ncmp(b"a\0", b"a\0", 1), 0, &mut passed, &mut failed);
    check("ncmp st1<st2 n=1 -> +1", str_ncmp(b"a\0", b"b\0", 1), 1, &mut passed, &mut failed);
    check("ncmp st1>st2 n=1 -> -1", str_ncmp(b"b\0", b"a\0", 1), -1, &mut passed, &mut failed);
    check("ncmp n=1 only first char", str_ncmp(b"a\0", b"ab\0", 1), 0, &mut passed, &mut failed);
    check("ncmp st1 shorter n=2 -> +1", str_ncmp(b"a\0", b"ab\0", 2), 1, &mut passed, &mut failed);
    check("ncmp st1 longer prefix n=2 -> +1", str_ncmp(b"ab\0", b"a\0", 2), 1, &mut passed, &mut failed);
    check("ncmp abc<abd n=3 -> +1", str_ncmp(b"abc\0", b"abd\0", 3), 1, &mut passed, &mut failed);
    check("ncmp abd>abc n=3 -> -1", str_ncmp(b"abd\0", b"abc\0", 3), -1, &mut passed, &mut failed);

    // ---------- StrCpy : _STRCPY U0 copy incl NUL, safe capacity ----------
    {
        let mut dst = [0xAAu8; 8];
        let r = str_cpy(&mut dst, b"\0");
        check("cpy empty Ok(1)", r, Ok(1), &mut passed, &mut failed);
        check("cpy empty writes NUL", dst[0], 0, &mut passed, &mut failed);
    }
    {
        let mut dst = [0xAAu8; 8];
        let r = str_cpy(&mut dst, b"A\0");
        check("cpy A Ok(2)", r, Ok(2), &mut passed, &mut failed);
        check("cpy A dst", &dst[..2], &[b'A', 0], &mut passed, &mut failed);
    }
    {
        let mut dst = [0xAAu8; 16];
        let r = str_cpy(&mut dst, b"Hello\0");
        check("cpy Hello Ok(6)", r, Ok(6), &mut passed, &mut failed);
        check("cpy Hello dst", &dst[..6], b"Hello\0", &mut passed, &mut failed);
    }
    {
        // src C-string stops at NUL; 'B' after NUL not copied
        let mut dst = [0xAAu8; 8];
        let r = str_cpy(&mut dst, b"A\0B\0");
        check("cpy src NUL Ok(2)", r, Ok(2), &mut passed, &mut failed);
        check("cpy src NUL dst", &dst[..2], &[b'A', 0], &mut passed, &mut failed);
    }
    {
        let mut dst = [0u8; 0];
        let r = str_cpy(&mut dst, b"A\0");
        check("cpy cap0 -> Capacity", r, Err(HolyCStrErr::Capacity), &mut passed, &mut failed);
    }
    {
        let mut dst = [0u8; 1];
        let r = str_cpy(&mut dst, b"A\0");
        check("cpy cap1 needs2 -> Capacity", r, Err(HolyCStrErr::Capacity), &mut passed, &mut failed);
    }

    // ---------- MemCmp : _MEMCMP REPE_CMPSB +1/-1/0 NOT inverted ----------
    check("memcmp eq -> 0", mem_cmp(b"ab", b"ab", 2), Ok(0), &mut passed, &mut failed);
    check("memcmp arg1>arg2 -> +1", mem_cmp(b"b", b"a", 1), Ok(1), &mut passed, &mut failed);
    check("memcmp arg1<arg2 -> -1", mem_cmp(b"a", b"b", 1), Ok(-1), &mut passed, &mut failed);
    check("memcmp size=0 -> 0", mem_cmp(b"", b"", 0), Ok(0), &mut passed, &mut failed);
    check("memcmp first byte diff", mem_cmp(b"zb", b"ab", 2), Ok(1), &mut passed, &mut failed);
    check("memcmp last byte diff", mem_cmp(b"az", b"ab", 2), Ok(1), &mut passed, &mut failed);
    check("memcmp size>len -> Size", mem_cmp(b"a", b"a", 2), Err(HolyCStrErr::Size), &mut passed, &mut failed);

    // ---------- MemCpy : _MEMCPY REP_MOVSB size bytes ----------
    {
        let mut dst = [0u8; 4];
        let r = mem_cpy(&mut dst, b"abcd", 4);
        check("memcpy Ok(4)", r, Ok(4), &mut passed, &mut failed);
        check("memcpy dst", &dst[..], b"abcd", &mut passed, &mut failed);
    }
    {
        let mut dst = [9u8; 4];
        let r = mem_cpy(&mut dst, b"abcd", 0);
        check("memcpy size=0 Ok(0)", r, Ok(0), &mut passed, &mut failed);
        check("memcpy size=0 untouched", &dst[..], &[9, 9, 9, 9], &mut passed, &mut failed);
    }
    {
        let mut dst = [0u8; 2];
        let r = mem_cpy(&mut dst, b"abcd", 4);
        check("memcpy size>len -> Size", r, Err(HolyCStrErr::Size), &mut passed, &mut failed);
    }

    // ---------- MemSet : _MEMSET REP_STOSB byte, size bytes ----------
    {
        let mut dst = [0u8; 4];
        let r = mem_set_fn(&mut dst, 0x7F, 4);
        check("memset Ok(4)", r, Ok(4), &mut passed, &mut failed);
        check("memset filled", &dst[..], &[0x7F, 0x7F, 0x7F, 0x7F], &mut passed, &mut failed);
    }
    {
        let mut dst = [1u8; 4];
        let r = mem_set_fn(&mut dst, 0, 0);
        check("memset size=0 Ok(0)", r, Ok(0), &mut passed, &mut failed);
        check("memset size=0 untouched", &dst[..], &[1, 1, 1, 1], &mut passed, &mut failed);
    }
    {
        let mut dst = [0u8; 2];
        let r = mem_set_fn(&mut dst, 0xFF, 3);
        check("memset size>len -> Size", r, Err(HolyCStrErr::Size), &mut passed, &mut failed);
    }

    // ---------- MemSetI64 : _MEMSET_I64 REP_STOSQ size=WORD count ----------
    {
        let mut dst = [0i64; 4];
        let r = mem_set_i64(&mut dst, 0x1122334455667788i64, 2);
        check("memset_i64 Ok(2 words)", r, Ok(2), &mut passed, &mut failed);
        check("memset_i64 first2", &dst[..2], &[0x1122334455667788, 0x1122334455667788], &mut passed, &mut failed);
        check("memset_i64 rest untouched", &dst[2..], &[0, 0], &mut passed, &mut failed);
    }
    {
        let mut dst = [7i64; 2];
        let r = mem_set_i64(&mut dst, -1, 0);
        check("memset_i64 size=0", r, Ok(0), &mut passed, &mut failed);
    }
    {
        let mut dst = [0i64; 1];
        let r = mem_set_i64(&mut dst, 1, 2); // size is WORD count; 2 > 1
        check("memset_i64 size(words)>len -> Size", r, Err(HolyCStrErr::Size), &mut passed, &mut failed);
    }

    // `mem_set` alias used above as mem_set_fn to avoid name clash in this gate
    let _ = mem_set as fn(&mut [u8], u8, usize) -> Result<usize, HolyCStrErr>;

    println!("================ MILESTONE 5 SLICE 2 RESULTS ================");
    println!("Passed: {}, Failed: {}", passed, failed);
    if failed == 0 {
        println!("M5 SLICE 2 GATE: ALL_PASS");
    } else {
        println!("M5 SLICE 2 GATE: FAILURES_PRESENT");
        std::process::exit(1);
    }
}

fn check<T: PartialEq + std::fmt::Debug>(name: &str, actual: T, expected: T, passed: &mut i32, failed: &mut i32) {
    if actual == expected {
        *passed += 1;
    } else {
        *failed += 1;
        eprintln!("FAIL {}: got {:?}, expected {:?}", name, actual, expected);
    }
}
