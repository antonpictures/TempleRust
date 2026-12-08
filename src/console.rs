//! Linear framebuffer console: 16-color TempleOS palette + 8x8 font.

use crate::font;
use bootloader_api::info::{FrameBuffer, PixelFormat};

#[derive(Copy, Clone)]
pub struct Color(u8, u8, u8);

pub const BLACK: Color = Color(0, 0, 0);
pub const BLUE: Color = Color(0, 0, 170);
pub const GREEN: Color = Color(0, 170, 0);
pub const CYAN: Color = Color(0, 170, 170);
pub const RED: Color = Color(170, 0, 0);
pub const MAGENTA: Color = Color(170, 0, 170);
pub const BROWN: Color = Color(170, 85, 0);
pub const LIGHT_GRAY: Color = Color(170, 170, 170);
pub const DARK_GRAY: Color = Color(85, 85, 85);
pub const LIGHT_BLUE: Color = Color(85, 85, 255);
pub const LIGHT_GREEN: Color = Color(85, 255, 85);
pub const LIGHT_CYAN: Color = Color(85, 255, 255);
pub const LIGHT_RED: Color = Color(255, 85, 85);
pub const LIGHT_MAGENTA: Color = Color(255, 85, 255);
pub const YELLOW: Color = Color(255, 255, 85);
pub const WHITE: Color = Color(255, 255, 255);

struct FbConsole {
    ptr: *mut u8,
    len: usize,
    width: usize,
    height: usize,
    stride: usize,
    bpp: usize,
    format: PixelFormat,
    origin_x: usize,
    origin_y: usize,
    width_px: usize,
    height_px: usize,
    origin_col: usize,
    origin_row: usize,
    col: usize,
    row: usize,
    fg: Color,
    bg: Color,
    /// Bottom terminal drawer visible (hidden by default).
    drawer_open: bool,
}

static mut CONSOLE: Option<FbConsole> = None;

/// Bottom pixel row of the last reply banner (header + wrapped rows).
/// `clear_banner` erases the whole previous footprint; the old fixed
/// 240px clear left rows of a long reply behind to collide with the next.
static mut BANNER_BOTTOM: usize = TEXT_BAND_Y1;
/// True between a banner draw (`say`/`llm`/`think`) and the next canvas
/// clear. While active, `draw text` ops landing in the banner zone are
/// dropped in the shell so free-form text can never overprint a reply.
static mut BANNER_ACTIVE: bool = false;

pub const SPLIT_X: usize = 832;

/// Glyph render scale (2 => 16x16 blocks from 8x8 bitmap font).
pub const GLYPH_SCALE: usize = 2;
/// Extra vertical pixel gap between text rows.
pub const ROW_GAP_PX: usize = 4;
/// Vertical line pitch in pixels: glyph height * scale + gap.
pub const LINE_PITCH_PX: usize = font::HEIGHT * GLYPH_SCALE + ROW_GAP_PX;
/// Character cell width in pixels.
pub const CELL_W_PX: usize = font::WIDTH * GLYPH_SCALE;
/// Layout bands on the 1264x684 canvas (zero overlap by construction):
/// head (creature face) on top, reply text in the middle, fractal body
/// below the text. The dock sits under all of it and is untouched.
pub const HEAD_BAND_Y0: usize = 8;
pub const HEAD_BAND_Y1: usize = 136;
pub const TEXT_BAND_Y0: usize = 144;
pub const TEXT_BAND_Y1: usize = 300;
pub const BODY_BAND_Y0: usize = 308;
pub const BODY_BAND_Y1: usize = 676;
/// Babel panels inside the body band, disjoint with 8px gutters between:
/// left = fractal, centre = poker table, right = LLM drawing.
pub const BODY_L_X0: usize = 8;
pub const BODY_L_X1: usize = 424;
pub const BODY_C_X0: usize = 432;
pub const BODY_C_X1: usize = 840;
pub const BODY_R_X0: usize = 848;
pub const BODY_R_X1: usize = 1272;

/// Terminal drawer height in text rows (hidden by default).
pub const DRAWER_ROWS: usize = 12;
/// Always-visible bottom dock height in text rows.
pub const DOCK_ROWS: usize = 1;

// ---- Static right-console line-ring scrollback (zero heap) ----
pub const RING_LINES: usize = 64;
pub const RING_COLS: usize = 32;
static mut RING_CHARS: [[u8; RING_COLS]; RING_LINES] = [[0; RING_COLS]; RING_LINES];
static mut RING_COLORS: [[u8; RING_COLS]; RING_LINES] = [[7; RING_COLS]; RING_LINES];
static mut RING_LEN: [u8; RING_LINES] = [0; RING_LINES];
static mut RING_N: usize = 0;
static mut RING_HEAD: usize = 0;
static mut LINE_CHARS: [u8; RING_COLS] = [0; RING_COLS];
static mut LINE_COLORS: [u8; RING_COLS] = [7; RING_COLS];
static mut LINE_LEN: usize = 0;
static mut VIEW_OFFSET: usize = 0;

