//! TINYLLM - the TempleRust swarm-reflex brain.
//!
//! Phase 1: a tiny deterministic integer inference engine living in Ring-0.
//! Three recurrent voters (the swarm) each keep their own state, read the
//! same byte tokens, and vote for the next byte by summed logit. Weights are
//! random-init at build time from a fixed seed - no training yet, no data
//! files, no host calls. Same prompt + same weights = same tokens, forever.
//!
//! The forward pass is pure: it depends only on the prompt bytes passed in.
//! `think` is the interactive shell face; the bridge is not required.

use crate::console;
use crate::serial;

pub const VOCAB: usize = 256;
pub const DIM: usize = 32;
pub const HIDDEN: usize = 48;
pub const VOTERS: usize = 3;
pub const MAX_SEQ: usize = 80;
pub const MAX_PROMPT: usize = 48;
pub const MAX_OUT: usize = 64;
pub const BOS: u8 = 255;

pub const PARAMS: usize = VOCAB * DIM
    + MAX_SEQ * DIM
    + VOTERS * HIDDEN * DIM
    + VOTERS * DIM * HIDDEN
    + VOTERS * HIDDEN;

const SEED: u64 = 0x5445_4D50_4C45_0001; // "TEMPLE" flavour, fixed forever

const fn next_i8(state: &mut u64) -> i8 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let v = ((*state >> 33) & 0xff) as i32;
    ((v >> 1) - 64) as i8
}

const fn build_emb() -> [[i8; DIM]; VOCAB] {
    let mut s = SEED;
    let mut out = [[0i8; DIM]; VOCAB];
    let mut v = 0usize;
    while v < VOCAB {
        let mut d = 0usize;
        while d < DIM {
            out[v][d] = next_i8(&mut s);
            d += 1;
        }
        v += 1;
    }
    out
}

const fn build_pos() -> [[i8; DIM]; MAX_SEQ] {
    let mut s = SEED ^ 0x9090_9090;
    let mut out = [[0i8; DIM]; MAX_SEQ];
    let mut p = 0usize;
    while p < MAX_SEQ {
        let mut d = 0usize;
        while d < DIM {
            out[p][d] = next_i8(&mut s);
            d += 1;
        }
        p += 1;
    }
    out
}

const fn build_w1(voter: usize) -> [[i8; DIM]; HIDDEN] {
    let mut s = SEED ^ (0xA11CE_0000 + voter as u64 * 0x9E37_79B9);
    let mut out = [[0i8; DIM]; HIDDEN];
    let mut h = 0usize;
    while h < HIDDEN {
        let mut d = 0usize;
        while d < DIM {
            out[h][d] = next_i8(&mut s);
            d += 1;
        }
        h += 1;
    }
    out
}

const fn build_w2(voter: usize) -> [[i8; HIDDEN]; DIM] {
    let mut s = SEED ^ (0xB0B5_0000 + voter as u64 * 0x85EB_CA6B);
    let mut out = [[0i8; HIDDEN]; DIM];
    let mut d = 0usize;
    while d < DIM {
        let mut h = 0usize;
        while h < HIDDEN {
            out[d][h] = next_i8(&mut s);
            h += 1;
        }
        d += 1;
    }
    out
}

const fn build_bias(voter: usize) -> [i8; HIDDEN] {
    let mut s = SEED ^ (0xC0FF_EE00 + voter as u64 * 0x27D4_EB2F);
    let mut out = [0i8; HIDDEN];
    let mut h = 0usize;
    while h < HIDDEN {
        out[h] = next_i8(&mut s);
        h += 1;
    }
    out
}

static EMB: [[i8; DIM]; VOCAB] = build_emb();
static POS: [[i8; DIM]; MAX_SEQ] = build_pos();
static W1: [[[i8; DIM]; HIDDEN]; VOTERS] = [build_w1(0), build_w1(1), build_w1(2)];
static W2: [[[i8; HIDDEN]; DIM]; VOTERS] = [build_w2(0), build_w2(1), build_w2(2)];
static BIAS: [[i8; HIDDEN]; VOTERS] = [build_bias(0), build_bias(1), build_bias(2)];

fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn step_state(states: &mut [[i32; DIM]; VOTERS], token: u8, pos: usize) {
    let p = if pos < MAX_SEQ { pos } else { MAX_SEQ - 1 };
    for v in 0..VOTERS {
        let mut input = [0i32; DIM];
        let mut d = 0usize;
        while d < DIM {
            input[d] = EMB[token as usize][d] as i32 * 4 + POS[p][d] as i32;
            d += 1;
        }
        let mut hidden = [0i32; HIDDEN];
        let mut h = 0usize;
        while h < HIDDEN {
            let mut acc = BIAS[v][h] as i32 * 4;
            let mut d2 = 0usize;
            while d2 < DIM {
                acc += W1[v][h][d2] as i32 * input[d2];
                d2 += 1;
            }
            let act = acc >> 8;
            hidden[h] = if act > 0 { clamp(act, 0, 1024) } else { 0 };
            h += 1;
        }
        let mut d3 = 0usize;
        while d3 < DIM {
            let mut acc = 0i32;
            let mut h2 = 0usize;
            while h2 < HIDDEN {
                acc += W2[v][d3][h2] as i32 * hidden[h2];
                h2 += 1;
            }
            let delta = clamp(acc >> 12, -512, 512);
            states[v][d3] = clamp(states[v][d3] / 2 + input[d3] + delta, -1024, 1024);
            d3 += 1;
        }
    }
}

fn allowed(b: u8) -> bool {
    b == b' '
        || (b >= b'a' && b <= b'z')
        || (b >= b'A' && b <= b'Z')
        || (b >= b'0' && b <= b'9')
        || b == b'.'
        || b == b','
        || b == b'?'
        || b == b'!'
        || b == b'\''
        || b == b'-'
}

fn pick(states: &[[i32; DIM]; VOTERS], hist: &[u8]) -> u8 {
    let mut best: u8 = b' ';
    let mut best_score = i32::MIN;
    let mut cand = 0usize;
    while cand < VOCAB {
        let b = cand as u8;
        if allowed(b) {
            let mut score = 0i32;
            for v in 0..VOTERS {
                let mut acc = 0i32;
                let mut d = 0usize;
                while d < DIM {
                    acc += states[v][d] * EMB[cand][d] as i32;
                    d += 1;
                }
                score += acc;
            }
            // Swarm anti-loop: every prior use of a byte taxes its vote.
            // Random weights love two-cycles; taxing the full history
            // forces the voters to move on and keep moving.
            let mut seen = 0i32;
            let mut h = 0usize;
            while h < hist.len() {
                if hist[h] == b {
                    seen += 1;
                }
                h += 1;
            }
            score -= seen * (1 << 20);
            if seen > 0 && hist[hist.len() - 1] == b {
                score -= 1 << 22;
            }
            if score > best_score {
                best_score = score;
                best = b;
            }
        }
        cand += 1;
    }
    best
}

/// Byte-level tokenizer: every byte is its own token (vocab 256).
pub fn tokenize(s: &str, out: &mut [u8]) -> usize {
    let bytes = s.as_bytes();
    let n = bytes.len().min(out.len()).min(MAX_PROMPT);
    let mut i = 0usize;
    while i < n {
        out[i] = bytes[i];
        i += 1;
    }
    n
}

/// Byte-level detokenizer into a caller buffer.
pub fn detokenize(ids: &[u8], out: &mut [u8]) -> usize {
    let n = ids.len().min(out.len());
    let mut i = 0usize;
    while i < n {
        out[i] = ids[i];
        i += 1;
    }
    n
}

