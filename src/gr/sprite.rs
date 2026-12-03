//! Authentic TempleOS CSprite binary plotter (GrSpritePlot.HC / Gr.HH).
//! No heap, no alloc, integer-only, `#![no_std]`.
//!
//! Binary layout: packed sequence of elements, each starting with `type` (u8,
//! masked by SPG_TYPE_MASK=0x7F). Stream ends at SPT_END (type 0). The blob
//! pointer is to the first element's type byte (same as TempleOS `U8 *elems`
//! passed to `Sprite3`).
//!
//! Source of truth (read from TempleOS.ISO):
//!   /Adam/Gr/Gr.HH          - SPT_* types, CSprite* element structs
//!   /Adam/Gr/GrSpritePlot.HC - Sprite3 plotter
//!   /Adam/Gr/SpriteNew.HC    - sprite_elem_base_sizes / SpriteElemSize

use crate::{console, serial};

// ---- SPT types (Gr.HH) ----
pub const SPT_END: u8 = 0;
pub const SPT_COLOR: u8 = 1;
pub const SPT_DITHER_COLOR: u8 = 2;
pub const SPT_THICK: u8 = 3;
pub const SPT_PLANAR_SYMMETRY: u8 = 4;
pub const SPT_TRANSFORM_ON: u8 = 5;
pub const SPT_TRANSFORM_OFF: u8 = 6;
pub const SPT_SHIFT: u8 = 7;
pub const SPT_PT: u8 = 8;
pub const SPT_POLYPT: u8 = 9;
pub const SPT_LINE: u8 = 10;
pub const SPT_POLYLINE: u8 = 11;
pub const SPT_RECT: u8 = 12;
pub const SPT_ROTATED_RECT: u8 = 13;
pub const SPT_CIRCLE: u8 = 14;
pub const SPT_ELLIPSE: u8 = 15;
pub const SPT_POLYGON: u8 = 16;
pub const SPT_BSPLINE2: u8 = 17;
pub const SPT_BSPLINE2_CLOSED: u8 = 18;
pub const SPT_BSPLINE3: u8 = 19;
pub const SPT_BSPLINE3_CLOSED: u8 = 20;
pub const SPT_FLOOD_FILL: u8 = 21;
pub const SPT_FLOOD_FILL_NOT: u8 = 22;
pub const SPT_BITMAP: u8 = 23;
pub const SPT_MESH: u8 = 24;
pub const SPT_SHIFTABLE_MESH: u8 = 25;
pub const SPT_ARROW: u8 = 26;
pub const SPT_TEXT: u8 = 27;
pub const SPT_TEXT_BOX: u8 = 28;
pub const SPT_TEXT_DIAMOND: u8 = 29;
pub const SPT_TYPES_NUM: usize = 30;
pub const SPG_TYPE_MASK: u8 = 0x7F;

