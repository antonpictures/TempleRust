//! M5 Slice 4 (Option 1) Gate: self-contained integer-only no-trig HolyC ->
//! holyc2rust. NOT a Terry file. NOT trig. NOT screen. NOT `Transform.HC`.
//! Verifies emitted no_std integer Rust + `gr_line`/`gr_plot` calls + no F64.
//! Kernel adaptation + screen NOT claimed. `holyc2rust` subset.

#[path = "../tools/holyc2rust.rs"]
mod holyc2rust;

use holyc2rust::transpile;

fn main() {
    let mut passed = 0;
    let mut failed = 0;

    let src = std::fs::read_to_string("tools/slice4_integer_gr.HC").expect("read slice4 .HC");
    let rs = match transpile(&src) { Ok(rs) => rs, Err(e) => { eprintln!("transpile: {}", e); std::process::exit(1); } };

    check("no_std", rs.contains("#![no_std]"), true, &mut passed, &mut failed);
    check("RectBorder", rs.contains("pub fn RectBorder(x: i64,y: i64,w: i64,h: i64,c: i64) -> i64"), true, &mut passed, &mut failed);
    check("PlotCorners", rs.contains("pub fn PlotCorners(x: i64,y: i64,w: i64,h: i64,c: i64) -> i64"), true, &mut passed, &mut failed);
    check("gr_line emitted", rs.contains("gr_line("), true, &mut passed, &mut failed);
    check("gr_plot emitted", rs.contains("gr_plot("), true, &mut passed, &mut failed);
    check("wrapping integer", rs.contains("wrapping_add") && rs.contains("wrapping_mul"), true, &mut passed, &mut failed);
    check("no F64", !rs.contains("f64") && !rs.contains("f32"), true, &mut passed, &mut failed);
    check("no Sin", !rs.contains("Sin"), true, &mut passed, &mut failed);
    check("no Cos", !rs.contains("Cos"), true, &mut passed, &mut failed);
    check("return area", rs.contains("w.wrapping_mul(h)"), true, &mut passed, &mut failed);
    check("return 4", rs.contains("return 4"), true, &mut passed, &mut failed);

    println!("================ MILESTONE 5 SLICE 4 RESULTS ================");
    println!("Passed: {}, Failed: {}", passed, failed);
    if failed == 0 { println!("M5 SLICE 4 GATE: ALL_PASS"); } else { println!("M5 SLICE 4 GATE: FAILURES_PRESENT"); std::process::exit(1); }
}

fn check<T: PartialEq + std::fmt::Debug>(name: &str, actual: T, expected: T, passed: &mut i32, failed: &mut i32) {
    if actual == expected { *passed += 1; } else { *failed += 1; eprintln!("FAIL {}: got {:?}, expected {:?}", name, actual, expected); }
}
