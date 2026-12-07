//! tinyllm13m — one-layer Llama integer inference in ring-0 (Rust, no_std,
//! no floats, no heap). Weights embedded from `src/tinyllm13m.bin`
//! (converted per-32-block Q8 + Q16.16 norms from arnir0/Tiny-LLM, MIT).
//!
//! `llm <prompt>`                   - tokenize in-kernel (llm_tok), generate, decode, draw.
//! `llm ids <n> <tok1> <tok2> ...`  - greedy-generate n tokens from token ids.
//! `llm`                            - print model + status.

use crate::llm_core::*;
use crate::serial;

static WEIGHTS_BIN: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/tinyllm13m.bin"));

const BPR_EMBED: usize = N_EMBD / BLOCK;      // 6
const BPR_MLP: usize = MLP_DIM / BLOCK;       // 32

// .bss scale tables (filled at boot)
static mut EMBED_SCALES: [u32; VOCAB * BPR_EMBED] = [0; VOCAB * BPR_EMBED];
static mut Q_SCALES: [u32; N_EMBD * BPR_EMBED] = [0; N_EMBD * BPR_EMBED];
static mut K_SCALES: [u32; KV_DIM * BPR_EMBED] = [0; KV_DIM * BPR_EMBED];
static mut V_SCALES: [u32; KV_DIM * BPR_EMBED] = [0; KV_DIM * BPR_EMBED];
static mut O_SCALES: [u32; N_EMBD * BPR_EMBED] = [0; N_EMBD * BPR_EMBED];
static mut GATE_SCALES: [u32; MLP_DIM * BPR_EMBED] = [0; MLP_DIM * BPR_EMBED];
static mut UP_SCALES: [u32; MLP_DIM * BPR_EMBED] = [0; MLP_DIM * BPR_EMBED];
static mut DOWN_SCALES: [u32; N_EMBD * BPR_MLP] = [0; N_EMBD * BPR_MLP];
static mut HEAD_SCALES: [u32; VOCAB * BPR_EMBED] = [0; VOCAB * BPR_EMBED];
static mut IN_NORM: [i32; N_EMBD] = [0; N_EMBD];
static mut POST_NORM: [i32; N_EMBD] = [0; N_EMBD];
static mut FIN_NORM: [i32; N_EMBD] = [0; N_EMBD];

static mut KV_CACHE: KvCache = KvCache::new();
static mut W: LlmWeights<'static> = LlmWeights {
    embed: Tensor { data: &[], scales: &[] },
    q_proj: Tensor { data: &[], scales: &[] },
    k_proj: Tensor { data: &[], scales: &[] },
    v_proj: Tensor { data: &[], scales: &[] },
    o_proj: Tensor { data: &[], scales: &[] },
    gate: Tensor { data: &[], scales: &[] },
    up: Tensor { data: &[], scales: &[] },
    down: Tensor { data: &[], scales: &[] },
    lm_head: Tensor { data: &[], scales: &[] },
    input_norm: &[],
    post_attn_norm: &[],
    final_norm: &[],
    rope_cos: &[],
    rope_sin: &[],
    exp_lut: &[],
    silu_lut: &[],
};
static mut INIT_DONE: bool = false;

#[inline(always)]
fn rd_u32(b: &[u8], off: &mut usize) -> u32 {
    let v = u32::from_le_bytes([b[*off], b[*off + 1], b[*off + 2], b[*off + 3]]);
    *off += 4; v
}