// sprite_elem_base_sizes[SPT_TYPES_NUM] from SpriteNew.HC
// sizeof packed CSprite* element structs (type byte included).
pub const ELEM_BASE_SIZES: [usize; SPT_TYPES_NUM] = [
    1,  // 0  SPT_END          CSpriteBase
    2,  // 1  SPT_COLOR        CSpriteColor      {u8 type; u8 color;}
    3,  // 2  SPT_DITHER_COLOR CSpriteDitherColor {u8 type; u16 dither_color;}
    5,  // 3  SPT_THICK        CSpriteT          {u8 type; i32 thick;}
    17, // 4  SPT_PLANAR_SYMMETRY CSpritePtPt   {u8; i32 x1,y1,x2,y2;}
    1,  // 5  SPT_TRANSFORM_ON CSpriteBase
    1,  // 6  SPT_TRANSFORM_OFF CSpriteBase
    9,  // 7  SPT_SHIFT        CSpritePt         {u8; i32 x1,y1;}
    9,  // 8  SPT_PT           CSpritePt
    13, // 9  SPT_POLYPT       CSpriteNumPtU8s   {u8; i32 num,x,y; u8 u[];}
    17, // 10 SPT_LINE         CSpritePtPt
    5,  // 11 SPT_POLYLINE     CSpriteNumU8s     {u8; i32 num; u8 u[];}
    17, // 12 SPT_RECT         CSpritePtPt
    25, // 13 SPT_ROTATED_RECT CSpritePtPtAng    {u8; i32 x1,y1,x2,y2; f64 angle;}
    13, // 14 SPT_CIRCLE       CSpritePtRad      {u8; i32 x1,y1,radius;}
    25, // 15 SPT_ELLIPSE      CSpritePtWHAng    {u8; i32 x1,y1,w,h; f64 angle;}
    29, // 16 SPT_POLYGON      CSpritePtWHAngSides {..; i32 sides;}
    5,  // 17 SPT_BSPLINE2     CSpriteNumU8s
    5,  // 18 SPT_BSPLINE2_CLOSED CSpriteNumU8s
    5,  // 19 SPT_BSPLINE3     CSpriteNumU8s
    5,  // 20 SPT_BSPLINE3_CLOSED CSpriteNumU8s
    9,  // 21 SPT_FLOOD_FILL   CSpritePt
    9,  // 22 SPT_FLOOD_FILL_NOT CSpritePt
    17, // 23 SPT_BITMAP       CSpritePtWHU8s    {u8; i32 x1,y1,w,h; u8 u[];}
    9,  // 24 SPT_MESH         CSpriteMeshU8s    {u8; i32 vertex_cnt,tri_cnt; u8 u[];}
    21, // 25 SPT_SHIFTABLE_MESH CSpritePtMeshU8s {u8; i32 x,y,z,vertex_cnt,tri_cnt; u8 u[];}
    17, // 26 SPT_ARROW        CSpritePtPt
    9,  // 27 SPT_TEXT         CSpritePtStr      {u8; i32 x1,y1; u8 st[];}
    9,  // 28 SPT_TEXT_BOX     CSpritePtStr
    9,  // 29 SPT_TEXT_DIAMOND CSpritePtStr
];

#[inline(always)]
fn rd_i32(b: &[u8], off: usize) -> i32 {
    if off + 4 > b.len() { return 0; }
    i32::from_le_bytes([b[off], b[off+1], b[off+2], b[off+3]])
}
#[inline(always)]
fn rd_u16(b: &[u8], off: usize) -> u16 {
    if off + 2 > b.len() { return 0; }
    u16::from_le_bytes([b[off], b[off+1]])
}
#[inline(always)]
fn rd_u8(b: &[u8], off: usize) -> u8 {
    if off < b.len() { b[off] } else { 0 }
}

/// Total element size in bytes (like TempleOS SpriteElemSize, minus queued header).
/// `base` points at the element's type byte.
pub fn elem_size(base: &[u8]) -> Option<usize> {
    if base.is_empty() { return None; }
    let t = (base[0] & SPG_TYPE_MASK) as usize;
    if t >= SPT_TYPES_NUM { return None; }
    let mut sz = ELEM_BASE_SIZES[t];
    match t as u8 {
        SPT_POLYLINE => {
            let num = rd_i32(base, 1).max(0) as usize;
            sz = sz.saturating_add(num.saturating_mul(8)); // CD2I32[?] = 8 bytes each
        }
        SPT_TEXT | SPT_TEXT_BOX | SPT_TEXT_DIAMOND => {
            // st starts at offset 9 (type + x1 + y1), NUL-terminated
            let mut n = 0usize;
            let mut i = 9usize;
            while i < base.len() && base[i] != 0 { n += 1; i += 1; if n > 4096 { break; } }
            sz = sz.saturating_add(n.saturating_add(1));
        }
        SPT_BITMAP => {
            let w = rd_i32(base, 9).max(0) as usize;
            let h = rd_i32(base, 13).max(0) as usize;
            let row = (w + 7) & !7;
            sz = sz.saturating_add(row.saturating_mul(h));
        }
        SPT_POLYPT => {
            let num = rd_i32(base, 1).max(0) as usize;
            sz = sz.saturating_add((num.saturating_mul(3) + 7) / 8);
        }
        SPT_BSPLINE2 | SPT_BSPLINE3 | SPT_BSPLINE2_CLOSED | SPT_BSPLINE3_CLOSED => {
            let num = rd_i32(base, 1).max(0) as usize;
            sz = sz.saturating_add(num.saturating_mul(12)); // CD3I32[?]
        }
        SPT_MESH => {
            let vc = rd_i32(base, 1).max(0) as usize;
            let tc = rd_i32(base, 5).max(0) as usize;
            sz = sz.saturating_add(vc.saturating_mul(12)).saturating_add(tc.saturating_mul(16)); // CD3I32 + CMeshTri
        }
        SPT_SHIFTABLE_MESH => {
            let vc = rd_i32(base, 13).max(0) as usize;
            let tc = rd_i32(base, 17).max(0) as usize;
            sz = sz.saturating_add(vc.saturating_mul(12)).saturating_add(tc.saturating_mul(16));
        }
        _ => {}
    }
    Some(sz)
}