fn ring_push_line() {
    unsafe {
        let head = RING_HEAD % RING_LINES;
        RING_LEN[head] = LINE_LEN.min(RING_COLS) as u8;
        RING_CHARS[head] = LINE_CHARS;
        RING_COLORS[head] = LINE_COLORS;
        RING_HEAD = (RING_HEAD + 1) % RING_LINES;
        if RING_N < RING_LINES { RING_N += 1; }
        LINE_LEN = 0;
        let mut i = 0;
        while i < RING_COLS { LINE_CHARS[i] = 0; i += 1; }
    }
}

/// (view_offset_lines, stored_lines) for gate receipts.
pub fn scrollback_info() -> (usize, usize) {
    unsafe { (VIEW_OFFSET, RING_N) }
}

/// delta > 0 scrolls back (older), delta < 0 returns toward live.
pub fn scrollback(delta: i32) {
    unsafe {
        let max = RING_N;
        let cur = VIEW_OFFSET;
        let next = if delta < 0 { cur.saturating_sub((-delta) as usize) }
                   else { (cur + delta as usize).min(max) };
        VIEW_OFFSET = next;
    }
    with_console(|c| c.redraw_right());
}

/// Return to the live bottom view (called on the first typed character).
pub fn scroll_to_live() {
    if unsafe { VIEW_OFFSET } != 0 {
        unsafe { VIEW_OFFSET = 0; }
        with_console(|c| c.redraw_right());
    }
}

pub fn init(fb: &'static mut FrameBuffer) {
    let info = fb.info();
    let buf = fb.buffer_mut();
    unsafe {
        CONSOLE = Some(FbConsole {
            ptr: buf.as_mut_ptr(),
            len: buf.len(),
            width: info.width,
            height: info.height,
            stride: info.stride,
            bpp: info.bytes_per_pixel,
            format: info.pixel_format,
            origin_x: 0,
            origin_y: info.height.saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX),
            width_px: info.width,
            height_px: DRAWER_ROWS * LINE_PITCH_PX,
            origin_col: 0,
            origin_row: info.height.saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX) / LINE_PITCH_PX,
            col: 0,
            row: info.height.saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX) / LINE_PITCH_PX,
            fg: LIGHT_GREEN,
            bg: BLACK,
            drawer_open: false,
        });
    }
}

/// Bottom-drawer layout: the terminal lives in a hidden 12-row drawer above a
/// one-row dock. The canvas uses the full width.
pub fn init_split() {
    with_console(|c| {
        c.drawer_open = false;
        layout_drawer(c);
    });
    clear_bottom_strips();
    draw_dock();
    draw_left_border();
}

fn layout_drawer(c: &mut FbConsole) {
    c.origin_x = 0;
    c.width_px = c.width;
    c.height_px = DRAWER_ROWS * LINE_PITCH_PX;
    c.origin_y = c.height.saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX);
    c.origin_col = 0;
    c.origin_row = c.origin_y / LINE_PITCH_PX;
    c.col = 0;
    c.row = c.origin_row;
}

fn clear_bottom_strips() {
    with_console(|c| {
        // Clear the drawer+dock strip AND the two border rows the canvas paints
        // just above it (draw_left_border writes bottom-2 and bottom-1). Without
        // the -2, closing the drawer leaves a cyan line across the desktop.
        let top = c
            .height
            .saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX)
            .saturating_sub(2);
        for y in top..c.height {
            for x in 0..c.width {
                c.put_pixel(x, y, BLACK);
            }
        }
    });
}

