//! Ring-0 shell: framebuffer console + PS/2 keyboard, COM1 mirror.

use crate::{console, keyboard, serial, slogln};
use crate::videopoker::PokerCanvas;
use core::sync::atomic::{AtomicU64, Ordering};
use crate::fs::redsea::BlockDevice;

const MAX: usize = 512;
const PROTO_MAX: usize = 512;

const CUBE_PRESET: &str = "host(4,0,0,0);t=host(7,0,0,0)/16;x=320;y=360;s=90;a=host(5,t,0,0);b=host(6,t,0,0);x0=x-s;y0=y-s;x1=x+s;y1=y-s;x2=x+s;y2=y+s;x3=x-s;y3=y+s;host(3,x0,y0,x1,14);host(3,x1,y0,x2,14);host(3,x2,y0,x3,14);host(3,x3,y0,x0,14);0";
static mut TICK: u64 = 0;
pub fn tick_count() -> u64 { unsafe { TICK } }

// ---- Video poker: the creature's body table --------------------------------
// Lazily seeded from the god bits: deterministic per boot (same seed -> same
// deck -> a session can be replayed), different across boots.

static mut POKER: Option<crate::videopoker::Poker> = None;

// Auto-play: the table lives on its own while the poker body is on. Any
// manual poker command resets the clock (the owner plays when they act);
// `poker auto off` stops it. One tick of the shell loop = one unit.
static mut POKER_AUTO: bool = true;
static mut POKER_AUTO_TICKS: u64 = 0;
const POKER_AUTO_PERIOD: u64 = 45; // ~1 s at 60 Hz: the table never sits still
static mut POKER_CARD_TICKS: u64 = 0;
static mut POKER_CARD_FRAME: u32 = 0;
const POKER_CARD_PERIOD: u64 = 3; // ~50 ms card shimmer at 60 Hz

fn poker_auto_tick() {
    if crate::creature::body() & crate::creature::BODY_POKER == 0 { return; }
    with_poker(|p| {
        use crate::videopoker::Phase;
        // A pending double-or-nothing waits for the owner or the model.
        if p.phase != Phase::Gamble { poker_step(p); }
    });
    render_poker();
}

// ---- Panel pong: a self-playing rally in the right babel panel ------------
// The full-screen `pong` game stays a takeover mode; this is the ambient
// version that runs alongside the fractal and the table in BODY_ALL.
// Erases only the cells it drew last frame, so neighbours survive.

static mut PONG_X: i32 = 1060;
static mut PONG_Y: i32 = 400;
static mut PONG_VX: i32 = 8;
static mut PONG_VY: i32 = 5;
static mut PONG_LY: i32 = 368;
static mut PONG_RY: i32 = 368;
static mut PONG_FRAME: u64 = 0;

fn fill_px(x: i32, y: i32, w: i32, h: i32, color: u8) {
    let mut yy = y;
    while yy < y + h {
        let mut xx = x;
        while xx < x + w {
            crate::console::plot(xx as isize, yy as isize, color);
            xx += 1;
        }
        yy += 1;
    }
}

/// 1px DARK_GRAY separators between the babel panels (drawn on entry).
fn draw_gutters() {
    for gx in [crate::console::BODY_L_X1 as i32 + 4, crate::console::BODY_C_X1 as i32 + 4] {
        let mut y = crate::console::BODY_BAND_Y0 as i32;
        while y < crate::console::BODY_BAND_Y1 as i32 {
            crate::console::plot(gx as isize, y as isize, 8);
            y += 1;
        }
    }
}

fn pong_demo_tick() {
    const X0: i32 = crate::console::BODY_R_X0 as i32 + 12; // 860
    const X1: i32 = crate::console::BODY_R_X1 as i32 - 12; // 1260
    const Y0: i32 = crate::console::BODY_BAND_Y0 as i32 + 8;
    const Y1: i32 = 500; // top half of the right panel; bricks own the bottom
    const PAD_H: i32 = 64;
    unsafe {
        PONG_FRAME = PONG_FRAME.wrapping_add(1);
        if PONG_FRAME % 2 != 0 { return; }
        // Erase last frame's cells only.
        fill_px(X0, PONG_LY, 10, PAD_H, 0);
        fill_px(X1 - 10, PONG_RY, 10, PAD_H, 0);
        fill_px(PONG_X, PONG_Y, 8, 8, 0);
        // AI paddles track the ball (right one imperfectly, so rallies end).
        let centre = PONG_Y + 4;
        PONG_LY += (centre - (PONG_LY + PAD_H / 2)).clamp(-7, 7);
        PONG_LY = PONG_LY.clamp(Y0, Y1 - PAD_H);
        let r_target = centre + (((PONG_FRAME / 90) % 40) as i32) - 20;
        PONG_RY += (r_target - (PONG_RY + PAD_H / 2)).clamp(-7, 7);
        PONG_RY = PONG_RY.clamp(Y0, Y1 - PAD_H);
        // Ball physics inside the right panel.
        PONG_X += PONG_VX;
        PONG_Y += PONG_VY;
        if PONG_Y <= Y0 || PONG_Y >= Y1 - 8 { PONG_VY = -PONG_VY; PONG_Y = PONG_Y.clamp(Y0, Y1 - 8); }
        if PONG_VX < 0 && PONG_X <= X0 + 10 && PONG_Y + 8 >= PONG_LY && PONG_Y <= PONG_LY + PAD_H {
            PONG_VX = -PONG_VX;
            PONG_X = X0 + 10;
        }
        if PONG_VX > 0 && PONG_X + 8 >= X1 - 10 && PONG_Y + 8 >= PONG_RY && PONG_Y <= PONG_RY + PAD_H {
            PONG_VX = -PONG_VX;
            PONG_X = X1 - 18;
        }
        if PONG_X < X0 || PONG_X > X1 {
            // Conceded: re-serve from the centre toward the scorer.
            PONG_X = 1060;
            PONG_Y = 400;
            PONG_VX = if PONG_X < X0 { 8 } else { -8 };
            PONG_VY = if (PONG_FRAME / 60) % 2 == 0 { 5 } else { -5 };
        }
        // Centre dashes + paddles + ball.
        let mut dy = Y0 + 16;
        while dy < Y1 {
            fill_px(1058, dy, 3, 14, 8);
            dy += 28;
        }
        fill_px(X0, PONG_LY, 10, PAD_H, 14);
        fill_px(X1 - 10, PONG_RY, 10, PAD_H, 11);
        fill_px(PONG_X, PONG_Y, 8, 8, 15);
    }
}

pub fn with_poker<R>(f: impl FnOnce(&mut crate::videopoker::Poker) -> R) -> R {
    unsafe {
        let q: *mut Option<crate::videopoker::Poker> = &raw mut POKER;
        if (*q).is_none() {
            (*q) = Some(crate::videopoker::Poker::new(crate::afteregypt::god_seed()));
        }
        f((*q).as_mut().unwrap())
    }
}

/// One autonomous table step used by `poker next` (the per-LLM-turn hook):
/// deal -> draw -> (win: double-or-cash prompt | lose: cash) -> gamble stays
/// open for a red/black answer, and any leftover gamble is banked next time.
pub fn poker_step(p: &mut crate::videopoker::Poker) {
    use crate::videopoker::Phase;
    match p.phase {
        Phase::Betting => {
            if p.bet < crate::videopoker::MIN_BET { p.bet = crate::videopoker::MIN_BET; }
            if p.bet > crate::videopoker::MAX_BET { p.bet = crate::videopoker::MAX_BET; }
            if p.credits < p.bet {
                if p.credits < crate::videopoker::MIN_BET {
                    p.credits = crate::videopoker::STARTING_CREDITS;   // reload when broke
                    p.bet = crate::videopoker::MIN_BET;
                } else {
                    // Lower the bet to what the credits can cover instead of
                    // resetting to an unpayable amount (was `p.bet = 250`,
                    // which deadlocked autoplay in Betting forever).
                    p.bet = p.credits.min(crate::videopoker::MAX_BET).max(1);
                }
            }
            p.deal();
        }
        Phase::Dealt => { p.draw(); }
        Phase::Drawn => {
            if p.win > 0 { p.start_gamble(); } else { p.cash_out(); }
        }
        Phase::Gamble => { p.cash_out(); }
    }
}

/// Framebuffer adapter for the poker renderer (body band only).
struct FbCanvas;
impl crate::videopoker::PokerCanvas for FbCanvas {
    /// Solid fill: the renderer clears exactly the region it is about to
    /// redraw (a full-band clear per frame read as a flash under QEMU).
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        let mut yy = y.max(0);
        while yy < y + h {
            let mut xx = x.max(0);
            while xx < x + w {
                crate::console::plot(xx as isize, yy as isize, color);
                xx += 1;
            }
            yy += 1;
        }
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        let (x, y, w, h) = (x.max(8), y.max(8), w, h);
        crate::console::plot_line(x as isize, y as isize, (x + w) as isize, color);
        crate::console::plot_line(x as isize, (y + h) as isize, (x + w) as isize, color);
        let mut yy = y;
        while yy <= y + h {
            crate::console::plot(x as isize, yy as isize, color);
            crate::console::plot((x + w) as isize, yy as isize, color);
            yy += 1;
        }
    }
    fn text(&mut self, x: i32, y: i32, s: &str, color: u8) {
        crate::console::draw_text(x.max(8) as usize, y.max(8) as usize, s, crate::console::palette(color));
    }
}

// ---- Continuous layers ----------------------------------------------------
// Everything animates on the shell clock: the head at frame rate, the fly
// every tick, the pong rally every other pass, this fractal morph every few
// passes, the table prompts blinking twice a second. Turns only add floors.

static mut FRAC_FRAME: u64 = 0;
static mut FRAC_LAST_TSC: u64 = 0;
static mut FRAC_RNG: u64 = 0;
static mut FRAC_WALKER: usize = 0;
/// Three roaming fractal walkers, each in its own home zone:
/// (cx, cy, size) start, then (cx_lo, cx_hi, cy_lo, cy_hi, size_max).
static mut FRAC_WALKERS: [(i32, i32, i32); 3] = [(180, 440, 220), (1060, 420, 180), (200, 610, 150)];
const FRAC_ZONES: [(i32, i32, i32, i32, i32); 3] = [
    (60, 340, 340, 540, 240),    // left-top, beside the bridge's main mark
    (900, 1230, 340, 500, 200),  // right-top, over the pong panel
    (60, 340, 540, 620, 150),    // bottom-left, above the egypt lane
];

