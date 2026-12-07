//! PONG — an original two-paddle integer Ring-0 game for TempleRust.
//! Ring-0 Rust: no floats, no allocation, no upstream code.
//! Controls: w/s left paddle, i/k right paddle, q quits.
//! Left paddle can also be driven by the kernel (auto-play) if no input.

use crate::{console, keyboard, llama};

const FIELD_LEFT: isize = 8;
// The field spans the real canvas. It used to be hard-coded to the old
// 640-px split pane (right edge 632, bottom past the canvas), which drew
// pong in the left half with its bottom border clipped.
fn field_right() -> isize { crate::console::canvas_width() as isize - 8 }
fn field_bottom() -> isize { crate::console::canvas_bottom_px() as isize - 8 }
fn field_center() -> isize { (FIELD_LEFT + field_right()) / 2 }
fn field_mid_y() -> i64 { ((FIELD_TOP + field_bottom()) / 2) as i64 }
// Reserve a top band for the HUD so score/title never overlap the field.
const FIELD_TOP: isize = 34;
const PADDLE_W: isize = 12;
const PADDLE_H: isize = 120;
const BALL_SIZE: isize = 10;
const LEFT_X: isize = 24;
fn right_x() -> isize { field_right() - PADDLE_W - 8 }

static mut LEFT_Y: i64 = 300;
static mut RIGHT_Y: i64 = 300;
static mut BALL_X: i64 = 320;
static mut BALL_Y: i64 = 360;
static mut VX: i64 = 6;
static mut VY: i64 = 4;
static mut SCORE_L: u32 = 0;
static mut SCORE_R: u32 = 0;

fn u32_dec(mut v: u32, out: &mut [u8]) -> usize {
    let mut tmp = [0u8; 10];
    let mut t = 0usize;
    if v == 0 { tmp[0] = b'0'; t = 1; }
    while v > 0 && t < tmp.len() { tmp[t] = b'0' + (v % 10) as u8; t += 1; v /= 10; }
    let mut n = 0usize;
    while n < t && n < out.len() { out[n] = tmp[t - 1 - n]; n += 1; }
    n
}

fn draw_paddle(x: isize, y: i64, color: u8) {
    let yi = y as isize;
    for yy in yi..yi + PADDLE_H {
        for xx in x..x + PADDLE_W {
            if xx >= FIELD_LEFT && xx < field_right() && yy >= FIELD_TOP && yy < field_bottom() {
                console::plot(xx, yy, color);
            }
        }
    }
}

fn draw_ball(x: i64, y: i64, color: u8) {
    let xi = x as isize;
    let yi = y as isize;
    for yy in yi..yi + BALL_SIZE {
        for xx in xi..xi + BALL_SIZE {
            if xx >= FIELD_LEFT && xx < field_right() && yy >= FIELD_TOP && yy < field_bottom() {
                console::plot(xx, yy, color);
            }
        }
    }
}

fn draw_field() {
    // border
    let mut x = FIELD_LEFT as isize;
    while x <= field_right() as isize {
        console::plot(x, FIELD_TOP as isize, 8);
        console::plot(x, (field_bottom() - 1) as isize, 8);
        x += 1;
    }
    let mut y = FIELD_TOP as isize;
    while y < field_bottom() as isize {
        console::plot(FIELD_LEFT as isize, y, 8);
        console::plot((field_right() - 1) as isize, y, 8);
        y += 1;
    }
    // center dashed line
    let mut y = FIELD_TOP as isize + 4;
    while y < field_bottom() as isize - 4 {
        console::plot(field_center() as isize, y, 8);
        y += 8;
    }
}

fn draw_hud() {
    let mut b = [0u8; 40];
    let mut n = 0usize;
    for &c in b"SCORE " { b[n] = c; n += 1; }
    let mut d1 = [0u8; 10];
    let n1 = u32_dec(unsafe { SCORE_L }, &mut d1);
    for i in 0..n1 { b[n] = d1[i]; n += 1; }
    for &c in b" : " { b[n] = c; n += 1; }
    let mut d2 = [0u8; 10];
    let n2 = u32_dec(unsafe { SCORE_R }, &mut d2);
    for i in 0..n2 { b[n] = d2[i]; n += 1; }
    if let Ok(s) = core::str::from_utf8(&b[..n]) {
        console::draw_text((field_center() - 60).max(8) as usize, 8, s, console::YELLOW);
    }
    console::draw_text(8, 8, "PONG  w/s left  i/k right  q quit", console::LIGHT_CYAN);
}

