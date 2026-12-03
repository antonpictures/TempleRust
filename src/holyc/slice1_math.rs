//! M5 Slice 1: Pure no_std integer math module matching Terry's `KernelB.HH` semantics.

#![no_std]

pub fn abs_i64(i: i64) -> i64 { i.abs() }
pub fn min_i64(n1: i64, n2: i64) -> i64 { n1.min(n2) }
pub fn max_i64(n1: i64, n2: i64) -> i64 { n1.max(n2) }
pub fn sign_i64(i: i64) -> i64 { i.signum() }
pub fn clamp_i64(num: i64, lo: i64, hi: i64) -> i64 {
    // Matches Terry's _CLAMP_I64 x86 assembly in Kernel/KUtils.HC:
    //   CMP RAX,RCX ; CMOVL RAX,RCX  (if num < lo, num=lo)
    //   CMP RAX,RDX ; CMOVG RAX,RDX  (if num > hi, num=hi)
    // NO panic on lo>hi! Order: first clamp lower bound, then upper bound.
    let mut num = num;
    if num < lo { num = lo; }
    if num > hi { num = hi; }
    num
}