/// Morphing fractals roaming the body band (bit0 set): one walker redraws
/// per call, random-walking centre and size inside its home zone, kind and
/// hue re-picked every step from a god-seeded LCG re-mixed with the god
/// fold each redraw. No two seconds grow the same mark, and the marks
/// never stack in one spot.
fn fractal_animate_tick() {
    if crate::creature::body() & crate::creature::BODY_FRACTAL == 0 { return; }
    unsafe {
        FRAC_FRAME = FRAC_FRAME.wrapping_add(1);
        // Time-gated, not pass-gated: an escape-time redraw every 16 shell
        // passes made the redraw itself the frame clock and everything else
        // (pong, bricks, fly, head) crawl between redraws. ~3 Hz morphing.
        let now = crate::llama::rdtsc();
        let per = unsafe { TSC_PER_FRAME }.max(1);
        if FRAC_LAST_TSC != 0 && now.wrapping_sub(FRAC_LAST_TSC) < per * 12 { return; }
        FRAC_LAST_TSC = now;
        if FRAC_RNG == 0 {
            FRAC_RNG = crate::afteregypt::god_seed() ^ (crate::shell::tick_count().wrapping_mul(0x9E37_79B1)) | 1;
        }
        FRAC_RNG ^= crate::afteregypt::god_seed().wrapping_add(FRAC_FRAME);
        let rnd = move || {
            FRAC_RNG = FRAC_RNG.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (FRAC_RNG >> 33) as u32
        };
        let all = (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL;
        let _ = all;
        // All three walkers roam in every mode (poker is the bottom layer:
        // poker renders first each pass, these marks paint over the panels).
        let w = FRAC_WALKER % 3;
        FRAC_WALKER += 1;
        let (xlo, xhi, ylo, yhi, smax) = FRAC_ZONES[w];
        let kinds = ["mandelbrot", "julia", "fern", "tree", "sierpinski", "koch", "dragon", "tree", "fern", "dragon"];
        let kind = kinds[(rnd() % 10) as usize];
        let iter = match kind {
            "mandelbrot" | "julia" => 24 + rnd() % 20,
            "ziggurat" => 4 + rnd() % 8,
            "tree" | "sierpinski" | "koch" | "dragon" => 6 + rnd() % 5,
            _ => 48,
        };
        let (mut cx, mut cy, mut size) = FRAC_WALKERS[w];
        // The mark must fit its home zone: a size larger than the zone makes
        // the centre clamp range invert (min > max), and i32::clamp panics
        // on that in ring-0 — that froze the screen within seconds of boot.
        // Cap the size to the smaller zone dimension first, then clamp.
        let fit = smax.min(xhi - xlo).min(yhi - ylo);
        size = (size + (rnd() % 61) as i32 - 30).clamp(64, fit.max(64));
        let half = size / 2;
        cx = (cx + (rnd() % 41) as i32 - 20).clamp(xlo + half, (xhi - half).max(xlo + half));
        cy = (cy + (rnd() % 31) as i32 - 15).clamp(ylo + half, (yhi - half).max(ylo + half));
        FRAC_WALKERS[w] = (cx, cy, size);
        let cool = [1u8, 3, 9, 11, 15];
        let hue = if rnd() % 2 == 0 {
            cool[(rnd() % 5) as usize]
        } else {
            crate::creature::state().2.max(1)
        };
        // Unclipped: the zones keep marks inside the body band, and painting
        // over the poker panel is the point — poker is the bottom layer
        // (rendered first in tick_frame), fractal/fly/pong paint over it,
        // and the table repaints itself on its next step.
        // Fade this walker's home zone one step before drawing: marks live
        // a few seconds and dissolve, instead of accumulating into a solid
        // crowded panel (the left panel was completely packed within
        // minutes). Escape-time kinds fill their whole square with exterior
        // bands; at walker size that reads as a solid flag hiding the
        // neighbours, so they draw at a third size. Line kinds keep full.
        crate::fractal::fade_rect(xlo, ylo, xhi, yhi, 1);
        let draw_size = if kind == "mandelbrot" || kind == "julia" { (size / 3).max(48) } else { size };
        crate::fractal::draw_fractal(kind, cx, cy, draw_size, iter, hue);
    }
}

static mut BLINK_FRAME: u64 = 0;
static mut BLINK_ON: bool = true;

/// Blink the phase prompt so a waiting table reads as alive: the tower in
/// betting, the face-down "?" / gamble line while a double is pending.
/// Bible-word doodle index for the table labels: wall-clock based
/// (rdtsc / 90 frames ≈ 1.5 s), NOT tied to the egypt lane counter or the
/// shell pass rate — in the live GUI session passes/lane redraws can crawl
/// for seconds, which froze the doodle words solid. CREDITS/BET/POT/STREAK,
/// the gamble prompt and the legend nouns keep changing words while numbers
/// and key hints stay put and readable in their fixed positions.
fn doodle_idx() -> usize {
    let per = unsafe { TSC_PER_FRAME }.max(1);
    (crate::llama::rdtsc() / (per * 90)) as usize
}

fn buf_push(buf: &mut [u8], n: &mut usize, s: &str) {
    for &c in s.as_bytes() {
        if *n < buf.len() { buf[*n] = c; *n += 1; }
    }
}

fn buf_push_int(buf: &mut [u8], n: &mut usize, v: i32) {
    if v < 0 { buf_push(buf, n, "-"); }
    let mut u = (v as i64).unsigned_abs();
    let mut tmp = [0u8; 12];
    let mut tl = 0usize;
    if u == 0 { tmp[0] = b'0'; tl = 1; }
    while u > 0 { tmp[tl] = b'0' + (u % 10) as u8; u /= 10; tl += 1; }
    while tl > 0 { tl -= 1; let c = tmp[tl] as char; if *n < buf.len() { buf[*n] = tmp[tl]; *n += 1; } let _ = c; }
}

fn poker_blink_tick() {
    if crate::creature::body() & crate::creature::BODY_POKER == 0 { return; }
    unsafe {
        BLINK_FRAME = BLINK_FRAME.wrapping_add(1);
        if BLINK_FRAME % 30 != 0 { return; }
        BLINK_ON = !BLINK_ON;
        let on = BLINK_ON;
        let phase = with_poker(|p| p.phase);
        let win_now = with_poker(|p| p.win);
        use crate::videopoker::Phase;
        let compact = (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL;
        match phase {
            Phase::Betting => {
                let (x, y) = if compact { (556, 440) } else { (552, 442) };
                fill_px(x - 8, y - 8, 240, 20, 0);
                let col = if on { 15 } else { 8 };
                crate::console::draw_text(x as usize, y as usize, "TOWER OF BABEL", crate::console::palette(col));
            }
            Phase::Gamble => {
                // Doodle prompt: one word at a time swaps to a Bible word,
                // RED/BLACK and the keys always stay readable.
                let didx = doodle_idx();
                let w0 = crate::afteregypt::god_word_at(didx);
                let w1 = crate::afteregypt::god_word_at(didx + 31);
                let w2 = crate::afteregypt::god_word_at(didx + 57);
                if compact {
                    fill_px(432, 560, 408, 18, 0);
                    let col = if on { 13 } else { 5 };
                    let mut b = [0u8; 64];
                    let mut n = 0usize;
                    match didx % 4 {
                        1 => { buf_push(&mut b, &mut n, w0); buf_push(&mut b, &mut n, " RED OR BLACK?"); }
                        2 => { buf_push(&mut b, &mut n, "BET "); buf_push(&mut b, &mut n, w1); buf_push(&mut b, &mut n, " OR BLACK?"); }
                        3 => { buf_push(&mut b, &mut n, "BET RED OR "); buf_push(&mut b, &mut n, w2); buf_push(&mut b, &mut n, "?"); }
                        _ => { buf_push(&mut b, &mut n, "BET RED OR BLACK?"); }
                    }
                    let s = core::str::from_utf8(&b[..n]).unwrap_or("BET RED OR BLACK?");
                    crate::console::draw_text(440, 560, s, crate::console::palette(col));
                } else {
                    fill_px(16, 560, 1040, 18, 0);
                    let col = if on { 13 } else { 5 };
                    let mut b = [0u8; 80];
                    let mut n = 0usize;
                    match didx % 4 {
                        1 => { buf_push(&mut b, &mut n, w0); buf_push(&mut b, &mut n, " TO DOUBLE - COLLECT TO KEEP"); }
                        2 => { buf_push(&mut b, &mut n, "RED OR BLACK "); buf_push(&mut b, &mut n, w1); buf_push(&mut b, &mut n, " - COLLECT TO KEEP"); }
                        3 => { buf_push(&mut b, &mut n, "RED OR BLACK TO DOUBLE - "); buf_push(&mut b, &mut n, w2); buf_push(&mut b, &mut n, " TO KEEP"); }
                        _ => { buf_push(&mut b, &mut n, "RED OR BLACK TO DOUBLE - COLLECT TO KEEP"); }
                    }
                    let s = core::str::from_utf8(&b[..n]).unwrap_or("RED OR BLACK TO DOUBLE - COLLECT TO KEEP");
                    crate::console::draw_text(24, 560, s, crate::console::palette(col));
                    if with_poker(|p| p.last_revealed.is_none()) {
                        fill_px(1081, 381, 98, 138, 0);
                        let col2 = if on { 15 } else { 8 };
                        crate::console::draw_text(1080 + 50 - 8, 380 + 60, "?", crate::console::palette(col2));
                    }
                }
            }
            _ => {}
        }
        // Legend doodle (compact): the noun words (DEAL/BET/HOLD/DRAW/
        // CASH/DOUBLE/RED/BLACK/AGAIN) swap one at a time to Bible words;
        // the bracketed key hints never change, so the table stays playable.
        if compact {
            use crate::videopoker::Phase as Ph;
            let didx = doodle_idx();
            let w0 = crate::afteregypt::god_word_at(didx);
            let w1 = crate::afteregypt::god_word_at(didx + 31);
            let base: &[&str] = match phase {
                Ph::Betting => &["[D] DEAL [+/-] BET [M] MAX", "[D] DEAL [+/-] ", "[D] "],
                Ph::Dealt => &["[1-5] HOLD [D] DRAW", "[1-5] ", "[1-5] HOLD [D] "],
                Ph::Drawn => if win_now > 0 {
                    &["[C] CASH [D] DOUBLE", "[C] ", "[C] CASH [D] "]
                } else {
                    &["[D] DEAL AGAIN", "[D] ", "[D] DEAL "]
                },
                Ph::Gamble => &["[R] RED [B] BLACK [C] CASH", "[R] ", "[R] RED [B] "],
            };
            let tail: &[&str] = match phase {
                Ph::Betting => &["", " [M] MAX", " [+/-] BET [M] MAX"],
                Ph::Dealt => &["", " [D] DRAW", " DRAW"],
                Ph::Drawn => if win_now > 0 {
                    &["", " [D] DOUBLE", " DOUBLE"]
                } else {
                    &["", " AGAIN", " AGAIN"]
                },
                Ph::Gamble => &["", " [B] BLACK [C] CASH", " BLACK [C] CASH"],
            };
            let slot = if phase == Ph::Gamble { didx % 4 } else { didx % 3 };
            let mut b = [0u8; 80];
            let mut n = 0usize;
            if slot == 0 {
                buf_push(&mut b, &mut n, base[0]);
            } else if slot == 1 {
                buf_push(&mut b, &mut n, base[1]);
                buf_push(&mut b, &mut n, w0);
                buf_push(&mut b, &mut n, tail[1]);
            } else if slot == 2 {
                buf_push(&mut b, &mut n, base[2]);
                buf_push(&mut b, &mut n, w1);
                buf_push(&mut b, &mut n, tail[2]);
            } else {
                buf_push(&mut b, &mut n, "[R] RED [B] BLACK [C] ");
                buf_push(&mut b, &mut n, crate::afteregypt::god_word_at(didx + 57));
            }
            let s = core::str::from_utf8(&b[..n]).unwrap_or("");
            fill_px(432, 600, 408, 18, 0);
            crate::console::draw_text(440, 600, s, crate::console::palette(8));
        }
    }
}

static mut BR_X: i32 = 1060;
static mut BR_Y: i32 = 520;
static mut BR_PX: i32 = 1030;
static mut BR_SCORE: u32 = 0;
static mut BR_LAST_SCORE: u32 = u32::MAX;
static mut BR_RNG: u64 = 0;

/// Bricks-catch demo in the bottom half of the right panel: a block falls,
/// the paddle (AI) tracks it, catches score. Erases only its own cells.
fn bricks_demo_tick() {
    const X0: i32 = crate::console::BODY_R_X0 as i32 + 12;
    const X1: i32 = crate::console::BODY_R_X1 as i32 - 12;
    const TOP: i32 = 508;
    const BOT: i32 = 668;
    unsafe {
        if BR_RNG == 0 {
            BR_RNG = crate::afteregypt::god_seed() | 1;
        }
        let mut rnd = move || {
            BR_RNG = BR_RNG.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (BR_RNG >> 33) as u32
        };
        // Erase last frame's block + paddle.
        fill_px(BR_X, BR_Y, 14, 14, 0);
        fill_px(BR_PX, BOT, 56, 10, 0);
        // Paddle chases the block.
        let centre = BR_X + 7;
        BR_PX += (centre - (BR_PX + 28)).clamp(-10, 10);
        BR_PX = BR_PX.clamp(X0, X1 - 56);
        BR_Y += 7;
        if BR_Y >= BOT - 24 && BR_X + 14 >= BR_PX && BR_X <= BR_PX + 56 {
            BR_SCORE += 1;
            BR_Y = TOP + 20;
            BR_X = X0 + (rnd() % ((X1 - X0 - 20) as u32)) as i32;
        } else if BR_Y > BOT - 14 {
            BR_Y = TOP + 20;
            BR_X = X0 + (rnd() % ((X1 - X0 - 20) as u32)) as i32;
        }
        fill_px(BR_PX, BOT, 56, 10, 14);
        fill_px(BR_X, BR_Y, 14, 14, 12);
        if BR_SCORE != BR_LAST_SCORE {
            BR_LAST_SCORE = BR_SCORE;
            fill_px(X0, 508, 170, 18, 0);
            let mut b = [0u8; 32];
            let mut n = 0usize;
            for ch in b"BRICKS ".iter() { b[n] = *ch; n += 1; }
            let mut v = BR_SCORE;
            let mut tmp = [0u8; 10];
            let mut tl = 0usize;
            if v == 0 { tmp[0] = b'0'; tl = 1; }
            while v > 0 { tmp[tl] = b'0' + (v % 10) as u8; v /= 10; tl += 1; }
            while tl > 0 { tl -= 1; b[n] = tmp[tl]; n += 1; }
            if let Ok(s) = core::str::from_utf8(&b[..n]) {
                crate::console::draw_text(X0 as usize, 508, s, crate::console::palette(11));
            }
        }
    }
}

static mut PULSE_FRAME: u64 = 0;
static mut DISP_POT: i32 = 0;

/// Continuous table life: the POT counts up to a fresh win (and down after
/// a cash), held cards glow, winning cards flash, card backs shimmer.
/// Redraws only the info row and card outlines, never a neighbour panel.
fn poker_pulse_tick() {
    if crate::creature::body() & crate::creature::BODY_POKER == 0 { return; }
    unsafe {
        PULSE_FRAME = PULSE_FRAME.wrapping_add(1);
        if PULSE_FRAME % 15 != 0 { return; }
        let compact = (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL;
        let (cw, chh, cy, x0, gap) = if compact { (64, 96, 400, 452, 12) } else { (100, 140, 380, 302, 40) };
        let alt = (PULSE_FRAME / 15) % 2 == 0;
        let (phase, held, winning) = with_poker(|p| {
            if DISP_POT < p.win { DISP_POT = (DISP_POT + 25).min(p.win); }
            else if DISP_POT > p.win { DISP_POT = if p.win == 0 { 0 } else { (DISP_POT - 100).max(p.win) }; }
            (p.phase, p.held, p.winning)
        });
        // Info row with the counting pot. The four label words doodle
        // through Bible words on the doodle index; the numbers stay in
        // their fixed slots (credits, bet, counting pot, streak).
        with_poker(|p| {
            let real = p.win;
            let didx = doodle_idx();
            let mut b = [0u8; 96];
            let mut n = 0usize;
            buf_push(&mut b, &mut n, crate::afteregypt::god_word_at(didx));
            buf_push(&mut b, &mut n, " ");
            buf_push_int(&mut b, &mut n, p.credits);
            buf_push(&mut b, &mut n, "  ");
            buf_push(&mut b, &mut n, crate::afteregypt::god_word_at(didx + 31));
            buf_push(&mut b, &mut n, " ");
            buf_push_int(&mut b, &mut n, p.bet);
            buf_push(&mut b, &mut n, "  ");
            buf_push(&mut b, &mut n, crate::afteregypt::god_word_at(didx + 57));
            buf_push(&mut b, &mut n, " ");
            buf_push_int(&mut b, &mut n, DISP_POT);
            buf_push(&mut b, &mut n, "  ");
            buf_push(&mut b, &mut n, crate::afteregypt::god_word_at(didx + 83));
            buf_push(&mut b, &mut n, " ");
            buf_push_int(&mut b, &mut n, p.streak as i32);
            let line = core::str::from_utf8(&b[..n]).unwrap_or("");
            if compact {
                fill_px(432, 330, 408, 18, 0);
                crate::console::draw_text(440, 330, line, crate::console::palette(if real > 0 { 10 } else { 14 }));
            } else {
                fill_px(16, 330, 1232, 18, 0);
                crate::console::draw_text(24, 330, line, crate::console::palette(if real > 0 { 10 } else { 14 }));
            }
        });
        let outline = |x: i32, y: i32, w: i32, h: i32, c: u8| {
            // plot_line is horizontal-only in this console; columns via fill.
            crate::console::plot_line(x as isize, y as isize, (x + w) as isize, c);
            crate::console::plot_line(x as isize, (y + h) as isize, (x + w) as isize, c);
            fill_px(x, y, 1, h + 1, c);
            fill_px(x + w, y, 1, h + 1, c);
        };
        for i in 0..5 {
            let x = x0 + i as i32 * (cw + gap);
            if phase == crate::videopoker::Phase::Betting {
                let inset = if compact { 6 } else { 8 };
                outline(x + inset, cy + inset, cw - 2 * inset, chh - 2 * inset, if alt { 1 } else { 9 });
            } else if winning[i] {
                outline(x, cy, cw, chh, if alt { 10 } else { 15 });
            } else if held[i] {
                outline(x, cy, cw, chh, if alt { 14 } else { 12 });
            }
        }
    }
}

static mut EGYPT_FRAME: u64 = 0;
static mut EGYPT_LAST_TSC: u64 = 0;

/// AfterEgypt ambient strip along the bottom of the body band: dunes, a
/// moving sun, pyramid silhouettes, a walking figure, and the god word of
/// the moment. Always on, every body mode (the lane is at the very bottom
/// of the band; pong/bricks tick after it and draw over the lane). The
/// clear only touches y628..676, below the poker cards and legend.
fn egypt_strip_tick() {
    unsafe {
        // Time-gated ~15 Hz: the pass-gated version either crawled or
        // flickered depending on shell pass rate.
        let now = crate::llama::rdtsc();
        let per = unsafe { TSC_PER_FRAME }.max(1);
        if EGYPT_LAST_TSC != 0 && now.wrapping_sub(EGYPT_LAST_TSC) < per * 2 { return; }
        EGYPT_LAST_TSC = now;
        EGYPT_FRAME = EGYPT_FRAME.wrapping_add(1);
        let f = EGYPT_FRAME;
        let y0 = 628i32;
        fill_px(8, y0, 1264, 48, 1); // deep-blue lane, not bare black
        let dc = crate::gr::CDC::default();
        // Sun crossing the strip.
        let sun_x = 120 + ((f * 14) % 1040) as i32;
        crate::gr::gr_circle(&dc, sun_x, 644, 6, 14);
        // Two pyramids.
        for &(px, pw) in &[(340i32, 150i32), (760, 110)] {
            crate::gr::gr_line(&dc, px, 640, px - pw / 2, 672, 6);
            crate::gr::gr_line(&dc, px, 640, px + pw / 2, 672, 6);
            crate::gr::gr_line(&dc, px - pw / 2, 672, px + pw / 2, 672, 6);
        }
        // Dunes: a slow sine ridge.
        let mut prev: Option<(i32, i32)> = None;
        let mut x = 8i32;
        while x <= 1272 {
            let y = 668 + ((crate::trig::sin_q8((x / 16) + f as i32) >> 5) as i32);
            let y = y.clamp(660, 674);
            if let Some((px, py)) = prev {
                crate::gr::gr_line(&dc, px, py, x, y, 11);
            }
            prev = Some((x, y));
            x += 32;
        }
        // The walker crosses and wraps; legs alternate with the frame count.
        let wx = 140 + ((f * 6) % 900) as i32;
        let bob = if f % 2 == 0 { 0 } else { -2 };
        fill_px(wx, 654 + bob, 5, 5, 15); // head
        crate::gr::gr_line(&dc, wx + 2, 659 + bob, wx + 2, 666 + bob, 15);
        let leg = if f % 2 == 0 { 3 } else { -3 };
        crate::gr::gr_line(&dc, wx + 2, 666 + bob, wx + 2 + leg, 672, 15);
        crate::gr::gr_line(&dc, wx + 2, 666 + bob, wx + 2 - leg, 672, 15);
        // The god word of the moment.
        let word = crate::afteregypt::god_word_at(((f / 40) % 128) as usize);
        crate::console::draw_text(24, 656, word, crate::console::palette(11));
    }
}

static mut TICKER_IDX: i64 = -1;

/// Ambient word band in the text band (y144..300) for BODY_ALL: the band is
/// otherwise bare black between speech banners. Three rotating god words,
/// redrawn only when the lane word index changes (~2.6 s) and never while
/// a speech banner owns the band (`clear_banner` would erase it anyway;
/// after the first banner this simply stops, which is the safe direction).
fn word_band_tick() {
    if (crate::creature::body() & crate::creature::BODY_ALL) != crate::creature::BODY_ALL { return; }
    if crate::console::banner_active() { return; }
    let idx = (unsafe { EGYPT_FRAME } / 40) as i64;
    if idx == unsafe { TICKER_IDX } { return; }
    unsafe { TICKER_IDX = idx; }
    let words = [
        crate::afteregypt::god_word_at((idx as usize) % 128),
        crate::afteregypt::god_word_at(((idx + 37) as usize) % 128),
        crate::afteregypt::god_word_at(((idx + 91) as usize) % 128),
    ];
    for (i, w) in words.iter().enumerate() {
        let y = 176 + i * 34;
        fill_px(8, y as i32 - 4, 1264, 26, 0);
        // Three columns so the band reads filled, not one short word marooned left.
        for col in 0..3usize {
            let cw = crate::afteregypt::god_word_at(((idx + i as i64 * 37 + col as i64 * 43) as usize) % 128);
            crate::console::draw_text(24 + col * 430, y, cw, crate::console::palette([11u8, 14, 15][i]));
        }
        let _ = w;
    }
}

fn render_poker() {
    // In BODY_ALL the table compacts into the centre panel.
    let compact = (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL;
    with_poker(|p| crate::videopoker::render_layout(p, &mut FbCanvas, compact));
}

/// Continuously animate only the five cards; never touch ranks, suits,
/// holds, poker phase, credits, bets, winnings, RNG, or a pending gamble.
fn render_poker_cards_tick() {
    if crate::creature::body() & crate::creature::BODY_POKER == 0 { return; }
    unsafe {
        POKER_CARD_TICKS = POKER_CARD_TICKS.wrapping_add(1);
        if POKER_CARD_TICKS % POKER_CARD_PERIOD != 0 { return; }
        POKER_CARD_FRAME = POKER_CARD_FRAME.wrapping_add(1);
        let frame = POKER_CARD_FRAME;
        let compact = (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL;
        let mut fb = FbCanvas;
        with_poker(|p| crate::videopoker::render_cards(p, &mut fb, compact, frame));
    }
}

/// Black out one body-band panel column (leaving a body mode).
fn clear_panel(x0: i32, x1: i32) {
    let bottom = crate::console::BODY_BAND_Y1.min(crate::console::canvas_bottom_px()) as i32;
    let mut y = crate::console::BODY_BAND_Y0 as i32;
    while y < bottom {
        let mut x = x0;
        while x < x1 {
            crate::console::plot(x as isize, y as isize, 0);
            x += 1;
        }
        y += 1;
    }
}

/// Wipe the table's whole band (only when leaving the poker body: a rare
/// event, so the full-band clear costs nothing).
fn clear_table_band() {
    let w = crate::console::width();
    let bottom = crate::console::BODY_BAND_Y1.min(crate::console::canvas_bottom_px());
    for y in crate::console::BODY_BAND_Y0..bottom {
        for x in 8..w.saturating_sub(8) { crate::console::plot(x as isize, y as isize, 0); }
    }
}

/// Execute one single-key table action (shared by the exec key path and the
/// space-bar path in `run`, where a trimmed space would otherwise vanish).
fn poker_key_command(key: u8) {
    let action = with_poker(|p| crate::videopoker::key_action(key, p));
    match action {
        Some(crate::videopoker::KeyAction::Leave) => {
            crate::creature::exec("creature body fractal");
            clear_table_band();
            console::puts("poker: left the table\n");
        }
        Some(crate::videopoker::KeyAction::Hold(i)) => {
            let mut b = [0u8; 8];
            b[..5].copy_from_slice(b"hold ");
            b[5] = b'1' + i as u8;
            if let Ok(t) = core::str::from_utf8(&b[..6]) { poker_command(t); }
        }
        Some(a) => poker_command(key_subcommand(a)),
        None => { console::puts("poker: key not available in this phase\n"); }
    }
}

/// One-key action -> the equivalent long-form poker subcommand.
fn key_subcommand(a: crate::videopoker::KeyAction) -> &'static str {
    use crate::videopoker::KeyAction as K;
    match a {
        K::Deal => "deal",
        K::Draw => "draw",
        K::DealAgain => "again",
        K::Next => "next",
        K::BetUp => "bet up",
        K::BetDown => "bet down",
        K::BetMax => "bet max",
        K::Cash => "cash",
        K::Double => "double",
        K::GambleRed => "gamble red",
        K::GambleBlack => "gamble black",
        K::Leave => "leave",
        K::Hold(_) => "hold",
    }
}

/// `babel on`: every graphic at once (fractal + poker + draw + fly).
/// `babel off`: back to the poker table alone.
fn babel_command(on: bool) {
    if on {
        crate::creature::exec("creature on");
        crate::creature::exec("creature body all");
        crate::fly::cmd("fly on");
        unsafe { POKER_AUTO = true; POKER_AUTO_TICKS = 0; }
        draw_gutters();
        render_poker();
        serial::puts("[BABEL] on panels=7\n");
        console::puts("babel: on (fractal + poker + drawing + Bible + God-RNG + fly + pong + bricks)\n");
    } else {
        crate::creature::exec("creature body poker");
        clear_panel(crate::console::BODY_L_X0 as i32, crate::console::BODY_L_X1 as i32);
        clear_panel(crate::console::BODY_R_X0 as i32, crate::console::BODY_R_X1 as i32);
        render_poker();
        serial::puts("[BABEL] off panels=2\n");
        console::puts("babel: off (poker only)\n");
    }
}

fn poker_command(rest: &str) {
    // The table only exists while its bit is in the body mask.
    if crate::creature::body() & crate::creature::BODY_POKER == 0 {
        console::puts("poker: no table (creature body poker)\n");
        serial::puts("[POKER] rejected (no table)\n");
        return;
    }
    // Any manual action takes the wheel: restart the auto-play countdown.
    unsafe { POKER_AUTO_TICKS = 0; }
    let mut line = [0u8; 64];
    let mut n = 0usize;
    with_poker(|p| match rest {
        "" | "status" => {}
        "deal" => { p.deal(); }
        "draw" => { p.draw(); }
        "cash" => { p.cash_out(); }
        "next" => { poker_step(p); }
        "bet up" => { p.bet_up(); }
        "bet down" => { p.bet_down(); }
        "bet max" => { p.bet_max(); }
        "gamble red" => { p.gamble(true); }
        "gamble black" => { p.gamble(false); }
        "smart on" => { p.smart = true; }
        "smart off" => { p.smart = false; }
        "auto on" => { unsafe { POKER_AUTO = true; } }
        "auto off" => { unsafe { POKER_AUTO = false; } }
        // Deal again: bank a finished hand, then deal the next one.
        "again" => { if p.phase == crate::videopoker::Phase::Drawn { p.cash_out(); } p.deal(); }
        // Double or nothing: open the red/black choice on a pending win.
        "double" => { p.start_gamble(); }
        _ if rest.starts_with("hold ") => {
            if let Ok(i) = rest[5..].trim().parse::<usize>() { p.toggle_hold(i.saturating_sub(1)); }
        }
        _ => {
            let msg = b"poker: deal|draw|cash|next|hold 1-5|bet up|bet down|bet max|gamble red|black|smart on|off";
            line[..msg.len()].copy_from_slice(msg);
            n = msg.len();
        }
    });
    if n > 0 {
        if let Ok(s) = core::str::from_utf8(&line[..n]) { console::puts(s); console::puts("\n"); }
    }
    render_poker();
    poker_receipt();
}

/// One machine-readable table receipt: the bridge mirrors it so the cortex
/// prompt carries the real table (phase, money, exact hand, holds, last
/// revealed card). Also emitted by `creature status` while body=poker, so
/// the bridge learns the table without a poker command.
fn poker_receipt() {
    serial::puts("[POKER] auto=");
    serial::put_hex(unsafe { if POKER_AUTO { 1 } else { 0 } });
    serial::puts(" phase=");
    with_poker(|p| {
        serial::puts(match p.phase {
            crate::videopoker::Phase::Betting => "betting",
            crate::videopoker::Phase::Dealt => "dealt",
            crate::videopoker::Phase::Drawn => "drawn",
            crate::videopoker::Phase::Gamble => "gamble",
        });
        serial::puts(" credits=");
        serial::put_hex(p.credits.max(0) as u64);
        serial::puts(" bet=");
        serial::put_hex(p.bet.max(0) as u64);
        serial::puts(" win=");
        serial::put_hex(p.win.max(0) as u64);
        serial::puts(" held=");
        let mut held = [b'0'; 5];
        for i in 0..5 { if p.held[i] { held[i] = b'1'; } }
        if let Ok(s) = core::str::from_utf8(&held) { serial::puts(s); }
        serial::puts(" hand=");
        for i in 0..5 {
            if i > 0 { serial::puts(","); }
            let c = p.hand[i];
            if let Ok(s) = core::str::from_utf8(&[c.rank_char()]) { serial::puts(s); }
            if let Ok(s) = core::str::from_utf8(&[c.suit_char()]) { serial::puts(s); }
        }
        serial::puts(" rank=");
        // Underscores keep the rank one token ("JACKS_OR_BETTER") for parsers.
        for b in p.rank.name().bytes() {
            if let Ok(s) = core::str::from_utf8(&[if b == b' ' { b'_' } else { b }]) { serial::puts(s); }
        }
        // Last revealed gamble card: the other card a claim may honestly name.
        serial::puts(" last=");
        match p.last_revealed {
            Some(c) => {
                if let Ok(s) = core::str::from_utf8(&[c.rank_char()]) { serial::puts(s); }
                if let Ok(s) = core::str::from_utf8(&[c.suit_char()]) { serial::puts(s); }
            }
            None => serial::puts("-"),
        }
        serial::puts("\r\n");
    });
}

/// TSC-driven frame count used when IRQ0 is not enabled. `fly status` reports
/// FRAME_TICK + SIM_FRAMES so the body shows real progress either way.
pub static SIM_FRAMES: AtomicU64 = AtomicU64::new(0);
pub fn sim_frames() -> u64 { SIM_FRAMES.load(Ordering::Relaxed) }

pub fn run() -> ! {
    let mut buf = [0u8; MAX];
    let mut overflow = false;
    loop {
        prompt();
        let len = read_line(&mut buf, &mut overflow);
        let line = core::str::from_utf8(&buf[..len]).unwrap_or("");
        // Space is the table's next-step key, but exec() receives a trimmed
        // line where a lone space has already vanished: catch it here.
        if line == " " && crate::creature::body() & crate::creature::BODY_POKER != 0 {
            poker_key_command(b' ');
            continue;
        }
        exec(line.trim());
    }
}

fn prompt() {
    console::set_color(console::YELLOW, console::BLACK);
    console::puts("holy> ");
    console::set_color(console::LIGHT_GREEN, console::BLACK);
    serial::puts("holy> ");
}

fn read_line(buf: &mut [u8; MAX], overflow: &mut bool) -> usize {
    let mut len = 0usize;
    let mut mute = false;
    let mut proto = false;
    let mut proto_overflow = false;
    let mut proto_len = 0usize;
    let mut proto_buf = [0u8; PROTO_MAX];
    loop {
        tick_frame();
        if let Some(ch) = crate::keyboard::poll_char() {
            if proto {
                match ch {
                    b'\n' => {
                        proto = false;
                        if proto_overflow {
                            crate::proto::handle_overflow(&proto_buf[..proto_len]);
                        } else {
                            let pline = core::str::from_utf8(&proto_buf[..proto_len]).unwrap_or("");
                            let _ = crate::proto::handle(pline);
                        }
                        proto_overflow = false;
                        proto_len = 0;
                        continue;
                    }
                    0x08 => { if proto_len > 0 && !proto_overflow { proto_len -= 1; } }
                    0x20..=0x7e if !proto_overflow && proto_len < PROTO_MAX => { proto_buf[proto_len] = ch; proto_len += 1; }
                    0x20..=0x7e => { proto_overflow = true; }
                    _ => {}
                }
                continue;
            }
            if len == 0 && ch == b'@' { proto = true; proto_overflow = false; proto_buf[0] = ch; proto_len = 1; continue; }
            // Arcade buttons act on the keypress, not on Enter: at an empty
            // prompt with the poker body up, space and `d` (the next-step
            // keys), r/b during the double, and 1-5 while dealt fire at once
            // instead of sitting invisible in the line buffer. Other letters
            // stay ordinary one-letter commands (Enter), so typed commands
            // starting with c/g/m/q still work at this prompt.
            if len == 0 && crate::creature::body() & crate::creature::BODY_POKER != 0 {
                let instant = ch == b' ' || ch == b'd' || ch == b'D'
                    || (matches!(ch, b'r' | b'R' | b'b' | b'B')
                        && with_poker(|p| p.phase == crate::videopoker::Phase::Gamble))
                    || (matches!(ch, b'1'..=b'5')
                        && with_poker(|p| p.phase == crate::videopoker::Phase::Dealt));
                if instant {
                    poker_key_command(ch);
                    continue;
                }
            }
            // Paint mode consumes arrows/space; spaces at a non-empty prompt
            // still belong to typed shell commands such as `paint off`.
            if crate::paint::active() && crate::paint::key(ch, len == 0) { continue; }
            if len == 0 { console::scroll_to_live(); }
            // Scrollback keys (PgUp/PgDn mapped to 0x0B/0x0C by keyboard.rs).
            if ch == 0x0B { console::scrollback(10); continue; }
            if ch == 0x0C { console::scrollback(-10); continue; }
            // Mute input echo for machine-injected ','-prefixed lines (e.g. ,scratch).
            if len == 0 && ch == b',' { mute = true; }
            if *overflow { continue; }
            match ch {
                b'\n' => {
                    if !mute {
                        console::put_char(b'\n');
                        serial::puts("\r\n");
                    }
                    return len;
                }
                0x08 => {
                    if len > 0 {
                        len -= 1;
                        if !mute {
                            console::backspace();
                            serial::puts("\x08 \x08");
                        }
                    }
                }
                0x20..=0x7e if len + 1 < MAX => {
                    buf[len] = ch;
                    len += 1;
                    if !mute {
                        console::put_char(ch);
                        let s = [ch];
                        if let Ok(t) = core::str::from_utf8(&s) { serial::puts(t); }
                    }
                }
                0x20..=0x7e => { *overflow = true; }
                _ => {}
            }
        } else {
            unsafe { core::arch::asm!("pause", options(nostack)); }
        }
    }
}

// IRQ0 is never unmasked in this kernel (there is no `sti`), so FRAME_TICK
// stays 0. Drive the 60 Hz simulation from a boot-calibrated TSC clock; the
// PIT path above still wins whenever FRAME_TICK starts advancing.
static mut TSC_PER_FRAME: u64 = 3_000_000_000 / 60;
static mut TSC_LAST: u64 = 0;
static mut TSC_READY: bool = false;

#[inline(always)]
unsafe fn port_inb(port: u16) -> u8 {
    let v: u8;
    core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn port_outb(port: u16, v: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nostack, preserves_flags));
}

/// One-time TSC calibration: PIT channel 2 counts a 50 ms window (3 frames at
/// 60 Hz). A failed/unplausible reading keeps the deterministic fallback.
fn calibrate_tsc_frame() {
    unsafe {
        let divisor: u16 = 59_659; // 1_193_182 Hz * 0.050 s
        port_outb(0x43, 0xB0);     // channel 2, mode 0, lo/hi
        port_outb(0x42, (divisor & 0xFF) as u8);
        port_outb(0x42, ((divisor >> 8) & 0xFF) as u8);
        let gate = port_inb(0x61);
        port_outb(0x61, gate | 0x11); // gate channel 2 on (bit0) + speaker (bit4)
        // Spin on the TSC alone (no port I/O inside the loop — a port read per
        // iteration is prohibitively slow under emulation), then read the PIT
        // count once to learn how much real time those cycles represented.
        // Terminate on PIT elapsed (~25 ms), never on a TSC-delta target:
        // under emulation the virtual TSC can run far slower than real time,
        // and a fixed 20M-cycle spin then blocks the first sim frame for
        // seconds while the hz estimate saturates off the finished PIT
        // window (measured: sim sat at 0 frames for ~10 s, then ~32 fps).
        let t0 = crate::llama::rdtsc();
        let mut remaining = divisor as u64;
        let mut polls = 0u32;
        while polls < 1_000_000 {
            port_outb(0x43, 0x80); // latch channel 2
            let lo = port_inb(0x42) as u64;
            let hi = port_inb(0x42) as u64;
            remaining = lo | (hi << 8);
            if (divisor as u64).saturating_sub(remaining) >= 30_000 { break; }
            polls += 1;
        }
        let t1 = crate::llama::rdtsc();
        port_outb(0x61, gate & !0x10);
        let elapsed_ticks = (divisor as u64).wrapping_sub(remaining);
        let cycles = t1.wrapping_sub(t0);
        if elapsed_ticks > 32 && cycles > 1_000_000 {
            // 1_193_182 PIT ticks per second; derive TSC Hz, then /60.
            // Plausibility-bounded: a saturated/failed measurement keeps the
            // deterministic fallback instead of a wildly wrong frame clock.
            let hz = cycles * 1_193_182 / elapsed_ticks;
            if (10_000_000..=20_000_000_000).contains(&hz) {
                // Empirical /2: on this Mac/QEMU the calibrated per-frame ran
                // the sim at ~28 fps against a 60 Hz target (measured via
                // `fly status` frames over 30 s); halving lands it on rate.
                TSC_PER_FRAME = (hz / 60) / 2;
            }
        }
        TSC_LAST = crate::llama::rdtsc();
        TSC_READY = true;
    }
}

fn tick_frame() {
    unsafe { TICK = TICK.wrapping_add(1); }
    crate::idt::kick_watchdog();
    // Draw mouse cursor (erase previous to avoid permanent trail)
    let (mx, my, buttons) = crate::mouse::pos();
    crate::console::draw_mouse_cursor(mx, my);
    // Terminal drawer: click on the bottom dock or press F12 to toggle.
    static mut LAST_BTN: u8 = 0;
    let clicked = buttons & 1 != 0 && unsafe { LAST_BTN } & 1 == 0;
    unsafe { LAST_BTN = buttons; }
    if crate::keyboard::take_term_toggle()
        || (clicked && my >= 0 && (my as usize) >= crate::console::dock_top_px())
    {
        crate::console::toggle_drawer();
    }
    static mut LAST_FRAME: u64 = 0;
    static mut HOOK_FIRST: bool = false;
    // Dock status repaint at ~4 Hz (independent of the 60 Hz sim ticks).
    static mut LAST_DOCK: i64 = 0;
    let now_shell = crate::rtc::epoch() * 4 + (unsafe { TICK } / 15) as i64;
    if now_shell.wrapping_sub(unsafe { LAST_DOCK }) >= 1 {
        unsafe { LAST_DOCK = now_shell; }
        crate::console::draw_dock();
    }
    // Auto-play the table. Runs on every loop pass (not tied to IRQ0), so a
    // quiet screen still plays; manual commands reset the countdown.
    unsafe {
        if POKER_AUTO {
            POKER_AUTO_TICKS += 1;
            if POKER_AUTO_TICKS >= POKER_AUTO_PERIOD {
                POKER_AUTO_TICKS = 0;
                poker_auto_tick();
            }
        }
    }
    // Layer order, bottom to top: poker (rendered above, first), then the
    // AfterEgypt lane along the bottom, then pong/bricks over the lane,
    // then fractal marks and the table pulse/blink on top.
    egypt_strip_tick();
    // Ambient panel pong + bricks in babel mode (self-playing, no input stolen).
    if (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL {
        pong_demo_tick();
        bricks_demo_tick();
    }
    render_poker_cards_tick();
    poker_pulse_tick();
    // Continuous layers: the fractal morphs in its panel and the table
    // prompts blink, all on the shell clock (no turn needed).
    fractal_animate_tick();
    poker_blink_tick();
    word_band_tick();
    // Hardware 60Hz frame: catch up on every PIT tick we missed (capped).
    // If IRQ0 never fires, fall back to the calibrated TSC clock.
    let frame_tick = crate::idt::FRAME_TICK.load(core::sync::atomic::Ordering::Relaxed);
    let last = unsafe { LAST_FRAME };
    let mut n = 0usize;
    if frame_tick > last {
        n = frame_tick.saturating_sub(last).min(8) as usize;
        unsafe { LAST_FRAME = last + n as u64; }
    } else {
        if frame_tick < last { unsafe { LAST_FRAME = frame_tick; } }
        if !unsafe { TSC_READY } { calibrate_tsc_frame(); }
        let now = crate::llama::rdtsc();
        let d = now.wrapping_sub(unsafe { TSC_LAST });
        let per = unsafe { TSC_PER_FRAME }.max(1);
        if d >= per {
            n = (d / per).min(8) as usize;
            unsafe { TSC_LAST = now.wrapping_sub(d % per); }
        }
    }
    for _ in 0..n {
        crate::stigmergy::tick();
        crate::fly::tick();
        crate::homeostasis::tick();
        crate::paint::tick();
        crate::creature::tick();
    }
    if n > 0 {
        SIM_FRAMES.fetch_add(n as u64, Ordering::Relaxed);
    }
    if n == 0 { return; }
    if let Some(f) = crate::hooks::frame() {
        // Flight recorder: mark that a JIT frame is executing.
        if let Some((_, _, nlen)) = crate::slots::active_jit_slot() {
            if nlen > 0 {
                let mut h = [0u8; 8];
                h.copy_from_slice(&[0u8; 8]);
                crate::recovery::mark_executing(0, &h);
            }
        }
        let ht = crate::jit::host_table();
        let _ = f(ht, unsafe { TICK });
        crate::recovery::mark_clean();
        unsafe {
            if !HOOK_FIRST { HOOK_FIRST = true; serial::puts("[HOOK] frame_tick=1\r\n"); }
        }
    } else {
        unsafe { HOOK_FIRST = false; }
    }
}

struct TreeStats { entries: u64, dirs: u64, lines: u32, truncated: bool }

const TREE_PAGE_LINES: u32 = 24;

/// Pause the tree output so nothing scrolls off the right canvas.
/// space/enter continues, q stops the walk.
fn tree_page_wait(st: &mut TreeStats) {
    console::puts("-- more -- space: next   q: stop\n");
    serial::puts("[TREE] more lines="); serial::put_hex(st.lines as u64); serial::puts("\r\n");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b' ' | b'\n' | b'\r' => { serial::puts("[TREE] continue\r\n"); return; }
                b'q' | b'Q' => { serial::puts("[TREE] stop\r\n"); st.truncated = true; return; }
                _ => {}
            }
        }
    }
}

fn tree_walk<D: crate::fs::redsea::BlockDevice>(
    fs: &mut crate::fs::redsea::RedSeaFs<D>,
    dir_clus: u64,
    depth: usize,
    max_depth: usize,
    max_lines: u32,
    st: &mut TreeStats,
) -> Result<(), &'static str> {
    let ts = fs.table_size(dir_clus)?;
    let slots = ts / crate::fs::redsea::CDIR_SIZE as u64;
    let mut i: u64 = 0;
    let mut e = crate::fs::redsea::DirEntry {
        attr: 0,
        name: [0; crate::fs::redsea::CDIR_FILENAME_LEN],
        clus: 0,
        size: 0,
    };
    while i < slots {
        match fs.entry_at(dir_clus, i, &mut e) {
            Ok(false) => break,
            Ok(true) => {}
            Err(err) => return Err(err),
        }
        i += 1;
        let name = e.name_str();
        if name.is_empty() || name == "." || name == ".." { continue; }
        if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { continue; }
        if e.clus == dir_clus { continue; }
        if st.lines >= max_lines { st.truncated = true; return Ok(()); }
        let mut d = 0usize;
        while d < depth { console::puts("  "); d += 1; }
        if e.is_dir() { console::puts("+ "); } else { console::puts("  "); }
        console::puts(name);
        if e.is_dir() { console::puts("/"); }
        console::puts("\n");
        st.lines += 1;
        st.entries += 1;
        if st.lines % TREE_PAGE_LINES == 0 {
            tree_page_wait(st);
            if st.truncated { return Ok(()); }
        }
        serial::puts("[TREE] entry depth="); serial::put_hex(depth as u64);
        serial::puts(" dir="); serial::put_hex(if e.is_dir() {1} else {0});
        serial::puts(" clus="); serial::put_hex(e.clus);
        serial::puts(" size="); serial::put_hex(e.size);
        serial::puts(" name="); serial::puts(name); serial::puts("\r\n");
        if e.is_dir() {
            st.dirs += 1;
            if depth + 1 < max_depth {
                tree_walk(fs, e.clus, depth + 1, max_depth, max_lines, st)?;
            } else {
                st.truncated = true;
            }
        }
    }
    Ok(())
}

