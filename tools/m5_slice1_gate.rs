//! Milestone 5 Slice 1 Gate: Differential host test for 5 pure integer math functions.
//! Tests 20 edge-case vectors against hand-computed HolyC truth values.
//! Source semantics derived from extracted_templeos/Kernel/KernelB.HH.

#[path = "../src/holyc/slice1_math.rs"]
mod slice1_math;

use slice1_math::{abs_i64, min_i64, max_i64, sign_i64, clamp_i64};

fn main() {
    let mut passed = 0;
    let mut failed = 0;

    // 1. abs_i64 checks
    check("abs_i64(0)", abs_i64(0), 0, &mut passed, &mut failed);
    check("abs_i64(5)", abs_i64(5), 5, &mut passed, &mut failed);
    check("abs_i64(-5)", abs_i64(-5), 5, &mut passed, &mut failed);
    check("abs_i64(i64::MIN+1)", abs_i64(i64::MIN + 1), i64::MAX, &mut passed, &mut failed);

    // 2. min_i64 checks
    check("min_i64(5, 10)", min_i64(5, 10), 5, &mut passed, &mut failed);
    check("min_i64(-5, 10)", min_i64(-5, 10), -5, &mut passed, &mut failed);
    check("min_i64(7, 7)", min_i64(7, 7), 7, &mut passed, &mut failed);
    check("min_i64(i64::MIN, i64::MAX)", min_i64(i64::MIN, i64::MAX), i64::MIN, &mut passed, &mut failed);

    // 3. max_i64 checks
    check("max_i64(5, 10)", max_i64(5, 10), 10, &mut passed, &mut failed);
    check("max_i64(-5, 10)", max_i64(-5, 10), 10, &mut passed, &mut failed);
    check("max_i64(7, 7)", max_i64(7, 7), 7, &mut passed, &mut failed);
    check("max_i64(i64::MIN, i64::MAX)", max_i64(i64::MIN, i64::MAX), i64::MAX, &mut passed, &mut failed);

    // 4. sign_i64 checks
    check("sign_i64(0)", sign_i64(0), 0, &mut passed, &mut failed);
    check("sign_i64(42)", sign_i64(42), 1, &mut passed, &mut failed);
    check("sign_i64(-42)", sign_i64(-42), -1, &mut passed, &mut failed);
    check("sign_i64(i64::MIN)", sign_i64(i64::MIN), -1, &mut passed, &mut failed);
    check("sign_i64(i64::MAX)", sign_i64(i64::MAX), 1, &mut passed, &mut failed);

    // 5. clamp_i64 checks
    check("clamp_i64(5, 0, 10)", clamp_i64(5, 0, 10), 5, &mut passed, &mut failed);
    check("clamp_i64(-5, 0, 10)", clamp_i64(-5, 0, 10), 0, &mut passed, &mut failed);
    check("clamp_i64(15, 0, 10)", clamp_i64(15, 0, 10), 10, &mut passed, &mut failed);
    check("clamp_i64(100, -50, 50)", clamp_i64(100, -50, 50), 50, &mut passed, &mut failed);
    // inverted bounds lo>hi: Terry CMOVL then CMOVG. num<lo->lo, then >hi->hi. NO panic.
    check("clamp_i64(5, 10, 0)", clamp_i64(5, 10, 0), 0, &mut passed, &mut failed);
    check("clamp_i64(15, 10, 0)", clamp_i64(15, 10, 0), 0, &mut passed, &mut failed);
    check("clamp_i64(-5, 10, 0)", clamp_i64(-5, 10, 0), 0, &mut passed, &mut failed);

    println!("================ MILESTONE 5 SLICE 1 RESULTS ================");
    println!("Passed: {}, Failed: {}", passed, failed);
    if failed == 0 {
        println!("M5 SLICE 1 GATE: ALL_PASS");
    } else {
        println!("M5 SLICE 1 GATE: FAILURES_PRESENT");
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