fn abs_i32(v: i32) -> i32 { if v < 0 { -v } else { v } }

fn line(x0: i32, y0: i32, x1: i32, y1: i32, color: u8) {
    let dx = abs_i32(x1 - x0);
    let dy = -abs_i32(y1 - y0);
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut x = x0;
    let mut y = y0;
    loop {
        console::plot(x as isize, y as isize, color);
        if x == x1 && y == y1 { break; }
        let e2 = 2 * err;
        if e2 >= dy { err += dy; x += sx; }
        if e2 <= dx { err += dx; y += sy; }
    }
}

fn circle(cx: i32, cy: i32, r: i32, color: u8) {
    let mut x = 0i32;
    let mut y = r;
    let mut d = 1 - r;
    while x <= y {
        console::plot((cx + x) as isize, (cy + y) as isize, color);
        console::plot((cx - x) as isize, (cy + y) as isize, color);
        console::plot((cx + x) as isize, (cy - y) as isize, color);
        console::plot((cx - x) as isize, (cy - y) as isize, color);
        console::plot((cx + y) as isize, (cy + x) as isize, color);
        console::plot((cx - y) as isize, (cy + x) as isize, color);
        console::plot((cx + y) as isize, (cy - x) as isize, color);
        console::plot((cx - y) as isize, (cy - x) as isize, color);
        x += 1;
        if d < 0 { d += 2 * x + 1; }
        else { y -= 1; d += 2 * (x - y) + 1; }
    }
}

fn ellipse(cx: i32, cy: i32, rx: i32, ry: i32, color: u8) {
    if rx <= 0 || ry <= 0 { return; }
    let rx2 = (rx as i64) * (rx as i64);
    let ry2 = (ry as i64) * (ry as i64);
    let mut x: i64 = 0;
    let mut y: i64 = ry as i64;
    let mut px: i64 = 0;
    let mut py: i64 = 2 * rx2 * y;
    // Region 1
    let mut p: i64 = ry2 - rx2 * (ry as i64) + rx2 / 4;
    while px < py {
        let xi = x as i32; let yi = y as i32;
        console::plot((cx + xi) as isize, (cy + yi) as isize, color);
        console::plot((cx - xi) as isize, (cy + yi) as isize, color);
        console::plot((cx + xi) as isize, (cy - yi) as isize, color);
        console::plot((cx - xi) as isize, (cy - yi) as isize, color);
        x += 1; px += 2 * ry2;
        if p < 0 { p += ry2 + px; }
        else { y -= 1; py -= 2 * rx2; p += ry2 + px - py; }
    }
    // Region 2
    p = ry2 * (x * 2 + 1) * (x * 2 + 1) / 4 + rx2 * (y - 1) * (y - 1) - rx2 * ry2;
    while y >= 0 {
        let xi = x as i32; let yi = y as i32;
        console::plot((cx + xi) as isize, (cy + yi) as isize, color);
        console::plot((cx - xi) as isize, (cy + yi) as isize, color);
        console::plot((cx + xi) as isize, (cy - yi) as isize, color);
        console::plot((cx - xi) as isize, (cy - yi) as isize, color);
        y -= 1; py -= 2 * rx2;
        if p > 0 { p += rx2 - py; }
        else { x += 1; px += 2 * ry2; p += rx2 - py + px; }
    }
}

