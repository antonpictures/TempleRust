//! TICTACTOE — an original 3x3 integer-only Ring-0 game for TempleRust.
//! Ring-0 Rust: no floats, no allocation, no upstream code.
//! Keys `1`..`9` place X (top-left=1, bottom-right=9), `n` starts a new
//! game, `q` quits back to the shell. The kernel plays O with minimax,
//! so a perfect human can only draw.

use crate::{console, keyboard};

const CELL: isize = 120;
const OX: isize = 140;
const OY: isize = 170;
const GRID_COLOR: u8 = 6;
const X_COLOR: u8 = 14;
const O_COLOR: u8 = 11;
const WIN_COLOR: u8 = 10;

const LINES: [[usize; 3]; 8] = [
    [0, 1, 2], [3, 4, 5], [6, 7, 8],
    [0, 3, 6], [1, 4, 7], [2, 5, 8],
    [0, 4, 8], [2, 4, 6],
];

static mut BOARD: [u8; 9] = [0; 9];
static mut TURN: u8 = 1;
static mut RESULT: u8 = 0; // 0=playing, 1=X wins, 2=O wins, 3=draw
static mut WINS: u32 = 0;
static mut LOSSES: u32 = 0;
static mut DRAWS: u32 = 0;

/// (human wins, kernel wins, draws) for the host telemetry gate.
pub fn tictactoe_stats() -> (u32, u32, u32) {
    unsafe { (WINS, LOSSES, DRAWS) }
}

unsafe fn reset_board() {
    BOARD = [0; 9];
    TURN = 1;
    RESULT = 0;
}

fn winner(b: &[u8; 9]) -> u8 {
    for line in LINES.iter() {
        let a = b[line[0]];
        if a != 0 && a == b[line[1]] && a == b[line[2]] {
            return a;
        }
    }
    0
}

fn full(b: &[u8; 9]) -> bool {
    for i in 0..9 {
        if b[i] == 0 {
            return false;
        }
    }
    true
}

/// Depth-aware minimax over the fixed 9-cell array; no heap, depth <= 9.
fn minimax(b: &[u8; 9], turn: u8, me: u8, depth: i32) -> i32 {
    let w = winner(b);
    if w != 0 {
        return if w == me { 10 - depth } else { depth - 10 };
    }
    if full(b) {
        return 0;
    }
    let mut best = if turn == me { -100 } else { 100 };
    for i in 0..9 {
        if b[i] == 0 {
            let mut nb = *b;
            nb[i] = turn;
            let s = minimax(&nb, if turn == 1 { 2 } else { 1 }, me, depth + 1);
            if turn == me {
                if s > best { best = s; }
            } else if s < best {
                best = s;
            }
        }
    }
    best
}

fn ai_move() -> usize {
    unsafe {
        let mut best_i = 0usize;
        let mut best_s = -100;
        for i in 0..9 {
            if BOARD[i] == 0 {
                let mut nb = BOARD;
                nb[i] = 2;
                let s = minimax(&nb, 1, 2, 1);
                if s > best_s {
                    best_s = s;
                    best_i = i;
                }
            }
        }
        best_i
    }
}

fn cell_rect(idx: usize) -> (isize, isize, isize, isize) {
    let c = (idx % 3) as isize;
    let r = (idx / 3) as isize;
    let x0 = OX + c * CELL;
    let y0 = OY + r * CELL;
    (x0, y0, x0 + CELL, y0 + CELL)
}

/// Integer Bresenham line; console::plot_line is horizontal-only.
fn line(x0: isize, y0: isize, x1: isize, y1: isize, c: u8) {
    let mut x = x0;
    let mut y = y0;
    let dx = if x1 > x0 { x1 - x0 } else { x0 - x1 };
    let dy = if y1 > y0 { y1 - y0 } else { y0 - y1 };
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx - dy;
    loop {
        console::plot(x, y, c);
        if x == x1 && y == y1 { break; }
        let e2 = 2 * err;
        if e2 > -dy { err -= dy; x += sx; }
        if e2 < dx { err += dx; y += sy; }
    }
}

fn thick_h(x0: isize, x1: isize, y: isize, c: u8) {
    line(x0, y, x1, y, c);
    line(x0, y + 1, x1, y + 1, c);
}

fn thick_v(y0: isize, y1: isize, x: isize, c: u8) {
    let mut y = y0;
    while y <= y1 {
        console::plot(x, y, c);
        console::plot(x + 1, y, c);
        y += 1;
    }
}

fn draw_grid() {
    let right = OX + 3 * CELL;
    let bottom = OY + 3 * CELL;
    thick_h(OX - 2, right + 2, OY - 2, GRID_COLOR);
    thick_h(OX - 2, right + 2, bottom + 1, GRID_COLOR);
    thick_v(OY - 2, bottom + 2, OX - 2, GRID_COLOR);
    thick_v(OY - 2, bottom + 2, right + 1, GRID_COLOR);
    thick_v(OY, bottom, OX + CELL, GRID_COLOR);
    thick_v(OY, bottom, OX + 2 * CELL, GRID_COLOR);
    thick_h(OX, right, OY + CELL, GRID_COLOR);
    thick_h(OX, right, OY + 2 * CELL, GRID_COLOR);
}

fn draw_x(idx: usize, c: u8) {
    let (x0, y0, x1, y1) = cell_rect(idx);
    let m = 22;
    line(x0 + m, y0 + m, x1 - m, y1 - m, c);
    line(x0 + m + 1, y0 + m, x1 - m + 1, y1 - m, c);
    line(x0 + m, y1 - m, x1 - m, y0 + m, c);
    line(x0 + m + 1, y1 - m, x1 - m + 1, y0 + m, c);
}