/// One-row dock with a clickable `[TERM]` button and a live status line:
/// local clock, owner label and a brief last-oracle line.
///
/// Repaints are field-diffed and span-local. The dock used to clear its whole
/// width black at ~4 Hz even when nothing changed, which read as a tear. Now
/// the static border is painted once, each field is cleared only when its own
/// text changes, and an unchanged dock costs a handful of byte compares.
pub fn draw_dock() {
    static mut DOCK_INIT: bool = false;
    static mut LAST_DRAWER: bool = false;
    static mut LAST_CLOCK: [u8; 18] = [0; 18];
    static mut LAST_LABEL: [u8; 16] = [0; 16];
    static mut LAST_ORACLE: [u8; 32] = [0; 32];
    static mut LAST_ORACLE_N: usize = 0;
    static mut LAST_TOGGLE: u8 = 0;
    static mut LAST_BODY: [u8; 16] = [0; 16];

    // The drawer toggle clears the whole bottom strip; force a full redraw
    // when the drawer state differs from the one this dock last painted.
    let drawer = drawer_is_open();
    if unsafe { LAST_DRAWER } != drawer {
        unsafe { LAST_DRAWER = drawer; DOCK_INIT = false; }
    }

    let border = dock_top_px();
    let top = border + 2;
    if unsafe { !DOCK_INIT } {
        unsafe { DOCK_INIT = true; }
        with_console(|c| {
            for y in border..c.height {
                for x in 0..c.width {
                    c.put_pixel(x, y, BLACK);
                }
            }
            for x in 0..c.width {
                c.put_pixel(x, border, DARK_GRAY);
            }
        });
        unsafe {
            LAST_CLOCK = [0; 18];
            LAST_LABEL = [0; 16];
            LAST_ORACLE_N = 0;
            LAST_TOGGLE = 0;
            LAST_BODY = [0; 16];
        }
    }

    let (y, mo, d, h, mi, s) = crate::rtc::now_parts();
    let months = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN",
                  "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    let mon = months.get((mo.clamp(1, 12) - 1) as usize).copied().unwrap_or("JAN");
    let mut clock_buf = *b"DD MMM YY HH:MM:SS";
    fn put2(clock: &mut [u8; 18], v: i64, at: usize) {
        clock[at] = b'0' + (v / 10) as u8;
        clock[at + 1] = b'0' + (v % 10) as u8;
    }
    put2(&mut clock_buf, d, 0);
    clock_buf[3..6].copy_from_slice(mon.as_bytes());
    put2(&mut clock_buf, y % 100, 7);
    put2(&mut clock_buf, h, 10);
    put2(&mut clock_buf, mi, 13);
    put2(&mut clock_buf, s, 16);
    // Fixed width: digits overwrite digits, so no clear is needed.
    if unsafe { LAST_CLOCK } != clock_buf {
        unsafe { LAST_CLOCK = clock_buf; }
        let line = core::str::from_utf8(&clock_buf).unwrap_or("DATE TIME");
        draw_text(8, top, line, LIGHT_GRAY);
    }

    // Presence, not identity, on the dock: any recognised face (owner,
    // stranger, friend) reads HUMAN; nobody reads ---. The identity label
    // stays internal — the kernel serial protocol still emits it
    // (host parsers and presence_metrics key on it), and match thresholds
    // are unchanged. This is display text only.
    let label = match crate::stigmergy::label() {
        1 | 2 | 3 => "HUMAN",
        _ => "---",
    };
    let mut label_buf = [b' '; 16];
    let lb = label.as_bytes();
    let ln = lb.len().min(16);
    label_buf[..ln].copy_from_slice(&lb[..ln]);
    if unsafe { LAST_LABEL } != label_buf {
        unsafe { LAST_LABEL = label_buf; }
        clear_dock_span(8 + 22 * CELL_W_PX, 12, top);
        if let Ok(s) = core::str::from_utf8(&label_buf) {
            draw_text(8 + 22 * CELL_W_PX, top, s.trim_end(), LIGHT_CYAN);
        }
    }

    let (oracle, n, ts) = crate::afteregypt::oracle_status();
    let mut obuf = [0u8; 32];
    let mut on = 0usize;
    if ts > 0 && crate::rtc::epoch() - ts < 12 {
        obuf[0] = b'O'; obuf[1] = b'R'; obuf[2] = b'A'; obuf[3] = b'C'; obuf[4] = b'L'; obuf[5] = b'E'; obuf[6] = b':'; obuf[7] = b' ';
        let n = n.min(16);
        obuf[8..8 + n].copy_from_slice(&oracle[..n]);
        on = 8 + n;
    }
    if unsafe { LAST_ORACLE_N } != on || unsafe { LAST_ORACLE }[..on] != obuf[..on] {
        unsafe { LAST_ORACLE = obuf; LAST_ORACLE_N = on; }
        clear_dock_span(8 + 34 * CELL_W_PX, 24, top);
        if on > 0 {
            let oline = core::str::from_utf8(&obuf[..on]).unwrap_or("ORACLE");
            draw_text(8 + 34 * CELL_W_PX, top, oline, YELLOW);
        }
    }

    // Interoception as numbers: energy, fear, novelty. Not a sentence about
    // how it feels - the human reads the arithmetic and decides.
    fn put_udec(buf: &mut [u8; 15], at: usize, width: usize, v: i16) {
        let mut v = v.max(0) as u32;
        let mut i = at + width;
        while i > at {
            i -= 1;
            buf[i] = b'0' + (v % 10) as u8;
            v /= 10;
        }
    }
    let (energy, fear, novelty) = crate::fly::interoception();
    let mut bbuf = *b"E0000 F000 N000";
    put_udec(&mut bbuf, 1, 4, energy);
    put_udec(&mut bbuf, 7, 3, fear);
    put_udec(&mut bbuf, 12, 3, novelty);
    if unsafe { LAST_BODY }[..15] != bbuf {
        unsafe { LAST_BODY[..15].copy_from_slice(&bbuf); }
        clear_dock_span(8 + 52 * CELL_W_PX, 16, top);
        let line = core::str::from_utf8(&bbuf).unwrap_or("BODY");
        draw_text(8 + 52 * CELL_W_PX, top, line, LIGHT_GRAY);
    }

    let toggle = if drawer { b'v' } else { b'^' };
    if unsafe { LAST_TOGGLE } != toggle {
        unsafe { LAST_TOGGLE = toggle; }
        let text = if drawer { "[TERM v]" } else { "[TERM ^]" };
        draw_text(width().saturating_sub(9 * CELL_W_PX), top, text, LIGHT_CYAN);
    }
}

