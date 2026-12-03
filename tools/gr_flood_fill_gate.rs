//! Standalone host test for `gr_flood_fill_pixels` on a small rectangle. Self-contained + #[path].

#[path = "../src/gr/mod.rs"]
mod gr;

use gr::gr_flood_fill_pixels;

fn main() {
    // 6x6 buffer, border=1, fill=2. Draw rectangle border at (1,1)-(4,4), interior zeros.
    let w=6usize; let h=6usize;
    let mut px = vec![0u8; w*h];
    // border color 1 rectangle inclusive (1,1)-(4,4)
    for x in 1..=4 { px[1*w+x]=1; px[4*w+x]=1; }
    for y in 1..=4 { px[y*w+1]=1; px[y*w+4]=1; }

    println!("=== before ==="); dump(&px,w,h);
    // fill interior from (2,2) color=2 border=1
    gr_flood_fill_pixels(&mut px, w, h, 2, 2, 2, 1);
    println!("=== after flood fill (2,2) color=2 border=1 ==="); dump(&px,w,h);

    // expected: interior (2,2),(3,2),(2,3),(3,3)==2; border==1; outside==0
    let ok = px[2*w+2]==2 && px[2*w+3]==2 && px[3*w+2]==2 && px[3*w+3]==2
        && px[1*w+1]==1 && px[4*w+4]==1 && px[0]==0 && px[w*h-1]==0;
    if ok { println!("GR FLOOD FILL GATE PASS"); } else { println!("GR FLOOD FILL GATE FAIL"); std::process::exit(1); }
}

fn dump(px:&[u8],w:usize,h:usize){
    for y in 0..h { let mut s=String::new(); for x in 0..w { s.push_str(&format!("{} ", px[y*w+x])); } println!("{}", s); }
}
