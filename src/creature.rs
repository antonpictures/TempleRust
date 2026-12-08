//! LIVING CREATURE - the Ring-0 animator for the Living Screen.
//!
//! Division of labour: the host LLM is the ART DIRECTOR (every few seconds it
//! changes kind, hue, mood, growth or speed through one validated op). This
//! module is the ANIMATOR: it renders the scene every frame from integer math,
//! reads the mouse and the sensory scratch directly, and copies only the
//! changed rectangle to the framebuffer. The LLM never draws pixels here.
//!
//! No floats, no heap, no cycle-counter reads. A 1264x684 colour-index
//! backbuffer lives in .bss; erase is free because the previous frame's
//! rectangle is cleared before the next one is drawn, and the blit covers the
//! union of old and new so no stale pixels survive.

use crate::console;
use crate::mouse;
use crate::trig::{cos_q8, sin_q8};

pub const W: usize = 1264;
pub const H: usize = 684;

pub const KIND_FACE: u8 = 0;
pub const KIND_TUNNEL: u8 = 1;
pub const KIND_REEF: u8 = 2;
pub const KIND_MANDALA: u8 = 3;

// BODY is a field of the organism, separate from KIND (the face style):
// a bitmask of what fills the body band. bit0 fractal (left panel),
// bit1 poker (centre panel), bit2 LLM drawing (right panel). All three
// bits set (BODY_ALL) is the Babel mode: every layer at once.
pub const BODY_FRACTAL: u8 = 1;
pub const BODY_POKER: u8 = 2;
pub const BODY_DRAW: u8 = 4;
pub const BODY_ALL: u8 = 7;

// Face and tunnel redraw small regions, so they can animate at 30 Hz.
// Reef and mandala repaint the whole body; 10 Hz is plenty for growth.
const EVERY_SMALL: u16 = 2;
const EVERY_FULL: u16 = 6;
// Retina face centre is in [0,160]x[0,120] (retina_face.rs), top-down.
const FACE_CX: i32 = 80;
const FACE_CY: i32 = 60;
// Camera updates arrive every ~3 s; easing the gaze keeps the eyes gliding
// instead of teleporting. Mouse-driven gaze stays immediate.
const GAZE_EASE: i16 = 8;

/// 1264x684 colour-index backbuffer (864 KB of .bss).
static mut CANVAS: [u8; W * H] = [0; W * H];

// Bounding box touched by the current frame: [x0, y0, x1, y1), exclusive end.
static mut BOUNDS: [usize; 4] = [W, H, 0, 0];

/// Talking-mouth window (shell ticks): while `tick_count() < TALK_UNTIL`
/// the mouth animates a synthetic envelope for the utterance duration.
/// One COM1 line per utterance (`creature talk <ms>`) — no phonemes, no
/// per-frame traffic, and no claim of lip-sync.
static mut TALK_UNTIL: u64 = 0;
static mut TALK_SEED: u32 = 0;

struct Creature {
    on: bool,
    kind: u8,
    hue: u8,
    mood: u8, // 0 calm, 1 curious, 2 alert, 3 drowsy
    growth: i16,
    speed: i16,
    phase: u16,
    gaze: [i16; 2],
    gaze_target: [i16; 2],
    last_mouse: [i32; 2],
    mouse_idle: u16,
    hear: i16,
    motion: i16,
    dirty: [usize; 4],
    has_dirty: bool,
    anchor: u8, // 0=br 1=bl 2=tr 3=tl 4=tc (corner the face lives in)
    body: u8,   // BODY_FRACTAL | BODY_POKER | BODY_DRAW
}

static mut C: Creature = Creature {
    on: true,
    kind: KIND_FACE,
    hue: 14,
    mood: 1,
    growth: 3,
    speed: 4,
    phase: 0,
    gaze: [0; 2],
    gaze_target: [0; 2],
    last_mouse: [0; 2],
    mouse_idle: 0,
    hear: 0,
    motion: 0,
    dirty: [0; 4],
    has_dirty: false,
    anchor: 4, // top default (tc): head band, centred in the right 30%
    body: BODY_ALL, // everything on at boot: fractal + poker + draw
};

fn reset_bounds() {
    unsafe { BOUNDS = [W, H, 0, 0]; }
}

fn touch(x: usize, y: usize) {
    unsafe {
        if x < BOUNDS[0] { BOUNDS[0] = x; }
        if y < BOUNDS[1] { BOUNDS[1] = y; }
        if x + 1 > BOUNDS[2] { BOUNDS[2] = x + 1; }
        if y + 1 > BOUNDS[3] { BOUNDS[3] = y + 1; }
    }
}

fn put(x: i32, y: i32, c: u8) {
    if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 { return; }
    let (x, y) = (x as usize, y as usize);
    unsafe { *core::ptr::addr_of_mut!(CANVAS).cast::<u8>().add(y * W + x) = c; }
    touch(x, y);
}