/// Convert IEEE754 f64 bits to signed Q16.16 radians/units (integer-only).
/// Good enough for sprite angles; no float instructions.
fn f64_bits_to_q16(bits: u64) -> i64 {
    let sign = ((bits >> 63) & 1) as i64;
    let exp = ((bits >> 52) & 0x7FF) as i32;
    let mant = bits & ((1u64 << 52) - 1);
    if exp == 0 { return 0; } // zero/subnormal -> 0
    if exp == 0x7FF { return 0; } // inf/nan -> 0
    // value = (-1)^s * (1.mant) * 2^(exp-1023)
    let m = (1u64 << 52) | mant; // 53-bit significand, value = m * 2^(exp-1023-52)
    let e = exp - 1023 - 52; // power of two for m
    // want Q16.16: val * 65536 = m * 2^(e+16)
    let shift = e + 16;
    let mag: i64 = if shift >= 0 {
        let sh = shift.min(30) as u32;
        ((m as i64).saturating_mul(1i64 << sh)) >> 0
    } else {
        let sh = (-shift).min(62) as u32;
        (m >> sh) as i64
    };
    if sign != 0 { -mag } else { mag }
}

fn rect_outline(x1: i32, y1: i32, x2: i32, y2: i32, color: u8) {
    line(x1, y1, x2, y1, color);
    line(x2, y1, x2, y2, color);
    line(x2, y2, x1, y2, color);
    line(x1, y2, x1, y1, color);
}

fn arrow(x1: i32, y1: i32, x2: i32, y2: i32, color: u8) {
    line(x1, y1, x2, y2, color);
    let dx = x2 - x1;
    let dy = y2 - y1;
    // Integer arrowhead: scale by 1/4, perpendicular by 1/4.
    let ax = x2 - dx / 4 - dy / 6;
    let ay = y2 - dy / 4 + dx / 6;
    let bx = x2 - dx / 4 + dy / 6;
    let by = y2 - dy / 4 - dx / 6;
    line(x2, y2, ax, ay, color);
    line(x2, y2, bx, by, color);
}

fn polyline_pts(base: &[u8], ox: i32, oy: i32, color: u8) {
    let num = rd_i32(base, 1).max(0) as usize;
    let mut i = 0usize;
    let mut prev: Option<(i32, i32)> = None;
    while i < num {
        let off = 5 + i * 8; // CD2I32 array after type+num
        let x = rd_i32(base, off) + ox;
        let y = rd_i32(base, off + 4) + oy;
        if let Some((px, py)) = prev { line(px, py, x, y, color); }
        prev = Some((x, y));
        i += 1;
    }
}

fn polygon(base: &[u8], ox: i32, oy: i32, color: u8) {
    // CSpritePtWHAngSides: type, x1,y1,w,h(F64? no - w/h are i32), angle(f64), sides(i32)
    // Layout: +0 type, +1 x1, +5 y1, +9 width, +13 height, +17 angle(f64), +25 sides(i32)
    let cx = rd_i32(base, 1) + ox;
    let cy = rd_i32(base, 5) + oy;
    let rx = rd_i32(base, 9).max(1);
    let ry = rd_i32(base, 13).max(1);
    let angle_bits = u64::from_le_bytes([
        rd_u8(base,17),rd_u8(base,18),rd_u8(base,19),rd_u8(base,20),
        rd_u8(base,21),rd_u8(base,22),rd_u8(base,23),rd_u8(base,24),
    ]);
    let rot_q16 = f64_bits_to_q16(angle_bits);
    let sides = rd_i32(base, 25).max(3).min(64);
    // Use gr_reg_poly_pts logic: integer Q24 sin/cos.
    use crate::gr::{sin_q24, cos_q24_terry, GR_SCALE1_BITS, GR_SCALE2_BITS};
    let pi2_q16: i64 = 411774;
    let angle_step_q16 = pi2_q16 / (sides as i64);
    let s1 = sin_q24(angle_step_q16);
    let c = cos_q24_terry(angle_step_q16);
    let s12 = sin_q24(rot_q16);
    let c2 = cos_q24_terry(rot_q16);
    let mut x: i64 = (rx as i64) << GR_SCALE2_BITS;
    let mut y: i64 = 0;
    let mut x2p = x;
    let mut y2p = y;
    let mut y1p = y2p * (ry as i64) / (rx as i64);
    let mut xx = (c2 * x2p + s12 * y1p) >> GR_SCALE1_BITS;
    let mut yy = (-s12 * x2p + c2 * y1p) >> GR_SCALE1_BITS;
    let mut px1 = cx + (xx >> GR_SCALE2_BITS) as i32;
    let mut py1 = cy + (yy >> GR_SCALE2_BITS) as i32;
    let mut i = 0i32;
    while i < sides {
        let nx = (c * x2p + s1 * y2p) >> GR_SCALE1_BITS;
        let ny = (-s1 * x2p + c * y2p) >> GR_SCALE1_BITS;
        x2p = nx; y2p = ny;
        y1p = y2p * (ry as i64) / (rx as i64);
        xx = (c2 * x2p + s12 * y1p) >> GR_SCALE1_BITS;
        yy = (-s12 * x2p + c2 * y1p) >> GR_SCALE1_BITS;
        let px2 = cx + (xx >> GR_SCALE2_BITS) as i32;
        let py2 = cy + (yy >> GR_SCALE2_BITS) as i32;
        line(px1, py1, px2, py2, color);
        px1 = px2; py1 = py2;
        i += 1;
    }
}

