//! Milestone 3 Gate 2: narrow renderer dump (plain text + 16-color, no links, no mouse).
//! Pure no-screenshot checkable output. First screenful only.

use std::fs;

#[path = "../src/doldoc.rs"]
mod doldoc;

use doldoc::{DocParser, DocNode, Color, MAX_NODES};

const COLS: usize = 98;   // 816 / CELL_W_PX(8)*... conservative; 98 cols
const ROWS: usize = 43;   // 704 / 16 conservative

#[derive(Clone, Copy)]
struct Cell { ch: u8, fg: u8 }
impl Cell { fn blank() -> Self { Cell { ch: b' ', fg: 15 } } }

fn color_index(c: Color) -> u8 { c as u8 }

fn render_first_screenful(input: &str) -> (Vec<Cell>, usize, usize) {
    let mut grid = vec![Cell::blank(); COLS * ROWS];
    let mut nodes = [DocNode::Text(""); MAX_NODES];
    let mut parser = DocParser::new(input);
    let count = parser.parse_all(&mut nodes);

    let mut x = 0usize; let mut y = 0usize; let mut fg = 15u8;

    let mut emit = |ch: u8, fg: u8, x: &mut usize, y: &mut usize, grid: &mut [Cell]| {
        match ch {
            b'\n' => { *y += 1; *x = 0; }
            b'\t' => { *x = (*x / 4 + 1) * 4; }
            0x20..=0x7e => {
                if *x < COLS && *y < ROWS { let i = *y * COLS + *x; grid[i] = Cell { ch, fg }; }
                *x += 1;
            }
            _ => { /* non-ascii -> '?' like console::draw_char_at */
                if *x < COLS && *y < ROWS { let i = *y * COLS + *x; grid[i] = Cell { ch: b'?', fg }; }
                *x += 1;
            }
        }
    };

    for n in 0..count {
        match nodes[n] {
            DocNode::Text(s) => { for &b in s.as_bytes() { emit(b, fg, &mut x, &mut y, &mut grid); if y >= ROWS { break; } } }
            DocNode::NewLine => { y += 1; x = 0; }
            DocNode::SetFg(c) => { fg = match c { Some(col) => color_index(col), None => 15 }; }
            DocNode::SetBg(_) => {} // Gate2: fg only
            DocNode::WordWrap(_) => {} // Gate2 gap
            DocNode::Highlight(_) => {} // Gate2 gap
            DocNode::Tree { .. } => {} // Gate2 gap
            DocNode::Indent(_) => {} // Gate2 gap
            DocNode::Link { tag, .. } => { // passive link: draw tag in light cyan, no hit-test
                for &b in tag.as_bytes() { emit(b, 11, &mut x, &mut y, &mut grid); if y >= ROWS { break; } }
            }
        }
        if y >= ROWS { break; }
    }
    (grid, x, y)
}

fn main() {
    let path = "extracted_templeos/Doc/RedSea.DD";
    let full = fs::read_to_string(path).expect("read");
    // first screenful only: limit input
    let screen_input = full.chars().take(1500).collect::<String>();

    let (grid, cx, cy) = render_first_screenful(&screen_input);

    println!("=== GATE 2 DUMP ({}x{}, fg-only, no links, no screenshot) ===", COLS, ROWS);
    println!("cursor=({},{})", cx, cy);
    // print non-empty rows
    for r in 0..ROWS {
        let row = &grid[r * COLS..(r + 1) * COLS];
        let s: String = row.iter().map(|c| c.ch as char).collect();
        if s.trim_end().is_empty() { continue; }
        let fgchanges: Vec<u8> = row.iter().map(|c| c.fg).collect();
        println!("ROW {:02} fg={:?} |{}|", r, &fgchanges[..fgchanges.len().min(8)], s.trim_end());
    }
    println!("=== END GATE 2 DUMP ===");
}