fn line(x0: i32, y0: i32, x1: i32, y1: i32, c: u8) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        put(x, y, c);
        if x == x1 && y == y1 { break; }
        let e2 = 2 * err;
        if e2 >= dy { err += dy; x += sx; }
        if e2 <= dx { err += dx; y += sy; }
    }
}

fn circle(cx: i32, cy: i32, r: i32, c: u8) {
    if r <= 0 { put(cx, cy, c); return; }
    let mut x = r;
    let mut y = 0i32;
    let mut err = 1 - r;
    while x >= y {
        for &(dx, dy) in &[(x, y), (y, x), (-y, x), (-x, y), (-x, -y), (-y, -x), (y, -x), (x, -y)] {
            put(cx + dx, cy + dy, c);
        }
        y += 1;
        if err < 0 {
            err += 2 * y + 1;
        } else {
            x -= 1;
            err += 2 * (y - x) + 1;
        }
    }
}

fn fill_circle(cx: i32, cy: i32, r: i32, c: u8) {
    let mut dy = -r;
    while dy <= r {
        let span = r * r - dy * dy;
        let mut dx = 0i32;
        while dx * dx <= span { dx += 1; }
        dx -= 1;
        let mut x = -dx;
        while x <= dx { put(cx + x, cy + dy, c); x += 1; }
        dy += 1;
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32, c: u8) {
    line(x, y, x + w, y, c);
    line(x, y + h, x + w, y + h, c);
    line(x, y, x, y + h, c);
    line(x + w, y, x + w, y + h, c);
}

/// Filled rectangle (the talking mouth opening).
fn fill_rect(x: i32, y: i32, w: i32, h: i32, c: u8) {
    let mut yy = y;
    while yy <= y + h {
        line(x, yy, x + w, yy, c);
        yy += 1;
    }
}

// ---- scenes ---------------------------------------------------------------/// Move `cur` toward `target` by at most `GAZE_EASE`. Pure, so the easing can
/// be tested without a camera.
pub fn ease_toward(cur: i16, target: i16) -> i16 {
    if cur < target {
        (cur + GAZE_EASE).min(target)
    } else if cur > target {
        (cur - GAZE_EASE).max(target)
    } else {
        cur
    }
}

/// Tiny deterministic drift so the eyes never look pinned. Render-only: the
/// stored gaze stays exact, which keeps eye-position tests crisp.
pub fn saccade(phase: u16) -> (i32, i32) {
    let x = if (phase / 40) % 2 == 0 { 2 } else { -2 };
    let y = if (phase / 57) % 2 == 0 { 1 } else { -1 };
    (x, y)
}

/// Slow deterministic drift INSIDE the anchor corner box (presence at the
/// edge, not a portrait in the middle). Pure function of phase.
pub fn wander(phase: u16) -> (i32, i32) {
    let wx = (sin_q8((phase / 24) as i32) * 20) >> 8;
    let wy = (cos_q8((phase / 31) as i32) * 6) >> 8;
    (wx, wy)
}

/// Face centre for an anchor corner (0=br, 1=bl, 2=tr, 3=tl) plus wander
/// offset, clamped so the face bbox (half-extent 62) stays in its corner
/// quadrant and never enters the central 60% of the canvas.
pub fn anchor_centre(anchor: u8, wx: i32, wy: i32) -> (i32, i32) {
    let (bx, by): (i32, i32) = match anchor {
        1 => (84, H as i32 - 84),
        2 => (W as i32 - 84, 84),
        3 => (84, 84),
        4 => (W as i32 * 85 / 100, 72), // top, centred in the right 30% (head band y 8..136)
        _ => (W as i32 - 84, H as i32 - 84),
    };
    ((bx + wx).clamp(62, W as i32 - 62), (by + wy).clamp(62, H as i32 - 62))
}

/// Face colours per part: (left socket, right socket, iris ring, mouth).
/// Slowly cycling from the creature hue; every index in 1..=15 (never black).
pub fn face_colours(hue: u8, phase: u16) -> (u8, u8, u8, u8) {
    let hi = 1 + ((hue as u16 + (phase / 30) as u16) % 15) as u8;
    let right = 1 + (hi + 5) % 15;
    let iris = 1 + (hi + 10) % 15;
    let mouth = 1 + (hi + 8) % 15;
    (hi, right, iris, mouth)
}

/// Is a talk window open at tick `now`? Pure, so expiry is testable.
pub fn talk_active(now: u64, until: u64) -> bool { now < until }

/// Mouth geometry while talking: (half-width, height), deterministic in
/// `phase`/`seed`. Full width follows the brief envelope 60..149, clamped
/// to this one-third face's mouth maximum half-width of 50; height 4..15.
pub fn talk_mouth(phase: u16, seed: u32) -> (i32, i32) {
    let width = 60 + ((phase as u32 * 11 + seed) % 90);
    let half = ((width / 2) as i32).clamp(15, 50);
    let height = 4 + ((phase as u32 * 7 + seed) % 12) as i32;
    (half, height)
}

/// Gentle fallback envelope for `say`-only paths (no explicit talk window)
/// while a reply is active: a slow ~3s oscillation, small amplitude.
pub fn reply_mouth(phase: u16) -> (i32, i32) {
    let s = sin_q8((phase / 6) as i32);
    let half = 32 + ((s * 10) >> 8);
    let height = 7 + ((s * 3) >> 8);
    (half.clamp(15, 50), height.clamp(4, 12))
}

/// True while an explicit `creature talk <ms>` window is open.
pub fn talking() -> bool {
    talk_active(crate::shell::tick_count(), unsafe { TALK_UNTIL })
}

fn scene_face(phase: u16, head: bool) {
    let hue = unsafe { C.hue };
    let anchor = unsafe { C.anchor };
    // One-third face, anchored in a corner: a presence at the edge of the
    // screen, leaving the middle for drawings. Wander stays in the box.
    let (wx, wy) = wander(phase);
    let (cx, mut cy) = anchor_centre(anchor, wx, wy);
    // Head band (BODY_ALL): a head-sized face. Eyes r30 at +/-46, mouth at
    // +58 with cy lifted to 58 — the whole face (18..127) fits the band,
    // instead of two small sockets floating in black at the corner.
    let (ex, eye_r, pup_r, pup2_r, mouth_dy, mouth_h) =
        if head { cy = cy.min(58); (46i32, 30i32, 11i32, 5i32, 58i32, 11i32) } else { (29, 19, 7, 3, 43, 7) };
    let ey = 0i32;
    let blink = unsafe { C.mood } == 3 || (phase % 180) < 8;
    let gx = unsafe { C.gaze[0] } as i32;
    let gy = unsafe { C.gaze[1] } as i32;
    // A third of the gaze shifts the sockets, so the whole head leans toward
    // what it is looking at instead of only the pupils sliding.
    let hx = gx / 3;
    let hy = gy / 3;
    let (left_c, right_c, iris_c, mouth_c) = face_colours(hue, phase);
    circle(cx - ex + hx, cy + ey + hy, eye_r, left_c);
    circle(cx + ex + hx, cy + ey + hy, eye_r, right_c);
    if blink {
        line(cx - ex - (eye_r - 1) + hx, cy + ey + hy, cx - ex + (eye_r - 1) + hx, cy + ey + hy, left_c);
        line(cx + ex - (eye_r - 1) + hx, cy + ey + hy, cx + ex + (eye_r - 1) + hx, cy + ey + hy, right_c);
    } else {
        let (sx, sy) = saccade(phase);
        // Pupil travel scaled to the tiny sockets (r=19, pupil r=7):
        // gaze/6 + saccade keeps the pupil inside the outline.
        let px = gx / 6 + sx;
        let py = gy / 6 + sy;
        fill_circle(cx - ex + px, cy + ey + py, pup_r, iris_c);
        fill_circle(cx + ex + px, cy + ey + py, pup_r, iris_c);
        fill_circle(cx - ex + px, cy + ey + py, pup2_r, 15);
        fill_circle(cx + ex + px, cy + ey + py, pup2_r, 15);
    }
    // Mouth: while talking (explicit window, or the 3s reply-active
    // fallback) it opens and closes on a synthetic envelope — honest
    // movement for the utterance's duration, not lip-sync. Otherwise the
    // idle mouth tracks HEAR: louder room, wider mouth. Half-width 15..50.
    let hear = unsafe { C.hear }.clamp(0, 100) as i32;
    let (mw, mh, filled) = if talking() {
        let (w, h) = talk_mouth(phase, unsafe { TALK_SEED });
        (w, h, true)
    } else if crate::stigmergy::reply_active() {
        let (w, h) = reply_mouth(phase);
        (w, h, true)
    } else {
        ((15 + hear * 35 / 100).min(50), 7, false)
    };
    let (mw, mh) = if head { (mw * 3 / 2, mouth_h) } else { (mw, mh) };
    let my = cy + mouth_dy;
    if filled {
        fill_rect(cx - mw, my, mw * 2, mh, mouth_c);
    } else {
        rect(cx - mw, my, mw * 2, mh, mouth_c);
    }
}

fn scene_tunnel(phase: u16, head: bool) {
    // Motion from the room speeds the tunnel up; `speed` is the director's base.
    // In head-only (BODY_ALL) rendering the scene is remapped into the head
    // band (rows < 128): a full-canvas tunnel centred at H/2 would be clipped
    // to a few faint arcs and the band would sit black for its whole window.
    let speed = (unsafe { C.speed } + unsafe { C.motion }.max(0) / 8).max(1) as u32;
    let cx = (W / 2) as i32;
    let cy = if head { 64 } else { (H / 2) as i32 };
    let mut ring = 0u32;
    while ring < 16 {
        let age = (phase as u32 * speed + ring * 56) % 896;
        let r = if head { 8 + (age as i32) / 8 } else { 30 + (age * age / 320) as i32 };
        if r < if head { 124 } else { 640 } {
            let c = 1 + ((ring + phase as u32 / 8) % 14) as u8;
            // The ring centre drifts so the tunnel twists instead of pulsing.
            let drift = if head { 64 } else { 24 };
            let ox = (sin_q8((ring * 16) as i32) * (age as i32 / drift)) >> 8;
            let oy = (cos_q8((ring * 16) as i32) * (age as i32 / drift)) >> 8;
            circle(cx + ox, cy + oy, r, c);
        }
        ring += 1;
    }
}

/// Twinkling starfield for the head band in BODY_ALL: fixed positions,
/// colours cycling with phase, so the band is never bare black behind the
/// cycling scenes. Cheap LCG, no trig.
fn head_sky(phase: u16) {
    let mut s: u32 = 0x51AB_3C9D;
    let mut i = 0u32;
    while i < 340 {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = ((s >> 8) % 1263) as i32;
        s = s.wrapping_mul(22695477).wrapping_add(1);
        let y = ((s >> 8) % 122) as i32;
        // Mostly bright (8..15), every fifth dim: 2x2 star blocks that
        // actually read against black, twinkling with phase.
        let c = if i % 5 == 0 {
            (1 + (((s >> 16) + i + (phase as u32) / 8) % 7)) as u8
        } else {
            (8 + (((s >> 16) + i + (phase as u32) / 8) % 8)) as u8
        };
        put(x, y, c);
        put(x + 1, y, c);
        put(x, y + 1, c);
        put(x + 1, y + 1, c);
        i += 1;
    }
}

fn branch(x: i32, y: i32, angle: i32, len: i32, depth: u8, hue: u8) {
    if depth == 0 || len < 3 { return; }
    let dx = (cos_q8(angle) * len) >> 8;
    let dy = (sin_q8(angle) * len) >> 8;
    line(x, y, x + dx, y + dy, hue);
    let spread = 22 + depth as i32 * 5;
    branch(x + dx, y + dy, angle + spread, len * 3 / 4, depth - 1, (hue % 14) + 1);
    branch(x + dx, y + dy, angle - spread, len * 3 / 4, depth - 1, (hue % 14) + 1);
}

fn scene_reef(phase: u16, head: bool) {
    let growth = unsafe { C.growth }.max(1) as i32;
    // A louder room grows the reef faster, exactly as the brief asks.
    let hear = unsafe { C.hear }.max(0) as i32;
    let depth = (3 + (phase as i32 / 120) % 2 + growth / 4 + hear / 40).clamp(3, 6) as u8;
    let hue = unsafe { C.hue }.max(1);
    let breathe = (phase as i32 % 64) / 8;
    // Head-only: rooted at the bottom of the head band, shorter trunks, so
    // the whole reef grows inside rows < 128 instead of below the clip.
    let root_y = if head { 124 } else { H as i32 - 12 };
    let (main_len, side_len) = if head { (92 + breathe * 3, 68 + breathe * 3) } else { (150 + breathe * 6, 110 + breathe * 4) };
    branch((W / 2) as i32, root_y, 192 + breathe, main_len, depth, hue);
    branch((W / 4) as i32, root_y, 200 - breathe, side_len, depth.saturating_sub(1), (hue % 13) + 2);
    branch((3 * W / 4) as i32, root_y, 184 + breathe, side_len, depth.saturating_sub(1), (hue % 11) + 3);
}

fn scene_mandala(phase: u16, head: bool) {
    let cx = (W / 2) as i32;
    let cy = if head { 64 } else { (H / 2) as i32 };
    let petals = 12i32;
    let hue = unsafe { C.hue }.max(1);
    let spin = (phase as i32 * (2 + unsafe { C.motion }.max(0) as i32 / 16)) % 256;
    let mut p = 0i32;
    while p < petals {
        let base = p * 256 / petals + spin;
        let mut k = 0i32;
        while k < 22 {
            let a = base + k * 10;
            let r = if head { 14 + ((k * 7) + (phase as i32 % 48)) % 52 } else { 70 + ((k * 20) + (phase as i32 % 80)) % 300 };
            let x = cx + (cos_q8(a) * r >> 8);
            let y = cy + (sin_q8(a) * r >> 8);
            fill_circle(x, y, if head { 4 } else { 6 }, ((p + k) as u8 % 14) + 1);
            k += 1;
        }
        p += 1;
    }
    let _ = hue;
}

// ---- frame machinery ------------------------------------------------------

/// Erase the previous frame in the backbuffer. Cheap RAM writes only.
/// Deliberately leaves `has_dirty`/the old rect in place: `blit_union`
/// needs it to copy the cleared area to the framebuffer. Clearing the flag
/// here (the old behaviour) made the union collapse to the new bounds, so
/// erased pixels outside a shrinking frame — e.g. the ends of last frame's
/// wider mouth — stayed on screen as ghosts.
fn erase_old() {
    unsafe {
        if !C.has_dirty { return; }
        let [x0, y0, x1, y1] = C.dirty;
        let base = core::ptr::addr_of_mut!(CANVAS).cast::<u8>();
        let mut y = y0;
        while y < y1.min(H) {
            let mut x = x0;
            while x < x1.min(W) {
                *base.add(y * W + x) = 0;
                x += 1;
            }
            y += 1;
        }
    }
}

/// Copy the union of the old and new rectangles to the framebuffer, so erased
/// pixels are actually cleared on screen, then remember the new rectangle.
fn blit_union() {
    unsafe {
        // In BODY_ALL the creature may cycle full-canvas scenes, but its
        // black-backed backbuffer must never blit over the body panels:
        // only the head-band slice (creature rows < 128 = console y < 136)
        // reaches the screen. The panels redraw themselves continuously.
        let head_only = (C.body & BODY_ALL) == BODY_ALL;
        let [nx0, ny0, nx1, ny1] = BOUNDS;
        if nx0 >= nx1 || ny0 >= ny1 {
            // Nothing drawn: still clear the old rect if there was one.
            if !C.has_dirty { return; }
            let [x0, y0, x1, y1] = C.dirty;
            if head_only {
                let y1 = y1.min(128);
                if y0 < y1 { blit_rect(x0, y0, x1, y1); }
            } else {
                blit_rect(x0, y0, x1, y1);
            }
            C.has_dirty = false;
            return;
        }
        let (x0, y0, x1, y1) = if C.has_dirty {
            let [ox0, oy0, ox1, oy1] = C.dirty;
            (ox0.min(nx0), oy0.min(ny0), ox1.max(nx1), oy1.max(ny1))
        } else {
            (nx0, ny0, nx1, ny1)
        };
        if head_only {
            let y1 = y1.min(128);
            if y0 < y1 { blit_rect(x0, y0, x1, y1); }
        } else {
            blit_rect(x0, y0, x1, y1);
        }
        C.dirty = [nx0, ny0, nx1, ny1];
        C.has_dirty = true;
    }
}

fn blit_rect(x0: usize, y0: usize, x1: usize, y1: usize) {
    // The live canvas bottom shrinks when the drawer opens.
    let bottom = console::canvas_bottom_px().saturating_sub(8);
    let ymax = y1.min(bottom);
    if y0 >= ymax { return; }
    let w = x1.min(W) - x0;
    if w == 0 { return; }
    unsafe {
        let base = core::ptr::addr_of!(CANVAS) as *const u8;
        let rows = ymax - y0;
        // Length covers exactly the pixels blit_rect reads: (rows-1) full
        // strides plus the final row's `w` pixels, never past the buffer.
        let len = (rows - 1) * W + w;
        let src = core::slice::from_raw_parts(base.add(y0 * W + x0), len);
        console::blit_rect(8 + x0, 8 + y0, w, rows, src, W);
    }
}

/// One animation step. Called from the 60 Hz frame loop.
pub fn tick() {
    unsafe {
        if !C.on { return; }
        C.phase = C.phase.wrapping_add(1);
        // The scene that will actually render this tick (all-mode cycles):
        // its rate follows the scene, not the body flag. Reef/mandala repaint
        // the whole backbuffer and are built for EVERY_FULL; running them at
        // EVERY_SMALL pegged the CPU and blacked the screen for 10 s windows.
        let scene_kind = if (C.body & BODY_ALL) == BODY_ALL {
            match (C.phase / 360) % 4 {
                1 => KIND_TUNNEL,
                2 => KIND_REEF,
                3 => KIND_MANDALA,
                _ => KIND_FACE,
            }
        } else {
            C.kind
        };
        let every = if scene_kind == KIND_FACE || scene_kind == KIND_TUNNEL { EVERY_SMALL } else { EVERY_FULL };
        if C.phase % every != 0 { return; }

        // Live senses, read directly by the kernel: the body reacts to the
        // owner in under a frame, before any LLM can be consulted.
        let (mx, my, _) = mouse::pos();
        // Mouse rest: after ~1 s without cursor movement, look at the real
        // face the retina reports instead. The face wins only when the mouse
        // is idle, so moving the mouse always takes the gaze back.
        if mx == C.last_mouse[0] && my == C.last_mouse[1] {
            C.mouse_idle = C.mouse_idle.saturating_add(1);
        } else {
            C.last_mouse = [mx, my];
            C.mouse_idle = 0;
        }
        let face = if C.mouse_idle > 30 { crate::stigmergy::face_pos() } else { None };
        match face {
            Some((fx, fy)) => {
                // Retina coords: [0,160]x[0,120], centre (80,60), y top-down.
                C.gaze_target[0] = (((fx - FACE_CX) * 44) / FACE_CX).clamp(-44, 44) as i16;
                C.gaze_target[1] = (((fy - FACE_CY) * 34) / FACE_CY).clamp(-34, 34) as i16;
                C.gaze[0] = ease_toward(C.gaze[0], C.gaze_target[0]);
                C.gaze[1] = ease_toward(C.gaze[1], C.gaze_target[1]);
            }
            None => {
                if C.mouse_idle > 30 {
                    // Nobody there and the mouse is resting: break eye contact
                    // by easing to centre and slightly down, instead of
                    // freezing on the last face.
                    C.gaze_target = [0, 8];
                    C.gaze[0] = ease_toward(C.gaze[0], C.gaze_target[0]);
                    C.gaze[1] = ease_toward(C.gaze[1], C.gaze_target[1]);
                } else {
                    C.gaze[0] = (mx - (8 + W as i32 / 2)).clamp(-44, 44) as i16;
                    C.gaze[1] = (my - (8 + (H as i32 / 2 - 40))).clamp(-34, 34) as i16;
                    C.gaze_target = C.gaze;
                }
            }
        }
        C.hear = crate::jit::scratch_get(5).clamp(-20, 100) as i16;
        C.motion = crate::jit::scratch_get(2).clamp(-20, 100) as i16;

        erase_old();
        reset_bounds();
        // Face: the head only. When an external body (poker table, LLM
        // drawing) owns the body band, the head's blits stay in the head
        // band and can never erase it. In BODY_ALL every scene takes its
        // turn on top of the panels, cycling face -> tunnel -> reef ->
        // mandala every ~10 s: the whole tower, all layers, all the time.
        let head_only = (C.body & BODY_ALL) == BODY_ALL;
        // Sky only behind the wide scenes (tunnel/reef/mandala): their
        // bounds already span the band. Behind the face it would pin the
        // blit rect to full width every frame, masking the wander-union
        // the regression test relies on (and the enlarged face fills its
        // corner on its own).
        if head_only && scene_kind != KIND_FACE { head_sky(C.phase); }
        match scene_kind {
            KIND_TUNNEL => scene_tunnel(C.phase, head_only),
            KIND_REEF => scene_reef(C.phase, head_only),
            KIND_MANDALA => scene_mandala(C.phase, head_only),
            _ => scene_face(C.phase, head_only),
        }
        blit_union();
    }
}

// ---- control surface ------------------------------------------------------

/// Full hermetic reset: off, screen cleared, backbuffer zeroed, and every
/// piece of animation state zeroed — phase, gaze, mouse-idle tracking,
/// HEAR/MOTION. The next `on` starts from the same state every time, so
/// renders are deterministic regardless of what a previous cycle (or a
/// previous test) left behind. `set_on(false)` is this without the
/// backbuffer zeroing.
pub fn reset() {
    unsafe {
        // Clear whatever the creature left on screen, once.
        erase_old();
        blit_rect(C.dirty[0], C.dirty[1], C.dirty[2], C.dirty[3]);
        core::ptr::write_bytes(core::ptr::addr_of_mut!(CANVAS).cast::<u8>(), 0, W * H);
        C.on = false;
        C.has_dirty = false;
        C.dirty = [0; 4];
        C.phase = 0;
        C.gaze = [0; 2];
        C.gaze_target = [0; 2];
        C.mouse_idle = 0;
        C.last_mouse = [0; 2];
        C.hear = 0;
        C.motion = 0;
        C.anchor = 4;
        C.body = BODY_ALL;
        TALK_UNTIL = 0;
        TALK_SEED = 0;
    }
}

/// Erase the creature's last frame and forget it, without changing mode:
/// after a kind change the next tick starts from a clean backbuffer, so the
/// union blit cannot paint stale black over drawing made in a freed band
/// (e.g. the poker table in the body band).
pub fn settle() {
    unsafe {
        erase_old();
        if C.has_dirty {
            blit_rect(C.dirty[0], C.dirty[1], C.dirty[2], C.dirty[3]);
        }
        // Head-only modes (face kind, or BODY_ALL) zero only the head band
        // of the backbuffer: the body band belongs to other layers now.
        let head_only = C.kind == KIND_FACE || (C.body & BODY_ALL) == BODY_ALL;
        let base = core::ptr::addr_of_mut!(CANVAS).cast::<u8>();
        if head_only {
            let mut y = 0usize;
            while y < 136.min(H) {
                core::ptr::write_bytes(base.add(y * W), 0, W);
                y += 1;
            }
        } else {
            core::ptr::write_bytes(base, 0, W * H);
        }
        C.has_dirty = false;
        C.dirty = [0; 4];
    }
}

pub fn set_on(on: bool) {
    unsafe {
        if !on {
            reset();
        } else {
            C.on = true;
        }
    }
}

pub fn is_on() -> bool { unsafe { C.on } }

/// Current scene kind (KIND_FACE, KIND_TUNNEL, ...): the face style.
pub fn kind() -> u8 { unsafe { C.kind } }

/// Current body (BODY_FRACTAL, BODY_POKER, BODY_DRAW): what fills the body band.
pub fn body() -> u8 { unsafe { C.body } }

/// Current anchor corner (0=br 1=bl 2=tr 3=tl 4=tc). 4 is the default.
pub fn anchor() -> u8 { unsafe { C.anchor } }

/// (on, kind, hue, mood, growth, speed, phase, hear, motion)
pub fn state() -> (bool, u8, u8, u8, i16, i16, u16, i16, i16) {
    unsafe { (C.on, C.kind, C.hue, C.mood, C.growth, C.speed, C.phase, C.hear, C.motion) }
}

/// Pupil offset in pixels, clamped inside the eye sockets.
pub fn gaze() -> (i16, i16) { unsafe { (C.gaze[0], C.gaze[1]) } }

fn kind_name(k: u8) -> &'static str {
    match k {
        KIND_TUNNEL => "tunnel",
        KIND_REEF => "reef",
        KIND_MANDALA => "mandala",
        _ => "face",
    }
}