fn isqrt(n: usize) -> usize {
    if n == 0 { return 0; }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

fn draw_o(idx: usize, c: u8) {
    let (x0, y0, x1, y1) = cell_rect(idx);
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let r: usize = 34;
    let mut dy = -(r as isize);
    while dy <= r as isize {
        let v = r * r - ((dy * dy) as usize);
        let dx = isqrt(v) as isize;
        console::plot(cx + dx, cy + dy, c);
        console::plot(cx - dx, cy + dy, c);
        console::plot(cx + dx - 1, cy + dy, c);
        console::plot(cx - dx + 1, cy + dy, c);
        dy += 1;
    }
}

fn cell_center(idx: usize) -> (isize, isize) {
    let (x0, y0, x1, y1) = cell_rect(idx);
    ((x0 + x1) / 2, (y0 + y1) / 2)
}

fn draw_win_line(cells: &[usize; 3]) {
    let (ax, ay) = cell_center(cells[0]);
    let (bx, by) = cell_center(cells[2]);
    line(ax, ay, bx, by, WIN_COLOR);
    line(ax, ay + 1, bx, by + 1, WIN_COLOR);
    line(ax, ay - 1, bx, by - 1, WIN_COLOR);
}

fn dec(mut v: u32, out: &mut [u8]) -> usize {
    let mut tmp = [0u8; 10];
    let mut t = 0usize;
    if v == 0 { tmp[0] = b'0'; t = 1; }
    while v > 0 && t < tmp.len() {
        tmp[t] = b'0' + (v % 10) as u8;
        t += 1;
        v /= 10;
    }
    let mut n = 0usize;
    while n < t && n < out.len() {
        out[n] = tmp[t - 1 - n];
        n += 1;
    }
    n
}

fn draw_hud() {
    console::draw_text(OX as usize, 6, "TICTACTOE  you=X  kernel=O  n=new  q=quit", console::YELLOW);
    unsafe {
        let mut b = [0u8; 64];
        let mut n = 0usize;
        for &c in b"wins " { b[n] = c; n += 1; }
        n += dec(WINS, &mut b[n..]);
        for &c in b"  losses " { b[n] = c; n += 1; }
        n += dec(LOSSES, &mut b[n..]);
        for &c in b"  draws " { b[n] = c; n += 1; }
        n += dec(DRAWS, &mut b[n..]);
        if let Ok(s) = core::str::from_utf8(&b[..n]) {
            console::draw_text(OX as usize, OY as usize + 3 * CELL as usize + 10, s, console::LIGHT_CYAN);
        }
        let msg = match RESULT {
            1 => "YOU WIN",
            2 => "KERNEL WINS",
            3 => "DRAW",
            _ => if TURN == 1 { "YOUR MOVE  1..9" } else { "KERNEL THINKING" },
        };
        console::draw_text(OX as usize, OY as usize + 3 * CELL as usize + 26, msg, console::WHITE);
    }
}

fn draw() {
    console::clear_canvas();
    draw_grid();
    unsafe {
        for i in 0..9 {
            if BOARD[i] == 1 {
                draw_x(i, X_COLOR);
            } else if BOARD[i] == 2 {
                draw_o(i, O_COLOR);
            }
        }
        for ln in LINES.iter() {
            let a = BOARD[ln[0]];
            if a != 0 && a == BOARD[ln[1]] && a == BOARD[ln[2]] {
                draw_win_line(ln);
                break;
            }
        }
    }
    draw_hud();
}

/// Blocking game loop. Returns to the shell on `q`.
pub fn tictactoe_loop() {
    unsafe { reset_board(); }
    console::puts("TICTACTOE - keys 1..9 place X, n new game, q quit\n");
    let mut dirty = true;
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'n' | b'N' => {
                    unsafe { reset_board(); }
                    dirty = true;
                }
                b'1'..=b'9' => {
                    let i = (ch - b'1') as usize;
                    unsafe {
                        if RESULT == 0 && TURN == 1 && BOARD[i] == 0 {
                            BOARD[i] = 1;
                            TURN = 2;
                            // Copy out by value; taking &BOARD would create a
                            // shared reference to a static mut (Rust 2024 lint).
                            let snapshot = BOARD;
                            let w = winner(&snapshot);
                            if w != 0 {
                                RESULT = w;
                                if w == 1 { WINS += 1; } else { LOSSES += 1; }
                            } else if full(&snapshot) {
                                RESULT = 3;
                                DRAWS += 1;
                            } else {
                                let ai = ai_move();
                                BOARD[ai] = 2;
                                TURN = 1;
                                let snapshot2 = BOARD;
                                let w2 = winner(&snapshot2);
                                if w2 != 0 {
                                    RESULT = w2;
                                    if w2 == 1 { WINS += 1; } else { LOSSES += 1; }
                                } else if full(&snapshot2) {
                                    RESULT = 3;
                                    DRAWS += 1;
                                }
                            }
                        }
                    }
                    dirty = true;
                }
                _ => {}
            }
        }
        // Only redraw on a state change: no flicker between moves.
        if dirty {
            draw();
            dirty = false;
        }
        let t0 = crate::llama::rdtsc();
        while crate::llama::rdtsc().wrapping_sub(t0) < 5_000_000 {}
    }
    console::clear_canvas();
    console::puts("tictactoe exited\n");
}
