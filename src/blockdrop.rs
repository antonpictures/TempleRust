//! DIAMOND DROP — an original falling-block puzzle for TempleRust.
//! Ring-0 Rust, integer-only grid logic, no allocation, no upstream code.
//! This is an homage to the spirit of TempleOS's tiny games, not a port.

use crate::console;
use crate::keyboard;
use crate::llama::rdtsc;

const COLS: usize = 10;
const ROWS: usize = 16;
const CELL: isize = 30;
const OX: isize = 160;
const OY: isize = 40;

static mut BOARD: [[u8; COLS]; ROWS] = [[0; COLS]; ROWS];
static mut SEED: u64 = 0x1234_5678_9ABC_DEF0;
static mut PIECE: usize = 0;
static mut ROT: usize = 0;
static mut PX: i32 = 3;
static mut PY: i32 = 0;
static mut TICKS: u32 = 0;
static mut SCORE: u32 = 0;

// Five original tetromino-like shapes, (dx,dy) in a 4-cell bounding box.
const SHAPES: [[(i32, i32); 4]; 5] = [
    [(0, 0), (1, 0), (2, 0), (3, 0)], // bar
    [(0, 0), (1, 0), (0, 1), (1, 1)], // square
    [(0, 0), (1, 0), (2, 0), (1, 1)], // tee
    [(0, 0), (0, 1), (1, 1), (2, 1)], // ell
    [(1, 0), (2, 0), (0, 1), (1, 1)], // zig
];

fn next_rand() -> u64 {
    unsafe {
        SEED = SEED
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        SEED >> 33
    }
}

fn cells(piece: usize, rot: usize) -> [(i32, i32); 4] {
    let mut out = SHAPES[piece];
    for i in 0..4 {
        let (x, y) = out[i];
        out[i] = match rot & 3 {
            1 => (-y, x),
            2 => (-x, -y),
            3 => (y, -x),
            _ => (x, y),
        };
    }
    let mut minx = out[0].0;
    let mut miny = out[0].1;
    for i in 1..4 {
        if out[i].0 < minx { minx = out[i].0; }
        if out[i].1 < miny { miny = out[i].1; }
    }
    for i in 0..4 {
        out[i].0 -= minx;
        out[i].1 -= miny;
    }
    out
}

fn fits(c: &[(i32, i32); 4], px: i32, py: i32) -> bool {
    unsafe {
        for &(dx, dy) in c.iter() {
            let x = px + dx;
            let y = py + dy;
            if x < 0 || x >= COLS as i32 || y >= ROWS as i32 { return false; }
            if y >= 0 && BOARD[y as usize][x as usize] != 0 { return false; }
        }
    }
    true
}

fn spawn() {
    unsafe {
        PIECE = (next_rand() % 5) as usize;
        ROT = 0;
        PX = 3;
        PY = 0;
        if !fits(&cells(PIECE, ROT), PX, PY) {
            BOARD = [[0; COLS]; ROWS];
            SCORE = 0;
        }
    }
}

fn lock(c: &[(i32, i32); 4], px: i32, py: i32, color: u8) {
    unsafe {
        for &(dx, dy) in c.iter() {
            let x = px + dx;
            let y = py + dy;
            if y >= 0 && y < ROWS as i32 && x >= 0 && x < COLS as i32 {
                BOARD[y as usize][x as usize] = color;
            }
        }
        let mut row = ROWS - 1;
        while row > 0 {
            let mut full = true;
            for col in 0..COLS {
                if BOARD[row][col] == 0 { full = false; break; }
            }
            if full {
                let mut r = row;
                while r > 0 {
                    BOARD[r] = BOARD[r - 1];
                    r -= 1;
                }
                BOARD[0] = [0; COLS];
                SCORE = SCORE.wrapping_add(1);
            } else {
                row -= 1;
            }
        }
    }
    spawn();
}

fn fill_cell(cx: usize, cy: usize, color: u8) {
    let x0 = OX + cx as isize * CELL;
    let y0 = OY + cy as isize * CELL;
    let mut y = 0isize;
    while y < CELL - 3 {
        let mut x = 0isize;
        while x < CELL - 3 {
            console::plot(x0 + x, y0 + y, color);
            x += 1;
        }
        y += 1;
    }
}

