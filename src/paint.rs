// Paintbrush-style paint mode — reference UX only (Microsoft Paintbrush 4.0,
// 1989: tool palette, click-drag, 16 colors, brush sizes). No source or
// assets from the floppy images are used. Integer-only, no heap, static RAM.
//
// The fly and the paint surface share one color/size state: `fly ink color`
// and `fly ink brush` write the same PaintState fields.

use crate::{console, mouse};

pub const X_MIN: i32 = 8;
pub const X_MAX: i32 = 1272;
pub const Y_MIN: i32 = 8;
pub const Y_MAX: i32 = 692;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Brush,
    Line,
    Rect,
    Circle,
    Fill,
    Erase,
}

impl Tool {
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("brush") || s.eq_ignore_ascii_case("pen") {
            Some(Tool::Brush)
        } else if s.eq_ignore_ascii_case("line") {
            Some(Tool::Line)
        } else if s.eq_ignore_ascii_case("rect") || s.eq_ignore_ascii_case("rectangle") {
            Some(Tool::Rect)
        } else if s.eq_ignore_ascii_case("circle") || s.eq_ignore_ascii_case("ellipse") {
            Some(Tool::Circle)
        } else if s.eq_ignore_ascii_case("fill") || s.eq_ignore_ascii_case("bucket") {
            Some(Tool::Fill)
        } else if s.eq_ignore_ascii_case("erase") || s.eq_ignore_ascii_case("eraser") {
            Some(Tool::Erase)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Brush => "brush",
            Tool::Line => "line",
            Tool::Rect => "rect",
            Tool::Circle => "circle",
            Tool::Fill => "fill",
            Tool::Erase => "erase",
        }
    }
}

// Undo: ring of 16 dirty rects. Each slot keeps the pixels it overwrote, so
// undo is exact within the recorded region. Max region is 128x96 (12 KiB per
// slot, 192 KiB total, all static). Strokes larger than one slot are clamped
// to that window; `clear` is a special idempotent slot.
const UNDO_CAP: usize = 16;
const UNDO_W: usize = 128;
const UNDO_H: usize = 96;
const UNDO_LEN: usize = UNDO_W * UNDO_H;
const FILL_STACK: usize = 2048;

#[derive(Clone, Copy)]
struct UndoRec {
    active: bool,
    clear_only: bool,
    x0: i32,
    y0: i32,
    w: usize,
    h: usize,
    pixels: [u8; UNDO_LEN],
}

const EMPTY_UNDO: UndoRec = UndoRec {
    active: false,
    clear_only: false,
    x0: 0,
    y0: 0,
    w: 0,
    h: 0,
    pixels: [0; UNDO_LEN],
};

static mut UNDO: [UndoRec; UNDO_CAP] = [EMPTY_UNDO; UNDO_CAP];
static mut UNDO_HEAD: usize = 0;
static mut UNDO_COUNT: usize = 0;
static mut BASE: UndoRec = EMPTY_UNDO;
static mut FILL_Q: [(i32, i32); FILL_STACK] = [(0, 0); FILL_STACK];

#[derive(Clone, Copy)]
pub struct PaintState {
    pub tool: Tool,
    pub color: u8,
    pub size: u8,
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub down: bool,
}

static mut P: PaintState = PaintState {
    tool: Tool::Brush,
    color: 14,
    size: 2,
    x0: 640,
    y0: 350,
    x1: 640,
    y1: 350,
    down: false,
};
static mut ACTIVE: bool = false;
static mut PREV_BTN: u8 = 0;

pub fn active() -> bool {
    unsafe { ACTIVE }
}

pub fn tool_name() -> &'static str {
    unsafe { P.tool.name() }
}

pub fn color() -> u8 {
    unsafe { P.color }
}

pub fn size() -> u8 {
    unsafe { P.size }
}

pub fn undo_depth() -> usize {
    unsafe { UNDO_COUNT }
}