/// Erase one dock field before its text is rewritten. Span-local, so a field
/// change never flashes the full-width dock.
fn clear_dock_span(x: usize, cells: usize, y: usize) {
    with_console(|c| {
        for yy in y..y + font::HEIGHT * GLYPH_SCALE {
            for xx in x..x + cells * CELL_W_PX {
                c.put_pixel(xx, yy, BLACK);
            }
        }
    });
}

pub fn drawer_is_open() -> bool { with_console(|c| c.drawer_open) }
pub fn dock_top_px() -> usize {
    with_console(|c| c.height.saturating_sub(DOCK_ROWS * LINE_PITCH_PX))
}
pub fn fb_size() -> Option<(usize, usize)> {
    with_console(|c| Some((c.width, c.height)))
}

pub fn canvas_width() -> usize { with_console(|c| c.width) }
pub fn canvas_bottom_px() -> usize { canvas_bottom() }

pub fn drawer_top_px() -> usize {
    with_console(|c| {
        c.height
            .saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX)
    })
}
fn canvas_bottom() -> usize {
    with_console(|c| {
        if c.drawer_open {
            c.height.saturating_sub((DOCK_ROWS + DRAWER_ROWS) * LINE_PITCH_PX)
        } else {
            c.height.saturating_sub(DOCK_ROWS * LINE_PITCH_PX)
        }
    })
}

/// Show/hide the terminal drawer (the canvas grows into the freed space).
pub fn set_drawer(open: bool) {
    let changed = with_console(|c| {
        let was = c.drawer_open;
        c.drawer_open = open;
        layout_drawer(c);
        was != open
    });
    if !changed {
        return;
    }
    clear_bottom_strips();
    if open {
        with_console(|c| c.redraw_right());
    }
    draw_dock();
    draw_left_border();
}

pub fn toggle_drawer() { set_drawer(!drawer_is_open()); }

pub fn clear_all() {
    with_console(|c| {
        for y in 0..c.height {
            for x in 0..c.width { c.put_pixel(x, y, BLACK); }
        }
    });
}

pub fn clear_right() {
    with_console(|c| {
        for y in c.origin_y..c.origin_y + c.height_px {
            for x in c.origin_x..c.origin_x + c.width_px { c.put_pixel(x, y, BLACK); }
        }
        c.col = c.origin_col; c.row = c.origin_row;
    });
}

pub fn clear_left_canvas() {
    // A full canvas clear ends any banner: its zone no longer exists, so
    // later draw-text ops (e.g. calibrate's countdown) are free to draw.
    unsafe { BANNER_ACTIVE = false; BANNER_BOTTOM = TEXT_BAND_Y1; }
    let bottom = canvas_bottom();
    with_console(|c| {
        for y in 8..bottom.saturating_sub(8) {
            for x in 8..c.width.saturating_sub(8) { c.put_pixel(x, y, BLACK); }
        }
    });
    draw_left_border();
}

pub fn banner_bottom() -> usize { unsafe { BANNER_BOTTOM } }
pub fn banner_active() -> bool { unsafe { BANNER_ACTIVE } }

/// Record the footprint of the banner just drawn (`bottom` = next free row
/// below it), clamped to the text band. Free-form `draw text` ops are kept
/// out of the zone meanwhile.
pub fn note_banner(bottom: usize) {
    unsafe { BANNER_BOTTOM = bottom.clamp(TEXT_BAND_Y0, TEXT_BAND_Y1); BANNER_ACTIVE = true; }
}

/// Pure zone test: banner text spans the full canvas width from y=8 to
/// `bottom`, so any later text starting above `bottom` would overprint it.
fn banner_blocks_text(y: usize, bottom: usize, active: bool) -> bool {
    active && y < bottom
}

pub fn text_blocked_by_banner(y: usize) -> bool {
    banner_blocks_text(y, banner_bottom(), banner_active())
}

/// Clear the text band (144..300) before a reply banner. The banner never
/// enters the head band above it, and the body band below keeps its
/// drawing: reply text is confined to its own band by construction.
pub fn clear_banner() {
    with_console(|c| {
        let bottom = TEXT_BAND_Y1.min(c.height.saturating_sub(8));
        for y in TEXT_BAND_Y0..bottom {
            for x in 8..c.width.saturating_sub(8) { c.put_pixel(x, y, BLACK); }
        }
    });
}

fn draw_left_border() {
    let bottom = canvas_bottom();
    with_console(|c| {
        let max_x = c.width.saturating_sub(1);
        let max_y = bottom.saturating_sub(1);
        for x in 0..c.width { c.put_pixel(x,0, LIGHT_CYAN); c.put_pixel(x,1, CYAN); c.put_pixel(x,max_y-1,CYAN); c.put_pixel(x,max_y,LIGHT_CYAN); }
        for y in 0..c.height { c.put_pixel(0,y,LIGHT_CYAN); c.put_pixel(1,y,CYAN); c.put_pixel(max_x-1,y,CYAN); c.put_pixel(max_x,y,LIGHT_CYAN); }
    });
}

