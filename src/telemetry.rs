//! Read-only kernel telemetry for the `holy> inspect` command.
//! Reports facts the kernel already holds. No allocation, no floats.
//! Rendering uses fixed-position glyph blits (draw_text) plus COM1, never
//! `puts`, so the console cursor is NOT advanced and the state digest is
//! unchanged by observation.

use crate::{console, crypto, flapbat, jit, llama, serial, shell, slots, tictactoe};

const X: usize = 648;
const STEP: usize = 10;

fn emit_str(s: &str, row: &mut usize) {
    console::draw_text(X, *row * STEP + 8, s, console::LIGHT_GREEN);
    serial::puts(s);
    serial::puts("\r\n");
    *row += 1;
}

fn emit_bytes(b: &[u8], row: &mut usize) {
    if let Ok(s) = core::str::from_utf8(b) { emit_str(s, row); }
}

fn u64_str(v: u64, out: &mut [u8]) -> usize {
    let mut tmp = [0u8; 20];
    let mut t = 0usize;
    let mut x = v;
    if x == 0 { tmp[0] = b'0'; t = 1; }
    while x > 0 { tmp[t] = b'0' + (x % 10) as u8; t += 1; x /= 10; }
    let mut n = 0usize;
    while n < t && n < out.len() {
        out[n] = tmp[t - 1 - n];
        n += 1;
    }
    n
}

fn line_u64(key: &str, v: u64, row: &mut usize) {
    let mut b = [0u8; 80];
    let kb = key.as_bytes();
    let mut n = 0usize;
    while n < kb.len() && n < b.len() { b[n] = kb[n]; n += 1; }
    if n < b.len() { b[n] = b'='; n += 1; }
    n += u64_str(v, &mut b[n..]);
    emit_bytes(&b[..n], row);
}

fn line_text(key: &str, v: &str, row: &mut usize) {
    let mut b = [0u8; 80];
    let kb = key.as_bytes();
    let vb = v.as_bytes();
    let mut n = 0usize;
    while n < kb.len() && n < b.len() { b[n] = kb[n]; n += 1; }
    if n < b.len() { b[n] = b'='; n += 1; }
    let mut i = 0usize;
    while i < vb.len() && n < b.len() { b[n] = vb[i]; n += 1; i += 1; }
    emit_bytes(&b[..n], row);
}

fn slot_line(label: &str, idx: usize, row: &mut usize) {
    let (valid, name, name_len, hash16, _code_len) = slots::slot_summary(idx);
    let mut nm = [0u8; 16];
    let name_ref = if valid && name_len > 0 && name_len <= 16 {
        nm[..name_len].copy_from_slice(&name[..name_len]);
        core::str::from_utf8(&nm[..name_len]).unwrap_or("-")
    } else {
        "-"
    };

    let mut b = [0u8; 80];
    let mut n = 0usize;
    for &c in label.as_bytes() { if n < b.len() { b[n] = c; n += 1; } }
    for &c in b"_name=" { if n < b.len() { b[n] = c; n += 1; } }
    for &c in name_ref.as_bytes() { if n < b.len() { b[n] = c; n += 1; } }
    emit_bytes(&b[..n], row);

    let mut h = [0u8; 80];
    let mut hn = 0usize;
    for &c in label.as_bytes() { if hn < h.len() { h[hn] = c; hn += 1; } }
    for &c in b"_hash=" { if hn < h.len() { h[hn] = c; hn += 1; } }
    let hv: &[u8] = if valid { &hash16 } else { b"-" };
    for &c in hv { if hn < h.len() { h[hn] = c; hn += 1; } }
    emit_bytes(&h[..hn], row);
}

/// Print telemetry to the framebuffer console and COM1. Returns 0.
pub fn print_inspect() -> i64 {
    // Reset right-pane cursor so repeated `inspect` calls are deterministic;
    // all rendering below uses fixed-position glyph blits, not `puts`.
    console::clear();
    let mut row = 0usize;
    emit_str("TEMPLE RUST INSPECT", &mut row);
    line_text("kernel_version", "0.6", &mut row);

    let boot = slots::boot_hex();
    line_text("boot_id", core::str::from_utf8(&boot).unwrap_or("-"), &mut row);

    line_u64("tick", shell::tick_count(), &mut row);
    line_u64("cycle_counter_rdtsc", llama::rdtsc(), &mut row);

    let (valid, _name, _len, _hash, code_len) = slots::slot_summary(0);
    let hook = if !valid { "none" } else if code_len == 0 { "cube" } else { "jit" };
    line_text("active_hook", hook, &mut row);
    slot_line("active", 0, &mut row);
    slot_line("staging", 1, &mut row);
    slot_line("prev", 2, &mut row);
    line_u64("slot_generation", slots::slot_generation(), &mut row);

    let dig = slots::kernel_state_digest_hex16();
    line_text("state_crc", core::str::from_utf8(&dig).unwrap_or("-"), &mut row);

    let fb = crypto::hex8(console::left_canvas_crc32());
    line_text("framebuffer_crc", core::str::from_utf8(&fb).unwrap_or("-"), &mut row);
    line_u64("framebuffer_width", console::width() as u64, &mut row);
    line_u64("framebuffer_height", console::height() as u64, &mut row);

    line_u64("jit_ready", jit::is_ready() as u64, &mut row);
    let mut names = [0u8; 128];
    let n = jit::skill_names_into(&mut names);
    let mut count = 0u64;
    if n > 0 {
        count = 1;
        for i in 0..n {
            if names[i] == b',' { count += 1; }
        }
    }
    line_u64("skill_slots_used", count, &mut row);
    line_u64("skill_slots_total", jit::SKILL_COUNT as u64, &mut row);
    line_u64("host_table_entries", 11, &mut row);
    let (ff, fc) = flapbat::flap_stats();
    line_u64("flap_frames", ff, &mut row);
    line_u64("flap_collisions", fc, &mut row);
    let (tw, tl, td) = tictactoe::tictactoe_stats();
    line_u64("ttt_wins", tw as u64, &mut row);
    line_u64("ttt_losses", tl as u64, &mut row);
    line_u64("ttt_draws", td as u64, &mut row);

    emit_str("inspect complete", &mut row);
    0
}
