//! TempleOS HolyC → Rust conversion program.
//!
//! Each submodule here is a faithful Rust conversion of one TempleOS
//! source file (from `extracted_templeos/`, extracted from TempleOS.ISO),
//! preserving Terry Davis's algorithms, constants and data layout.
//! HolyC semantics that differ from Rust (pointer arithmetic, by-ref
//! comparators, `MemCpy` swaps, caller scratch instead of `MAlloc`)
//! are called out in each module header. Conversion status for every
//! TempleOS file is tracked in `TEMPLEOS_RUST_PORT.md` at the repo root.
//!
//! TempleOS is public domain; conversions carry attribution comments
//! naming the exact source file and function for auditability.

pub mod kdate;
pub mod qsort;