pub fn clear() {
    with_console(|c| {
        if !c.drawer_open {
            c.col = c.origin_col;
            c.row = c.origin_row;
            return;
        }
        c.col = c.origin_col;
        c.row = c.origin_row;
        for y in c.origin_y..c.origin_y + c.height_px {
            for x in c.origin_x..c.origin_x + c.width_px {
                c.put_pixel(x, y, c.bg);
            }
        }
    });
}

pub fn set_color(fg: Color, bg: Color) {
    with_console(|c| { c.fg = fg; c.bg = bg; });
}

pub fn width() -> usize { with_console(|c| c.width) }
pub fn height() -> usize { with_console(|c| c.height) }

pub fn cursor_state() -> (usize, usize, usize, usize) {
    unsafe {
        // Raw pointer avoids creating a shared reference directly to a `static mut`,
        // which Rust 2024's static_mut_refs lint rejects.
        let p: *const Option<FbConsole> = &raw const CONSOLE;
        match &*p {
            Some(c) => (c.col, c.row, c.origin_col, c.origin_row),
            None => (0, 0, 0, 0),
        }
    }
}

pub fn plot(x: isize, y: isize, color: u8) {
    let c = palette(color);
    let bottom = canvas_bottom();
    with_console(|fb| {
        if x >= 8 && y >= 8 && x < (fb.width as isize - 8) && y < (bottom as isize - 8) {
            fb.put_pixel(x as usize, y as usize, c);
        }
    });
}

/// Fast rectangle copy for the creature animator: `src` holds palette indices
/// (one byte per pixel, `stride` bytes per row) and is written straight into
/// the framebuffer at (x, y). The pixel-format branch is hoisted out of the
/// per-pixel loop, so this is a tight copy instead of `plot` per pixel.
pub fn blit_rect(x: usize, y: usize, w: usize, h: usize, src: &[u8], stride: usize) {
    with_console(|c| {
        if x >= c.width || y >= c.height || w == 0 || h == 0 { return; }
        let w = w.min(c.width - x);
        let h = h.min(c.height - y);
        let bpp = c.bpp;
        let row_bytes = c.stride * bpp;
        let mut row = 0usize;
        while row < h {
            let srow = &src[row * stride..row * stride + w];
            let mut off = (y + row) * row_bytes + x * bpp;
            match c.format {
                PixelFormat::Rgb => {
                    for &idx in srow {
                        if off + bpp > c.len { break; }
                        let Color(r, g, b) = palette(idx);
                        unsafe { let p = c.ptr.add(off); *p = r; *p.add(1) = g; *p.add(2) = b; }
                        off += bpp;
                    }
                }
                PixelFormat::Bgr => {
                    for &idx in srow {
                        if off + bpp > c.len { break; }
                        let Color(r, g, b) = palette(idx);
                        unsafe { let p = c.ptr.add(off); *p = b; *p.add(1) = g; *p.add(2) = r; }
                        off += bpp;
                    }
                }
                _ => {
                    for &idx in srow {
                        if off + bpp > c.len { break; }
                        let Color(r, g, b) = palette(idx);
                        unsafe { let p = c.ptr.add(off); *p = r / 3 + g / 3 + b / 3; }
                        off += bpp;
                    }
                }
            }
            row += 1;
        }
    });
}

pub fn clear_canvas() { clear_left_canvas(); }

fn crc32_update(crc: &mut u32, b: u8) { *crc ^= b as u32; for _ in 0..8 { let lsb = *crc & 1; *crc >>= 1; if lsb != 0 { *crc ^= 0xEDB8_8320; } } }

pub fn left_canvas_crc32() -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    with_console(|fb| {
        for y in 8..712usize {
            for x in 8..632usize {
                let c = fb.get_color(x, y);
                crc32_update(&mut crc, c.0);
                crc32_update(&mut crc, c.1);
                crc32_update(&mut crc, c.2);
            }
        }
    });
    !crc
}

pub fn plot_line(x0: isize, y0: isize, x1: isize, color: u8) {
    let c = palette(color);
    with_console(|fb| {
        let mut x = x0; let y = y0;
        let dx = if x1 > x0 { 1 } else { -1 };
        while x != x1 {
            if x >= 8 && y >= 8 && x < (fb.width as isize - 8) && y < (fb.height as isize - 8) {
                fb.put_pixel(x as usize, y as usize, c);
            }
            x += dx;
        }
    });
}

pub fn palette(idx: u8) -> Color {
    match idx & 15 {
        0 => BLACK, 1 => BLUE, 2 => GREEN, 3 => CYAN, 4 => RED, 5 => MAGENTA, 6 => BROWN, 7 => LIGHT_GRAY,
        8 => DARK_GRAY, 9 => LIGHT_BLUE, 10 => LIGHT_GREEN, 11 => LIGHT_CYAN, 12 => LIGHT_RED, 13 => LIGHT_MAGENTA, 14 => YELLOW, _ => WHITE,
    }
}