unsafe fn as_i8_slice(b: &'static [u8]) -> &'static [i8] {
    unsafe { &*(b as *const [u8] as *const [i8]) }
}

fn read_i8_tensor<'a>(b: &'static [u8], off: &mut usize, scales: &'a mut [u32]) -> &'static [i8] {
    let n_rows = rd_u32(b, off) as usize;
    let n_cols = rd_u32(b, off) as usize;
    let n_scales = n_rows * (n_cols / BLOCK);
    let mut k = 0usize;
    while k < n_scales && k < scales.len() {
        scales[k] = rd_u32(b, off);
        k += 1;
    }
    let len = rd_u32(b, off) as usize;
    let payload = &b[*off..*off + len];
    *off += len;
    unsafe { as_i8_slice(payload) }
}

fn read_i32_vec(b: &[u8], off: &mut usize, out: &mut [i32]) {
    let len = rd_u32(b, off) as usize;
    let mut k = 0usize;
    while k < len && k < out.len() {
        out[k] = i32::from_le_bytes([b[*off], b[*off + 1], b[*off + 2], b[*off + 3]]);
        *off += 4; k += 1;
    }
    // skip any excess
    while k < len { *off += 4; k += 1; }
}

pub fn init() {
    if unsafe { INIT_DONE } { return; }
    let b = WEIGHTS_BIN;
    let mut off = 0usize;
    let magic = rd_u32(b, &mut off);
    if magic != 0x4C4C4D38 { serial::puts("[LLM] bad magic\r\n"); return; }
    let _version = rd_u32(b, &mut off);

    unsafe {
        let embed_data = read_i8_tensor(b, &mut off, &mut EMBED_SCALES[..]);
        let q_data = read_i8_tensor(b, &mut off, &mut Q_SCALES[..]);
        let k_data = read_i8_tensor(b, &mut off, &mut K_SCALES[..]);
        let v_data = read_i8_tensor(b, &mut off, &mut V_SCALES[..]);
        let o_data = read_i8_tensor(b, &mut off, &mut O_SCALES[..]);
        let gate_data = read_i8_tensor(b, &mut off, &mut GATE_SCALES[..]);
        let up_data = read_i8_tensor(b, &mut off, &mut UP_SCALES[..]);
        let down_data = read_i8_tensor(b, &mut off, &mut DOWN_SCALES[..]);
        let head_data = read_i8_tensor(b, &mut off, &mut HEAD_SCALES[..]);
        read_i32_vec(b, &mut off, &mut IN_NORM[..]);
        read_i32_vec(b, &mut off, &mut POST_NORM[..]);
        read_i32_vec(b, &mut off, &mut FIN_NORM[..]);

        let p = &raw mut W;
        (*p).embed = Tensor { data: embed_data, scales: &EMBED_SCALES[..] };
        (*p).q_proj = Tensor { data: q_data, scales: &Q_SCALES[..] };
        (*p).k_proj = Tensor { data: k_data, scales: &K_SCALES[..] };
        (*p).v_proj = Tensor { data: v_data, scales: &V_SCALES[..] };
        (*p).o_proj = Tensor { data: o_data, scales: &O_SCALES[..] };
        (*p).gate = Tensor { data: gate_data, scales: &GATE_SCALES[..] };
        (*p).up = Tensor { data: up_data, scales: &UP_SCALES[..] };
        (*p).down = Tensor { data: down_data, scales: &DOWN_SCALES[..] };
        (*p).lm_head = Tensor { data: head_data, scales: &HEAD_SCALES[..] };
        (*p).input_norm = &IN_NORM[..];
        (*p).post_attn_norm = &POST_NORM[..];
        (*p).final_norm = &FIN_NORM[..];
        (*p).rope_cos = &crate::llm_tables::ROPE_COS_Q15[..];
        (*p).rope_sin = &crate::llm_tables::ROPE_SIN_Q15[..];
        (*p).exp_lut = &crate::llm_tables::EXP_Q15[..];
        (*p).silu_lut = &crate::llm_tables::SILU_LUT_Q16[..];
        (*&raw mut KV_CACHE).clear();
        INIT_DONE = true;
    }
    serial::puts("[LLM] tinyllm13m ready\r\n");
}

/// Called from the shell `llm` command.
pub fn run(line: &str) -> bool {
    init();
    let rest = match line.strip_prefix("llm") { Some(r) => r.trim(), None => return false };
    if rest.is_empty() || rest == "status" { print_status(); return true; }
    if let Some(rest) = rest.strip_prefix("ids ") {
        let mut toks = rest.split_whitespace();
        let n: usize = toks.next().and_then(|s| s.parse().ok()).unwrap_or(0).min(32);
        let mut prompt = [0u32; 48];
        let mut prompt_len = 0usize;
        for t in toks {
            if let Ok(v) = t.parse::<u32>() {
                if prompt_len < prompt.len() { prompt[prompt_len] = v; prompt_len += 1; }
            }
        }
        if n == 0 || prompt_len == 0 { serial::puts("usage: llm ids <n> <tok1> [tok2...]\r\n"); return true; }
        let _ = generate(&prompt[..prompt_len], n);
        return true;
    }
    // llm <prompt> — tokenize in-kernel, generate, decode, draw the exchange.
    let mut prompt_ids = [0u32; 48];
    let n_ids = crate::llm_tok::encode(rest, true, &mut prompt_ids);
    if n_ids == 0 {
        serial::puts("usage: llm <prompt> | llm ids <n> <tok1> [tok2...] | llm status\r\n");
        return true;
    }
    let (gen, gen_len) = generate(&prompt_ids[..n_ids], 24);
    let mut dec = [0u8; 512];
    let dn = crate::llm_tok::decode(&gen[..gen_len], &mut dec);
    // Display buffer: prompt + space + answer, non-ASCII shown as '?'.
    let mut disp = [0u8; 768];
    let mut dl = 0usize;
    for &b in rest.as_bytes() {
        if dl < disp.len() { disp[dl] = if b < 128 { b } else { b'?' }; dl += 1; }
    }
    if dl < disp.len() { disp[dl] = b' '; dl += 1; }
    let mut j = 0usize;
    while j < dn {
        if dl < disp.len() { disp[dl] = if dec[j] < 128 { dec[j] } else { b'?' }; dl += 1; }
        j += 1;
    }
    if let Ok(text) = core::str::from_utf8(&disp[..dl]) {
        serial::puts("[LLM] ");
        serial::puts(text);
        serial::puts("\r\n");
        draw_llm_text(text);
        crate::console::puts(text);
        crate::console::puts("\n");
    }
    true
}

/// Draw prompt+answer like the `say` banner: header line, wrapped body.
fn draw_llm_text(text: &str) {
    crate::fly::erase_footprint();
    crate::stigmergy::set_reply_active(true);
    crate::hooks::clear_frame();
    crate::console::clear_banner();
    crate::console::draw_text(24, crate::console::TEXT_BAND_Y0, "LLM:", crate::console::LIGHT_CYAN);
    let max_chars = (crate::console::canvas_width().saturating_sub(24 + 8)) / crate::console::CELL_W_PX;
    let max_chars = if max_chars < 8 { 8 } else { max_chars };
    let mut row_y = crate::console::TEXT_BAND_Y0 + 32;
    let mut start = 0usize;
    while start < text.len() && row_y + 16 <= crate::console::TEXT_BAND_Y1 {
        let mut end = start;
        let mut count = 0usize;
        for (off, ch) in text[start..].char_indices() {
            if count >= max_chars { break; }
            end = start + off + ch.len_utf8();
            count += 1;
        }
        let mut break_at = end;
        if end < text.len() {
            if let Some(sp) = text[start..end].rfind(' ') {
                if sp > start { break_at = start + sp; }
            }
        }
        let slice = text[start..break_at].trim();
        if !slice.is_empty() {
            crate::console::draw_text(24, row_y, slice, crate::console::YELLOW);
        }
        row_y += crate::console::LINE_PITCH_PX;
        start = break_at;
        while start < text.len() && text.as_bytes()[start] == b' ' { start += 1; }
        if break_at == start { start += 1; }
    }
    // Same footprint bookkeeping as `say`: next banner clears all these
    // rows, and draw-text ops cannot overprint them meanwhile.
    crate::console::note_banner(row_y);
}

fn print_status() {
    serial::puts("[LLM] tinyllm13m one-layer llama, params=12988992, weights=Q8_0(block32)+Q16.16, ctx=64, vocab=32000\r\n");
    serial::puts("[LLM] image sha weights="); serial::puts("embedded"); serial::puts("\r\n");
}

fn generate(prompt_ids: &[u32], n: usize) -> ([u32; 32], usize) {
    let mut generated = [0u32; 32];
    unsafe {
        (*&raw mut KV_CACHE).clear();
        let mut pos = 0usize;
        let mut last = 0u32;
        let p = &raw mut W;
        let p = match p.as_mut() { Some(p) => p, None => return (generated, 0) };
        let kv = &raw mut KV_CACHE;
        let kv = match kv.as_mut() { Some(k) => k, None => return (generated, 0) };

        let mut i = 0usize;
        while i < prompt_ids.len() && pos < MAX_POS {
            last = forward_token(p, kv, prompt_ids[i], pos);
            pos += 1; i += 1;
        }
        serial::puts("[LLM] prompt_len="); serial::put_hex(prompt_ids.len() as u64); serial::puts("\r\n");
        serial::puts("[LLM-OUT]");
        // Repetition control: the last 24 generated ids are penalized in
        // the argmax, and generation stops outright when a 3-gram repeats.
        // Greedy decoding on this base otherwise locks into spoken loops.
        let mut recent = [0u32; 24];
        let mut recent_len = 0usize;
        // `last` (forward on last prompt token) predicts generated token 1.
        let mut fed = last;
        let mut printed = 0usize;
        while printed < n && pos < MAX_POS {
            if printed > 0 {
                let pred = forward_token_penalized(p, kv, fed, pos, &recent[..recent_len]);
                fed = pred;
                pos += 1;
            }
            serial::puts(" "); serial::put_hex(fed as u64);
            if printed < generated.len() { generated[printed] = fed; }
            printed += 1;
            push_recent(&mut recent, &mut recent_len, fed);
            if has_repeated_trigram(&generated[..printed.min(generated.len())]) {
                serial::puts("\r\n[LLM] stopped: repetition\r\n[LLM-OUT-END]");
                break;
            }
        }
        serial::puts("\r\n");
        (generated, printed.min(generated.len()))
    }
}