fn body_name(b: u8) -> &'static str {
    match b {
        BODY_ALL => "all",
        BODY_FRACTAL => "fractal",
        BODY_POKER => "poker",
        BODY_DRAW => "draw",
        3 => "fractal+poker",
        5 => "fractal+draw",
        6 => "poker+draw",
        _ => "fractal",
    }
}

fn body_from(name: &str) -> Option<u8> {
    match name {
        "fractal" => Some(BODY_FRACTAL),
        "poker" => Some(BODY_POKER),
        "draw" => Some(BODY_DRAW),
        "all" => Some(BODY_ALL),
        "fractal+poker" => Some(BODY_FRACTAL | BODY_POKER),
        "fractal+draw" => Some(BODY_FRACTAL | BODY_DRAW),
        "poker+draw" => Some(BODY_POKER | BODY_DRAW),
        _ => None,
    }
}

fn kind_from(name: &str) -> Option<u8> {
    match name {
        "face" => Some(KIND_FACE),
        "tunnel" => Some(KIND_TUNNEL),
        "reef" => Some(KIND_REEF),
        "mandala" => Some(KIND_MANDALA),
        _ => None,
    }
}

fn mood_from(name: &str) -> Option<u8> {
    match name {
        "calm" => Some(0),
        "curious" => Some(1),
        "alert" => Some(2),
        "drowsy" => Some(3),
        _ => None,
    }
}