fn draw_text(base: &[u8], ox: i32, oy: i32, color: u8) {
    let x = rd_i32(base, 1) + ox;
    let y = rd_i32(base, 5) + oy;
    // Draw as a single string so console handles CELL_W_PX spacing (16px/glyph).
    // Previous per-char draw advanced by 8px and overlapped glyphs.
    let mut buf = [0u8; 128];
    let mut n = 0usize;
    let mut i = 9usize;
    while i < base.len() && base[i] != 0 && n < buf.len() - 1 {
        let ch = base[i];
        if ch == b'\n' || (ch >= 0x20 && ch <= 0x7e) {
            buf[n] = if ch == b'\n' { b' ' } else { ch };
            n += 1;
        }
        i += 1;
    }
    if n > 0 {
        if let Ok(s) = core::str::from_utf8(&buf[..n]) {
            let p = console::PALETTE_16[(color as usize) & 0xF];
            console::draw_text(x.max(0) as usize, y.max(0) as usize, s, p);
        }
    }
}

/// Bitmap: CSpritePtWHU8s {type,u8 pad? no - see layout}
/// layout: +0 type, +1 x1(i32), +5 y1(i32), +9 width(i32), +13 height(i32), +17 u[]
/// rows are ((width+7)&~7) bytes, 1-bit MSB-left? TempleOS bitmaps in sprites are 1-bpp.
/// Sprite3: img->body=&tmpg->pwhu.u; GrBlot3 plots it. 1 bit per pixel.
fn bitmap(base: &[u8], ox: i32, oy: i32, color: u8) {
    let x0 = rd_i32(base, 1) + ox;
    let y0 = rd_i32(base, 5) + oy;
    let w = rd_i32(base, 9).max(0) as usize;
    let h = rd_i32(base, 13).max(0) as usize;
    let stride = (w + 7) & !7;
    let mut row = 0usize;
    while row < h {
        let mut col = 0usize;
        while col < w {
            let byte_idx = 17 + row * stride + (col / 8);
            let bit = 7 - (col % 8);
            let b = rd_u8(base, byte_idx);
            if (b >> bit) & 1 != 0 {
                console::plot((x0 + col as i32) as isize, (y0 + row as i32) as isize, color);
            }
            col += 1;
        }
        row += 1;
        if row > 512 { break; }
    }
}

pub struct SpritePlotResult {
    pub elements: u32,
    pub unsupported: u32,
    pub bytes_advanced: u32,
}

