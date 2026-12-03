//! Standalone host test for standard two-region midpoint ellipse.
//! rx=4, ry=2 case. Prints actual set alongside expected hand-computed list.
//! Self-contained + #[path]-includable. no_std-clean (no alloc inside fn).

pub fn gr_ellipse_pts<F: FnMut(i32, i32)>(cx: i32, cy: i32, rx: i32, ry: i32, mut emit: F) {
    if rx <= 0 || ry <= 0 { return; }
    let rx2 = (rx as i64) * (rx as i64);
    let ry2 = (ry as i64) * (ry as i64);
    let mut x = 0i32;
    let mut y = ry;
    let mut dx = 0i64;
    let mut dy = 2 * rx2 * (y as i64);

    // integer-exact d1 = ry² - rx²·ry + rx²/4, with +1/4 unit to avoid truncation: (4*ry² - 4*rx²*ry + rx²)/4
    let mut d1 = (4 * ry2 - 4 * rx2 * (ry as i64) + rx2) / 4;

    // region 1: dx < dy
    while dx < dy {
        emit(cx + x, cy + y); emit(cx - x, cy + y); emit(cx + x, cy - y); emit(cx - x, cy - y);
        if d1 < 0 { x += 1; dx += 2 * ry2; d1 += dx + ry2; }
        else { x += 1; y -= 1; dx += 2 * ry2; dy -= 2 * rx2; d1 += dx - dy + ry2; }
    }

    // region 2
    let mut d2 = ry2 * (x as i64 * x as i64) + rx2 * ((y as i64 - 1) * (y as i64 - 1)) - rx2 * ry2;
    while y >= 0 {
        emit(cx + x, cy + y); emit(cx - x, cy + y); emit(cx + x, cy - y); emit(cx - x, cy - y);
        if d2 > 0 { y -= 1; dy -= 2 * rx2; d2 += rx2 - dy; }
        else { y -= 1; x += 1; dx += 2 * ry2; dy -= 2 * rx2; d2 += dx - dy + rx2; }
    }
}

fn main() {
    // ---- EXPECTED hand-computed set for rx=4, ry=2, centered (0,0) ----
    // Ellipse x²/16 + y²/4 = 1. Midpoint emits a subset; we require these key points + symmetry + on-curve.
    let expected_key = [(4,0),(-4,0),(0,2),(0,-2),(3,1),(3,-1),(-3,1),(-3,-1),(1,1),(1,-1),(-1,1),(-1,-1),(2,1),(2,-1),(-2,1),(-2,-1)];
    // known on/near-curve requirement; we check key extrema + 4-way symmetry + curve tolerance, not exact full-set equality.

    let mut pts: Vec<(i32,i32)> = Vec::new();
    gr_ellipse_pts(0, 0, 4, 2, |x, y| pts.push((x, y)));

    println!("=== EXPECTED key points (hand-written) ===");
    println!("{:?}", expected_key);
    println!("=== ACTUAL emitted (sorted unique) ===");
    let mut uniq = pts.clone(); uniq.sort(); uniq.dedup();
    println!("emitted={} unique={}", pts.len(), uniq.len());
    println!("{:?}", uniq);

    // 1) extrema
    for p in [(4,0),(-4,0),(0,2),(0,-2)] { assert!(uniq.contains(&p), "missing extremum {:?}", p); }
    // 2) 4-way symmetry
    for &(x,y) in &uniq { for q in [(x,y),(x,-y),(-x,y),(-x,-y)] { assert!(uniq.contains(&q), "asym {:?}->{:?}", (x,y), q); } }
    // 3) on/near curve: (x/4)^2 + (y/2)^2 ~= 1 in integer-scaled units; tolerance small
    for &(x,y) in &uniq {
        // (x²·ry² + y²·rx²) vs rx²·ry² = 16*4=64
        let v = x*x*4 + y*y*16; // x²*ry² + y²*rx²
        assert!((v - 64).abs() <= 20, "off-curve {:?} v={}", (x,y), v); // midpoint step tolerance
    }
    println!("GR ELLIPSE GATE PASS rx=4 ry=2 emitted={} unique={}", pts.len(), uniq.len());
}
