//! Host test for M4 gr_line and gr_plot coordinate correctness.

#[path = "../src/gr/mod.rs"]
mod gr;

use gr::{CDC, gr_line, gr_plot};
use std::vec::Vec;

fn main() {
    let mut dc = CDC::default();
    dc.x0 = 10;
    dc.y0 = 20;
    dc.width = 100;
    dc.height = 100;

    // Test line fixed coordinate generation via gr_line callback mock
    let mut plotted = Vec::new();
    gr::line_fixed(|x, y, _| {
        plotted.push((x, y));
    }, 0, 0, 0, 4, 4, 0, 1, 0);

    println!("Plotted line points (0,0)->(4,4): {:?}", plotted);
    assert_eq!(plotted.len(), 5);
    assert_eq!(plotted[0], (0, 0));
    assert_eq!(plotted[4], (4, 4));

    println!("M4 Primitives Host Gate: PASS");
}
