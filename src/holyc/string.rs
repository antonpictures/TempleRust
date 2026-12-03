//! Milestone 5 Slice 2: TempleOS HolyC string & memory runtime.
//!
//! Pure `#![no_std]`, no heap, integer-only. Reproduces Terry's exact semantics
//! from `extracted_templeos/Kernel/StrA.HC`, `Kernel/KernelB.HH`, and the
//! assembly in `extracted_templeos/Kernel/KUtils.HC`.
//!
//! Verified against real source:
//!   - `StrLen`  : `_intern IC_STRLEN 0x84`, no HolyC body. NUL-terminated scan.
//!   - `StrCmp`  : `_extern _STRCMP`,   StrA.HC:85.   INVERTED sign + st2-NUL quirk.
//!   - `StrNCmp` : `_extern _STRNCMP`,  StrA.HC:153.  n-cap + same inversion + quirk.
//!   - `StrCpy`  : `_extern _STRCPY`,   StrA.HC:64.   `U0`, copy incl NUL. (asm:
//!                 NULL-dst noop / NULL-src store-NUL / UNBOUNDED; safe Rust can't
//!                 match NULL/raw-memory; here: no silent truncation.)
//!   - `MemCmp`  : `_extern _MEMCMP`,   KUtils.HC:69. `REPE_CMPSB`, +1 if arg1>arg2
//!                 else -1, 0 equal; NOT inverted (unlike StrCmp!). size=0->0.
//!   - `MemCpy`  : `_extern _MEMCPY`,   KUtils.HC:54. `REP_MOVSB` forward, size bytes.
//!   - `MemSet`  : `_extern _MEMSET`,   KUtils.HC:2.  `REP_STOSB`, byte val, size bytes.
//!   - `MemSetI64`:`_extern _MEMSET_I64`,KUtils.HC:41.`REP_STOSQ`, size=WORD count.
//!
//! Terry's `_MEMCPY`/`_MEMSET`/`_MEMSET_I64` return advanced raw `U8*`/`I64*`.
//! Safe `#![no_std]` Rust cannot return a pointer past the slice; we return the
//! number of bytes/words written. No silent truncation: capacity/size violations
//! are `Err`, never silent. No panics, no `unsafe`, no allocation.
//!
//! `_STRICMP`, `_STRNICMP`, `StrMatch`, `_STRIMATCH`, `_STRIPMATCH` (case-
//! insensitive / match) exist in source but are intentionally OUT of Slice 2.
//! `ClampU64` etc. unaffected. `Sin`/`Cos` unaffected.

#![no_std]

/// No silent wrong results. Caller violations are reported, never silently clamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolyCStrErr {
    /// Destination slice too small (e.g. `StrCpy` needs `src_len + 1` incl. NUL).
    Capacity,
    /// `size` exceeds a source/destination slice length.
    Size,
}

