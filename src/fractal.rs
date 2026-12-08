//! Fractal drawing primitives for Ring-0 — integer math only (Q16.16
//! fixed point), no heap. One command line from the host buys thousands
//! of pixels: `draw fractal <kind> <x> <y> <size> <depth|iter> <color>`.
//! Kinds: mandelbrot, julia (escape-time), fern (Barnsley affine),
//! tree / sierpinski / koch (recursive), dragon (recursive IFS),
//! ziggurat (stepped brick tower).
//! `fade(steps)` decrements every non-black pixel toward black so old
//! layers dim instead of turning to mush between turns.

use crate::console;
use crate::trig::{cos_q8, sin_q8};

const ONE: i32 = 1 << 16;

fn mul(a: i32, b: i32) -> i32 {
    ((a as i64 * b as i64) >> 16) as i32
}

fn band_color(base: u8, iter: u32) -> u8 {
    let b = (base.max(1) as i32 - 1 + (iter >> 2) as i32).rem_euclid(14);
    (1 + b) as u8
}

/// Canvas-clamped region [x0, y0, x1, y1) for a centred square of `size`.
fn region(cx: i32, cy: i32, size: i32) -> (i32, i32, i32, i32) {
    let half = size / 2;
    let x0 = (cx - half).max(8);
    let y0 = (cy - half).max(8);
    let x1 = (cx + half).min(console::width() as i32 - 8).max(x0);
    let y1 = (cy + half).min(console::canvas_bottom_px() as i32 - 8).max(y0);
    (x0, y0, x1, y1)
}

/// Optional per-draw panel clip (x0, y0, x1, y1). Babel renders several
/// living panels in one body; nothing from a panel-local fractal may spill
/// into its neighbours. `None` keeps the historical full-canvas behavior.
static mut PANEL_CLIP: Option<(i32, i32, i32, i32)> = None;

fn plot(x: i32, y: i32, c: u8) {
    let panel_ok = unsafe {
        match PANEL_CLIP {
            Some((x0, y0, x1, y1)) => x >= x0 && x < x1 && y >= y0 && y < y1,
            None => true,
        }
    };
    if panel_ok { console::plot(x as isize, y as isize, c); }
}

fn line(x0: i32, y0: i32, x1: i32, y1: i32, c: u8) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        plot(x, y, c);
        if x == x1 && y == y1 { break; }
        let e2 = 2 * err;
        if e2 >= dy { err += dy; x += sx; }
        if e2 <= dx { err += dx; y += sy; }
    }
}

/// Escape-time pixel: z0 = point (mandelbrot, c = point) or z0 = point with
/// fixed c (julia). Returns escape iteration or max_iter when interior.
fn escape(zr0: i32, zi0: i32, cr: i32, ci: i32, max_iter: u32) -> u32 {
    let (mut zr, mut zi) = (zr0, zi0);
    let mut k = 0u32;
    while k < max_iter {
        let zr2 = mul(zr, zr);
        let zi2 = mul(zi, zi);
        if zr2 as i64 + zi2 as i64 > (16i64 << 16) {
            return k;
        }
        zi = 2 * mul(zr, zi) + ci;
        zr = zr2 - zi2 + cr;
        k += 1;
    }
    max_iter
}

fn escape_map(cx: i32, cy: i32, size: i32, iter: u32, color: u8, julia: bool) {
    let max_iter = iter.clamp(8, 64) as i32;
    let (x0, y0, x1, y1) = region(cx, cy, size.max(16));
    let half = size / 2;
    // Sample every 2 px (2x blocks): ~7M ops worst case at full size.
    let mut py = y0;
    while py < y1 {
        // im spans +1.75 (top) .. -1.75 (bottom) in Q16.16:
        // (cy-half) maps to +1.75, (cy+half) to -1.75.
        let im = (7i64 << 14) - ((py - (cy - half)) as i64 * (7i64 << 16) / 2) / size.max(1) as i64;
        let im = im as i32;
        let mut px = x0;
        while px < x1 {
            let re = (-(5i64 << 16) / 2) + ((px - (cx - half)) as i64 * (7i64 << 16) / 2) / size.max(1) as i64;
            let re = re as i32;
            let (zr0, zi0, cr, ci) = if julia {
                // Classic julia constant c = -0.8 + 0.156i.
                (re, im, -52429, 10224)
            } else {
                (0, 0, re, im)
            };
            let k = escape(zr0, zi0, cr, ci, max_iter as u32);
            let c = if k >= max_iter as u32 { 0 } else { band_color(color, k) };
            for dy in 0..2 {
                for dx in 0..2 {
                    plot(px + dx, py + dy, c);
                }
            }
            px += 2;
        }
        py += 2;
    }
}