pub fn pos() -> (i32, i32, bool) {
    unsafe { (P.x1, P.y1, P.down) }
}

pub fn set_active(on: bool) {
    unsafe {
        ACTIVE = on;
        P.down = false;
        PREV_BTN = mouse::pos().2;
    }
}

/// Called by `fly ink color`. One shared palette for fly and paint.
pub fn set_color(c: u8) {
    unsafe { P.color = c.min(15); }
}

/// Called by `fly ink brush`. One shared brush size for fly and paint.
pub fn set_size(s: u8) {
    unsafe { P.size = s.clamp(1, 5); }
}

fn clamp_xy(x: i32, y: i32) -> (i32, i32) {
    (x.clamp(X_MIN, X_MAX), y.clamp(Y_MIN, Y_MAX))
}

fn capture_base(cx: i32, cy: i32) {
    unsafe {
        let w = (UNDO_W as i32).min(X_MAX - X_MIN + 1);
        let h = (UNDO_H as i32).min(Y_MAX - Y_MIN + 1);
        BASE.active = true;
        BASE.clear_only = false;
        BASE.x0 = (cx - w / 2).clamp(X_MIN, X_MAX + 1 - w);
        BASE.y0 = (cy - h / 2).clamp(Y_MIN, Y_MAX + 1 - h);
        BASE.w = w as usize;
        BASE.h = h as usize;
        let mut row = 0usize;
        while row < BASE.h {
            let mut col = 0usize;
            while col < BASE.w {
                BASE.pixels[row * UNDO_W + col] = console::peek(
                    (BASE.x0 + col as i32) as isize,
                    (BASE.y0 + row as i32) as isize,
                );
                col += 1;
            }
            row += 1;
        }
    }
}

fn restore(rec: &UndoRec) {
    if rec.clear_only {
        console::clear_canvas();
        return;
    }
    let mut row = 0usize;
    while row < rec.h {
        let mut col = 0usize;
        while col < rec.w {
            console::plot(
                (rec.x0 + col as i32) as isize,
                (rec.y0 + row as i32) as isize,
                rec.pixels[row * UNDO_W + col],
            );
            col += 1;
        }
        row += 1;
    }
}

fn commit() {
    unsafe {
        let idx = UNDO_HEAD;
        UNDO[idx] = BASE;
        BASE.active = false;
        UNDO_HEAD = (UNDO_HEAD + 1) % UNDO_CAP;
        if UNDO_COUNT < UNDO_CAP {
            UNDO_COUNT += 1;
        }
    }
}

pub fn undo() -> bool {
    unsafe {
        if UNDO_COUNT == 0 {
            return false;
        }
        let idx = (UNDO_HEAD + UNDO_CAP - UNDO_COUNT) % UNDO_CAP;
        let rec = UNDO[idx];
        restore(&rec);
        UNDO[idx] = EMPTY_UNDO;
        UNDO_COUNT -= 1;
        UNDO_HEAD = idx;
        true
    }
}

pub fn clear() {
    unsafe {
        let idx = UNDO_HEAD;
        UNDO[idx] = EMPTY_UNDO;
        UNDO[idx].active = true;
        UNDO[idx].clear_only = true;
        UNDO_HEAD = (UNDO_HEAD + 1) % UNDO_CAP;
        if UNDO_COUNT < UNDO_CAP {
            UNDO_COUNT += 1;
        }
        console::clear_canvas();
    }
}

fn dot(x: i32, y: i32, color: u8, size: u8) {
    let r = (size / 2) as i32;
    let limit = r * r + r + 1;
    let mut dy = -r;
    while dy <= r {
        let mut dx = -r;
        while dx <= r {
            if dx * dx + dy * dy <= limit {
                console::plot((x + dx) as isize, (y + dy) as isize, color);
            }
            dx += 1;
        }
        dy += 1;
    }
}