fn reset_round() {
    unsafe {
        BALL_X = field_center() as i64;
        BALL_Y = field_mid_y();
        VX = if (SCORE_L + SCORE_R) % 2 == 0 { 6 } else { -6 };
        VY = 4;
    }
}

pub fn pong_loop() {
    unsafe {
        LEFT_Y = 300;
        RIGHT_Y = 300;
        SCORE_L = 0;
        SCORE_R = 0;
    }
    reset_round();
    console::puts("PONG - w/s left paddle, i/k right paddle, q quit\n");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'w' | b'W' => unsafe { LEFT_Y = (LEFT_Y - 18).max(FIELD_TOP as i64 + 4); },
                b's' | b'S' => unsafe { LEFT_Y = (LEFT_Y + 18).min(field_bottom() as i64 - PADDLE_H as i64 - 4); },
                b'i' | b'I' => unsafe { RIGHT_Y = (RIGHT_Y - 18).max(FIELD_TOP as i64 + 4); },
                b'k' | b'K' => unsafe { RIGHT_Y = (RIGHT_Y + 18).min(field_bottom() as i64 - PADDLE_H as i64 - 4); },
                _ => {}
            }
        }

        unsafe {
            // auto-play right paddle tracks ball
            if RIGHT_Y + (PADDLE_H as i64) / 2 < BALL_Y - 4 {
                RIGHT_Y = (RIGHT_Y + 12).min(field_bottom() as i64 - PADDLE_H as i64 - 4);
            } else if RIGHT_Y + (PADDLE_H as i64) / 2 > BALL_Y + 4 {
                RIGHT_Y = (RIGHT_Y - 12).max(FIELD_TOP as i64 + 4);
            }

            BALL_X += VX;
            BALL_Y += VY;

            // wall bounces
            if BALL_Y <= FIELD_TOP as i64 + 4 { VY = VY.abs(); BALL_Y = FIELD_TOP as i64 + 5; }
            if BALL_Y >= field_bottom() as i64 - BALL_SIZE as i64 - 4 { VY = -VY.abs(); BALL_Y = field_bottom() as i64 - BALL_SIZE as i64 - 5; }

            // left paddle collision
            if VX < 0 && BALL_X <= LEFT_X as i64 + PADDLE_W as i64 + 2
                && BALL_Y + BALL_SIZE as i64 > LEFT_Y
                && BALL_Y < LEFT_Y + PADDLE_H as i64 {
                VX = VX.abs();
                BALL_X = LEFT_X as i64 + PADDLE_W as i64 + 3;
                VY += (BALL_Y - LEFT_Y - PADDLE_H as i64 / 2) / 12;
                if VY > 8 { VY = 8; }
                if VY < -8 { VY = -8; }
                if VX == 0 { VX = 2; }
            }
            // right paddle collision
            if VX > 0 && BALL_X + BALL_SIZE as i64 >= right_x() as i64 - 2
                && BALL_Y + BALL_SIZE as i64 > RIGHT_Y
                && BALL_Y < RIGHT_Y + PADDLE_H as i64 {
                VX = -VX.abs();
                BALL_X = right_x() as i64 - BALL_SIZE as i64 - 3;
                VY += (BALL_Y - RIGHT_Y - PADDLE_H as i64 / 2) / 12;
                if VY > 8 { VY = 8; }
                if VY < -8 { VY = -8; }
                if VX == 0 { VX = -2; }
            }

            // scoring
            if BALL_X < FIELD_LEFT as i64 {
                SCORE_R += 1;
                reset_round();
            } else if BALL_X > field_right() as i64 - BALL_SIZE as i64 {
                SCORE_L += 1;
                reset_round();
            }
        }

        console::clear_canvas();
        draw_field();
        draw_paddle(LEFT_X, unsafe { LEFT_Y }, 11);
        draw_paddle(right_x(), unsafe { RIGHT_Y }, 12);
        draw_ball(unsafe { BALL_X }, unsafe { BALL_Y }, 14);
        draw_hud();
        let (mx, my, _) = crate::mouse::pos();
        crate::console::draw_mouse_cursor(mx, my);

        let t0 = llama::rdtsc();
        while llama::rdtsc().wrapping_sub(t0) < 12_000_000 {}
    }
    console::clear_canvas();
    console::puts("pong exited\n");
}