fn fern(cx: i32, cy: i32, size: i32, color: u8) {
    let base = color.max(1);
    let mut rng: u32 = (cx as u32).wrapping_mul(374761393)
        ^ (cy as u32).wrapping_mul(668265263)
        ^ (size as u32).wrapping_mul(974634211)
        ^ 0x9E37_79B9;
    let (mut x, mut y): (i32, i32) = (0, 0);
    for _ in 0..10_000 {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let r = rng % 100;
        let (a, b, c, d, e, f): (i32, i32, i32, i32, i32, i32) = if r == 0 {
            (0, 0, 0, 10486, 0, 0)
        } else if r < 86 {
            (55706, 2621, -2621, 55706, 0, 104858)
        } else if r < 93 {
            (13107, -17039, 15073, 14418, 0, 104858)
        } else {
            (-9830, 18350, 17039, 15729, 0, 28836)
        };
        let nx = mul(a, x) + mul(b, y) + e;
        let ny = mul(c, x) + mul(d, y) + f;
        x = nx;
        y = ny;
        // Plane x in ~[-2.5, 2.5], y in [0, 10] -> box centred (cx, cy).
        let px = cx + ((x as i64 * size as i64) / (5 * 65536)) as i32;
        let py = cy - ((y as i64 * size as i64) / (10 * 65536)) as i32 + size / 2;
        let shade = (base as u32 + (r % 3) as u32).min(15) as u8;
        plot(px, py, shade);
    }
}

fn branch(x: i32, y: i32, angle: i32, len: i32, depth: u32, color: u8) {
    if depth == 0 || len < 3 { return; }
    let dx = (cos_q8(angle) * len) >> 8;
    let dy = (sin_q8(angle) * len) >> 8;
    line(x, y, x + dx, y + dy, color);
    let spread = 26;
    branch(x + dx, y + dy, angle + spread, len * 2 / 3, depth - 1, color);
    branch(x + dx, y + dy, angle - spread, len * 2 / 3, depth - 1, color);
}

fn tree(cx: i32, cy: i32, size: i32, depth: u32, color: u8) {
    let d = depth.clamp(1, 10);
    let base_y = cy + size / 2;
    // Trunk upward: angle 192 units = 270 degrees in the 256/rev table.
    branch(cx, base_y, 192, size / 2, d, color);
}

type Pt = (i32, i32);

fn mid(a: Pt, b: Pt) -> Pt { ((a.0 + b.0) / 2, (a.1 + b.1) / 2) }

fn tri(a: Pt, b: Pt, c: Pt, depth: u32, color: u8) {
    line(a.0, a.1, b.0, b.1, color);
    line(b.0, b.1, c.0, c.1, color);
    line(c.0, c.1, a.0, a.1, color);
    if depth == 0 { return; }
    let ab = mid(a, b);
    let bc = mid(b, c);
    let ca = mid(c, a);
    tri(a, ab, ca, depth - 1, color);
    tri(ab, b, bc, depth - 1, color);
    tri(ca, bc, c, depth - 1, color);
}

fn sierpinski(cx: i32, cy: i32, size: i32, depth: u32, color: u8) {
    let d = depth.clamp(0, 8);
    let h = size * 866 / 1000;
    let top = (cx, cy - h / 2);
    let bl = (cx - size / 2, cy + h / 2);
    let br = (cx + size / 2, cy + h / 2);
    tri(top, bl, br, d, color);
}

fn koch_seg(x1: i32, y1: i32, x2: i32, y2: i32, depth: u32, color: u8) {
    if depth == 0 {
        line(x1, y1, x2, y2, color);
        return;
    }
    let dx = x2 - x1;
    let dy = y2 - y1;
    let ax = x1 + dx / 3;
    let ay = y1 + dy / 3;
    let bx = x1 + 2 * dx / 3;
    let by = y1 + 2 * dy / 3;
    // Apex: midpoint rotated +60 degrees (integer approx 0.866 ~ 7/8).
    let mx = (ax + bx) / 2;
    let my = (ay + by) / 2;
    let px = -dy * 7 / 16;
    let py = dx * 7 / 16;
    let apex = (mx + px, my + py);
    koch_seg(x1, y1, ax, ay, depth - 1, color);
    koch_seg(ax, ay, apex.0, apex.1, depth - 1, color);
    koch_seg(apex.0, apex.1, bx, by, depth - 1, color);
    koch_seg(bx, by, x2, y2, depth - 1, color);
}

fn koch(cx: i32, cy: i32, size: i32, depth: u32, color: u8) {
    let d = depth.clamp(0, 6);
    let h = size * 866 / 1000;
    let top = (cx, cy - h / 2);
    let bl = (cx - size / 2, cy + h / 2);
    let br = (cx + size / 2, cy + h / 2);
    koch_seg(top.0, top.1, bl.0, bl.1, d, color);
    koch_seg(bl.0, bl.1, br.0, br.1, d, color);
    koch_seg(br.0, br.1, top.0, top.1, d, color);
}

fn dragon_seg(x1: i32, y1: i32, x2: i32, y2: i32, depth: u32, sign: i32, color: u8) {
    if depth == 0 {
        line(x1, y1, x2, y2, color);
        return;
    }
    let dx = x2 - x1;
    let dy = y2 - y1;
    let ax = (x1 + x2) / 2 - sign * dy / 2;
    let ay = (y1 + y2) / 2 + sign * dx / 2;
    dragon_seg(x1, y1, ax, ay, depth - 1, sign, color);
    dragon_seg(ax, ay, x2, y2, depth - 1, -sign, color);
}