fn line(x0: i32, y0: i32, x1: i32, y1: i32, color: u8, size: u8) {
    if x0 == x1 && y0 == y1 {
        dot(x0, y0, color, size);
        return;
    }
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        dot(x, y, color, size);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn circle(cx: i32, cy: i32, r: i32, color: u8, size: u8) {
    let mut x = 0i32;
    let mut y = r;
    let mut d = 1 - r;
    while x <= y {
        for (px, py) in [
            (cx + x, cy + y), (cx + y, cy + x), (cx - y, cy + x), (cx - x, cy + y),
            (cx - x, cy - y), (cx - y, cy - x), (cx + y, cy - x), (cx + x, cy - y),
        ] {
            dot(px, py, color, size);
        }
        x += 1;
        if d < 0 {
            d += 2 * x + 1;
        } else {
            y -= 1;
            d += 2 * (x - y) + 1;
        }
    }
}

fn rect(x0: i32, y0: i32, x1: i32, y1: i32, color: u8, size: u8) {
    line(x0, y0, x1, y0, color, size);
    line(x1, y0, x1, y1, color, size);
    line(x1, y1, x0, y1, color, size);
    line(x0, y1, x0, y0, color, size);
}

fn fill(x: i32, y: i32, color: u8) {
    // `plot` clips x < 1272 and y < 692, so the flood must never queue a span
    // on the unwritable last row/column or it re-queues itself forever.
    let x_hi = X_MAX - 1;
    let y_hi = Y_MAX - 1;
    let sx = x.clamp(X_MIN, x_hi);
    let sy = y.clamp(Y_MIN, y_hi);
    let target = console::peek(sx as isize, sy as isize);
    if target == color {
        return;
    }
    unsafe {
        let mut top = 0usize;
        FILL_Q[top] = (sx, sy);
        top += 1;
        while top > 0 {
            top -= 1;
            let (px, py) = FILL_Q[top];
            if console::peek(px as isize, py as isize) != target {
                continue;
            }
            let mut left = px;
            while left >= X_MIN && console::peek(left as isize, py as isize) == target {
                left -= 1;
            }
            left += 1;
            let mut right = px;
            while right <= x_hi && console::peek(right as isize, py as isize) == target {
                right += 1;
            }
            right -= 1;
            let mut xx = left;
            while xx <= right {
                console::plot(xx as isize, py as isize, color);
                xx += 1;
            }
            if py > Y_MIN && top + 2 <= FILL_STACK {
                FILL_Q[top] = (left, py - 1);
                top += 1;
                FILL_Q[top] = (right, py - 1);
                top += 1;
            }
            if py < y_hi && top + 2 <= FILL_STACK {
                FILL_Q[top] = (left, py + 1);
                top += 1;
                FILL_Q[top] = (right, py + 1);
                top += 1;
            }
        }
    }
}

fn draw_shape() {
    unsafe {
        let c = if P.tool == Tool::Erase { 0 } else { P.color };
        let s = P.size;
        match P.tool {
            Tool::Brush | Tool::Erase => {
                // Always draw the whole stroke, including on release: preview
                // restores the saved base first, so a single endpoint dot
                // would erase the drag.
                line(P.x0, P.y0, P.x1, P.y1, c, s);
            }
            Tool::Line => line(P.x0, P.y0, P.x1, P.y1, c, s),
            Tool::Rect => rect(P.x0, P.y0, P.x1, P.y1, c, s),
            Tool::Circle => {
                let r = (P.x1 - P.x0).abs().max((P.y1 - P.y0).abs()).max(1);
                circle(P.x0, P.y0, r, c, s);
            }
            Tool::Fill => fill(P.x0, P.y0, c),
        }
    }
}

fn preview() {
    unsafe {
        if BASE.active {
            let base_ptr: *const UndoRec = core::ptr::addr_of!(BASE);
            restore(&*base_ptr);
        }
        draw_shape();
    }
}

/// Called once per simulated frame by the shell frame loop. Mouse click-drag
/// strokes are committed on release; previews are repainted from the saved
/// base region so the canvas never accumulates stale preview pixels.
pub fn tick() {
    unsafe {
        if !ACTIVE {
            return;
        }
    }
    let (x, y, btn) = mouse::pos();
    unsafe {
        let now = btn & 1 != 0;
        let was = PREV_BTN & 1 != 0;
        if now && !was {
            P.x0 = x;
            P.y0 = y;
            P.x1 = x;
            P.y1 = y;
            P.down = true;
            capture_base(x, y);
            if P.tool == Tool::Fill {
                draw_shape();
                commit();
            }
        } else if P.down && now {
            if x != P.x1 || y != P.y1 {
                P.x1 = x;
                P.y1 = y;
                preview();
            }
        } else if !now && was && P.down {
            P.x1 = x;
            P.y1 = y;
            P.down = false;
            if P.tool != Tool::Fill {
                preview();
                commit();
            }
        }
        PREV_BTN = btn;
    }
}

/// Control bytes from the keyboard (arrows + space), consumed by the shell
/// input loop when paint mode is active. `at_prompt` keeps spaces available
/// for typing shell commands such as `paint off`.
pub fn key(ch: u8, at_prompt: bool) -> bool {
    unsafe {
        if !ACTIVE {
            return false;
        }
    }
    unsafe {
        let step = (P.size as i32 * 2).max(2);
        let moved = match ch {
            0x11 => Some((P.x1, P.y1 - step)),
            0x12 => Some((P.x1, P.y1 + step)),
            0x13 => Some((P.x1 - step, P.y1)),
            0x14 => Some((P.x1 + step, P.y1)),
            _ => None,
        };
        if let Some((x, y)) = moved {
            let (x, y) = clamp_xy(x, y);
            P.x1 = x;
            P.y1 = y;
            preview();
            return true;
        }
        if ch == b' ' && at_prompt {
            if P.down {
                P.down = false;
                preview();
                commit();
            } else {
                P.x0 = P.x1;
                P.y0 = P.y1;
                P.down = true;
                capture_base(P.x1, P.y1);
                if P.tool == Tool::Fill {
                    draw_shape();
                    commit();
                }
            }
            return true;
        }
    }
    false
}

pub fn exec(cmd: &str) -> bool {
    let s = cmd.trim();
    if s == "paint" || s == "paint status" {
        // Status is emitted by the shell, which has serial access.
        return true;
    }
    let Some(rest) = s.strip_prefix("paint ") else { return false; };
    let rest = rest.trim();
    if let Some(name) = rest.strip_prefix("tool ") {
        if let Some(t) = Tool::parse(name.trim()) {
            unsafe { P.tool = t; }
            return true;
        }
        return false;
    }
    if let Some(v) = rest.strip_prefix("color ") {
        if let Ok(n) = v.trim().parse::<u8>() {
            set_color(n.min(15));
            return true;
        }
        return false;
    }
    if let Some(v) = rest.strip_prefix("size ") {
        if let Ok(n) = v.trim().parse::<u8>() {
            set_size(n.clamp(1, 5));
            return true;
        }
        return false;
    }
    match rest {
        "on" => { set_active(true); true }
        "off" => { set_active(false); true }
        "clear" => { clear(); true }
        "undo" => undo(),
        _ => false,
    }
}

#[cfg(test)]
/// Test-only reset so included-source tests never share static paint state.
pub fn reset_for_test() {
    unsafe {
        ACTIVE = false;
        PREV_BTN = 0;
        P = PaintState {
            tool: Tool::Brush,
            color: 14,
            size: 2,
            x0: 640,
            y0: 350,
            x1: 640,
            y1: 350,
            down: false,
        };
        UNDO = [EMPTY_UNDO; UNDO_CAP];
        UNDO_HEAD = 0;
        UNDO_COUNT = 0;
        BASE = EMPTY_UNDO;
    }
}