fn mood_name(m: u8) -> &'static str {
    match m {
        0 => "calm",
        2 => "alert",
        3 => "drowsy",
        _ => "curious",
    }
}

fn print_status() {
    let (on, kind, hue, mood, growth, speed, phase, hear, motion) = state();
    crate::serial::puts("[CREATURE] on=");
    crate::serial::puts(if on { "1" } else { "0" });
    crate::serial::puts(" kind=");
    crate::serial::puts(kind_name(kind));
    crate::serial::puts(" hue=");
    crate::serial::put_hex(hue as u64);
    crate::serial::puts(" mood=");
    crate::serial::puts(mood_name(mood));
    crate::serial::puts(" growth=");
    crate::serial::put_hex(growth.max(0) as u64);
    crate::serial::puts(" speed=");
    crate::serial::put_hex(speed.max(0) as u64);
    crate::serial::puts(" phase=");
    crate::serial::put_hex(phase as u64);
    crate::serial::puts(" hear=");
    crate::serial::put_hex(hear.max(0) as u64);
    crate::serial::puts(" body=");
    crate::serial::puts(body_name(unsafe { C.body }));
    crate::serial::puts(" anchor=");
    crate::serial::put_hex(unsafe { C.anchor } as u64);
    crate::serial::puts(" motion=");
    crate::serial::put_hex(motion.max(0) as u64);
    crate::serial::puts(" talk=");
    crate::serial::put_hex(unsafe { TALK_UNTIL });
    crate::serial::puts("\r\n");
}

