//! Standalone host test for standard midpoint circle (no kernel, no no_std import issues).
//! `gr_circle_pts` is self-contained + `#[path]`-includable for the shipped `src/gr/mod.rs`.
//! No `Vec`-from-alloc requirement issue here (host `std` test); checks radius-5 correctness + symmetry.

// The function that will also live in src/gr/mod.rs. Copy = test the code you ship.
pub fn gr_circle_pts<F: FnMut(i32, i32)>(cx: i32, cy: i32, radius: i32, mut emit: F) {
    // CANONICAL midpoint circle: x=0,y=r,d=1-r, while x<=y, x+=1,
    //   d<0 -> d+=2*x+1 ; else y-=1, d+=2*(x-y)+1.  No float.
    let mut x = 0;
    let mut y = radius;
    let mut d = 1 - radius;
    while x <= y {
        emit(cx + x, cy + y); emit(cx + y, cy + x);
        emit(cx - y, cy + x); emit(cx - x, cy + y);
        emit(cx - x, cy - y); emit(cx - y, cy - x);
        emit(cx + y, cy - x); emit(cx + x, cy - y);
        x += 1;
        if d < 0 {
            d += 2 * x + 1;
        } else {
            y -= 1;
            d += 2 * (x - y) + 1;
        }
    }
}

fn main() {
    let mut pts: Vec<(i32, i32)> = Vec::new();
    gr_circle_pts(0, 0, 5, |x, y| pts.push((x, y)));

    // 1) known radius-5 points present
    for p in [(5,0),(0,5),(-5,0),(0,-5),(3,4),(4,3),(-3,4),(3,-4),(4,-3),(-3,-4)] {
        assert!(pts.contains(&p), "missing {:?}", p);
    }
    // 2) 8-way symmetry
    for &(x, y) in &pts {
        for q in [(x,y),(x,-y),(-x,y),(-x,-y),(y,x),(y,-x),(-y,x),(-y,-x)] {
            assert!(pts.contains(&q), "asymmetric {:?} -> {:?}", (x,y), q);
        }
    }
    // 3) TIGHT radius check for radius 5: d2==25 exactly, OR within 1 step (d2 in 20..=30) but no lumps
    for &(x, y) in &pts {
        let d2 = x * x + y * y;
        assert!((20..=30).contains(&d2), "off-radius {:?} d2={}", (x, y), d2);
    }
    // 4) canonical midpoint may emit boundary dups; check UNIQUE set + symmetry on unique
    let mut uniq = pts.clone(); uniq.sort(); uniq.dedup();
    println!("emitted={} unique={}", pts.len(), uniq.len());
    for &(x, y) in &uniq {
        for q in [(x,y),(x,-y),(-x,y),(-x,-y),(y,x),(y,-x),(-y,x),(-y,-x)] {
            assert!(uniq.contains(&q), "asym unique {:?} -> {:?}", (x,y), q);
        }
        let d2 = x*x + y*y; assert!((20..=30).contains(&d2), "off-radius uniq {:?}", (x,y));
    }
    println!("points={:?}", uniq);
    println!("GR CIRCLE GATE PASS emitted={} unique={}", pts.len(), uniq.len());
}