/// 16-entry table of palette colors (matches `palette(idx)` for idx 0..15). Used by `color_to_idx`.
pub const PALETTE_16: [Color; 16] = [
    BLACK, BLUE, GREEN, CYAN, RED, MAGENTA, BROWN, LIGHT_GRAY,
    DARK_GRAY, LIGHT_BLUE, LIGHT_GREEN, LIGHT_CYAN, LIGHT_RED, LIGHT_MAGENTA, YELLOW, WHITE,
];

/// Inverse of `palette()`: return 0..15 if `c` exactly matches a palette entry, else 0 (BLACK).
/// Framebuffer is RGB/BGR/U8 via `PixelFormat` in `FbConsole::get_color`; we match on the
/// `Color` `get_color` already produced (RGB order normalized), not raw framebuffer bytes.
pub fn color_to_idx(c: Color) -> u8 {
    let mut i = 0usize;
    while i < 16 {
        let p = PALETTE_16[i];
        if p.0 == c.0 && p.1 == c.1 && p.2 == c.2 { return i as u8; }
        i += 1;
    }
    0
}

/// Read framebuffer pixel at `(x,y)` -> 16-color palette index (0..15), matching `palette()`.
/// Respects `PixelFormat::{Rgb,Bgr,U8}` already handled in `FbConsole::get_color`.
/// Returns 0 if out of bounds. Inverse uses `color_to_idx`.
/// Return current framebuffer `PixelFormat` (Rgb / Bgr / U8). None if no console.
pub fn fmt() -> Option<PixelFormat> { with_console(|fb| Some(fb.format)) }

pub fn peek(x: isize, y: isize) -> u8 {
    if x < 0 || y < 0 { return 0; }
    let xu = x as usize; let yu = y as usize;
    with_console(|fb| {
        if xu >= fb.width || yu >= fb.height { return 0; }
        let c = fb.get_color(xu, yu);
        color_to_idx(c)
    })
}

/// Draw a small mouse cursor (crosshair) at the given position.
static mut MOUSE_LAST_X: i32 = 0;
static mut MOUSE_LAST_Y: i32 = 0;
static mut MOUSE_LAST_SET: bool = false;

fn paint_cross(x: i32, y: i32, color: Color) {
    with_console(|fb| {
        let xu = x as usize; let yu = y as usize;
        if xu >= fb.width || yu >= fb.height { return; }
        for dx in -4..=4isize {
            let px = xu as isize + dx;
            if px >= 0 && (px as usize) < fb.width {
                fb.put_pixel(px as usize, yu, color);
            }
        }
        for dy in -4..=4isize {
            let py = yu as isize + dy;
            if py >= 0 && (py as usize) < fb.height {
                fb.put_pixel(xu, py as usize, color);
            }
        }
    });
}

pub fn draw_mouse_cursor(x: i32, y: i32) {
    unsafe {
        if MOUSE_LAST_SET {
            paint_cross(MOUSE_LAST_X, MOUSE_LAST_Y, Color(0, 0, 0));
        }
        paint_cross(x, y, Color(255, 255, 255));
        MOUSE_LAST_X = x;
        MOUSE_LAST_Y = y;
        MOUSE_LAST_SET = true;
    }
}

/// Draw one ASCII glyph on the left canvas using a 0..15 palette index.
/// Used by JIT host(10, ascii, x, y, color) and by the `say` banner.
pub fn draw_char_at(x: isize, y: isize, ascii: u8, color: u8) {
    if x < 8 || y < 8 || x >= (width() as isize - 8 * GLYPH_SCALE as isize) || y >= canvas_bottom().saturating_sub(8) as isize { return; }
    let ch = if ascii >= 32 && ascii <= 126 { ascii } else { b'?' };
    let buf = [ch];
    if let Ok(s) = core::str::from_utf8(&buf) {
        draw_text(x as usize, y as usize, s, palette(color));
    }
}

pub fn draw_text(x: usize, y: usize, text: &str, color: Color) {
    with_console(|c| {
        for (i, ch) in text.bytes().enumerate() {
            let glyph = font::glyph(ch);
            let x0 = x + i * CELL_W_PX;
            for (dy, bits) in glyph.iter().enumerate() {
                for dx in 0..font::WIDTH {
                    if (bits >> (7 - dx)) & 1 == 1 {
                        for sy in 0..GLYPH_SCALE {
                            for sx in 0..GLYPH_SCALE {
                                c.put_pixel(x0 + dx * GLYPH_SCALE + sx, y + dy * GLYPH_SCALE + sy, color);
                            }
                        }
                    }
                }
            }
        }
    });
}

pub fn puts(text: &str) {
    for b in text.bytes() {
        put_char(b);
    }
}

pub fn put_char(ch: u8) {
    with_console(|c| c.put_char(ch));
}

pub fn backspace() {
    with_console(|c| {
        if c.col > 0 {
            c.col -= 1;
        } else if c.row > 0 {
            c.row -= 1;
            c.col = c.cols().saturating_sub(1);
        } else {
            return;
        }
        c.draw_char(b' ', c.col, c.row);
    });
}

