//! M5 Slice 3 Gate: `holyc2rust` minimal transpiler.
//! Verifies lexer+parser+codegen on a small real HolyC integer subset and
//! compiles the generated `#![no_std]` Rust with `rustc`, plus a differential
//! run vs a hand-written Rust reference. NOT full HolyC. NOT `Sin`/`Cos`.
//! NOT reanchor. no `open`, no FIFO.

#[path = "../tools/holyc2rust.rs"]
mod holyc2rust;

use holyc2rust::transpile;
use std::process::Command;

fn main() {
    let mut passed = 0;
    let mut failed = 0;

    let src = r#"
        // HolyC integer subset
        I64 AddOne(I64 x) { return x + 1; }
        I64 SumTo(I64 n) {
            I64 s = 0;
            I64 i = 1;
            while (i <= n) { s = s + i; i = i + 1; }
            return s;
        }
        I64 Max2(I64 a, I64 b) { if (a > b) { return a; } else { return b; } }
        U8 Inc8(U8 x) { return x + 1; }
        U0 Noop() { }
    "#;

    let rs = match transpile(src) {
        Ok(rs) => rs,
        Err(e) => { eprintln!("transpile error: {}", e); std::process::exit(1); }
    };

    check("emits no_std", rs.contains("#![no_std]"), true, &mut passed, &mut failed);
    check("emits AddOne i64", rs.contains("pub fn AddOne(x: i64) -> i64"), true, &mut passed, &mut failed);
    check("emits SumTo", rs.contains("pub fn SumTo(n: i64) -> i64"), true, &mut passed, &mut failed);
    check("emits Max2", rs.contains("pub fn Max2(a: i64,b: i64) -> i64"), true, &mut passed, &mut failed);
    check("emits Inc8 u8", rs.contains("pub fn Inc8(x: u8) -> u8"), true, &mut passed, &mut failed);
    check("emits U0 unit", rs.contains("pub fn Noop() -> ()"), true, &mut passed, &mut failed);
    check("wrapping_add", rs.contains("wrapping_add"), true, &mut passed, &mut failed);
    check("while loop", rs.contains("while "), true, &mut passed, &mut failed);
    check("no float emitted", !rs.contains("f64") && !rs.contains("f32"), true, &mut passed, &mut failed);

    // ---- compile generated no_std Rust ----
    let tmp = std::env::temp_dir();
    let gen = tmp.join("m5_slice3_gen.rs");
    let rlib = tmp.join("libm5slice3.rlib");
    std::fs::write(&gen, &rs).unwrap();

    let compile = Command::new("rustc")
        .args(["--edition", "2021", "--crate-type=lib", "--crate-name", "m5slice3"])
        .arg(&gen).arg("-o").arg(&rlib)
        .output().expect("rustc");
    check("rustc compiles generated", compile.status.success(), true, &mut passed, &mut failed);
    if !compile.status.success() {
        eprintln!("--- generated ---\n{}\n--- stderr ---\n{}", rs, String::from_utf8_lossy(&compile.stderr));
    }

    // ---- differential: generated vs hand-written Rust reference ----
    let test_main = tmp.join("m5_slice3_test.rs");
    let test_src = format!(
        "extern crate m5slice3;\nfn main(){{\n\
         assert_eq!(m5slice3::AddOne(41),42);\n\
         assert_eq!(m5slice3::SumTo(5),15);\n\
         assert_eq!(m5slice3::SumTo(100),5050);\n\
         assert_eq!(m5slice3::Max2(3,7),7);\n\
         assert_eq!(m5slice3::Max2(9,2),9);\n\
         assert_eq!(m5slice3::Inc8(255u8),0u8); /* u8 wrapping */\n\
         m5slice3::Noop();\n\
         }}\n");
    std::fs::write(&test_main, test_src).unwrap();
    let testbin = tmp.join("m5slice3_test");
    let build = Command::new("rustc").args(["--edition","2021"]).arg(&test_main)
        .arg("--extern").arg(format!("m5slice3={}", rlib.display())).arg("-o").arg(&testbin)
        .output().expect("rustc test");
    if !build.status.success() { eprintln!("test build stderr {}", String::from_utf8_lossy(&build.stderr)); }
    let run = if build.status.success() { Command::new(&testbin).output().ok() } else { None };
    check("differential run", run.map(|o| o.status.success()).unwrap_or(false), true, &mut passed, &mut failed);

    // ---- error handling: no silent wrong results ----
    let bad = transpile("I64 Broken(I64 x { return x; }");
    check("malformed rejected", bad.is_err(), true, &mut passed, &mut failed);
    let bad2 = transpile("I64 X(){ return 1 + ; }");
    check("malformed expr rejected", bad2.is_err(), true, &mut passed, &mut failed);

    println!("================ MILESTONE 5 SLICE 3 RESULTS ================");
    println!("Passed: {}, Failed: {}", passed, failed);
    if failed == 0 { println!("M5 SLICE 3 GATE: ALL_PASS"); } else { println!("M5 SLICE 3 GATE: FAILURES_PRESENT"); std::process::exit(1); }
}

fn check<T: PartialEq + std::fmt::Debug>(name: &str, actual: T, expected: T, passed: &mut i32, failed: &mut i32) {
    if actual == expected { *passed += 1; } else { *failed += 1; eprintln!("FAIL {}: got {:?}, expected {:?}", name, actual, expected); }
}
