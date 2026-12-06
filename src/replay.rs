//! TRPL v1 deterministic replay.
//!
//! The stream is RAM-only and travels over COM1 as shell commands, so no
//! filesystem is involved. `replay save` prints the exact command stream
//! that `replay begin|data|crc|final|end` consumes and verifies.
//!
//! One input byte per tick, bots cost zero bytes (they are deterministic
//! from the seed), and a CRC32 chain every 600 ticks localizes divergence.

use crate::cycles;
use crate::serial;

const LOAD_MAX: usize = cycles::REC_MAX;
const LOAD_CRC_MAX: usize = 8;

static mut LOAD_IN: [u8; LOAD_MAX] = [0; LOAD_MAX];
static mut LOAD_LEN: usize = 0;
static mut LOAD_SEED: u64 = 0;
static mut LOAD_TICKS: usize = 0;
static mut LOAD_RULES: u32 = 0;
static mut LOAD_CRC: [u32; 8] = [0; 8];
static mut LOAD_CRC_N: usize = 0;
static mut LOAD_FINAL: u32 = 0;
static mut LOAD_HAS_FINAL: bool = false;

const HEX: [u8; 16] = *b"0123456789abcdef";

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn parse_hex_u64(s: &str) -> Option<u64> {
    let s = s.trim();
    let s = s.strip_prefix("0x").unwrap_or(s);
    if s.is_empty() { return None; }
    let mut v = 0u64;
    for c in s.bytes() {
        v = v.checked_mul(16)?.checked_add(hex_val(c)? as u64)?;
    }
    Some(v)
}

fn print_hex_bytes(bytes: &[u8]) {
    for b in bytes {
        let hi = HEX[(b >> 4) as usize] as char;
        let lo = HEX[(b & 0xf) as usize] as char;
        let mut buf = [0u8; 2];
        buf[0] = hi as u8;
        buf[1] = lo as u8;
        serial::puts(core::str::from_utf8(&buf).unwrap_or("??"));
    }
}

fn save() {
    serial::puts("replay begin ");
    serial::put_hex(cycles::rec_seed());
    serial::puts(" ");
    serial::put_hex(cycles::rec_len() as u64);
    serial::puts(" ");
    serial::put_hex(cycles::rec_rules_hash() as u64);
    serial::puts("\r\n");
    let mut i = 0usize;
    while i < cycles::rec_len() {
        let n = (cycles::rec_len() - i).min(64);
        serial::puts("replay data ");
        for k in 0..n {
            let b = cycles::rec_input(i + k);
            let mut buf = [0u8; 2];
            buf[0] = HEX[(b >> 4) as usize];
            buf[1] = HEX[(b & 0xf) as usize];
            serial::puts(core::str::from_utf8(&buf).unwrap_or("??"));
        }
        serial::puts("\r\n");
        i += n;
    }
    for c in 0..cycles::rec_crc_count() {
        serial::puts("replay crc ");
        serial::put_hex(cycles::rec_crc(c) as u64);
        serial::puts("\r\n");
    }
    serial::puts("replay final ");
    serial::put_hex(cycles::rec_final_crc() as u64);
    serial::puts("\r\nreplay end\r\n");
}

fn begin(rest: &str) {
    let mut it = rest.split_whitespace();
    let (Some(seed), Some(ticks), Some(rules)) = (it.next(), it.next(), it.next()) else {
        serial::puts("[REPLAY] usage: replay begin <seed_hex> <ticks> <rules_hash>\r\n");
        return;
    };
    unsafe {
        LOAD_LEN = 0; LOAD_CRC_N = 0; LOAD_HAS_FINAL = false;
        LOAD_SEED = parse_hex_u64(seed).unwrap_or(0);
        LOAD_TICKS = parse_hex_u64(ticks).unwrap_or(0) as usize;
        LOAD_RULES = parse_hex_u64(rules).unwrap_or(0) as u32;
    }
    serial::puts("[REPLAY] begin seed=");
    serial::put_hex(unsafe { LOAD_SEED });
    serial::puts(" ticks=");
    serial::put_hex(unsafe { LOAD_TICKS } as u64);
    serial::puts("\r\n");
}