/// Plot a TempleOS CSprite blob at (ox, oy). Integer-only, no heap.
/// Returns element count; unsupported types are skipped by size (no silent desync).
pub fn sprite3(elems: &[u8], ox: i32, oy: i32) -> SpritePlotResult {
    let mut off: usize = 0;
    let mut color: u8 = 15; // white default
    let mut thick: i32 = 1;
    let mut tx = ox;
    let mut ty = oy;
    let mut transform_on = false;
    let mut xform_dx: i32 = 0;
    let mut xform_dy: i32 = 0;
    let mut elements: u32 = 0;
    let mut unsupported: u32 = 0;

    while off < elems.len() {
        let t_raw = elems[off];
        let t = t_raw & SPG_TYPE_MASK;
        if t == SPT_END { break; }
        let Some(sz) = elem_size(&elems[off..]) else {
            serial::puts("[SPRITE] bad_elem type="); serial::put_hex(t as u64); serial::puts("\r\n");
            break;
        };
        if sz == 0 || off + sz > elems.len() { break; }
        let e = &elems[off..off + sz];
        let (dx, dy) = if transform_on { (tx + xform_dx, ty + xform_dy) } else { (tx, ty) };

        match t {
            SPT_COLOR => { color = rd_u8(e, 1) & 0x0F; }
            SPT_DITHER_COLOR => { color = rd_u8(e, 1) & 0x0F; }
            SPT_THICK => { thick = rd_i32(e, 1).max(1); let _ = thick; }
            SPT_TRANSFORM_ON => {
                if !transform_on { xform_dx = 0; xform_dy = 0; }
                transform_on = true;
            }
            SPT_TRANSFORM_OFF => { transform_on = false; }
            SPT_SHIFT => { tx += rd_i32(e, 1); ty += rd_i32(e, 5); }
            SPT_PT => { console::plot((rd_i32(e,1)+dx) as isize, (rd_i32(e,5)+dy) as isize, color); }
            SPT_LINE => { line(rd_i32(e,1)+dx, rd_i32(e,5)+dy, rd_i32(e,9)+dx, rd_i32(e,13)+dy, color); }
            SPT_ARROW => { arrow(rd_i32(e,1)+dx, rd_i32(e,5)+dy, rd_i32(e,9)+dx, rd_i32(e,13)+dy, color); }
            SPT_RECT => {
                let x1 = rd_i32(e,1)+dx; let y1 = rd_i32(e,5)+dy;
                let x2 = rd_i32(e,9)+dx; let y2 = rd_i32(e,13)+dy;
                rect_outline(x1, y1, x2, y2, color);
            }
            SPT_CIRCLE => { circle(rd_i32(e,1)+dx, rd_i32(e,5)+dy, rd_i32(e,9), color); }
            SPT_ELLIPSE => {
                let cx = rd_i32(e,1)+dx; let cy = rd_i32(e,5)+dy;
                let rx = rd_i32(e,9); let ry = rd_i32(e,13);
                // angle at +17 (f64) - ignore rotation for v1, render axis-aligned
                ellipse(cx, cy, rx, ry, color);
            }
            SPT_POLYGON => { polygon(e, dx, dy, color); }
            SPT_POLYLINE => { polyline_pts(e, dx, dy, color); }
            SPT_TEXT | SPT_TEXT_BOX | SPT_TEXT_DIAMOND => { draw_text(e, dx, dy, color); }
            SPT_BITMAP => { bitmap(e, dx, dy, color); }
            SPT_FLOOD_FILL | SPT_FLOOD_FILL_NOT => {
                let fx = rd_i32(e,1)+dx; let fy = rd_i32(e,5)+dy;
                let _ = fx; let _ = fy;
                serial::puts("[SPRITE] skip_flood_fill type="); serial::put_hex(t as u64); serial::puts("\r\n");
                unsupported += 1;
            }
            SPT_PLANAR_SYMMETRY => { /* symmetry state - skip for v1 */ unsupported += 1; }
            SPT_ROTATED_RECT => { unsupported += 1; }
            SPT_POLYPT | SPT_BSPLINE2 | SPT_BSPLINE2_CLOSED | SPT_BSPLINE3 | SPT_BSPLINE3_CLOSED
            | SPT_MESH | SPT_SHIFTABLE_MESH => {
                serial::puts("[SPRITE] skip_unsupported type="); serial::put_hex(t as u64); serial::puts("\r\n");
                unsupported += 1;
            }
            _ => {
                serial::puts("[SPRITE] skip_unknown type="); serial::put_hex(t as u64); serial::puts("\r\n");
                unsupported += 1;
            }
        }
        elements += 1;
        off += sz;
    }

    serial::puts("[SPRITE] plotted elements="); serial::put_hex(elements as u64);
    serial::puts(" unsupported="); serial::put_hex(unsupported as u64);
    serial::puts(" bytes="); serial::put_hex(off as u64);
    serial::puts("\r\n");

    SpritePlotResult { elements, unsupported, bytes_advanced: off as u32 }
}