fn dragon(cx: i32, cy: i32, size: i32, depth: u32, color: u8) {
    let d = depth.clamp(0, 12);
    dragon_seg(cx - size / 2, cy, cx + size / 2, cy, d, 1, color);
}

/// Draw one fractal kind centred at (cx, cy) within a `size` box.
/// `depth` is iterations for escape-time kinds, recursion depth otherwise.
pub fn draw_fractal(kind: &str, cx: i32, cy: i32, size: i32, depth: u32, color: u8) {
    let size = size.clamp(16, 1024);
    let color = color.min(15);
    match kind {
        "mandelbrot" => escape_map(cx, cy, size, depth, color, false),
        "julia" => escape_map(cx, cy, size, depth, color, true),
        "fern" => fern(cx, cy, size, color),
        "tree" => tree(cx, cy, size, depth, color),
        "sierpinski" => sierpinski(cx, cy, size, depth, color),
        "koch" => koch(cx, cy, size, depth, color),
        "dragon" => dragon(cx, cy, size, depth, color),
        "ziggurat" => ziggurat(cx, cy, size, depth, color),
        _ => {}
    }
}

/// `draw_fractal` with output confined to `[x0,y0,x1,y1)`. Points outside
/// the rectangle are dropped, never cleared or overwritten. Restores any
/// previous panel clip before returning.
pub fn draw_fractal_clipped(
    kind: &str, cx: i32, cy: i32, size: i32, depth: u32, color: u8,
    x0: i32, y0: i32, x1: i32, y1: i32,
) {
    let saved = unsafe { PANEL_CLIP };
    unsafe { PANEL_CLIP = Some((x0, y0, x1, y1)); }
    draw_fractal(kind, cx, cy, size, depth, color);
    unsafe { PANEL_CLIP = saved; }
}

/// Stepped ziggurat of fired-brick courses: levels shrink toward the apex,
/// joints offset every other course (running bond), colour bands rise with
/// height. The tower the Babel mode keeps rebuilding and scattering.
fn ziggurat(cx: i32, cy: i32, size: i32, depth: u32, color: u8) {
    let levels = depth.clamp(1, 12) as i32;
    let (x0, y0, x1, y1) = region(cx, cy, size);
    let base_y = y1;
    let top_y = (cy - size / 2).max(y0);
    let course_h = ((base_y - top_y) / levels).max(2);
    let base = color.max(1);
    for lvl in 0..levels {
        let width = size * (levels - lvl) / levels;
        let lx = (cx - width / 2).max(x0);
        let rx = (cx + width / 2).min(x1);
        let y_bot = base_y - lvl * course_h;
        let y_top = (y_bot - course_h).max(top_y);
        let col = (1 + ((base as i32 - 1 + lvl) % 14)) as u8;
        let joint_off = if lvl % 2 == 0 { 0 } else { 8 };
        let mut y = y_top;
        while y < y_bot {
            let mut x = lx;
            while x < rx {
                // Bitumen joint every 16px, offset on alternate courses.
                if (x - lx + joint_off) % 16 == 0 {
                    plot(x, y, 0);
                } else {
                    plot(x, y, col);
                }
                x += 1;
            }
            y += 1;
        }
    }
    // Apex shrine cap.
    let cap_w = (size / 12).max(8);
    let cap_y = top_y;
    line(cx - cap_w, cap_y, cx + cap_w, cap_y, base);
    line(cx - cap_w, cap_y, cx - cap_w, cap_y + course_h, base);
    line(cx + cap_w, cap_y, cx + cap_w, cap_y + course_h, base);
}

/// Decrement non-black pixels in a rect toward black (walker zones fade
/// their own home rect each redraw so marks live seconds, not forever —
/// without it the panels accumulate into solid mush within minutes).
pub fn fade_rect(x0: i32, y0: i32, x1: i32, y1: i32, steps: u32) {
    let dec = steps.min(15) as u8;
    if dec == 0 { return; }
    let xa = x0.max(8);
    let ya = y0.max(8);
    let xb = x1.min(console::width() as i32 - 8);
    let yb = y1.min(console::canvas_bottom_px() as i32 - 8);
    let mut y = ya;
    while y < yb {
        let mut x = xa;
        while x < xb {
            let v = console::peek(x as isize, y as isize);
            if v > 0 { console::plot(x as isize, y as isize, v.saturating_sub(dec)); }
            x += 1;
        }
        y += 1;
    }
}

/// Decrement every non-black pixel toward black by `steps` palette steps.
pub fn fade(steps: u32) {
    let dec = steps.min(15) as u8;
    if dec == 0 { return; }
    let w = console::width() as isize;
    let bottom = console::canvas_bottom_px() as isize;
    let mut y = 8isize;
    while y < bottom {
        let mut x = 8isize;
        while x < w - 8 {
            let v = console::peek(x, y);
            if v > 0 {
                console::plot(x, y, v.saturating_sub(dec));
            }
            x += 1;
        }
        y += 1;
    }
}