/// Pure forward pass. Returns generated token count written to `out`.
pub fn forward(prompt_ids: &[u8], max_tokens: usize, out: &mut [u8]) -> usize {
    let mut states = [[0i32; DIM]; VOTERS];
    let mut pos = 0usize;
    step_state(&mut states, BOS, pos);
    pos += 1;
    let prompt_n = prompt_ids.len().min(MAX_PROMPT);
    let mut i = 0usize;
    while i < prompt_n && pos < MAX_SEQ {
        step_state(&mut states, prompt_ids[i], pos);
        pos += 1;
        i += 1;
    }
    let limit = max_tokens.min(out.len()).min(MAX_OUT);
    let mut made = 0usize;
    while made < limit {
        let tok = pick(&states, &out[..made]);
        out[made] = tok;
        made += 1;
        if pos < MAX_SEQ {
            step_state(&mut states, tok, pos);
            pos += 1;
        }
        if tok == b'.' && made >= 8 {
            break;
        }
    }
    made
}

fn crc_byte(crc: &mut u32, b: u8) {
    *crc ^= b as u32;
    let mut k = 0;
    while k < 8 {
        let lsb = *crc & 1;
        *crc >>= 1;
        if lsb != 0 {
            *crc ^= 0xEDB8_8320;
        }
        k += 1;
    }
}

/// Deterministic hash of every embedded weight (put this in replay headers).
pub fn weights_hash() -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    let mut v = 0usize;
    while v < VOCAB {
        let mut d = 0usize;
        while d < DIM {
            crc_byte(&mut c, EMB[v][d] as u8);
            d += 1;
        }
        v += 1;
    }
    let mut p = 0usize;
    while p < MAX_SEQ {
        let mut d = 0usize;
        while d < DIM {
            crc_byte(&mut c, POS[p][d] as u8);
            d += 1;
        }
        p += 1;
    }
    for voter in 0..VOTERS {
        let mut h = 0usize;
        while h < HIDDEN {
            crc_byte(&mut c, BIAS[voter][h] as u8);
            let mut d = 0usize;
            while d < DIM {
                crc_byte(&mut c, W1[voter][h][d] as u8);
                d += 1;
            }
            h += 1;
        }
        let mut d = 0usize;
        while d < DIM {
            let mut h = 0usize;
            while h < HIDDEN {
                crc_byte(&mut c, W2[voter][d][h] as u8);
                h += 1;
            }
            d += 1;
        }
    }
    !c
}

pub fn output_crc(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    let mut i = 0usize;
    while i < bytes.len() {
        crc_byte(&mut c, bytes[i]);
        i += 1;
    }
    !c
}

pub fn info() {
    serial::puts("[TINYLLM] swarm-reflex voters=");
    serial::put_hex(VOTERS as u64);
    serial::puts(" params=");
    serial::put_hex(PARAMS as u64);
    serial::puts(" weights=");
    serial::put_hex(weights_hash() as u64);
    serial::puts(" vocab=byte256\r\n");
}

/// Shell face: `think <prompt>` draws the reflex answer on the canvas and
/// emits a COM1 receipt the host (or a replay) can verify bit-for-bit.
pub fn think(prompt: &str) {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        console::puts("think <prompt> - the swarm-reflex needs a prompt\n");
        serial::puts("[TINYLLM] empty prompt\r\n");
        return;
    }
    let mut ids = [0u8; MAX_PROMPT];
    let n = tokenize(prompt, &mut ids);
    let mut out = [0u8; MAX_OUT];
    let made = forward(&ids[..n], MAX_OUT, &mut out);
    let text = core::str::from_utf8(&out[..made]).unwrap_or("?");
    console::clear_canvas();
    console::draw_text(24, 24, "TINYLLM SWARM-REFLEX:", console::LIGHT_CYAN);
    let mut line = 0usize;
    let mut i = 0usize;
    while i < made {
        let end = (i + 64).min(made);
        let chunk = core::str::from_utf8(&out[i..end]).unwrap_or("?");
        console::draw_text(24, 56 + line * 24, chunk, console::WHITE);
        line += 1;
        i = end;
    }
    serial::puts("[TINYLLM] tokens=");
    serial::put_hex(made as u64);
    serial::puts(" weights=");
    serial::put_hex(weights_hash() as u64);
    serial::puts(" crc=");
    serial::put_hex(output_crc(&out[..made]) as u64);
    serial::puts("\r\n[TINYLLM-OUT] ");
    serial::puts(text);
    serial::puts(" [/TINYLLM-OUT]\r\n");
}