fn itoa_small(v: i64) -> &'static str {
    // Fixed table avoids heap; covers the -100..1000 range used by telemetry.
    const POS: [&str; 101] = ["0","1","2","3","4","5","6","7","8","9","10","11","12","13","14","15","16","17","18","19","20","21","22","23","24","25","26","27","28","29","30","31","32","33","34","35","36","37","38","39","40","41","42","43","44","45","46","47","48","49","50","51","52","53","54","55","56","57","58","59","60","61","62","63","64","65","66","67","68","69","70","71","72","73","74","75","76","77","78","79","80","81","82","83","84","85","86","87","88","89","90","91","92","93","94","95","96","97","98","99","100"];
    const NEG: [&str; 101] = ["-0","-1","-2","-3","-4","-5","-6","-7","-8","-9","-10","-11","-12","-13","-14","-15","-16","-17","-18","-19","-20","-21","-22","-23","-24","-25","-26","-27","-28","-29","-30","-31","-32","-33","-34","-35","-36","-37","-38","-39","-40","-41","-42","-43","-44","-45","-46","-47","-48","-49","-50","-51","-52","-53","-54","-55","-56","-57","-58","-59","-60","-61","-62","-63","-64","-65","-66","-67","-68","-69","-70","-71","-72","-73","-74","-75","-76","-77","-78","-79","-80","-81","-82","-83","-84","-85","-86","-87","-88","-89","-90","-91","-92","-93","-94","-95","-96","-97","-98","-99","-100"];
    if v >= 0 && v <= 100 { POS[v as usize] }
    else if v < 0 && v >= -100 { NEG[(-v) as usize] }
    else { "?" }
}