fn with_console<R>(f: impl FnOnce(&mut FbConsole) -> R) -> R {
    unsafe {
        // Access through a raw pointer so no `&mut` reference is taken directly
        // to the `static mut` (Rust 2024 static_mut_refs compatibility).
        let p: *mut Option<FbConsole> = &raw mut CONSOLE;
        let c = (*p).as_mut().expect("console not initialized");
        f(c)
    }
}

impl FbConsole {
    fn cols(&self) -> usize { (self.origin_x + self.width_px) / CELL_W_PX }
    fn rows(&self) -> usize { (self.origin_y + self.height_px) / LINE_PITCH_PX }

    fn get_color(&self, x: usize, y: usize) -> Color {
        unsafe {
            let off = y * self.stride * self.bpp + x * self.bpp;
            let p = self.ptr.add(off);
            let mut c = Color(0, 0, 0);
            match self.format {
                PixelFormat::Rgb => { c.0 = *p; c.1 = *p.add(1); c.2 = *p.add(2); }
                PixelFormat::Bgr => { c.2 = *p; c.1 = *p.add(1); c.0 = *p.add(2); }
                PixelFormat::U8 => { let v = *p; c.0 = v; c.1 = v; c.2 = v; }
                _ => { c.0 = *p; c.1 = *p.add(1); c.2 = *p.add(2); }
            }
            c
        }
    }

    fn put_pixel(&mut self, x: usize, y: usize, color: Color) {
        if x >= self.width || y >= self.height { return; }
        let off = y * self.stride * self.bpp + x * self.bpp;
        if off + self.bpp > self.len { return; }
        let Color(r, g, b) = color;
        unsafe {
            let p = self.ptr.add(off);
            match self.format {
                PixelFormat::Rgb => { *p = r; *p.add(1) = g; *p.add(2) = b; }
                PixelFormat::Bgr => { *p = b; *p.add(1) = g; *p.add(2) = r; }
                PixelFormat::U8 => { *p = r / 3 + g / 3 + b / 3; }
                _ => { *p = r; *p.add(1) = g; *p.add(2) = b; }
            }
            if self.bpp >= 4 { *p.add(3) = 0; }
        }
    }

    fn draw_char(&mut self, ch: u8, col: usize, row: usize) {
        let glyph = font::glyph(ch);
        let x0 = col * CELL_W_PX;
        let y0 = row * LINE_PITCH_PX;
        for (dy, bits) in glyph.iter().enumerate() {
            for dx in 0..8 {
                let on = (bits >> (7 - dx)) & 1 == 1;
                let color = if on { self.fg } else { self.bg };
                for sy in 0..GLYPH_SCALE {
                    for sx in 0..GLYPH_SCALE {
                        self.put_pixel(x0 + dx * GLYPH_SCALE + sx, y0 + dy * GLYPH_SCALE + sy, color);
                    }
                }
            }
        }
    }

    fn newline(&mut self) {
        self.col = self.origin_col;
        self.row += 1;
        if self.row >= self.rows() {
            self.scroll_up();
            self.row = self.rows().saturating_sub(1);
        }
    }

    fn scroll_up(&mut self) {
        if !self.drawer_open { return; }
        let row_h = LINE_PITCH_PX;
        let rows = self.rows();
        if rows <= 1 { return; }
        for row in self.origin_row..rows-1 {
            let src_y = (row + 1) * row_h;
            let dst_y = row * row_h;
            for dy in 0..row_h {
                for x in self.origin_x..self.origin_x + self.width_px {
                    let off_src = (src_y + dy) * self.stride * self.bpp + x * self.bpp;
                    let off_dst = (dst_y + dy) * self.stride * self.bpp + x * self.bpp;
                    if off_src + self.bpp <= self.len && off_dst + self.bpp <= self.len {
                        unsafe {
                            for b in 0..self.bpp { *self.ptr.add(off_dst+b) = *self.ptr.add(off_src+b); }
                        }
                    }
                }
            }
        }
        let last = rows.saturating_sub(1);
        for dy in 0..row_h {
            let y = last * row_h + dy;
            if y >= self.height { continue; }
            for x in self.origin_x..self.origin_x + self.width_px { self.put_pixel(x, y, self.bg); }
        }
    }