fn draw() {
    console::clear_canvas();
    console::draw_text(OX as usize, 4, "DIAMOND DROP", console::YELLOW);
    console::draw_text(OX as usize + 104, 4, "a/d move w rot s drop q quit", console::LIGHT_CYAN);

    // board frame
    let mut x = OX - 2;
    while x <= OX + (COLS as isize) * CELL + 2 {
        console::plot(x, OY - 2, 6);
        console::plot(x, OY + (ROWS as isize) * CELL + 2, 6);
        x += 1;
    }
    let mut y = OY - 2;
    while y <= OY + (ROWS as isize) * CELL + 2 {
        console::plot(OX - 2, y, 6);
        console::plot(OX + (COLS as isize) * CELL + 2, y, 6);
        y += 1;
    }

    unsafe {
        for r in 0..ROWS {
            for c in 0..COLS {
                let v = BOARD[r][c];
                if v != 0 { fill_cell(c, r, v); }
            }
        }
        let color = (PIECE as u8 + 9).clamp(9, 14);
        let c = cells(PIECE, ROT);
        for &(dx, dy) in c.iter() {
            let rx = PX + dx;
            let ry = PY + dy;
            if ry >= 0 && rx >= 0 && (rx as usize) < COLS && (ry as usize) < ROWS {
                fill_cell(rx as usize, ry as usize, color);
            }
        }
        let mut sb = [0u8; 24];
        let mut n = 0usize;
        let mut v = SCORE;
        if v == 0 { sb[0] = b'0'; n = 1; }
        while v > 0 { sb[n] = b'0' + (v % 10) as u8; n += 1; v /= 10; }
        let mut s = [0u8; 24];
        for i in 0..n { s[n - 1 - i] = sb[i]; }
        let mut label = [0u8; 24];
        label[..6].copy_from_slice(b"score ");
        for i in 0..n { label[6 + i] = s[i]; }
        if let Ok(t) = core::str::from_utf8(&label[..6 + n]) {
            console::draw_text(OX as usize, OY as usize + ROWS * CELL as usize + 8, t, console::YELLOW);
        }
    }
}

/// Blocking game loop. Returns to the shell on `q`.
pub fn blockdrop_loop() {
    unsafe {
        BOARD = [[0; COLS]; ROWS];
        SCORE = 0;
        SEED = rdtsc() | 1;
        TICKS = 0;
    }
    spawn();
    console::puts("DIAMOND DROP - a/d move, w rotate, s drop, q quit\n");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            unsafe {
                match ch {
                    b'q' | b'Q' => break,
                    b'a' | b'A' => {
                        let c = cells(PIECE, ROT);
                        if fits(&c, PX - 1, PY) { PX -= 1; }
                    }
                    b'd' | b'D' => {
                        let c = cells(PIECE, ROT);
                        if fits(&c, PX + 1, PY) { PX += 1; }
                    }
                    b'w' | b'W' | b' ' => {
                        let next = (ROT + 1) & 3;
                        let c = cells(PIECE, next);
                        if fits(&c, PX, PY) { ROT = next; }
                    }
                    b's' | b'S' => {
                        let c = cells(PIECE, ROT);
                        if fits(&c, PX, PY + 1) {
                            PY += 1;
                        } else {
                            let color = (PIECE as u8 + 9).clamp(9, 14);
                            lock(&c, PX, PY, color);
                        }
                    }
                    _ => {}
                }
            }
        }
        unsafe {
            TICKS = TICKS.wrapping_add(1);
            if TICKS % 12 == 0 {
                let c = cells(PIECE, ROT);
                if fits(&c, PX, PY + 1) {
                    PY += 1;
                } else {
                    let color = (PIECE as u8 + 9).clamp(9, 14);
                    lock(&c, PX, PY, color);
                }
            }
        }
        draw();
        // small fixed-delay so the framebuffer is not redrawn thousands of times/sec
        let t0 = rdtsc();
        while rdtsc().wrapping_sub(t0) < 30000 {}
    }
    console::clear_canvas();
    console::puts("blocks exited\n");
}