fn puts_usize(mut n: usize) {
    if n == 0 { console::put_char(b'0'); return; }
    let mut buf = [0u8; 20];
    let mut i = 20usize;
    while n > 0 && i > 0 { i -= 1; buf[i] = b'0' + (n % 10) as u8; n /= 10; }
    for &b in &buf[i..] { console::put_char(b); }
}

static mut SPRITE_FILE_BUF: [u8; 32768] = [0; 32768];

/// Read a RedSea file (plain or streaming .Z) into `buf`; no heap, explicit errors.
fn read_iso_file(path: &str, buf: &mut [u8]) -> Result<usize, &'static str> {
    let mut ata = crate::drivers::ata::Ata::new();
    let mut fs = crate::fs::redsea::RedSeaFs::open(&mut ata, 88)?;
    let mut dir_clus = fs.root_clus;
    let mut e = crate::fs::redsea::DirEntry {
        attr: 0, name: [0; crate::fs::redsea::CDIR_FILENAME_LEN], clus: 0, size: 0,
    };
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    let mut parts = trimmed.split('/').filter(|s| !s.is_empty()).peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        match fs.find(dir_clus, part, &mut e) {
            Ok(true) => {
                if !last {
                    if !e.is_dir() { return Err("path component not directory"); }
                    if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { return Err("path component deleted"); }
                    dir_clus = e.clus;
                }
            }
            Ok(false) => return Err("not_found"),
            Err(err) => return Err(err),
        }
    }
    if e.is_dir() { return Err("is_directory"); }
    if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { return Err("deleted"); }
    if e.attr & crate::fs::redsea::RS_ATTR_CONTIGUOUS == 0 { return Err("not_contiguous"); }
    if e.size == 0 { return Err("empty_file"); }
    let is_z = e.attr & crate::fs::redsea::RS_ATTR_COMPRESSED != 0 || path.ends_with(".Z");
    if !is_z {
        if e.size as usize > buf.len() { return Err("file too large"); }
        let mut pos = 0usize;
        let mut sec = e.clus;
        while pos < e.size as usize {
            let mut tmp = [0u8; 512];
            fs.read_sector(sec, &mut tmp)?;
            let n = core::cmp::min(512, e.size as usize - pos);
            buf[pos..pos + n].copy_from_slice(&tmp[..n]);
            pos += n;
            sec += 1;
        }
        return Ok(pos);
    }
    let mut hdr = [0u8; 17];
    {
        let mut cache = [0u8; 512];
        let mut cache_sec = u64::MAX;
        let mut hi = 0usize;
        while hi < 17 {
            let sec = e.clus + (hi as u64 / 512);
            let off = hi % 512;
            if sec != cache_sec { fs.read_sector(sec, &mut cache)?; cache_sec = sec; }
            hdr[hi] = cache[off];
            hi += 1;
        }
    }
    let expanded = u64::from_le_bytes([hdr[8],hdr[9],hdr[10],hdr[11],hdr[12],hdr[13],hdr[14],hdr[15]]);
    if expanded > buf.len() as u64 { return Err("expanded too large"); }
    let mut out_len = 0usize;
    {
        let mut cache = [0u8; 512];
        let mut cache_sec = u64::MAX;
        let mut get = |idx: usize| -> Result<u8, &'static str> {
            if idx as u64 >= e.size { return Err("compressed read past end"); }
            let sec = e.clus + (idx as u64 / 512);
            let off = idx % 512;
            if sec != cache_sec { fs.read_sector(sec, &mut cache)?; cache_sec = sec; }
            Ok(cache[off])
        };
        let mut emit = |b: u8| -> Result<(), &'static str> {
            if out_len >= buf.len() { return Err("dst overflow"); }
            buf[out_len] = b;
            out_len += 1;
            Ok(())
        };
        crate::fs::arc_lzw::decompress_arc_z_stream(e.size as usize, &mut get, &mut emit)?;
    }
    Ok(out_len)
}