    fn redraw_right(&mut self) {
        // Clear only the drawer rect (keep the canvas above it untouched).
        let mut y = self.origin_y;
        while y < self.origin_y + self.height_px {
            let mut x = self.origin_x;
            while x < self.origin_x + self.width_px { self.put_pixel(x, y, self.bg); x += 1; }
            y += 1;
        }
        let visible = self.rows();
        let (offset, total) = unsafe { (VIEW_OFFSET.min(RING_N), RING_N) };
        let end = total - offset;
        let start = end.saturating_sub(visible);
        let oldest = unsafe { if RING_N < RING_LINES { 0 } else { RING_HEAD } };
        let mut row = self.origin_row;
        let mut i = start;
        while i < end && row < visible {
            let idx = (oldest + i) % RING_LINES;
            let len = unsafe { RING_LEN[idx] as usize };
            let mut j = 0usize;
            while j < len {
                let ch = unsafe { RING_CHARS[idx][j] };
                if ch != 0 {
                    let old_fg = self.fg;
                    self.fg = palette(unsafe { RING_COLORS[idx][j] });
                    self.draw_char(ch, self.origin_col + j, row);
                    self.fg = old_fg;
                }
                j += 1;
            }
            row += 1;
            i += 1;
        }
        if offset == 0 {
            let len = unsafe { LINE_LEN };
            let mut j = 0usize;
            while j < len {
                let ch = unsafe { LINE_CHARS[j] };
                if ch != 0 {
                    let old_fg = self.fg;
                    self.fg = palette(unsafe { LINE_COLORS[j] });
                    self.draw_char(ch, self.origin_col + j, row);
                    self.fg = old_fg;
                }
                j += 1;
            }
            self.row = row;
            self.col = self.origin_col + len;
        } else {
            self.row = visible.saturating_sub(1);
            self.col = self.origin_col;
        }
    }

    fn put_char(&mut self, ch: u8) {
        match ch {
            b'\n' => { ring_push_line(); self.newline(); }
            b'\r' => self.col = 0,
            0x08 => {
                if self.col > self.origin_col { self.col -= 1; }
                else if self.row > self.origin_row { self.row -= 1; self.col = self.cols().saturating_sub(1); }
                unsafe { if LINE_LEN > 0 { LINE_LEN -= 1; LINE_CHARS[LINE_LEN] = 0; } }
                let col = self.col; let row = self.row;
                if self.drawer_open { self.draw_char(b' ', col, row); }
            },
            0x20..=0x7e => {
                if self.col >= self.cols() { ring_push_line(); self.newline(); }
                let col = self.col;
                let row = self.row;
                unsafe {
                    if LINE_LEN < RING_COLS {
                        LINE_CHARS[LINE_LEN] = ch;
                        LINE_COLORS[LINE_LEN] = color_to_idx(self.fg);
                        LINE_LEN += 1;
                    }
                }
                if self.drawer_open { self.draw_char(ch, col, row); }
                self.col += 1;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn split_x_is_no_longer_a_canvas_bound() {
        // SPLIT_X remains a legacy anchor for the CRC golden, but nothing else
        // may use it as the right canvas edge.
        assert_eq!(SPLIT_X, 832);
        assert_eq!(DRAWER_ROWS, 12);
        assert_eq!(DOCK_ROWS, 1);
        assert_eq!(DRAWER_ROWS * LINE_PITCH_PX, 12 * LINE_PITCH_PX);
    }

    #[test]
    fn banner_zone_blocks_text_above_bottom() {
        assert!(banner_blocks_text(8, 240, true));
        assert!(banner_blocks_text(239, 240, true));
        assert!(!banner_blocks_text(240, 240, true), "text at/below the footprint is free");
        assert!(!banner_blocks_text(8, 240, false), "no active banner, no block");
        assert!(!banner_blocks_text(0, 0, false));
    }

    #[test]
    fn layout_bands_never_intersect() {
        assert!(HEAD_BAND_Y1 <= TEXT_BAND_Y0, "head band must end above the text band");
        assert!(TEXT_BAND_Y1 <= BODY_BAND_Y0, "text band must end above the body band");
        assert_eq!((HEAD_BAND_Y0, HEAD_BAND_Y1), (8, 136));
        assert_eq!((TEXT_BAND_Y0, TEXT_BAND_Y1), (144, 300));
        assert_eq!((BODY_BAND_Y0, BODY_BAND_Y1), (308, 676));
    }

    #[test]
    fn banners_track_and_clear_their_full_footprint() {
        let src = include_str!("console.rs");
        assert!(src.contains("for y in TEXT_BAND_Y0..bottom"),
            "clear_banner must erase only the text band, never the head band");
        let shell = include_str!("shell.rs");
        assert!(shell.contains("note_banner(row_y)"), "say handler must record its footprint");
        assert!(shell.contains("text_blocked_by_banner"), "draw text must respect the banner zone");
        assert!(include_str!("llm.rs").contains("note_banner(row_y)"), "llm banner must record its footprint");
        assert!(include_str!("tinyllm.rs").contains("note_banner("), "think banner must record its footprint");
    }

    #[test]
    fn drawer_rect_is_derived_from_origin_not_split_x() {
        // The redraw implementation uses self.origin_x / self.width_px.
        let src = include_str!("console.rs");
        let redraw = src
            .split("fn redraw_right(&mut self)")
            .nth(1)
            .unwrap_or("")
            .split("fn put_char")
            .next()
            .unwrap_or("");
        assert!(redraw.contains("let mut x = self.origin_x;"));
        assert!(redraw.contains("x < self.origin_x + self.width_px"));
        assert!(!redraw.contains("let mut x = SPLIT_X;"));
    }
}