/// `creature on|off|status|anchor br|bl|tr|tl|tc|talk <ms>` and
/// `creature set kind=face hue=9 mood=curious ...`
pub fn exec(line: &str) -> bool {
    let line = line.split('#').next().unwrap_or(line).trim();
    let rest = match line.strip_prefix("creature") { Some(r) => r.trim(), None => return false };
    if rest.is_empty() || rest == "status" { print_status(); return true; }
    if rest == "on" { set_on(true); crate::serial::puts("[CREATURE] on\r\n"); return true; }
    if rest == "off" { set_on(false); crate::serial::puts("[CREATURE] off\r\n"); return true; }
    if rest == "reset" { reset(); crate::serial::puts("[CREATURE] reset\r\n"); return true; }
    if let Some(ms_s) = rest.strip_prefix("talk ") {
        // Synthetic talking window: ~16ms per shell tick. One line per
        // utterance; the mouth envelope is computed in-kernel per frame.
        let ms: u64 = ms_s.trim().parse().unwrap_or(0);
        unsafe {
            TALK_UNTIL = crate::shell::tick_count().saturating_add(ms / 16);
            TALK_SEED = (ms as u32).wrapping_mul(0x9E37_79B1) ^ ((ms as u32) << 7);
        }
        crate::serial::puts("[CREATURE] talk ms=");
        crate::serial::put_hex(ms);
        crate::serial::puts("\r\n");
        return true;
    }
    if let Some(name) = rest.strip_prefix("body ") {
        let b = body_from(name.trim());
        match b {
            Some(b) => {
                let old = unsafe { C.body };
                unsafe { C.body = b; }
                if old != b { settle(); }
                crate::serial::puts("[CREATURE] body=");
                crate::serial::puts(body_name(b));
                crate::serial::puts("\r\n");
            }
            None => crate::serial::puts("[CREATURE] body usage: fractal|poker|draw\r\n"),
        }
        return true;
    }
    if let Some(name) = rest.strip_prefix("anchor ") {
        let a = match name.trim() {
            "bl" => 1,
            "tr" => 2,
            "tl" => 3,
            "tc" => 4,
            _ => 0,
        };
        unsafe { C.anchor = a; }
        crate::serial::puts("[CREATURE] anchor=");
        crate::serial::puts(name.trim());
        crate::serial::puts("\r\n");
        return true;
    }
    if let Some(args) = rest.strip_prefix("set") {
        let mut applied = 0u32;
        let old_kind = unsafe { C.kind };
        let old_body = unsafe { C.body };
        for tok in args.split_whitespace() {
            let Some((k, v)) = tok.split_once('=') else { continue };
            let ok = unsafe {
                match k {
                    "kind" => kind_from(v).map(|x| { C.kind = x; }).is_some(),
                    "hue" => v.parse::<u8>().ok().map(|x| { C.hue = x.min(15); }).is_some(),
                    "mood" => mood_from(v).map(|x| { C.mood = x; }).is_some(),
                    "growth" => v.parse::<i16>().ok().map(|x| { C.growth = x.clamp(1, 8); }).is_some(),
                    "speed" => v.parse::<i16>().ok().map(|x| { C.speed = x.clamp(1, 12); }).is_some(),
                    "body" => body_from(v).map(|x| { C.body = x; }).is_some(),
                    _ => false,
                }
            };
            if ok { applied += 1; }
        }
        if applied == 0 {
            crate::serial::puts("[CREATURE] set usage: kind=face|tunnel|reef|mandala body=fractal|poker|draw hue=1..15 mood=calm|curious|alert|drowsy growth=1..8 speed=1..12\r\n");
            return true;
        }
        // A kind or body switch frees (or claims) whole bands: settle first
        // so the next frame cannot blit stale pixels over the new composition.
        if unsafe { C.kind } != old_kind || unsafe { C.body } != old_body {
            settle();
        }
        crate::serial::puts("[CREATURE] set applied=");
        crate::serial::put_hex(applied as u64);
        crate::serial::puts(" kind=");
        crate::serial::puts(kind_name(unsafe { C.kind }));
        // Shared head/body state: the bridge mirrors hue+phase from this
        // receipt so the fractal body zooms/colours with the head.
        crate::serial::puts(" body=");
        crate::serial::puts(body_name(unsafe { C.body }));
        crate::serial::puts(" hue=");
        crate::serial::put_hex(unsafe { C.hue } as u64);
        crate::serial::puts(" phase=");
        crate::serial::put_hex(unsafe { C.phase } as u64);
        crate::serial::puts(" mood=");
        crate::serial::puts(mood_name(unsafe { C.mood }));
        crate::serial::puts(" anchor=");
        crate::serial::put_hex(unsafe { C.anchor } as u64);
        crate::serial::puts("\r\n");
        return true;
    }
    false
}