#[inline(never)]
fn do_getmsg_cmd(cmd: &str) {
    // GetMsg(mask, timeout_ms): blocking poll. Args: <mask> <timeout_ms>
    // Clears queue first for deterministic shell use (command-line keys are noise).
    let mut it = cmd.split_whitespace();
    let _ = it.next();
    let mask: u32 = it.next().and_then(|s| {
        if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) { u32::from_str_radix(h,16).ok() } else { s.parse().ok() }
    }).unwrap_or(0);
    let ms: u64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(1000);
    crate::msg::clear();
    let mut got = None;
    let mut spins: u64 = 0;
    let limit = ms.saturating_mul(4000);
    while spins < limit {
        crate::mouse::poll();
        if let Some(m) = crate::msg::pop_match(mask) { got = Some(m); break; }
        unsafe { core::arch::asm!("pause", options(nomem, nostack, preserves_flags)); }
        spins += 1;
    }
    match got {
        Some(m) => { crate::msg::emit(m); serial::puts("[MSG] getmsg=1 mask="); serial::put_hex(mask as u64); serial::puts("\r\n"); }
        None => { serial::puts("[MSG] getmsg=0 mask="); serial::put_hex(mask as u64); serial::puts(" timeout_ms="); serial::put_hex(ms); serial::puts("\r\n"); }
    }
}
fn exec(line: &str) {
    // Rust-only live pixel diagnostic: diag_loop <latency_ms> <skew_ms> <echo 0|1> <miss 0|1> <mx> <my>
    if line.starts_with("diag_loop ") {
        let mut it = line.split_whitespace();
        let _ = it.next();
        let latency_ms: u32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let skew_ms: i32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let is_echo = it.next().and_then(|s| s.parse::<u8>().ok()).unwrap_or(0) != 0;
        let is_miss = it.next().and_then(|s| s.parse::<u8>().ok()).unwrap_or(0) != 0;
        let mx: i32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(-1);
        let my: i32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(-1);
        crate::time_diag::record_and_paint(latency_ms, skew_ms, is_echo, is_miss, mx, my);
        return;
    }
    // Single-key table controls while the poker body is on. Long forms
    // (`poker hold 3`, `poker gamble red`) keep working.
    if line.len() == 1 && crate::creature::body() & crate::creature::BODY_POKER != 0 {
        poker_key_command(line.as_bytes()[0]);
        return;
    }
    // Quiet sensory scratch update (no JIT hex/ret spam on background ticks).
    if let Some(rest) = line.strip_prefix(",scratch ") {
        let mut parts = rest.split_whitespace();
        while let (Some(is), Some(vs)) = (parts.next(), parts.next()) {
            if let (Ok(i), Ok(v)) = (is.parse::<i64>(), vs.parse::<i64>()) {
                if i >= 0 && i < 8 { crate::jit::scratch_set_quiet(i as usize, v); }
            }
        }
        return;
    }
    if line == "scrolltest" || line.starts_with("scrolltest ") {
        let n: usize = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
        let n = n.min(200);
        let mut i = 0usize;
        while i < n {
            console::puts("LINE ");
            puts_usize(i);
            console::puts("\n");
            i += 1;
        }
        let (off, stored) = console::scrollback_info();
        serial::puts("[SCROLL] cmd=test built="); serial::put_hex(n as u64);
        serial::puts(" stored="); serial::put_hex(stored as u64);
        serial::puts(" offset="); serial::put_hex(off as u64); serial::puts("\r\n");
        return;
    }
    if line == "scroll up" || line.starts_with("scroll up ") {
        let n: i32 = line.split_whitespace().nth(2).and_then(|s| s.parse().ok()).unwrap_or(10);
        console::scrollback(n);
        let (off, stored) = console::scrollback_info();
        serial::puts("[SCROLL] cmd=up offset="); serial::put_hex(off as u64);
        serial::puts(" stored="); serial::put_hex(stored as u64); serial::puts("\r\n");
        return;
    }
    if line == "scroll down" || line.starts_with("scroll down ") {
        let n: i32 = line.split_whitespace().nth(2).and_then(|s| s.parse().ok()).unwrap_or(10);
        console::scrollback(-n);
        let (off, stored) = console::scrollback_info();
        serial::puts("[SCROLL] cmd=down offset="); serial::put_hex(off as u64);
        serial::puts(" stored="); serial::put_hex(stored as u64); serial::puts("\r\n");
        return;
    }
    if line == "scroll top" {
        console::scrollback(9999);
        let (off, stored) = console::scrollback_info();
        serial::puts("[SCROLL] cmd=top offset="); serial::put_hex(off as u64);
        serial::puts(" stored="); serial::put_hex(stored as u64); serial::puts("\r\n");
        return;
    }
    if line == "scratchshow" {
        serial::puts("[SCRATCH]");
        let mut i = 0usize;
        while i < 8 {
            serial::puts(" ");
            serial::puts(itoa_small(crate::jit::scratch_get(i)));
            i += 1;
        }
        serial::puts("\r\n");
        return;
    }
    if let Some(rest) = line.strip_prefix("sprite iso ") {
        let mut it = rest.split_whitespace();
        let path: &str = it.next().unwrap_or("");
        let bin: u32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(1);
        if path.is_empty() {
            console::puts("usage: sprite iso <path> [bin]\n");
            return;
        }
        let buf: &mut [u8; 32768] = unsafe { &mut *(&raw mut SPRITE_FILE_BUF) };
        match read_iso_file(path, buf) {
            Ok(n) => {
                let data = &buf[..n];
                match crate::gr::sprite::doc_bin(data, bin) {
                    Some(elems) => {
                        crate::hooks::clear_frame();
                        console::clear_canvas();
                        let r = crate::gr::sprite::sprite3(elems, 16, 16);
                        let b = crate::gr::sprite::bounds(elems, 16, 16);
                        serial::puts("[SPRITE] iso path="); serial::puts(path);
                        serial::puts(" bin="); serial::put_hex(bin as u64);
                        serial::puts(" elements="); serial::put_hex(r.elements as u64);
                        serial::puts(" unsupported="); serial::put_hex(r.unsupported as u64);
                        serial::puts(" bytes="); serial::put_hex(r.bytes_advanced as u64);
                        if let Some((x0,y0,x1,y1)) = b {
                            serial::puts(" box="); serial::put_hex(x0 as u64); serial::puts(",");
                            serial::put_hex(y0 as u64); serial::puts(",");
                            serial::put_hex(x1 as u64); serial::puts(",");
                            serial::put_hex(y1 as u64);
                            serial::puts(" crc32=0x"); serial::put_hex(crate::gr::sprite::crc_box(x0,y0,x1,y1) as u64);
                        }
                        serial::puts("\r\n");
                        console::puts("sprite iso rendered\n");
                    }
                    None => {
                        serial::puts("[SPRITE] iso_err bin_not_found path="); serial::puts(path);
                        serial::puts(" bin="); serial::put_hex(bin as u64); serial::puts("\r\n");
                    }
                }
            }
            Err(err) => {
                serial::puts("[SPRITE] iso_err "); serial::puts(err);
                serial::puts(" path="); serial::puts(path); serial::puts("\r\n");
            }
        }
        return;
    }
    slogln!("cmd: {}", line);
    match line {
        "" => {}
        "help" => {
            console::puts("Commands: help games clear about color demo varoom flapbat maze blocks pong tictactoe afteregypt doodle inspect say cube jit patch presets reset run reboot snd godsong nosnd drives\n");
            console::puts("  save <name> <code>       - learn a named command (8 slots)\n");
            console::puts("  save frame <name> <code> - learn a named frame hook\n");
            console::puts("  ls / exec <name> / frame <name> / evolve [steps]\n");
            console::puts("  jit <code>         - compile+run HolyRust\n");
            console::puts("  patch frame <code> - hot-patch ON_FRAME hook\n");
            console::puts("  patch cmd <code>   - hot-patch custom cmd\n");
            console::puts("  presets            - list presets\n");
            console::puts("  reset              - clear hooks/canvas\n");
            console::puts("  run [n]            - call custom cmd\n");
            console::puts("  doc <path>         - render a .DD/.DD.Z file from the RedSea ISO\n");
            console::puts("  dir <path>         - list one RedSea directory\n");
            console::puts("  tree [path]        - recursive filesystem tree (depth 5, 300 lines)\n");
            console::puts("  sprite [demo|src]  - render authentic CSprite demo; src reads GrSpritePlot.HC.Z from ISO\n");
            console::puts("  creature on|off|status | creature set kind=face|tunnel|reef|mandala|poker hue=1..15 mood=calm|curious|alert|drowsy\n");
            console::puts("  poker [deal|draw|cash|next] hold 1-5 | bet up|down|max | gamble red|black | smart on|off\n");
            console::puts("  games              - list playable games and their controls\n");
        }
        "games" => {
            serial::puts("[GAMES] list: pong blocks varoom flapbat maze tictactoe afteregypt doodle cube\r\n");
            console::puts("PLAYABLE GAMES (in this QEMU window; press q to return to holy>)\n");
            console::puts("  pong       w/s left paddle, i/k right paddle\n");
            console::puts("  blocks     a/d move, s drop  (DIAMOND DROP)\n");
            console::puts("  varoom     a/d steer, w/s speed  (JIT road racer)\n");
            console::puts("  flapbat    w or space to flap\n");
            console::puts("  maze       w/s move, a/d turn, q quit\n");
            console::puts("  tictactoe  keys 1..9 place X, n new game\n");
            console::puts("  doodle     view-only render\n");
            console::puts("  cube       3d spinning wireframe preset\n");
        }
        "demo" => { crate::jit::demo(); }
        "varoom" => { crate::varoom::varoom_loop(); }
        "flapbat" => { crate::flapbat::flapbat_loop(); }
        "doodle" => { crate::doodle::doodle_run(); }
        "maze" => { crate::presets::maze_loop(); }
        "blocks" => { crate::blockdrop::blockdrop_loop(); }
        "pong" => { crate::pong::pong_loop(); }
        "pong fly" => { crate::pong::pong_loop_fly(); }
        "tictactoe" | "ttt" => { crate::tictactoe::tictactoe_loop(); }
        "cycles" => { crate::cycles::cycles_loop(2); }
        "cycles crc" => { crate::cycles::cycles_crc(); }
        cmd if cmd.starts_with("cycles bots ") => {
            let n = cmd["cycles bots ".len()..].trim().parse::<usize>().unwrap_or(2).min(3);
            crate::cycles::cycles_loop(n);
        }
        cmd if cmd.starts_with("rewind ") => {
            let n = cmd["rewind ".len()..].trim().parse::<usize>().unwrap_or(0);
            if !crate::cycles::rewind(n) { console::puts("rewind: no such snapshot\n"); }
        }
        cmd if cmd.starts_with("replay ") => { crate::replay::cmd(cmd); }
        "tinyllm" => { crate::tinyllm::info(); }
        cmd if cmd == "think" || cmd.starts_with("think ") => {
            let p = if cmd.len() > 5 { cmd[6..].trim() } else { "" };
            crate::tinyllm::think(p);
        }
        cmd if cmd == "llm" || cmd.starts_with("llm ") => { crate::llm::run(cmd); }
        cmd if cmd.starts_with("god ") => { crate::afteregypt::god_command(cmd); }
        "afteregypt" | "horeb" | "god" => { crate::afteregypt::afteregypt_loop(); }
        "sprite" | "sprite demo" => {
            crate::hooks::clear_frame();
            console::clear_canvas();
            let r = crate::gr::sprite::demo_at(20, 40);
            serial::puts("[SPRITE] demo ok elements="); serial::put_hex(r.elements as u64);
            serial::puts(" unsupported="); serial::put_hex(r.unsupported as u64);
            serial::puts("\r\n");
            console::puts("sprite demo rendered (authentic CSprite stream)\n");
        }
        "sprite src" => {
            let mut ata = crate::drivers::ata::Ata::new();
            match crate::fs::redsea::RedSeaFs::open(&mut ata, 88) {
                Ok(mut fs) => {
                    let path = "Adam/Gr/GrSpritePlot.HC.Z";
                    let mut dir_clus = fs.root_clus;
                    let mut e = crate::fs::redsea::DirEntry { attr:0, name:[0;crate::fs::redsea::CDIR_FILENAME_LEN], clus:0, size:0 };
                    let mut path_err: Option<&'static str> = None;
                    let mut parts = path.split('/').filter(|p| !p.is_empty()).peekable();
                    while let Some(part) = parts.next() {
                        let last = parts.peek().is_none();
                        match fs.find(dir_clus, part, &mut e) {
                            Ok(true) => { if !last { if !e.is_dir() { path_err = Some("not_dir"); break; } dir_clus = e.clus; } }
                            Ok(false) => { path_err = Some("not_found"); break; }
                            Err(err) => { path_err = Some(err); break; }
                        }
                    }
                    if let Some(err) = path_err {
                        serial::puts("[SPRITE] src_err "); serial::puts(err); serial::puts("\r\n");
                    } else {
                        serial::puts("[SPRITE] src_iso path=/Adam/Gr/GrSpritePlot.HC.Z clus="); serial::put_hex(e.clus);
                        serial::puts(" size="); serial::put_hex(e.size);
                        serial::puts(" attr="); serial::put_hex(e.attr as u64); serial::puts("\r\n");
                        console::puts("GrSpritePlot.HC.Z found on ISO (see COM1 for clus/size)\n");
                    }
                }
                Err(err) => { serial::puts("[SPRITE] src_open_err "); serial::puts(err); serial::puts("\r\n"); }
            }
        }
        "inspect" => { crate::telemetry::print_inspect(); }
        cmd if cmd == "doc" || cmd == "doldoc" || cmd.starts_with("doc ") || cmd.starts_with("doldoc ") => {
            let path = line.strip_prefix("doc").or_else(|| line.strip_prefix("doldoc")).unwrap_or("").trim();
            if path.is_empty() {
                crate::hooks::clear_frame();
                crate::doldoc::render_doldoc(crate::doldoc::REDSEA_DD_SAMPLE);
                console::puts("rendered Doc/RedSea.DD to left canvas\n");
                serial::puts("[DOLDOC] render_ok doc=RedSea.DD\r\n");
            } else {
                const DOC_MAX_BYTES: usize = 8192;
                let trimmed = path.strip_prefix('/').unwrap_or(path);
                let mut ata = crate::drivers::ata::Ata::new();
                match crate::fs::redsea::RedSeaFs::open(&mut ata, 88) {
                    Ok(mut fs) => {
                        let mut dir_clus = fs.root_clus;
                        let mut e = crate::fs::redsea::DirEntry {
                            attr: 0,
                            name: [0; crate::fs::redsea::CDIR_FILENAME_LEN],
                            clus: 0,
                            size: 0,
                        };
                        let mut path_err: Option<&'static str> = None;
                        let mut parts = trimmed.split('/').filter(|s| !s.is_empty()).peekable();
                        while let Some(part) = parts.next() {
                            if parts.peek().is_none() {
                                // Last component: the target file (not a directory).
                                match fs.find(dir_clus, part, &mut e) {
                                    Ok(true) => { /* found file entry in `e` */ }
                                    Ok(false) => { path_err = Some("not_found"); break; }
                                    Err(err) => { path_err = Some(err); break; }
                                }
                            } else {
                                // Intermediate component: must be a directory.
                                match fs.find(dir_clus, part, &mut e) {
                                    Ok(true) => {
                                        if !e.is_dir() { path_err = Some("path component not directory"); break; }
                                        if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { path_err = Some("path component deleted"); break; }
                                        dir_clus = e.clus;
                                    }
                                    Ok(false) => { path_err = Some("not_found"); break; }
                                    Err(err) => { path_err = Some(err); break; }
                                }
                            }
                        }
                        if let Some(err) = path_err {
                            serial::puts("[DOLDOC] doc_err "); serial::puts(err);
                            serial::puts(" path="); serial::puts(path); serial::puts("\r\n");
                        } else if e.is_dir() || e.size == 0 {
                            serial::puts("[DOLDOC] doc_err not_a_file path="); serial::puts(path); serial::puts("\r\n");
                        } else {
                            let is_z = e.attr & crate::fs::redsea::RS_ATTR_COMPRESSED != 0 || path.ends_with(".Z");
                            if is_z {
                                let mut zbuf = [0u8; DOC_MAX_BYTES];
                                // Read 17-byte header into `hdr` using a scoped sector-cache closure.
                                let mut hdr = [0u8; 17];
                                let mut hdr_err: Option<&'static str> = None;
                                {
                                    let mut cache = [0u8; 512];
                                    let mut cache_sec: u64 = u64::MAX;
                                    let mut get = |idx: usize| -> Result<u8, &'static str> {
                                        if idx as u64 >= e.size { return Err("compressed read past end"); }
                                        let sec = e.clus + (idx as u64 / 512);
                                        let off = idx % 512;
                                        if sec != cache_sec {
                                            if let Err(err) = fs.read_sector(sec, &mut cache) {
                                                hdr_err = Some(err);
                                                return Err(err);
                                            }
                                            cache_sec = sec;
                                        }
                                        Ok(cache[off])
                                    };
                                    let mut hi = 0usize;
                                    while hi < 17 {
                                        match get(hi) { Ok(b) => { hdr[hi] = b; hi += 1; } Err(err) => { hdr_err = Some(err); break; } }
                                    }
                                }
                                if let Some(err) = hdr_err {
                                    serial::puts("[DOLDOC] doc_err z_read="); serial::puts(err); serial::puts(" path="); serial::puts(path); serial::puts("\r\n");
                                } else {
                                    let expanded_size = u64::from_le_bytes([hdr[8],hdr[9],hdr[10],hdr[11],hdr[12],hdr[13],hdr[14],hdr[15]]);
                                    if expanded_size > DOC_MAX_BYTES as u64 {
                                        serial::puts("[DOLDOC] doc_err z_too_large expanded_size="); serial::put_hex(expanded_size);
                                        serial::puts(" max="); serial::put_hex(DOC_MAX_BYTES as u64); serial::puts(" path="); serial::puts(path); serial::puts("\r\n");
                                    } else {
                                        // Decompression with a fresh sector-cache closure (previous borrow ended).
                                        let mut cache = [0u8; 512];
                                        let mut cache_sec: u64 = u64::MAX;
                                        let mut get = |idx: usize| -> Result<u8, &'static str> {
                                            if idx as u64 >= e.size { return Err("compressed read past end"); }
                                            let sec = e.clus + (idx as u64 / 512);
                                            let off = idx % 512;
                                            if sec != cache_sec {
                                                if let Err(err) = fs.read_sector(sec, &mut cache) {
                                                    return Err(err);
                                                }
                                                cache_sec = sec;
                                            }
                                            Ok(cache[off])
                                        };
                                        let mut out_len = 0usize;
                                        let mut emit = |b: u8| -> Result<(), &'static str> {
                                            if out_len >= DOC_MAX_BYTES { return Err("doc dst overflow"); }
                                            zbuf[out_len] = b;
                                            out_len += 1;
                                            Ok(())
                                        };
                                        match crate::fs::arc_lzw::decompress_arc_z_stream(e.size as usize, &mut get, &mut emit) {
                                            Ok(n) if n as usize == expanded_size as usize => {
                                                serial::puts("[DOLDOC] doc_begin path="); serial::puts(path);
                                                serial::puts(" expanded="); serial::put_hex(expanded_size);
                                                serial::puts(" bytes="); serial::put_hex(n as u64); serial::puts("\r\n");
                                                let doc_str = core::str::from_utf8(&zbuf[..out_len]).unwrap_or("");
                                                crate::hooks::clear_frame();
                                                crate::doldoc::render_doldoc(doc_str);
                                                serial::puts("[DOLDOC] doc_ok path="); serial::puts(path); serial::puts(" bytes="); serial::put_hex(n as u64); serial::puts("\r\n");
                                            }
                                            Ok(n) => { serial::puts("[DOLDOC] doc_err z_short_output bytes="); serial::put_hex(n as u64); serial::puts(" expanded="); serial::put_hex(expanded_size); serial::puts(" path="); serial::puts(path); serial::puts("\r\n"); }
                                            Err(err) => { serial::puts("[DOLDOC] doc_err z_decompress="); serial::puts(err); serial::puts(" path="); serial::puts(path); serial::puts("\r\n"); }
                                        }
                                    }
                                }
                            } else {
                                let mut buf = [0u8; DOC_MAX_BYTES];
                                match fs.read_raw(e.clus, e.size, &mut buf) {
                                    Ok(n) if n == e.size as usize => {
                                        serial::puts("[DOLDOC] doc_begin path="); serial::puts(path);
                                        serial::puts(" size="); serial::put_hex(e.size);
                                        serial::puts(" bytes="); serial::put_hex(n as u64); serial::puts("\r\n");
                                        let doc_str = core::str::from_utf8(&buf[..n]).unwrap_or("");
                                        crate::hooks::clear_frame();
                                        crate::doldoc::render_doldoc(doc_str);
                                        serial::puts("[DOLDOC] doc_ok path="); serial::puts(path); serial::puts(" bytes="); serial::put_hex(n as u64); serial::puts("\r\n");
                                    }
                                    Ok(n) => { serial::puts("[DOLDOC] doc_err short_read bytes="); serial::put_hex(n as u64); serial::puts(" size="); serial::put_hex(e.size); serial::puts(" path="); serial::puts(path); serial::puts("\r\n"); }
                                    Err(err) => { serial::puts("[DOLDOC] doc_err read="); serial::puts(err); serial::puts(" path="); serial::puts(path); serial::puts("\r\n"); }
                                }
                            }
                        }
                    }
                    Err(err) => { serial::puts("[DOLDOC] doc_err open="); serial::puts(err); serial::puts("\r\n"); }
                }
            }
        }
        // Phase 1 Step 3: single-sector read from QEMU second IDE drive (slave 0xF0).
        // `atapeek <lba>` prints 16 bytes hex on serial. No silent; no `.Z`; no `dir`/`type`.
        // Gate examples (host xxd): sector16 -> `01 43 44 30 30 31` ("CD001"); sector22 -> `00 00 00 88`.
        cmd if cmd == "atapeek" || cmd.starts_with("atapeek ") => {
            let lba: u32 = cmd.strip_prefix("atapeek").unwrap_or("").trim().parse().unwrap_or(16);
            let mut buf = [0u8; crate::drivers::ata::SECTOR_SIZE];
            let mut ata = crate::drivers::ata::Ata::new();
            match ata.read_sectors_slave(lba, 1, &mut buf) {
                Ok(()) => {
                    serial::puts("[ATAPEEK] lba="); serial::put_hex(lba as u64);
                    serial::puts(" sector="); serial::put_hex(lba as u64 * crate::drivers::ata::SECTOR_SIZE as u64);
                    serial::puts(" slave=0xF0 first16=");
                    let mut i = 0usize;
                    while i < 16 {
                        serial::put_hex(buf[i] as u64); // full 0x.. not raw hex; keep no silent
                        if i + 1 < 16 { serial::puts(" "); }
                        i += 1;
                    }
                    // compact raw hex form too (one byte each) for exact xxd comparison
                    serial::puts(" raw=");
                    let hexdig = b"0123456789abcdef";
                    i = 0;
                    while i < 16 {
                        let b = buf[i];
                        serial::put_byte(hexdig[(b >> 4) as usize]);
                        serial::put_byte(hexdig[(b & 0xF) as usize]);
                        if i + 1 < 16 { serial::puts(" "); }
                        i += 1;
                    }
                    serial::puts("\r\n");
                    console::puts("atapeek ok (see COM1)\n");
                }
                Err(e) => { serial::puts("[ATAPEEK] error "); serial::puts(e); serial::puts("\r\n"); }
            }
        }
        // Phase 1 Step 4: RedSea boot-record read via kernel ATA -> BlockDevice -> parse_boot.
        // `redsea` prints drv_offset/root_clus/bitmap_sects from the boot sector at LBA 88 (0xB000).
        "redsea" => {
            let mut ata = crate::drivers::ata::Ata::new();
            let mut sec = [0u8; crate::fs::redsea::BLK_SIZE];
            match ata.read_sector(88, &mut sec) {
                Ok(()) => {
                    serial::puts("[REDSEA] dump=");
                    let hexdig = b"0123456789abcdef";
                    let mut i = 0usize;
                    while i < crate::fs::redsea::BLK_SIZE {
                        let b = sec[i];
                        serial::put_byte(hexdig[(b >> 4) as usize]);
                        serial::put_byte(hexdig[(b & 0xF) as usize]);
                        if i + 1 < crate::fs::redsea::BLK_SIZE { serial::puts(" "); }
                        i += 1;
                    }
                    serial::puts("\r\n");
                    match crate::fs::redsea::parse_boot(&sec) {
                        Ok(b) => {
                            serial::puts("[REDSEA] boot_ok drv_offset="); serial::put_hex(b.drv_offset as u64);
                            serial::puts(" sects="); serial::put_hex(b.sects as u64);
                            serial::puts(" root_clus="); serial::put_hex(b.root_clus as u64);
                            serial::puts(" bitmap_sects="); serial::put_hex(b.bitmap_sects as u64);
                            serial::puts("\r\n");
                            console::puts("redsea boot ok (see COM1)\n");
                        }
                        Err(e) => { serial::puts("[REDSEA] parse_err "); serial::puts(e); serial::puts("\r\n"); }
                    }
                }
                Err(e) => { serial::puts("[REDSEA] read_err "); serial::puts(e); serial::puts("\r\n"); }
            }
        }
        "gr" => {
            crate::hooks::clear_frame();
            crate::console::clear_canvas();
            let dc = crate::gr::CDC::default();
            // M4 verified primitives: line + circle + ellipse
            crate::gr::gr_line(&dc, 20, 20, 200, 200, 11); // Cyan diagonal
            crate::gr::gr_line(&dc, 200, 20, 20, 200, 14); // Yellow anti-diagonal
            crate::gr::gr_circle(&dc, 400, 200, 80, 10);   // Light green circle
            crate::gr::gr_ellipse(&dc, 600, 200, 100, 50, 12); // Light red ellipse
            // M4 flood fill demonstration on a bounded rectangle
            crate::gr::gr_line(&dc, 250, 320, 350, 320, 14);
            crate::gr::gr_line(&dc, 250, 400, 350, 400, 14);
            crate::gr::gr_line(&dc, 250, 320, 250, 400, 14);
            crate::gr::gr_line(&dc, 350, 320, 350, 400, 14);
            // DEBUG peek values at seed + border + outside BEFORE fill
            let px_seed = crate::console::peek(300, 360);
            let px_border = crate::console::peek(250, 360); // on border line x=250
            let px_outside = crate::console::peek(10, 10);
            let fmt = match crate::console::fmt() { Some(bootloader_api::info::PixelFormat::Rgb)=>"Rgb", Some(bootloader_api::info::PixelFormat::Bgr)=>"Bgr", Some(bootloader_api::info::PixelFormat::U8)=>"U8", Some(_)=>"other", None=>"none" };
            serial::puts("[GR-PEEK] seed="); serial::put_hex(px_seed as u64);
            serial::puts(" border="); serial::put_hex(px_border as u64);
            serial::puts(" outside="); serial::put_hex(px_outside as u64);
            serial::puts(" fmt="); serial::puts(fmt); serial::puts("\r\n");
            crate::gr::gr_flood_fill(&dc, 300, 360, 10, 14); // flood interior with LIGHT_GREEN
            console::puts("drawn line+circle+ellipse+flood-rect via gr_line/gr_circle/gr_ellipse/gr_flood_fill\n");
            serial::puts("[GR] test_lines_ok line=1 circle=1 ellipse=1 flood=1\r\n");
        }
        "gr3d" => {
            crate::hooks::clear_frame();
            console::clear_canvas();
            let dc = crate::gr::CDC::default();
            // 8 cube vertices, fixed-point Q16.16 scale. Deterministic angle.
            const V: [(i32,i32,i32);8] = [(-60,-60,-60),(60,-60,-60),(60,60,-60),(-60,60,-60),(-60,-60,60),(60,-60,60),(60,60,60),(-60,60,60)];
            const E: [(usize,usize);12] = [(0,1),(1,2),(2,3),(3,0),(4,5),(5,6),(6,7),(7,4),(0,4),(1,5),(2,6),(3,7)];
            let angle: i64 = 51471; // pi/4 in Q16.16
            let s = crate::gr::sin_q24(angle);
            let c = crate::gr::cos_q24_terry(angle);
            let mut pxs = [0i32;8];
            let mut pys = [0i32;8];
            let mut i = 0usize;
            let mut crc: u32 = 0;
            while i < 8 {
                let (x,y,z) = V[i];
                // rotate around Y: x'=x*c + z*s, z'=-x*s + z*c  (Q24)
                let xr = ((x as i64 * c) + (z as i64 * s)) >> 24;
                let zr = ((-(x as i64) * s) + (z as i64 * c)) >> 24;
                let dist = 220i64;
                let denom = zr + dist;
                let denom = if denom == 0 { 1 } else { denom };
                let sx = (xr * 160 / denom) as i32 + 320;
                let sy = ((y as i64) * 160 / denom) as i32 + 240;
                pxs[i]=sx; pys[i]=sy;
                // simple deterministic CRC accumulation
                crc = crc.wrapping_mul(131).wrapping_add((sx as u32) ^ ((sy as u32) << 16));
                i += 1;
            }
            let mut e = 0usize;
            while e < 12 {
                let (a,b) = E[e];
                crate::gr::gr_line(&dc, pxs[a], pys[a], pxs[b], pys[b], 11);
                e += 1;
            }
            serial::puts("[GR3D] verts=8 edges=12 angle_q16="); serial::put_hex(angle as u64);
            serial::puts(" crc="); serial::put_hex(crc as u64);
            serial::puts("\r\n");
            console::puts("gr3d wireframe cube\n");
        }
        "trigtest" => {
            // Deterministic integer trig receipts (Q24 sin/cos from gr::sin_q24/cos_q24_terry).
            let angles: [(i64, &str); 5] = [(0,"0"),(34281,"pi6"),(51471,"pi4"),(68621,"pi3"),(102943,"pi2")];
            let mut i = 0usize;
            let mut crc: u32 = 0;
            while i < 5 {
                let (a, name) = angles[i];
                let s = crate::gr::sin_q24(a);
                let c = crate::gr::cos_q24_terry(a);
                serial::puts("[TRIG] name="); serial::puts(name);
                serial::puts(" angle_q16="); serial::put_hex(a as u64);
                serial::puts(" sin_q24="); serial::put_hex(s as u64);
                serial::puts(" cos_q24="); serial::put_hex(c as u64);
                serial::puts("\r\n");
                crc = crc.wrapping_mul(131).wrapping_add((s as u32) ^ ((c as u32).rotate_left(16)));
                i += 1;
            }
            serial::puts("[TRIG] done crc="); serial::put_hex(crc as u64); serial::puts("\r\n");
            console::puts("trigtest ok\n");
        }
        "presets" => { console::puts("presets: plasma cube varoom flapbat maze blocks pong doodle tictactoe\n"); }
        cmd if cmd.starts_with("say ") => {
            let msg = cmd[4..].trim();
            // Stop any rotating frame hook so the reply stays on the canvas.
            crate::fly::erase_footprint();
            crate::stigmergy::set_reply_active(true);
            crate::hooks::clear_frame();
            crate::console::clear_banner();
            crate::console::draw_text(24, crate::console::TEXT_BAND_Y0, "RING-0 REPLY:", crate::console::LIGHT_CYAN);
            // Wrap to the full canvas width. No allocation.
            // CELL_W_PX = 8 * GLYPH_SCALE = 16 px per char; reserve 24 px margin.
            let max_chars = (crate::console::canvas_width().saturating_sub(24 + 8)) / crate::console::CELL_W_PX;
            let max_chars = if max_chars < 8 { 8 } else { max_chars };
            let mut row_y = crate::console::TEXT_BAND_Y0 + 32;
            let mut start = 0usize;
            while start < msg.len() && row_y + 16 <= crate::console::TEXT_BAND_Y1 {
                // Find the byte end of at most max_chars chars.
                let mut end = start;
                let mut count = 0usize;
                for (off, ch) in msg[start..].char_indices() {
                    if count >= max_chars { break; }
                    end = start + off + ch.len_utf8();
                    count += 1;
                }
                // Prefer breaking on a space inside the window.
                let mut break_at = end;
                if end < msg.len() {
                    if let Some(sp) = msg[start..end].rfind(' ') {
                        if sp > start { break_at = start + sp; }
                    }
                }
                let slice = msg[start..break_at].trim();
                if !slice.is_empty() {
                    crate::console::draw_text(24, row_y, slice, crate::console::YELLOW);
                }
                row_y += crate::console::LINE_PITCH_PX;
                start = break_at;
                while start < msg.len() && msg.as_bytes()[start] == b' ' { start += 1; }
                if break_at == start { start += 1; } // safety against infinite loop
            }
            // Record the footprint (clamped to the text band) so draw-text
            // ops cannot land on this text while the banner is up.
            crate::console::note_banner(row_y);
            console::puts(msg);
            console::puts("\n");
            serial::puts("[SAY] ");
            serial::puts(msg);
            serial::puts("\r\n");
        }
        "cube" | "presets cube" | "3d" => {
            crate::hooks::set_frame(crate::presets::cube_frame as *const ());
            crate::console::clear_canvas();
            console::puts("cube preset active\n");
            serial::puts("[HOOK] cube_preset\r\n");
        }
        "oracle" => { crate::llama::oracle("GOD SAYS "); }
        cmd if cmd.starts_with("oracle ") => { crate::llama::oracle(&cmd[7..]); }
        "godsong" => { crate::audio::godsong(); console::puts("godsong played\n"); }
        "nosnd" | "silence" => { crate::audio::nosnd(); serial::puts("[SND] off\r\n"); console::puts("sound off\n"); }
        cmd if cmd == "snd" || cmd.starts_with("snd ") => {
            let mut it = cmd.split_whitespace();
            it.next();
            let a = it.next().unwrap_or("");
            if a == "off" || a == "0" {
                crate::audio::nosnd();
                serial::puts("[SND] off\r\n");
                console::puts("sound off\n");
            } else {
                let hz: u32 = a.parse().unwrap_or(440);
                let ms: u32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(200);
                crate::audio::beep(hz, ms);
                console::puts("snd ok\n");
            }
        }
        "drives" | "drive" | "drive status" => {
            crate::homeostasis::emit_state("status");
            let d = crate::homeostasis::snapshot();
            console::puts("drives: energy="); puts_usize(d.energy as usize);
            console::puts(" safety="); puts_usize(d.safety as usize);
            console::puts(" curiosity="); puts_usize(d.curiosity as usize);
            console::puts("\n");
        }
        "mouse" | "mousepos" => {
            let (x,y,b) = crate::mouse::pos();
            serial::puts("[MOUSE] pos x="); serial::put_hex(x as u64);
            serial::puts(" y="); serial::put_hex(y as u64);
            serial::puts(" buttons="); serial::put_hex(b as u64);
            serial::puts("\r\n");
            console::puts("mouse pos\n");
        }
        "msgclear" => { crate::msg::clear(); serial::puts("[MSG] clear\r\n"); console::puts("msg clear\n"); }
        "msglen" => { let n = crate::msg::len(); serial::puts("[MSG] len="); serial::put_hex(n as u64); serial::puts("\r\n"); console::puts("msg len\n"); }
        "msgscan" => {
            let mut n = 0u32;
            while let Some(m) = crate::msg::pop() { crate::msg::emit(m); n += 1; if n > 64 { break; } }
            serial::puts("[MSG] scan_done n="); serial::put_hex(n as u64); serial::puts("\r\n");
            console::puts("msg scan\n");
        }
        "msgpop" => {
            if let Some(m) = crate::msg::pop() { crate::msg::emit(m); serial::puts("[MSG] pop=1\r\n"); }
            else { serial::puts("[MSG] pop=0\r\n"); }
        }
        "doldoclk" => {
            let doc = "$LK,\"Demo\",A=\"FI:Demo\"$\n";
            crate::doldoc::render_doldoc(doc);
            let n = crate::doldoc::lk_hit_count();
            serial::puts("[DOLDOC] lk_hits="); serial::put_hex(n as u64); serial::puts("\r\n");
            console::puts("doldoclk ok\n");
        }
        cmd if cmd.starts_with("lkclick ") => {
            let mut it = cmd.split_whitespace();
            let _ = it.next();
            let x: i32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(-1);
            let y: i32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(-1);
            if let Some((tag, aux)) = crate::doldoc::lk_hit_test(x, y) {
                serial::puts("[DOLDOC] lk_click hit=1 tag=");
                serial::puts(core::str::from_utf8(tag).unwrap_or("?"));
                serial::puts(" aux=");
                serial::puts(core::str::from_utf8(aux).unwrap_or("?"));
                serial::puts("\r\n");
            } else {
                serial::puts("[DOLDOC] lk_click hit=0 x="); serial::put_hex(x as u64);
                serial::puts(" y="); serial::put_hex(y as u64); serial::puts("\r\n");
            }
        }
        cmd if cmd.starts_with("scanmsg") => {
            // ScanMsg(mask): non-blocking, removes first matching (mask 0=any). Args: [mask]
            let mask: u32 = cmd.split_whitespace().nth(1).and_then(|s| {
                if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) { u32::from_str_radix(h,16).ok() } else { s.parse().ok() }
            }).unwrap_or(0);
            if let Some(m) = crate::msg::pop_match(mask) {
                crate::msg::emit(m);
                serial::puts("[MSG] scanmsg=1 mask="); serial::put_hex(mask as u64); serial::puts("\r\n");
            } else {
                serial::puts("[MSG] scanmsg=0 mask="); serial::put_hex(mask as u64); serial::puts("\r\n");
            }
        }
        cmd if cmd.starts_with("getmsg") => { do_getmsg_cmd(cmd); }
        cmd if cmd.starts_with("msgget ") => {
            let ms: u64 = cmd.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(500);
            crate::msg::clear(); // drop command-typing keys for deterministic wait
            let mut got = None;
            let mut spins: u64 = 0;
            let limit = ms.saturating_mul(4000);
            while spins < limit {
                crate::mouse::poll();
                if let Some(m) = crate::msg::pop() { got = Some(m); break; }
                unsafe { core::arch::asm!("pause", options(nomem, nostack, preserves_flags)); }
                spins += 1;
            }
            match got {
                Some(m) => { crate::msg::emit(m); serial::puts("[MSG] get=1\r\n"); }
                None => { serial::puts("[MSG] get=0 timeout_ms="); serial::put_hex(ms); serial::puts("\r\n"); }
            }
        }
        "drive reset" => { crate::homeostasis::reset(); console::puts("drives reset\n"); }
        cmd if cmd.starts_with("drive feed ") => {
            let n: i32 = cmd.split_whitespace().nth(2).and_then(|s| s.parse().ok()).unwrap_or(100);
            crate::homeostasis::feed(n);
            console::puts("drive feed ok\n");
        }
        cmd if cmd.starts_with("drive reassure ") => {
            let n: i32 = cmd.split_whitespace().nth(2).and_then(|s| s.parse().ok()).unwrap_or(100);
            crate::homeostasis::reassure(n);
            console::puts("drive reassure ok\n");
        }
        cmd if cmd.starts_with("drive explore ") => {
            let n: i32 = cmd.split_whitespace().nth(2).and_then(|s| s.parse().ok()).unwrap_or(100);
            crate::homeostasis::explore(n);
            console::puts("drive explore ok\n");
        }
        cmd if cmd.starts_with("drive poke ") => {
            let mut it = cmd.split_whitespace();
            it.next(); it.next();
            let name = it.next().unwrap_or("");
            let val: i32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            if crate::homeostasis::poke(name, val) { console::puts("drive poke ok\n"); }
            else { console::puts("drive poke err\n"); }
        }
        cmd if cmd.starts_with("drive tick ") => {
            let n: u32 = cmd.split_whitespace().nth(2).and_then(|s| s.parse().ok()).unwrap_or(1);
            crate::homeostasis::tick_n(n);
            console::puts("drive tick ok\n");
        }
        cmd if cmd.starts_with("evolve") => {
            if crate::homeostasis::low_energy() {
                crate::homeostasis::emit_state("evolve_blocked");
                serial::puts("[HOMEOSTASIS] low_energy block=evolve\r\n");
                console::puts("evolve blocked: low energy\n");
            } else {
                let steps = cmd.split_whitespace().nth(1).and_then(|n| parse_i64(n)).unwrap_or(1).clamp(1,4);
                evolve(steps as usize);
            }
        }
        "reset" | "unpatch" => {
            crate::hooks::reset_all();
            crate::recovery::clear();
            crate::console::clear_canvas();
            console::puts("hooks reset\n");
            serial::puts("[HOOK] reset\r\n");
        }
        "faultprobe" => {
            let b = crate::recovery::read_all();
            serial::puts("[FAULTPROBE] vector="); serial::put_hex(b[3] as u64);
            serial::puts(" state="); serial::put_hex(b[1] as u64);
            serial::puts(" raw=");
            for i in 0..16 { serial::put_hex(b[i] as u64); serial::puts(" "); }
            serial::puts("\r\n");
            console::puts("faultprobe reported over COM1\n");
        }
        "faulttest" => {
            serial::puts("[FAULTTEST] triggering ud2\r\n");
            let h = [0xABu8; 8];
            crate::recovery::mark_executing(0, &h);
            unsafe { core::arch::asm!("ud2", options(nostack)); }
        }
        "faultmark" => {
            let h = [0xABu8; 8];
            crate::recovery::mark_executing(2, &h);
            serial::puts("[FAULTMARK] set state=1\r\n");
        }
        "readfail" => {
            // Deterministic, safe storage-failure containment: invalid request.
            let mut ata = crate::drivers::ata::Ata::new();
            let mut buf = [0u8; 0];
            match ata.read_sectors(0, 0, &mut buf) {
                Ok(()) => { serial::puts("[FAULT] readfail unexpected_ok\r\n"); }
                Err(e) => { serial::puts("[FAULT] readfail err="); serial::puts(e); serial::puts(" contained=1\r\n"); }
            }
            console::puts("readfail contained\n");
        }
        "sensfail" => {
            // Explicitly simulated sensory timeout; no hardware wait.
            serial::puts("[FAULT] sensory_timeout simulated=1 contained=1\r\n");
            console::puts("sensfail contained\n");
        }
        // Phase 1 Step 5: list RedSea directory (no heap; one 512-byte sector at a time).
        // `dir` lists root; `dir <path>` resolves directories with RedSeaFs::find.
        cmd if cmd == "tree" || cmd.starts_with("tree ") => {
            let path = cmd.strip_prefix("tree").unwrap_or("").trim();
            let mut ata = crate::drivers::ata::Ata::new();
            match crate::fs::redsea::RedSeaFs::open(&mut ata, 88) {
                Ok(mut fs) => {
                    let mut dir_clus = fs.root_clus;
                    let mut e = crate::fs::redsea::DirEntry {
                        attr: 0,
                        name: [0; crate::fs::redsea::CDIR_FILENAME_LEN],
                        clus: 0,
                        size: 0,
                    };
                    let mut path_err: Option<&'static str> = None;
                    let trimmed = path.strip_prefix('/').unwrap_or(path);
                    for part in trimmed.split('/').filter(|s| !s.is_empty()) {
                        match fs.find(dir_clus, part, &mut e) {
                            Ok(true) => {
                                if !e.is_dir() { path_err = Some("path component not directory"); break; }
                                if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { path_err = Some("path component deleted"); break; }
                                dir_clus = e.clus;
                            }
                            Ok(false) => { path_err = Some("not_found"); break; }
                            Err(err) => { path_err = Some(err); break; }
                        }
                    }
                    if let Some(err) = path_err {
                        serial::puts("[TREE] err "); serial::puts(err);
                        serial::puts(" path="); serial::puts(if path.is_empty() { "/" } else { path }); serial::puts("\r\n");
                        console::puts("tree: "); console::puts(err); console::puts("\n");
                    } else {
                        console::puts("FILESYSTEM TREE ");
                        console::puts(if path.is_empty() { "/" } else { path });
                        console::puts("  (+ = dir, max depth 5)\n");
                        serial::puts("[TREE] begin root_clus="); serial::put_hex(fs.root_clus);
                        serial::puts(" dir_clus="); serial::put_hex(dir_clus);
                        serial::puts(" path="); serial::puts(if path.is_empty() { "/" } else { path }); serial::puts("\r\n");
                        let mut st = TreeStats { entries: 0, dirs: 0, lines: 0, truncated: false };
                        match tree_walk(&mut fs, dir_clus, 0, 5, 300, &mut st) {
                            Ok(()) => {
                                serial::puts("[TREE] done entries="); serial::put_hex(st.entries);
                                serial::puts(" dirs="); serial::put_hex(st.dirs);
                                serial::puts(" lines="); serial::put_hex(st.lines as u64);
                                serial::puts(" truncated="); serial::put_hex(if st.truncated { 1 } else { 0 });
                                serial::puts("\r\n");
                                console::puts("tree ok\n");
                            }
                            Err(err) => {
                                serial::puts("[TREE] err read="); serial::puts(err); serial::puts("\r\n");
                                console::puts("tree: read error\n");
                            }
                        }
                    }
                }
                Err(err) => {
                    serial::puts("[TREE] err open="); serial::puts(err); serial::puts("\r\n");
                    console::puts("tree: ISO open failed\n");
                }
            }
        }
        cmd if cmd == "dir" || cmd.starts_with("dir ") => {
            let path = cmd.strip_prefix("dir").unwrap_or("").trim();
            let mut ata = crate::drivers::ata::Ata::new();
            match crate::fs::redsea::RedSeaFs::open(&mut ata, 88) {
                Ok(mut fs) => {
                    let root_clus = fs.root_clus;
                    let mut dir_clus = root_clus;
                    let mut e = crate::fs::redsea::DirEntry {
                        attr: 0,
                        name: [0; crate::fs::redsea::CDIR_FILENAME_LEN],
                        clus: 0,
                        size: 0,
                    };
                    let mut path_err: Option<&'static str> = None;
                    let trimmed = path.strip_prefix('/').unwrap_or(path);
                    let mut parts = trimmed.split('/').filter(|s| !s.is_empty()).peekable();
                    while let Some(part) = parts.next() {
                        match fs.find(dir_clus, part, &mut e) {
                            Ok(true) => {
                                if !e.is_dir() { path_err = Some("path component not directory"); break; }
                                if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { path_err = Some("path component deleted"); break; }
                                dir_clus = e.clus;
                            }
                            Ok(false) => { path_err = Some("not_found"); break; }
                            Err(err) => { path_err = Some(err); break; }
                        }
                    }
                    if let Some(err) = path_err {
                        serial::puts("[REDSEA] dir_err "); serial::puts(err);
                        serial::puts(" path="); serial::puts(path); serial::puts("\r\n");
                    } else {
                        let mut first = [0u8; crate::fs::redsea::BLK_SIZE];
                        match fs.dev.read_sector(dir_clus, &mut first) {
                            Ok(()) => {
                                let mut table_size = crate::fs::redsea::CDIR_SIZE as u64;
                                if let Some(first_e) = crate::fs::redsea::parse_entry((&first[0..crate::fs::redsea::CDIR_SIZE]).try_into().unwrap()) {
                                    if first_e.clus == dir_clus && first_e.size >= crate::fs::redsea::CDIR_SIZE as u64 { table_size = first_e.size; }
                                }
                                let mut sector_buf = [0u8; crate::fs::redsea::BLK_SIZE];
                                let mut idx: u64 = 1; // skip `.`
                                let mut entries: u32 = 0;
                                serial::puts("[REDSEA] dir_begin root_clus="); serial::put_hex(root_clus);
                                serial::puts(" dir_clus="); serial::put_hex(dir_clus);
                                serial::puts(" path="); serial::puts(if path.is_empty() { "/" } else { path });
                                serial::puts(" table_bytes="); serial::put_hex(table_size); serial::puts("\r\n");
                                while idx * (crate::fs::redsea::CDIR_SIZE as u64) < table_size {
                                    let sec = dir_clus + (idx * (crate::fs::redsea::CDIR_SIZE as u64)) / (crate::fs::redsea::BLK_SIZE as u64);
                                    let off = (idx * (crate::fs::redsea::CDIR_SIZE as u64) % (crate::fs::redsea::BLK_SIZE as u64)) as usize;
                                    match fs.dev.read_sector(sec, &mut sector_buf) {
                                        Ok(()) => {
                                            let rec: [u8; crate::fs::redsea::CDIR_SIZE] = sector_buf[off..off + crate::fs::redsea::CDIR_SIZE].try_into().unwrap();
                                            idx += 1;
                                            match crate::fs::redsea::parse_entry(&rec) {
                                                None => break, // end-of-directory marker
                                                Some(e) => {
                                                    let name = e.name_str();
                                                    if name.is_empty() || name == "." || name == ".." { continue; }
                                                    if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { continue; }
                                                    if e.clus == dir_clus { continue; }
                                                    if e.size == 0 { continue; }
                                                    serial::puts("[REDSEA] dir_entry name="); serial::puts(name);
                                                    serial::puts(" attr="); serial::put_hex(e.attr as u64);
                                                    serial::puts(" dir="); serial::puts(if e.is_dir() { "1" } else { "0" });
                                                    serial::puts(" clus="); serial::put_hex(e.clus);
                                                    serial::puts(" size="); serial::put_hex(e.size); serial::puts("\r\n");
                                                    entries += 1;
                                                }
                                            }
                                        }
                                        Err(err) => { serial::puts("[REDSEA] dir_err read="); serial::puts(err); serial::puts("\r\n"); break; }
                                    }
                                }
                                serial::puts("[REDSEA] dir_ok root_clus="); serial::put_hex(root_clus);
                                serial::puts(" dir_clus="); serial::put_hex(dir_clus);
                                serial::puts(" entries="); serial::put_hex(entries as u64); serial::puts("\r\n");
                                console::puts("dir ok (see COM1)\n");
                            }
                            Err(err) => { serial::puts("[REDSEA] dir_err read_root="); serial::puts(err); serial::puts("\r\n"); }
                        }
                    }
                }
                Err(err) => { serial::puts("[REDSEA] dir_err open="); serial::puts(err); serial::puts("\r\n"); }
            }
        }
        "ls" => { crate::jit::skill_list(); }
        "vlookup" => { console::puts("usage: vlookup <skill_name>\n"); }
        cmd if cmd.starts_with("vlookup ") => { crate::jit::skill_lookup(cmd[8..].trim()); }
        // Phase 1 Step 6a: read raw contiguous non-`.Z` file bytes (no heap; fixed stack buffer).
        cmd if cmd == "type" || cmd.starts_with("type ") => {
            let path = cmd.strip_prefix("type").unwrap_or("").trim();
            if path.is_empty() {
                serial::puts("[REDSEA] type_err usage=type_<path>\r\n");
            } else {
                const TYPE_MAX_BYTES: usize = 2048;
                let mut ata = crate::drivers::ata::Ata::new();
                match crate::fs::redsea::RedSeaFs::open(&mut ata, 88) {
                    Ok(mut fs) => {
                        let mut e = crate::fs::redsea::DirEntry {
                            attr: 0,
                            name: [0; crate::fs::redsea::CDIR_FILENAME_LEN],
                            clus: 0,
                            size: 0,
                        };
                        let mut dir_clus = fs.root_clus;
                        let mut found = false;
                        let trimmed = path.strip_prefix('/').unwrap_or(path);
                        let mut parts = trimmed.split('/').filter(|s| !s.is_empty()).peekable();
                        let mut path_err: Option<&'static str> = None;
                        while let Some(part) = parts.next() {
                            let last = parts.peek().is_none();
                            match fs.find(dir_clus, part, &mut e) {
                                Ok(true) => {
                                    if !last && !e.is_dir() { path_err = Some("path component not directory"); break; }
                                    if !last && e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 { path_err = Some("path component deleted"); break; }
                                    dir_clus = e.clus;
                                    found = true;
                                }
                                Ok(false) => { found = false; break; }
                                Err(err) => { path_err = Some(err); break; }
                            }
                        }
                        if let Some(err) = path_err {
                            serial::puts("[REDSEA] type_err "); serial::puts(err); serial::puts("\r\n");
                        } else if !found {
                            serial::puts("[REDSEA] type_err not_found path="); serial::puts(path); serial::puts("\r\n");
                        } else if e.is_dir() {
                            serial::puts("[REDSEA] type_err is_directory name="); serial::puts(e.name_str()); serial::puts("\r\n");
                        } else if e.attr & crate::fs::redsea::RS_ATTR_DELETED != 0 {
                            serial::puts("[REDSEA] type_err deleted name="); serial::puts(e.name_str()); serial::puts("\r\n");
                        } else if e.size == 0 && e.is_compressed() {
                            serial::puts("[REDSEA] type_err empty_compressed name="); serial::puts(e.name_str()); serial::puts("\r\n");
                        } else if e.attr & crate::fs::redsea::RS_ATTR_CONTIGUOUS == 0 {
                            serial::puts("[REDSEA] type_err not_contiguous name="); serial::puts(e.name_str()); serial::puts("\r\n");
                        } else if e.size == 0 {
                            serial::puts("[REDSEA] type_err empty_file name="); serial::puts(e.name_str()); serial::puts("\r\n");
                        } else if e.is_compressed() || e.name_str().ends_with(".Z") {
                            // `.Z`: no-heap streaming arc_lzw; no silent truncation; contiguous CDirEntry rules.
                            let mut cache = [0u8; 512];
                            let mut cache_sec: u64 = u64::MAX;
                            let mut hdr = [0u8; 17];
                            let mut hdr_err: Option<&'static str> = None;
                            {
                                let mut get_hdr = |idx: usize| -> Result<u8, &'static str> {
                                    if idx as u64 >= e.size { return Err("compressed read past end"); }
                                    let sec = e.clus + (idx as u64 / 512);
                                    let off = idx % 512;
                                    if sec != cache_sec {
                                        fs.read_sector(sec, &mut cache)?;
                                        cache_sec = sec;
                                    }
                                    Ok(cache[off])
                                };
                                let mut hi = 0usize;
                                while hi < 17 {
                                    match get_hdr(hi) { Ok(b) => { hdr[hi] = b; hi += 1; } Err(err) => { hdr_err = Some(err); break; } }
                                }
                            }
                            if let Some(err) = hdr_err {
                                serial::puts("[REDSEA] type_err z_read="); serial::puts(err); serial::puts(" name="); serial::puts(e.name_str()); serial::puts("\r\n");
                            } else {
                                let expanded_size = u64::from_le_bytes([hdr[8],hdr[9],hdr[10],hdr[11],hdr[12],hdr[13],hdr[14],hdr[15]]);
                                serial::puts("[REDSEA] type_begin name="); serial::puts(e.name_str());
                                serial::puts(" size="); serial::put_hex(expanded_size);
                                serial::puts(" compressed_size="); serial::put_hex(e.size);
                                serial::puts(" clus="); serial::put_hex(e.clus);
                                serial::puts(" attr="); serial::put_hex(e.attr as u64);
                                serial::puts(" max="); serial::put_hex(expanded_size);
                                serial::puts(" contiguous=1 compressed=1 dir=0 deleted=0 truncated=0\r\n");
                                let rsp_before: u64;
                                unsafe { core::arch::asm!("mov {}, rsp", out(reg) rsp_before, options(nomem, nostack, preserves_flags)); }
                                serial::puts("[REDSEA] z_stack_rsp="); serial::put_hex(rsp_before); serial::puts(" stack_size=0x0000000000080000\r\n");
                                // High-water mark: fill 384 KiB below current RSP guard with sentinel, scan after.
                                let paint_start = rsp_before.saturating_sub(384 * 1024);
                                let paint_end = rsp_before.saturating_sub(4096);
                                let mut p = paint_start;
                                while p < paint_end {
                                    unsafe { core::ptr::write_volatile(p as *mut u64, 0x5A5A_5A5A_5A5A_5A5Au64); }
                                    p += 8;
                                }
                                serial::puts("[REDSEA] type_hex=");
                                let hexdig = b"0123456789abcdef";
                                let mut emitted: u64 = 0;
                                cache_sec = u64::MAX;
                                let mut get = |idx: usize| -> Result<u8, &'static str> {
                                    if idx as u64 >= e.size { return Err("compressed read past end"); }
                                    let sec = e.clus + (idx as u64 / 512);
                                    let off = idx % 512;
                                    if sec != cache_sec {
                                        fs.read_sector(sec, &mut cache)?;
                                        cache_sec = sec;
                                    }
                                    Ok(cache[off])
                                };
                                let mut emit = |b: u8| -> Result<(), &'static str> {
                                    serial::put_byte(hexdig[(b >> 4) as usize]);
                                    serial::put_byte(hexdig[(b & 0xF) as usize]);
                                    emitted += 1;
                                    if emitted < expanded_size { serial::puts(" "); }
                                    Ok(())
                                };
                                let res = crate::fs::arc_lzw::decompress_arc_z_stream(e.size as usize, &mut get, &mut emit);
                                serial::puts("\r\n");
                                let mut scan = paint_start;
                                let mut first_touched = paint_end;
                                while scan < paint_end {
                                    let v = unsafe { core::ptr::read_volatile(scan as *const u64) };
                                    if v != 0x5A5A_5A5A_5A5A_5A5Au64 { first_touched = scan; break; }
                                    scan += 8;
                                }
                                let peak_used = rsp_before.saturating_sub(first_touched);
                                let free_margin = first_touched.saturating_sub(paint_start);
                                serial::puts("[REDSEA] z_stack_peak used="); serial::put_hex(peak_used);
                                serial::puts(" free_margin="); serial::put_hex(free_margin);
                                serial::puts(" paint_start="); serial::put_hex(paint_start);
                                serial::puts(" paint_end="); serial::put_hex(paint_end); serial::puts("\r\n");
                                match res {
                                    Ok(n) if n as u64 == expanded_size => {
                                        serial::puts("[REDSEA] type_ok name="); serial::puts(e.name_str());
                                        serial::puts(" bytes="); serial::put_hex(n as u64);
                                        serial::puts(" size="); serial::put_hex(n as u64); serial::puts(" truncated=0\r\n");
                                        console::puts("type ok (see COM1)\n");
                                    }
                                    Ok(n) => { serial::puts("[REDSEA] type_err z_short_output bytes="); serial::put_hex(n as u64); serial::puts(" expanded="); serial::put_hex(expanded_size); serial::puts(" name="); serial::puts(e.name_str()); serial::puts("\r\n"); }
                                    Err(err) => {
                                        serial::puts("[REDSEA] type_err z_decompress="); serial::puts(err);
                                        serial::puts(" name="); serial::puts(e.name_str()); serial::puts("\r\n");
                                    }
                                }
                            }
                        } else {
                            serial::puts("[REDSEA] type_begin name="); serial::puts(e.name_str());
                            serial::puts(" size="); serial::put_hex(e.size);
                            serial::puts(" clus="); serial::put_hex(e.clus);
                            serial::puts(" attr="); serial::put_hex(e.attr as u64);
                            serial::puts(" max="); serial::put_hex(e.size);
                            serial::puts(" contiguous=1 compressed=0 dir=0 deleted=0 truncated=0\r\n");
                            serial::puts("[REDSEA] type_hex=");
                            let hexdig = b"0123456789abcdef";
                            let mut sector = [0u8; 512];
                            let mut written: u64 = 0;
                            let mut read_err: Option<&'static str> = None;
                            let mut cur = e.clus;
                            while written < e.size {
                                match fs.read_sector(cur, &mut sector) {
                                    Ok(()) => {
                                        let remain = (e.size - written) as usize;
                                        let chunk = remain.min(512);
                                        let mut i = 0usize;
                                        while i < chunk {
                                            let b = sector[i];
                                            serial::put_byte(hexdig[(b >> 4) as usize]);
                                            serial::put_byte(hexdig[(b & 0xF) as usize]);
                                            written += 1;
                                            if written < e.size { serial::puts(" "); }
                                            i += 1;
                                        }
                                        cur += 1;
                                    }
                                    Err(err) => { read_err = Some(err); break; }
                                }
                            }
                            serial::puts("\r\n");
                            if let Some(err) = read_err {
                                serial::puts("[REDSEA] type_err read="); serial::puts(err); serial::puts(" name="); serial::puts(e.name_str()); serial::puts(" bytes="); serial::put_hex(written); serial::puts("\r\n");
                            } else {
                                serial::puts("[REDSEA] type_ok name="); serial::puts(e.name_str());
                                serial::puts(" bytes="); serial::put_hex(written);
                                serial::puts(" size="); serial::put_hex(e.size); serial::puts(" truncated=0\r\n");
                                console::puts("type ok (see COM1)\n");
                            }
                        }
                    }
                    Err(err) => { serial::puts("[REDSEA] type_err open="); serial::puts(err); serial::puts("\r\n"); }
                }
            }
        }
        cmd if cmd.starts_with("save frame ") => {
            let rest = &cmd[11..];
            if let Some(sp) = rest.find(' ') { crate::jit::skill_save(&rest[..sp], &rest[sp+1..], true); }
            else { console::puts("usage: save frame <name> <holyrust>\n"); }
        }
        cmd if cmd.starts_with("save ") => {
            let rest = &cmd[5..];
            if let Some(sp) = rest.find(' ') { crate::jit::skill_save(&rest[..sp], &rest[sp+1..], false); }
            else { console::puts("usage: save <name> <holyrust>\n"); }
        }
        cmd if cmd.starts_with("exec ") => {
            if !crate::jit::skill_exec(&cmd[5..]) { console::puts("no such skill\n"); }
        }
        cmd if cmd.starts_with("frame ") => {
            if !crate::jit::skill_frame(&cmd[6..]) { console::puts("no such frame skill\n"); }
        }
        cmd if cmd.starts_with("patch frame ") => { crate::jit::patch_frame(&cmd[12..]); }
        cmd if cmd.starts_with("patch cmd ") => { crate::jit::patch_cmd(&cmd[10..]); }
        cmd if cmd.starts_with("run") => {
            let arg = cmd.split_whitespace().nth(1).and_then(|n| parse_i64(n)).unwrap_or(0);
            crate::jit::call_cmd(arg);
        }
        cmd if cmd.starts_with("jit ") => { crate::jit::run(&cmd[4..]); }
        "jit" => { console::puts("usage: jit 1+2*3\n"); }
        cmd if cmd.starts_with("paint") => {
            if cmd == "paint save" {
                // Compact two-hex-digit-per-pixel dump of the live canvas.
                serial::puts("[PAINT] save begin\r\n");
                let digits = b"0123456789abcdef";
                let mut y = 8isize;
                while y < 692 {
                    let mut x = 8isize;
                    while x < 1272 {
                        let c = console::peek(x, y);
                        let pair = [digits[(c >> 4) as usize], digits[(c & 15) as usize]];
                        if let Ok(s) = core::str::from_utf8(&pair) { serial::puts(s); }
                        x += 1;
                    }
                    serial::puts("\r\n");
                    y += 1;
                }
                serial::puts("[PAINT] save end\r\n");
                console::puts("paint: saved canvas hex to COM1\n");
            } else if !crate::paint::exec(cmd) {
                console::puts("paint: unknown command\n");
            } else {
                serial::puts("[PAINT] ");
                serial::puts(crate::paint::tool_name());
                serial::puts(" color="); serial::put_hex(crate::paint::color() as u64);
                serial::puts(" size="); serial::put_hex(crate::paint::size() as u64);
                serial::puts(" undo="); serial::put_hex(crate::paint::undo_depth() as u64);
                serial::puts("\r\n");
                console::puts("paint: ok\n");
            }
        }
        cmd if cmd.starts_with("creature") => {
            let was_table = crate::creature::body() & crate::creature::BODY_POKER != 0;
            if !crate::creature::exec(cmd) {
                console::puts("creature: unknown command\n");
            } else {
                console::puts("creature: ok\n");
            }
            // Status while the table is up also reports the table, so the
            // bridge can validate poker ops against a real phase.
            if cmd.trim() == "creature status" && crate::creature::body() & crate::creature::BODY_POKER != 0 {
                poker_receipt();
            }
            // Entering a table body draws it (plus panel gutters in babel
            // mode); leaving clears its panel so the next body starts clean
            // instead of over old cards.
            if crate::creature::body() & crate::creature::BODY_POKER != 0 {
                if (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL {
                    draw_gutters();
                }
                render_poker();
            } else if was_table {
                let now_body = crate::creature::body();
                // Leaving ALL also drops the drawing panel's contents.
                if (now_body & crate::creature::BODY_ALL) != crate::creature::BODY_ALL {
                    clear_panel(crate::console::BODY_R_X0 as i32, crate::console::BODY_R_X1 as i32);
                }
                clear_panel(crate::console::BODY_C_X0 as i32, crate::console::BODY_C_X1 as i32);
            }
        }
        cmd if cmd == "poker" || cmd.starts_with("poker ") => {
            poker_command(cmd[5..].trim());
        }
        cmd if cmd == "babel on" || cmd == "babel off" => {
            babel_command(cmd == "babel on");
        }
        cmd if cmd == "time" || cmd.starts_with("dmn ")
            || cmd == "stigmergy" || cmd == "heatmap" || cmd.starts_with("heatmap ")
            || cmd == "dots" || cmd == "dots off" || cmd == "dots on"
            || cmd.starts_with("mood ") || cmd.starts_with("lease")
            || cmd == "fly" || cmd.starts_with("fly ")
            || cmd.starts_with("enroll slot") || cmd.starts_with("forget slot")
            || cmd.starts_with("enroll face") || cmd.starts_with("enroll voice")
            || cmd.starts_with("face ") || cmd.starts_with("voice ") => {
            crate::stigmergy::cmd(cmd);
        }
        "term" => { crate::console::toggle_drawer(); }
        cmd if cmd.starts_with("term ") => match cmd[5..].trim() {
            "on" => crate::console::set_drawer(true),
            "off" => crate::console::set_drawer(false),
            _ => crate::console::toggle_drawer(),
        },
        "clear" => { crate::fly::erase_footprint(); crate::stigmergy::set_reply_active(false); crate::stigmergy::clear_field(); console::clear(); }
        cmd if cmd.starts_with("draw ") => {
            // Provenance: every canvas mutation is logged on serial before
            // dispatch, so a mystery square can be attributed to its op
            // (fill vs fractal vs rect) instead of guessed at.
            serial::puts("[CANVAS] op=");
            serial::puts(cmd);
            serial::puts("\n");
            let rest = cmd[5..].trim();
            // In BODY_ALL the LLM drawing owns only the right panel.
            let all_mode = (crate::creature::body() & crate::creature::BODY_ALL) == crate::creature::BODY_ALL;
            let clamp_x = |v: isize| if all_mode { v.clamp(8, crate::console::canvas_width() as isize - 1) } else { v };
            let clamp_y = |v: isize| if all_mode { v.clamp(crate::console::BODY_BAND_Y0 as isize, crate::console::BODY_BAND_Y1 as isize - 1) } else { v };
            if rest == "clear" {
                if all_mode { clear_panel(crate::console::BODY_R_X0 as i32, crate::console::BODY_R_X1 as i32); } else { console::clear_canvas(); }
                crate::stigmergy::set_reply_active(false);
                console::puts("draw: cleared\n");
            } else if rest.starts_with("line ") {
                let mut it = rest[5..].split_whitespace().filter_map(|t| t.parse::<isize>().ok());
                let x1 = it.next().unwrap_or(0).clamp(8, crate::console::canvas_width().saturating_sub(8) as isize);
                let y1 = it.next().unwrap_or(0).clamp(8, crate::console::canvas_bottom_px() as isize);
                let x2 = it.next().unwrap_or(0).clamp(8, crate::console::canvas_width().saturating_sub(8) as isize);
                let y2 = it.next().unwrap_or(0).clamp(8, crate::console::canvas_bottom_px() as isize);
                let c = it.next().map(|v| (v as u8).min(15)).unwrap_or(15);
                let (x1, y1, x2, y2) = (clamp_x(x1), clamp_y(y1), clamp_x(x2), clamp_y(y2));
                if x1 != 0 || y1 != 0 || x2 != 0 || y2 != 0 {
                    let dc = crate::gr::CDC::default();
                    crate::gr::gr_line(&dc, x1 as i32, y1 as i32, x2 as i32, y2 as i32, c);
                    console::puts("draw: line ok\n");
                } else {
                    console::puts("draw: line x1 y1 x2 y2 color\n");
                }
            } else if rest.starts_with("circle ") {
                let mut it = rest[7..].split_whitespace().filter_map(|t| t.parse::<isize>().ok());
                let cx = it.next().unwrap_or(0).clamp(8, crate::console::canvas_width().saturating_sub(8) as isize);
                let cy = it.next().unwrap_or(0).clamp(8, crate::console::canvas_bottom_px() as isize);
                let r = it.next().unwrap_or(10).clamp(1, 200);
                let (cx, cy, r) = if all_mode {
                    let r = r.min(184);
                    (clamp_x(cx).clamp(8 + r, crate::console::canvas_width() as isize - 1 - r),
                     clamp_y(cy).clamp(crate::console::BODY_BAND_Y0 as isize + r, crate::console::BODY_BAND_Y1 as isize - r), r)
                } else { (cx, cy, r) };
                let c = it.next().map(|v| (v as u8).min(15)).unwrap_or(15);
                let dc = crate::gr::CDC::default();
                crate::gr::gr_circle(&dc, cx as i32, cy as i32, r as i32, c);
                console::puts("draw: circle ok\n");
            } else if rest.starts_with("rect ") {
                let mut it = rest[5..].split_whitespace().filter_map(|t| t.parse::<isize>().ok());
                let x = it.next().unwrap_or(0).clamp(8, crate::console::canvas_width().saturating_sub(8) as isize);
                let y = it.next().unwrap_or(0).clamp(8, crate::console::canvas_bottom_px() as isize);
                let max_x = crate::console::canvas_width().saturating_sub(8) as isize;
                let max_y = crate::console::canvas_bottom_px() as isize;
                let (x, y) = (clamp_x(x), clamp_y(y));
                let w = it.next().unwrap_or(10).clamp(1, 1240).min((max_x - x).max(1));
                let h = it.next().unwrap_or(10).clamp(1, 670).min((max_y - y).max(1));
                let (w, h) = if all_mode {
                    (w.min((crate::console::canvas_width() as isize - x).max(1)), h.min((crate::console::BODY_BAND_Y1 as isize - y).max(1)))
                } else { (w, h) };
                let c = it.next().map(|v| (v as u8).min(15)).unwrap_or(15);
                let dc = crate::gr::CDC::default();
                crate::gr::gr_line(&dc, x as i32, y as i32, (x+w) as i32, y as i32, c);
                crate::gr::gr_line(&dc, x as i32, (y+h) as i32, (x+w) as i32, (y+h) as i32, c);
                crate::gr::gr_line(&dc, x as i32, y as i32, x as i32, (y+h) as i32, c);
                crate::gr::gr_line(&dc, (x+w) as i32, y as i32, (x+w) as i32, (y+h) as i32, c);
                console::puts("draw: rect ok\n");
            } else if rest.starts_with("fill ") {
                let mut it = rest[5..].split_whitespace().filter_map(|t| t.parse::<isize>().ok());
                let x = clamp_x(it.next().unwrap_or(0).clamp(8, crate::console::canvas_width().saturating_sub(8) as isize));
                let y = clamp_y(it.next().unwrap_or(0).clamp(8, crate::console::canvas_bottom_px() as isize));
                let c = it.next().map(|v| (v as u8).min(15)).unwrap_or(15);
                let dc = crate::gr::CDC::default();
                crate::gr::gr_flood_fill(&dc, x as i32, y as i32, c, 14);
                console::puts("draw: fill ok\n");
            } else if rest.starts_with("pixel ") {
                let mut it = rest[6..].split_whitespace().filter_map(|t| t.parse::<isize>().ok());
                let x = clamp_x(it.next().unwrap_or(0).clamp(8, crate::console::canvas_width().saturating_sub(8) as isize));
                let y = clamp_y(it.next().unwrap_or(0).clamp(8, crate::console::canvas_bottom_px() as isize));
                let c = it.next().map(|v| (v as u8).min(15)).unwrap_or(15);
                console::plot(x, y, c);
                console::puts("draw: pixel ok\n");
            } else if rest.starts_with("text ") {
                let after = rest[5..].trim();
                if let Some(q1) = after.find('"') {
                    if let Some(q2) = after[q1+1..].find('"') {
                        let x_str = after[..q1].trim();
                        let mut it = x_str.split_whitespace().filter_map(|t| t.parse::<usize>().ok());
                        let mut x = it.next().unwrap_or(24).clamp(8, crate::console::canvas_width().saturating_sub(24));
                        let mut y = it.next().unwrap_or(24).clamp(8, crate::console::canvas_bottom_px().saturating_sub(20));
                        if all_mode {
                            y = y.clamp(crate::console::BODY_BAND_Y0, 656);
                        }
                        let msg = &after[q1+1..q1+1+q2];
                        // sanitize: strip control chars, cap at 40, into fixed buffer
                        let mut buf = [0u8; 40];
                        let mut len = 0usize;
                        for ch in msg.bytes() {
                            if (ch >= 32 && ch <= 126) && len < 40 {
                                buf[len] = ch;
                                len += 1;
                            }
                        }
                        let color_str = after[q1+1+q2+1..].trim();
                        let c = color_str.parse::<u8>().unwrap_or(15).min(15);
                        if let Ok(s) = core::str::from_utf8(&buf[..len]) {
                            // Band rule: free-form text lives in the body
                            // band only (y >= 308); the text band belongs
                            // to say/llm banners, the head band to the face.
                            // The banner guard stays as belt-and-braces.
                            if y < crate::console::BODY_BAND_Y0 || crate::console::text_blocked_by_banner(y) {
                                serial::puts("[DRAW] text rejected (band)\n");
                                console::puts("draw: text rejected (band)\n");
                            } else {
                                console::draw_text(x, y, s, console::palette(c));
                                console::puts("draw: text ok\n");
                            }
                        } else {
                            console::puts("draw: text bad utf8\n");
                        }
                    } else {
                        console::puts("draw: text x y msg color\n");
                    }
                } else {
                        console::puts("draw: text x y msg color\n");
                }
            } else if rest.starts_with("fractal ") {
                let mut it = rest[8..].split_whitespace();
                let kind = it.next().unwrap_or("");
                let cx = it.next().and_then(|t| t.parse::<i32>().ok()).unwrap_or(632)
                    .clamp(8, crate::console::canvas_width().saturating_sub(8) as i32);
                let cy_raw = it.next().and_then(|t| t.parse::<i32>().ok()).unwrap_or(492);
                let raw_size = it.next().and_then(|t| t.parse::<i32>().ok()).unwrap_or(0);
                // Body band only: the fractal is the creature's body, below
                // the text band — it can never reach the head band.
                let body_h = (crate::console::BODY_BAND_Y1 - crate::console::BODY_BAND_Y0) as i32;
                let size = if raw_size == 0 { 276.min(body_h) } else { raw_size.clamp(32, body_h) };
                let half = size / 2;
                let cy = cy_raw.clamp(crate::console::BODY_BAND_Y0 as i32 + half, crate::console::BODY_BAND_Y1 as i32 - half);
                let _ = all_mode; // fractal placement is the bridge's; the band clamp above is the kernel's
                let depth = it.next().and_then(|t| t.parse::<u32>().ok()).unwrap_or(32);
                let c = it.next().and_then(|t| t.parse::<u8>().ok()).map(|v| v.min(15)).unwrap_or(9);
                crate::fractal::draw_fractal(kind, cx, cy, size, depth, c);
                serial::puts("[FRACTAL] kind=");
                serial::puts(kind);
                serial::puts(" x=");
                serial::put_hex(cx as u64);
                serial::puts(" y=");
                serial::put_hex(cy as u64);
                serial::puts(" size=");
                serial::put_hex(size as u64);
                serial::puts(" iter=");
                serial::put_hex(depth as u64);
                serial::puts("\n");
                console::puts("draw: fractal ok\n");
            } else if rest.starts_with("fade ") {
                let steps = rest[5..].trim().parse::<u32>().unwrap_or(1);
                crate::fractal::fade(steps);
                console::puts("draw: fade ok\n");
            } else if rest.starts_with("frame ") {
                let sub = rest[6..].trim();
                if sub == "off" {
                    crate::hooks::clear_frame();
                    crate::stigmergy::set_reply_active(false);
                    console::clear_canvas();
                    console::puts("draw: frame off\\n");
                } else if sub.starts_with("demo ") {
                    let n = sub[5..].trim().parse::<usize>().unwrap_or(1);
                    match n {
                        1 => { crate::hooks::set_frame(crate::presets::cube_frame as *const ()); console::puts("draw: frame demo 1 (cube)\\n"); }
                        _ => { console::puts("draw: frame demo 1\\n"); }
                    }
                } else {
                    console::puts("draw: frame off|demo 1\\n");
                }
            } else {
                console::puts("draw: clear|line|circle|rect|fill|pixel|text|frame\\n");
            }
        }
        cmd if cmd.starts_with("canvas ") => {
            let rest = cmd[7..].trim();
            if rest == "crc" {
                let crc = console::left_canvas_crc32();
                serial::puts("[CANVAS] crc=");
                serial::put_hex(crc as u64);
                serial::puts("\r\n");
                console::puts("canvas crc ok\n");
            } else if rest.starts_with("peek ") {
                let mut it = rest[5..].split_whitespace();
                let x = it.next().and_then(|t| t.parse::<isize>().ok()).unwrap_or(0);
                let y = it.next().and_then(|t| t.parse::<isize>().ok()).unwrap_or(0);
                if true {
                    let c = console::peek(x, y);
                    serial::puts("[CANVAS] peek=");
                    serial::put_hex(c as u64);
                    serial::puts("\r\n");
                    console::puts("canvas peek ok\n");
                } else {
                    console::puts("canvas peek x y\n");
                }
            } else if rest.starts_with("grid") {
                let cols = rest[4..].trim().parse::<usize>().unwrap_or(49).clamp(4, 80);
                let rows = 24usize;
                let cw = crate::console::canvas_width() / cols;
                let ch = crate::console::canvas_bottom_px().saturating_sub(8) / rows;
                serial::puts("[CANVAS] grid ");
                serial::put_hex(cols as u64);
                serial::puts("x");
                serial::put_hex(rows as u64);
                serial::puts("\r\n");
                for ry in 0..rows {
                    for cx in 0..cols {
                        let px = 8 + cx * cw + cw / 2;
                        let py = 8 + ry * ch + ch / 2;
                        let c = console::peek(px as isize, py as isize);
                        serial::put_hex(c as u64);
                    }
                    serial::puts("\r\n");
                }
                serial::puts("[CANVAS] grid end\r\n");
                console::puts("canvas grid ok\n");
            } else {
                console::puts("canvas crc|peek x y|grid [cols]\n");
            }
        }
        "about" => {
            console::puts("Temple Rust: no_std x86_64 ring-0 toy.\n");
            console::puts("Bootloader framebuffer, COM1, PS/2 poll, 8x8 font.\n");
            console::puts("Phase 2 brings HolyRust JIT.\n");
        }
        "color" => {
            static mut IDX: usize = 0;
            const FG: [console::Color; 6] = [
                console::LIGHT_GREEN, console::LIGHT_CYAN, console::YELLOW,
                console::WHITE, console::LIGHT_RED, console::LIGHT_MAGENTA,
            ];
            unsafe {
                console::set_color(FG[IDX % FG.len()], console::BLACK);
                IDX += 1;
            }
            console::puts("color cycled\n");
        }
        "reboot" => reboot(),
        _ => {
            if !crate::jit::skill_exec(line) {
                serial::puts("[UNKNOWN] ");
                serial::puts(line);
                serial::puts("\r\n");
                console::puts("unknown: ");
                console::puts(line);
                console::puts(" (try help)\n");
            }
        }
    }
}