/// `_intern IC_STRLEN`. Length up to first NUL, or slice length if unterminated.
/// `no silent wrong results`: an unterminated slice returns its full length, not
/// a fabricated NUL. (Terry scans raw memory to NUL; safe Rust is bounded.)
pub fn str_len(s: &[u8]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// `_STRCMP`. Returns `0` equal, `+1`, or `-1`. NOT raw byte difference.
///
/// Reproduces `_STRCMP::` (StrA.HC:85) exactly. NOTE Terry's sign is INVERTED
/// vs C `strcmp`, AND has a st2-NUL quirk:
///   - read st2 byte `b2`; if `b2 == 0`: return `+1` if st1 current byte != 0
///     else `0` (st1-longer-prefix -> +1, NOT inverted here!).   (`JZ @@20`, `SCASB`, `JNE @@10`.)
///   - else if `st1byte == b2`: advance both.                     (`SCASB`, `JE @@05`.)
///   - else if `st1byte > b2`: return `-1`.                       (`JA @@15`, `MOV RAX,-1`.)
///   - else: return `+1`.                                         (`@@10`, `MOV RAX,1`.)
/// Reads NUL-terminated strings. Safe slices are bounded: missing byte -> NUL.
/// Out-of-bounds-raw-memory behavior of TempleOS is not matched (can't safely).
pub fn str_cmp(st1: &[u8], st2: &[u8]) -> i64 {
    let mut i: usize = 0;
    let mut j: usize = 0;
    loop {
        let b2 = st2.get(j).copied().unwrap_or(0);
        if b2 == 0 {
            let b1 = st1.get(i).copied().unwrap_or(0);
            return if b1 != 0 { 1 } else { 0 };
        }
        let b1 = st1.get(i).copied().unwrap_or(0);
        if b1 == b2 {
            i += 1;
            j += 1;
            continue;
        }
        if b1 > b2 {
            return -1; // JA @@15
        }
        return 1; // @@10
    }
}

/// `_STRNCMP`. Compare up to `n` bytes. `n == 0 -> 0`.
///
/// Reproduces `_STRNCMP::` (StrA.HC:153): `RCX=n`; `TEST RCX,RCX;JZ->0`;
/// `DEC RCX`; same `_STRCMP` inversion + st2-NUL quirk (`@@20` reads st1 byte,
/// `JNE -> +1`, else `0`, without consuming it first). ±1, not raw diff.
pub fn str_ncmp(st1: &[u8], st2: &[u8], n: usize) -> i64 {
    let mut i: usize = 0;
    let mut j: usize = 0;
    let mut rcx: usize = n;
    loop {
        if rcx == 0 {
            return 0; // JZ @@25
        }
        rcx -= 1; // DEC RCX
        let b2 = st2.get(j).copied().unwrap_or(0);
        if b2 == 0 {
            let b1 = st1.get(i).copied().unwrap_or(0);
            return if b1 != 0 { 1 } else { 0 }; // @@20
        }
        let b1 = st1.get(i).copied().unwrap_or(0);
        if b1 == b2 {
            i += 1;
            j += 1;
            continue; // JE @@05
        }
        if b1 > b2 {
            return -1; // JA @@15
        }
        return 1; // @@10
    }
}

/// `_STRCPY`. Terry `U0`. Reproduces `_STRCPY::` (StrA.HC:64): copy src
/// C-string INCLUDING terminating NUL to dst.
///
/// asm `_STRCPY`: NULL-dst -> noop; NULL-src -> store single NUL; UNBOUNDED
/// `STOSB`. Safe `#![no_std]` Rust has no NULL slices and can't write past
/// `dst`; `src`/`dst` are `&[u8]`/`&mut [u8]`. **No silent truncation:**
/// requires `dst.len() >= str_len(src) + 1`, else `Err(Capacity)`.
/// src slice is read to first NUL (`str_len`); a src with no NUL copies all +
/// appends NUL. Returns `Ok(str_len(src) + 1)` bytes written. (Terry `U0`.)
pub fn str_cpy(dst: &mut [u8], src: &[u8]) -> Result<usize, HolyCStrErr> {
    let src_len = str_len(src);
    if dst.len() < src_len + 1 {
        return Err(HolyCStrErr::Capacity);
    }
    dst[..src_len].copy_from_slice(&src[..src_len]);
    dst[src_len] = 0;
    Ok(src_len + 1)
}

/// `_MEMCMP`. `I64`. `REPE_CMPSB` over `size` bytes.
///
/// Reproduces `_MEMCMP::` (KUtils.HC:69): `RSI=arg1`, `RDI=arg2`, `RCX=size`;
/// `JZ->0`, `MOV AL,1`, `JA->+1`, else `-1`. **NOT inverted (unlike _STRCMP).**
///   - `arg1byte > arg2byte -> +1`; `< -> -1`; equal-all -> `0`.
///   - `size == 0 -> 0`. NOT raw byte difference.
/// `size <= arg1.len() && size <= arg2.len()` required; else `Err(Size)`.
/// (Terry reads raw memory; safe Rust is bounded; no silent.) `arg1`=dst,`arg2`=src
/// per `KernelB.HH` signature; comparison order preserved. `CLD`.
pub fn mem_cmp(arg1: &[u8], arg2: &[u8], size: usize) -> Result<i64, HolyCStrErr> {
    if size > arg1.len() || size > arg2.len() {
        return Err(HolyCStrErr::Size);
    }
    let mut i: usize = 0;
    while i < size {
        let b1 = arg1[i];
        let b2 = arg2[i];
        if b1 != b2 {
            return Ok(if b1 > b2 { 1 } else { -1 });
        }
        i += 1;
    }
    Ok(0)
}

/// `_MEMCPY`. `U8 *`. `REP_MOVSB` forward (`CLD`), `size` bytes, `RDI=dst,RSI=src`.
///
/// Reproduces `_MEMCPY::` (KUtils.HC:54). `size <= dst.len() && size <= src.len()`
/// required; else `Err(Size)`. **No silent truncation.** Safe `&mut`/`&` Rust
/// already forbids overlapping buffers (Terry forward `REP_MOVSB` would corrupt
/// on `dst > src` overlap; can't match unsafe overlap; no silent corruption).
/// Terry returns advanced `dst + size`; safe Rust returns `Ok(size)`. `CLD`.
pub fn mem_cpy(dst: &mut [u8], src: &[u8], size: usize) -> Result<usize, HolyCStrErr> {
    if size > dst.len() || size > src.len() {
        return Err(HolyCStrErr::Size);
    }
    dst[..size].copy_from_slice(&src[..size]);
    Ok(size)
}

/// `_MEMSET`. `U8 *`. `REP_STOSB`, **byte** `val`, `size` BYTES. (`AL=val`.)
///
/// Reproduces `_MEMSET::` (KUtils.HC:2). `size <= dst.len()`; else `Err(Size)`.
/// No silent. Terry returns advanced `dst+size`; safe returns `Ok(size)`. `CLD`.
/// (`val` is `u8`; asm stores low byte `AL`.)
pub fn mem_set(dst: &mut [u8], val: u8, size: usize) -> Result<usize, HolyCStrErr> {
    if size > dst.len() {
        return Err(HolyCStrErr::Size);
    }
    let mut i: usize = 0;
    while i < size {
        dst[i] = val;
        i += 1;
    }
    Ok(size)
}

/// `_MEMSET_I64`. `I64 *`. `REP_STOSQ`, `val` 64-bit, **`size` = count of i64
/// WORDS, not bytes.** (`RCX=size`, `REP_STOSQ`, `RAX=val`.)
///
/// Reproduces `_MEMSET_I64::` (KUtils.HC:41). `size <= dst.len()`; else
/// `Err(Size)`. No silent. Terry returns advanced `I64*`; safe returns `Ok(size)`.
/// Pure integer, no floats, no alloc. `CLD`. `KernelB.HH:172`.
pub fn mem_set_i64(dst: &mut [i64], val: i64, size: usize) -> Result<usize, HolyCStrErr> {
    if size > dst.len() {
        return Err(HolyCStrErr::Size);
    }
    let mut i: usize = 0;
    while i < size {
        dst[i] = val;
        i += 1;
    }
    Ok(size)
}
