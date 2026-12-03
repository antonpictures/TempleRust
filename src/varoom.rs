//! VAROOM — playable pseudo-3D road racer driven by a live HolyRust JIT slot.
//!
//! Unlike static-Rust `maze` and `blocks`, `varoom` renders every 3D road frame
//! through HolyRust JIT machine code:
//! - At boot (when `SLOTS[0]` is still `"cube"`), it runs `VAROOM_V0_SRC`
//!   (naive per-pixel road shader — zero fake sleep loops).
//! - Once a human authorizes `promote` of an accepted optimized shader into
//!   `SLOTS[0]`, `varoom` automatically executes the promoted `SLOTS[0]` JIT
//!   entry point and displays the live per-frame cycle drop on the HUD.

use crate::{console, jit, keyboard, llama, slots};

pub const VAROOM_V0_SRC: &str =
    "host(4,0,0,0);s=0;y=240;while(y<640){x=40;while(x<600){w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;l=m-w;r=m+w;c=2;if(x>=l-16){if(x<r+16){c=4+((y/16+arg)&1)*10;if(x>=l){if(x<r){c=8;}}}}host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s";

fn draw_rect(x0: isize, y0: isize, x1: isize, y1: isize, color: u8) {
    let mut y = y0;
    while y < y1 {
        console::plot_line(x0, y, x1, color);
        y += 1;
    }
}

fn draw_sky_and_car(car_x: isize) {
    // Horizon sky + sun
    draw_rect(40, 140, 600, 240, 9);
    draw_rect(480, 158, 520, 196, 14);
    console::plot_line(40, 239, 600, 11);

    // 16-color race car sprite centered at (car_x, 580)
    // Tires
    draw_rect(car_x - 28, 566, car_x - 18, 582, 7);
    draw_rect(car_x + 18, 566, car_x + 28, 582, 7);
    draw_rect(car_x - 30, 592, car_x - 18, 612, 7);
    draw_rect(car_x + 18, 592, car_x + 30, 612, 7);
    // Red chassis + yellow nose stripe + cyan cockpit
    draw_rect(car_x - 18, 560, car_x + 18, 614, 12);
    draw_rect(car_x - 5, 554, car_x + 5, 614, 14);
    draw_rect(car_x - 12, 574, car_x + 12, 590, 11);
}

fn u64_dec(mut v: u64, out: &mut [u8]) -> usize {
    let mut tmp = [0u8; 20];
    let mut t = 0usize;
    if v == 0 { tmp[0] = b'0'; t = 1; }
    while v > 0 { tmp[t] = b'0' + (v % 10) as u8; t += 1; v /= 10; }
    let mut n = 0usize;
    while n < t && n < out.len() { out[n] = tmp[t - 1 - n]; n += 1; }
    n
}

fn draw_hud(slot_name: &[u8], slot_len: usize, kcycles: u64, speed: i64) {
    console::draw_text(40, 16, "VAROOM  a/d steer  w/s speed  q quit", console::YELLOW);
    let mut line = [0u8; 72];
    let mut n = 0usize;
    for &b in b"slot=" { line[n] = b; n += 1; }
    let sl = slot_len.min(16);
    for i in 0..sl { line[n] = slot_name[i]; n += 1; }
    for &b in b"  road_kcycles=" { line[n] = b; n += 1; }
    n += u64_dec(kcycles, &mut line[n..]);
    for &b in b"  spd=" { line[n] = b; n += 1; }
    n += u64_dec(speed.max(0) as u64, &mut line[n..]);
    if let Ok(s) = core::str::from_utf8(&line[..n]) {
        console::draw_text(40, 32, s, console::LIGHT_CYAN);
    }
}

pub fn varoom_loop() {
    let mut car_x: isize = 320;
    let mut scroll: i64 = 0;
    let mut speed: i64 = 1;
    console::puts("VAROOM (JIT road shader) - a/d steer, w/s speed, q quit\n");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'a' | b'A' => car_x = (car_x - 18).max(90),
                b'd' | b'D' => car_x = (car_x + 18).min(550),
                b'w' | b'W' => speed = (speed + 1).min(4),
                b's' | b'S' => speed = (speed - 1).max(0),
                _ => {}
            }
        }
        let (cycles, slot_label, slot_len) = if let Some((ptr, nm, nlen)) = slots::active_jit_slot() {
            let (c, _ret) = jit::run_entry_timed(ptr, scroll);
            (c, nm, nlen)
        } else {
            let c = jit::bench_source(VAROOM_V0_SRC, scroll).map(|(cy, _)| cy).unwrap_or(0);
            let mut nm = [0u8; 16];
            nm[..9].copy_from_slice(b"varoom_v0");
            (c, nm, 9)
        };
        draw_sky_and_car(car_x);
        draw_hud(&slot_label, slot_len, cycles / 1000, speed);
        scroll = scroll.wrapping_add(speed);
        let t0 = llama::rdtsc();
        while llama::rdtsc().wrapping_sub(t0) < 35_000_000 {}
    }
    console::clear_canvas();
    console::puts("varoom exited\n");
}
