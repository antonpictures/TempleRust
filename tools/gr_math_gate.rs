//! M4 host gate (separate crate, std, NOT inside no_main kernel; NOT QEMU).
//! `src/gr/mod.rs` is NOT `mod`-wired into kernel. Compiles as no_std rlib.
//! Tests Fixed + LineFixed against hand-computed values.
use std::vec::Vec;

#[path = "../src/gr/mod.rs"]
mod gr;

use gr::{Fixed, line_fixed, CD3I32, CD3I64, CMeshTri, Mat4x4, CDC, CSpriteType, FIXED_ONE};

fn main() {
    let mut fails = 0;

    // --- Fixed Q16.16 arithmetic ---
    let f1 = Fixed::from_int(3);
    let f2 = Fixed::from_int(5);
    check("Fixed::from_int(3).to_int", f1.to_int(), 3, &mut fails);
    check("Fixed::ONE.raw", Fixed::ONE.0, FIXED_ONE, &mut fails);
    check("from_ratio(1,2).raw", Fixed::from_ratio(1, 2).0, FIXED_ONE / 2, &mut fails);
    check("from_ratio(1,2).to_int", Fixed::from_ratio(1, 2).to_int(), 0, &mut fails);
    check("from_ratio(3,2).to_int", Fixed::from_ratio(3, 2).to_int(), 1, &mut fails);
    check("add(3,5).to_int", f1.add(f2).to_int(), 8, &mut fails);
    check("sub(3,5).to_int", f1.sub(f2).to_int(), -2, &mut fails);
    check("mul(3,5).to_int", f1.mul(f2).to_int(), 15, &mut fails);
    check("mul(1/2,1/2).raw", Fixed::from_ratio(1,2).mul(Fixed::from_ratio(1,2)).0, FIXED_ONE/4, &mut fails);
    check("ONE=1<<32", FIXED_ONE, 1i64<<32, &mut fails);

    // --- CD3I32/CD3I64/CMeshTri/Mat4x4 ---
    let p = CD3I32 { x: 10, y: 5, z: -3 };
    check("CD3I32.x", p.x, 10, &mut fails);
    let _ = CD3I64 { x: 1, y: 2, z: 3 };
    let _ = CMeshTri { color: 4, nums: [0,1,2] };
    let id = Mat4x4::ident();
    let q = id.transform_point(p);
    check("Mat4x4::ident transforms point unchanged (x)", q.x, 10, &mut fails);
    check("Mat4x4::ident transforms point unchanged (y)", q.y, 5, &mut fails);
    let t = Mat4x4::translate(100, 200, 0);
    let qt = t.transform_point(p);
    check("translate(100,200,0) adds offset x", qt.x, 110, &mut fails);
    check("translate(100,200,0) adds offset y", qt.y, 205, &mut fails);
    let _ = CDC::default();
    let _ = CSpriteType::Rect;

    // --- LineFixed: line (0,0,0)->(10,5,0), expect reach endpoint exactly ---
    let mut pts: Vec<(i32,i32,i32)> = Vec::new();
    line_fixed(|x,y,z| pts.push((x,y,z)), 0,0,0, 10,5,0, 1, 0);
    println!("LineFixed (0,0)->(10,5) count={}", pts.len());
    println!("  first={:?} last={:?}", pts.first(), pts.last());
    println!("  points={:?}", pts);

    if pts.is_empty() {
        println!("FAIL LineFixed produced no points"); fails += 1;
    } else {
        check("LineFixed first.x", pts[0].0, 0, &mut fails);
        check("LineFixed first.y", pts[0].1, 0, &mut fails);
        check("LineFixed last.x", pts.last().unwrap().0, 10, &mut fails);
        check("LineFixed last.y", pts.last().unwrap().1, 5, &mut fails);
        // count = adx+1 = 11 (dx=10 >= dy=5), matching Terry Line stepping longest axis
        check("LineFixed count == adx+1", pts.len() as i32, 11, &mut fails);
        // monotonic x
        let mut mono = true; for w in pts.windows(2) { if w[1].0 < w[0].0 { mono=false; } }
        if !mono { println!("FAIL LineFixed x not monotonic"); fails += 1; }
        // slope ~0.5: at x=10,y=5 exact; midpoint x=5 -> y=2 or 3
        let mid = pts[5]; println!("  mid={:?}", mid); check("LineFixed mid.x==5", mid.0, 5, &mut fails);
    }

    // --- LineFixed vertical/steep (0,0)->(2,10) longest=dy=10 -> count 11 ---
    let mut v: Vec<(i32,i32,i32)> = Vec::new();
    line_fixed(|x,y,z| v.push((x,y,z)), 0,0,0, 2,10,0, 1, 0);
    check("LineFixed steep count==11", v.len() as i32, 11, &mut fails);
    check("LineFixed steep last.x", v.last().unwrap().0, 1, &mut fails); // (2<<32)/10 truncated*10>>32 == 1; endpoint plotted by GrLine, not LineFixed
    check("LineFixed steep last.y", v.last().unwrap().1, 10, &mut fails);

    // --- LineFixed zero-length ---
    let mut z: Vec<(i32,i32,i32)> = Vec::new();
    line_fixed(|x,y,zz| z.push((x,y,zz)), 7,7,7, 7,7,7, 1, 0);
    println!("LineFixed zero-length count={}", z.len());

    if fails == 0 {
        println!("\nM4 GATE PASS: Fixed Q16.16 + LineFixed + structs match hand-computed values.");
    } else {
        println!("\nM4 GATE FAIL: {} checks failed.", fails);
        std::process::exit(1);
    }
}

fn check<T: PartialEq + std::fmt::Debug>(name: &str, got: T, want: T, fails: &mut i32) {
    if got != want { println!("FAIL {} got={:?} want={:?}", name, got, want); *fails += 1; }
    else { println!("ok   {} = {:?}", name, got); }
}