/// Authentic demo CSprite blob (TempleOS binary format, hand-assembled from SPT_* specs).
/// Elements: COLOR, THICK, RECT, LINE, COLOR, CIRCLE, COLOR, POLYGON, COLOR, ARROW, COLOR, TEXT, END.
pub const DEMO_SPRITE: &[u8] = &[
    1,10,3,2,0,0,0,12,10,0,0,0,10,0,0,0,120,0,0,0,70,0,0,0,10,10,0,0,0,10,0,0,0,120,0,0,0,70,0,0,0,1,12,14,65,0,0,0,40,0,0,0,20,0,0,0,1,14,16,180,0,0,0,40,0,0,0,30,0,0,0,30,0,0,0,0,0,0,0,0,0,0,0,6,0,0,0,1,11,26,10,0,0,0,90,0,0,0,120,0,0,0,90,0,0,0,1,15,27,10,0,0,0,110,0,0,0,84,69,77,80,76,69,79,83,32,83,80,82,73,84,69,0,0
];

pub fn demo_at(ox: i32, oy: i32) -> SpritePlotResult {
    sprite3(DEMO_SPRITE, ox, oy)
}

/// Fetch a CDocBin by numeric id from a DolDoc buffer:
///   text (NUL-terminated), then repeated {u32 num, u32 flags, u32 size, u32 use_cnt} + data.
pub fn doc_bin(data: &[u8], bin_num: u32) -> Option<&[u8]> {
    let nul = data.iter().position(|&b| b == 0)?;
    let mut pos = nul + 1;
    while pos + 16 <= data.len() {
        let num = u32::from_le_bytes([data[pos], data[pos+1], data[pos+2], data[pos+3]]);
        let size = u32::from_le_bytes([data[pos+8], data[pos+9], data[pos+10], data[pos+11]]);
        let sz = size as usize;
        if pos + 16 + sz > data.len() { return None; }
        if num == bin_num { return Some(&data[pos+16..pos+16+sz]); }
        pos += 16 + sz;
    }
    None
}

/// Bounding box of the pixels a sprite will touch (same coordinate model as sprite3).
pub fn bounds(elems: &[u8], ox: i32, oy: i32) -> Option<(i32, i32, i32, i32)> {
    let mut minx = i32::MAX; let mut miny = i32::MAX;
    let mut maxx = i32::MIN; let mut maxy = i32::MIN;
    let mut any = false;
    let mut off = 0usize;
    let mut tx = ox; let mut ty = oy;
    while off < elems.len() {
        let t = elems[off] & SPG_TYPE_MASK;
        if t == SPT_END { break; }
        let sz = elem_size(&elems[off..])?;
        if sz == 0 || off + sz > elems.len() { return None; }
        let e = &elems[off..off + sz];
        match t {
            SPT_SHIFT => { tx += rd_i32(e, 1); ty += rd_i32(e, 5); }
            SPT_PT => {
                let x = rd_i32(e, 1) + tx; let y = rd_i32(e, 5) + ty;
                if x < minx { minx = x; } if x > maxx { maxx = x; }
                if y < miny { miny = y; } if y > maxy { maxy = y; }
                any = true;
            }
            SPT_LINE | SPT_RECT | SPT_ARROW => {
                let x1 = rd_i32(e, 1) + tx; let y1 = rd_i32(e, 5) + ty;
                let x2 = rd_i32(e, 9) + tx; let y2 = rd_i32(e, 13) + ty;
                if x1 < minx { minx = x1; } if x2 > maxx { maxx = x2; }
                if y1 < miny { miny = y1; } if y2 > maxy { maxy = y2; }
                if x2 < minx { minx = x2; } if x1 > maxx { maxx = x1; }
                if y2 < miny { miny = y2; } if y1 > maxy { maxy = y1; }
                any = true;
            }
            SPT_CIRCLE => {
                let cx = rd_i32(e, 1) + tx; let cy = rd_i32(e, 5) + ty; let r = rd_i32(e, 9);
                if cx - r < minx { minx = cx - r; } if cx + r > maxx { maxx = cx + r; }
                if cy - r < miny { miny = cy - r; } if cy + r > maxy { maxy = cy + r; }
                any = true;
            }
            _ => {}
        }
        off += sz;
    }
    if any { Some((minx, miny, maxx, maxy)) } else { None }
}

/// CRC-32/ISO-HDLC over palette indices in the box (row-major), matching host zlib.crc32.
pub fn crc_box(x0: i32, y0: i32, x1: i32, y1: i32) -> u32 {
    let mut crc = crate::crypto::CRC32_INIT;
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            let idx = crate::console::peek(x as isize, y as isize);
            crate::crypto::crc32_update(&mut crc, &[idx]);
            x += 1;
        }
        y += 1;
    }
    crate::crypto::crc32_finish(crc)
}