// Fly-opponent Pong: the Ring-0 fly plays the left paddle, human plays right.
pub fn pong_loop_fly() {
    unsafe {
        LEFT_Y = 300;
        RIGHT_Y = 300;
        SCORE_L = 0;
        SCORE_R = 0;
    }
    crate::fly::erase_footprint();
    crate::fly::set_on(true);  // ensure fly on
    crate::fly::set_target(320, 360);
    reset_round();
    console::puts("PONG vs FLY - i/k right paddle, q quit (fly plays left)\n");
    loop {
        if let Some(ch) = keyboard::poll_char_ps2() {
            match ch {
                b'q' | b'Q' => break,
                b'i' | b'I' => unsafe { RIGHT_Y = (RIGHT_Y - 18).max(FIELD_TOP as i64 + 4); },
                b'k' | b'K' => unsafe { RIGHT_Y = (RIGHT_Y + 18).min(field_bottom() as i64 - PADDLE_H as i64 - 4); },
                _ => {}
            }
        }

        unsafe {
            // Auto-play right paddle tracks ball as backup
            if RIGHT_Y + (PADDLE_H as i64) / 2 < BALL_Y - 4 {
                RIGHT_Y = (RIGHT_Y + 8).min(field_bottom() as i64 - PADDLE_H as i64 - 4);
            } else if RIGHT_Y + (PADDLE_H as i64) / 2 > BALL_Y + 4 {
                RIGHT_Y = (RIGHT_Y - 8).max(FIELD_TOP as i64 + 4);
            }

            // Fly chases the ball: target = predicted ball position
            let pred_y = BALL_Y + VY * 8;
            crate::fly::set_target(BALL_X as i32, pred_y as i32);
            // Boost fly speed for the game
            crate::fly::tick_forced();

            // Left paddle follows fly's body
            let fy = crate::fly::pos().1;
            LEFT_Y = (fy as i64 - PADDLE_H as i64 / 2).clamp(FIELD_TOP as i64 + 4, field_bottom() as i64 - PADDLE_H as i64 - 4);

            BALL_X += VX;
            BALL_Y += VY;

            // wall bounces
            if BALL_Y <= FIELD_TOP as i64 + 4 { VY = VY.abs(); BALL_Y = FIELD_TOP as i64 + 5; }
            if BALL_Y >= field_bottom() as i64 - BALL_SIZE as i64 - 4 { VY = -VY.abs(); BALL_Y = field_bottom() as i64 - BALL_SIZE as i64 - 5; }

            // left paddle collision
            if VX < 0 && BALL_X <= LEFT_X as i64 + PADDLE_W as i64 + 2
                && BALL_Y + BALL_SIZE as i64 > LEFT_Y
                && BALL_Y < LEFT_Y + PADDLE_H as i64 {
                VX = VX.abs();
                BALL_X = LEFT_X as i64 + PADDLE_W as i64 + 3;
                VY += (BALL_Y - LEFT_Y - PADDLE_H as i64 / 2) / 12;
                if VY > 8 { VY = 8; }
                if VY < -8 { VY = -8; }
                if VX == 0 { VX = 2; }
            }
            // right paddle collision
            if VX > 0 && BALL_X + BALL_SIZE as i64 >= right_x() as i64 - 2
                && BALL_Y + BALL_SIZE as i64 > RIGHT_Y
                && BALL_Y < RIGHT_Y + PADDLE_H as i64 {
                VX = -VX.abs();
                BALL_X = right_x() as i64 - BALL_SIZE as i64 - 3;
                VY += (BALL_Y - RIGHT_Y - PADDLE_H as i64 / 2) / 12;
                if VY > 8 { VY = 8; }
                if VY < -8 { VY = -8; }
                if VX == 0 { VX = -2; }
            }

            // scoring
            if BALL_X < FIELD_LEFT as i64 {
                SCORE_R += 1;
                reset_round();
            } else if BALL_X > field_right() as i64 - BALL_SIZE as i64 {
                SCORE_L += 1;
                reset_round();
            }
        }

        console::clear_canvas();
        draw_field();
        draw_paddle(LEFT_X, unsafe { LEFT_Y }, 11);
        draw_paddle(right_x(), unsafe { RIGHT_Y }, 12);
        draw_ball(unsafe { BALL_X }, unsafe { BALL_Y }, 14);
        // Draw fly spectator on top
        crate::fly::erase_footprint();
        crate::fly::draw_fly_pub();
        draw_hud();
        let (mx, my, _) = crate::mouse::pos();
        crate::console::draw_mouse_cursor(mx, my);

        let t0 = llama::rdtsc();
        while llama::rdtsc().wrapping_sub(t0) < 12_000_000 {}
    }
    console::clear_canvas();
    console::puts("pong vs fly exited\n");
}