fn data(rest: &str) {
    for pair in rest.trim().as_bytes().chunks(2) {
        if pair.len() < 2 { break; }
        let (Some(hi), Some(lo)) = (hex_val(pair[0]), hex_val(pair[1])) else { break; };
        unsafe {
            if LOAD_LEN < LOAD_MAX {
                LOAD_IN[LOAD_LEN] = (hi << 4) | lo;
                LOAD_LEN += 1;
            }
        }
    }
}

fn crc(rest: &str) {
    let v = parse_hex_u64(rest).unwrap_or(0) as u32;
    unsafe {
        if LOAD_CRC_N < LOAD_CRC_MAX {
            LOAD_CRC[LOAD_CRC_N] = v;
            LOAD_CRC_N += 1;
        }
    }
}

fn final_crc(rest: &str) {
    unsafe {
        LOAD_FINAL = parse_hex_u64(rest).unwrap_or(0) as u32;
        LOAD_HAS_FINAL = true;
    }
}

fn end() {
    let (seed, rules, len, ticks) = unsafe { (LOAD_SEED, LOAD_RULES, LOAD_LEN, LOAD_TICKS) };
    let mut s = cycles::reset(seed, cycles::DEFAULT_RULES[cycles::R_BOTS] as usize);
    if cycles::rules_hash(&s.rules) != rules {
        serial::puts("[REPLAY] FAIL rules hash mismatch\r\n");
        return;
    }
    let mut next_crc = 0usize;
    for t in 0..len {
        cycles::step(&mut s, unsafe { LOAD_IN[t] });
        if (t + 1) % cycles::CRC_EVERY == 0 && next_crc < unsafe { LOAD_CRC_N } {
            let actual = cycles::state_crc(&s);
            if actual != unsafe { LOAD_CRC[next_crc] } {
                serial::puts("[REPLAY] FAIL at tick ");
                serial::put_hex((t + 1) as u64);
                serial::puts(" expected ");
                serial::put_hex(unsafe { LOAD_CRC[next_crc] } as u64);
                serial::puts(" got ");
                serial::put_hex(actual as u64);
                serial::puts("\r\n");
                return;
            }
            next_crc += 1;
        }
    }
    let final_actual = cycles::state_crc(&s);
    if unsafe { LOAD_HAS_FINAL } && final_actual != unsafe { LOAD_FINAL } {
        serial::puts("[REPLAY] FAIL final crc expected ");
        serial::put_hex(unsafe { LOAD_FINAL } as u64);
        serial::puts(" got ");
        serial::put_hex(final_actual as u64);
        serial::puts("\r\n");
        return;
    }
    if len != ticks {
        serial::puts("[REPLAY] FAIL tick count expected ");
        serial::put_hex(ticks as u64);
        serial::puts(" got ");
        serial::put_hex(len as u64);
        serial::puts("\r\n");
        return;
    }
    serial::puts("[REPLAY] PASS ticks=");
    serial::put_hex(len as u64);
    serial::puts(" crc=");
    serial::put_hex(final_actual as u64);
    serial::puts("\r\n");
}

pub fn cmd(line: &str) -> bool {
    if line == "replay save" { save(); return true; }
    if line == "replay end" { end(); return true; }
    if let Some(rest) = line.strip_prefix("replay begin ") { begin(rest); return true; }
    if let Some(rest) = line.strip_prefix("replay data ") { data(rest); return true; }
    if let Some(rest) = line.strip_prefix("replay crc ") { crc(rest); return true; }
    if let Some(rest) = line.strip_prefix("replay final ") { final_crc(rest); return true; }
    false
}