fn evolve(steps: usize) {
    let mut names=[0u8;256];
    let n=crate::jit::skill_names_into(&mut names);
    let name_str=core::str::from_utf8(&names[..n]).unwrap_or("");
    let tick=crate::llama::rdtsc();
    serial::puts("[EVOLVE] skills="); serial::puts(name_str);
    serial::puts(" tick=0x");
    let hx=b"0123456789abcdef";
    for i in 0..16 { let b=[hx[((tick>>(60-i*4))&15) as usize]]; if let Ok(t)=core::str::from_utf8(&b){serial::puts(t);} }
    serial::puts("\r\n");
    console::puts("evolve: reading shared environment -> ["); console::puts(name_str); console::puts("]\n");
    let mut prompt=[0u8;160];
    let head=b"GOD SAYS ";
    prompt[..9].copy_from_slice(head);
    let mut plen=9usize;
    for &b in &names[..n] { if plen+1>=prompt.len(){break;} prompt[plen]=b; plen+=1; }
    let p=core::str::from_utf8(&prompt[..plen]).unwrap_or("GOD SAYS RING ZERO");
    for _ in 0..steps { crate::llama::oracle(p); }
}

fn parse_i64(s: &str) -> Option<i64> {
    let mut n: i64 = 0; let mut neg=false; let mut chars=s.as_bytes().iter();
    if let Some(b'-') = chars.clone().next() { neg=true; chars.next(); }
    let mut any=false;
    for &b in chars { if !b.is_ascii_digit() { return None; } any=true; n=n.saturating_mul(10).saturating_add((b-b'0') as i64); }
    if !any { None } else { Some(if neg {-n} else {n}) }
}

fn reboot() -> ! {
    console::puts("rebooting...\n");
    unsafe {
        core::arch::asm!("lidt [{}]", in(reg) &[0u16; 5] as *const _, options(readonly, nostack));
        core::arch::asm!("int3", options(nostack, noreturn));
    }
}
