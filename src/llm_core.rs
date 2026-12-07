//! tinyllm13m integer inference core (Rust, `#![no_std]`, no floats, no heap).
//!
//! One transformer layer Llama-style (arnir0/Tiny-LLM, MIT), 12,988,992 params,
//! converted to **per-row Q8** weights + **Q16.16** norms/activations + Q15
//! tables by `convert_llm`.
//!
//! Scaling conventions (all integer):
//!   activations x: i32 Q16.16     (x_real = x / 65536)
//!   weights w_i8:  i8  Q8 per output row (w_real = w_q * scale; scale_fp32 = scale*2^32)
//!   norms:         i32 Q16.16     (n_real = n / 65536)
//!   rope cos/sin:  i16 Q15
//!   attention exp: i32 Q15
//!   silu lut:      i32 Q16.16
//!
//! `forward_token` returns the argmax token id for the next token.

pub const N_EMBD: usize = 192;
pub const N_HEAD: usize = 2;
pub const N_KV_HEAD: usize = 1;
pub const HEAD_DIM: usize = N_EMBD / N_HEAD; // 96
pub const KV_DIM: usize = N_KV_HEAD * HEAD_DIM; // 96
pub const MLP_DIM: usize = 1024;
pub const VOCAB: usize = 32000;
pub const MAX_POS: usize = 64;
pub const HALF: usize = HEAD_DIM / 2; // 48
pub const INV_SQRT_HEAD_DIM_Q15: i64 = 3_345; // round(32768 / sqrt(96))
pub const SILU_STEPS: usize = 512;
pub const EXP_STEPS: usize = 256;
pub const Q: i64 = 65_536; // 2^16 fixed-point unit

#[derive(Clone, Copy)]
pub struct Tensor<'a> {
    pub data: &'a [i8],
    pub scales: &'a [u32], // per output row, scale * 2^32
}

pub struct LlmWeights<'a> {
    pub embed: Tensor<'a>,
    pub q_proj: Tensor<'a>,
    pub k_proj: Tensor<'a>,
    pub v_proj: Tensor<'a>,
    pub o_proj: Tensor<'a>,
    pub gate: Tensor<'a>,
    pub up: Tensor<'a>,
    pub down: Tensor<'a>,
    pub lm_head: Tensor<'a>,
    pub input_norm: &'a [i32],   // Q16.16
    pub post_attn_norm: &'a [i32],
    pub final_norm: &'a [i32],
    pub rope_cos: &'a [i16],
    pub rope_sin: &'a [i16],
    pub exp_lut: &'a [i32],      // Q15 exp(-x), x in [-16,0]
    pub silu_lut: &'a [i32],     // Q16.16 silu
}

pub struct KvCache {
    pub k: [[i32; KV_DIM]; MAX_POS],
    pub v: [[i32; KV_DIM]; MAX_POS],
}

impl KvCache {
    pub const fn new() -> Self { KvCache { k: [[0; KV_DIM]; MAX_POS], v: [[0; KV_DIM]; MAX_POS] } }
    pub fn clear(&mut self) { *self = KvCache::new(); }
}

#[inline(always)]
fn clamp_i32(v: i64, lo: i32, hi: i32) -> i32 {
    if v < lo as i64 { lo } else if v > hi as i64 { hi } else { v as i32 }
}

#[inline(always)]
fn isqrt(v: u64) -> u64 {
    let mut x = v; let mut r = 0u64; let mut b = 1u64 << 62;
    while b > v { b >>= 2; }
    while b != 0 {
        if x >= r + b { x -= r + b; r = (r >> 1) + b; } else { r >>= 1; }
        b >>= 2;
    }
    r
}

#[inline(always)]
fn div_round(num: i64, den: i64) -> i32 {
    if den == 0 { return 0; }
    if num >= 0 { clamp_i32((num + den / 2) / den, -2_000_000_000, 2_000_000_000) }
    else { clamp_i32(-((-num + den / 2) / den), -2_000_000_000, 2_000_000_000) }
}

pub const BLOCK: usize = 32;

/// Dot product of Q16.16 activations `x` with Q8 row `w`, per-32-block rescaled
/// to Q16.16 out. `block_scales` has in_dim/32 Q32 scales for this output row.
pub fn dot_q8_row(x: &[i32], w_row: &[i8], block_scales: &[u32]) -> i32 {
    let in_dim = x.len().min(w_row.len());
    let n_blocks = in_dim / BLOCK;
    let mut acc_total: i64 = 0;
    let mut b = 0usize;
    while b < n_blocks {
        let base = b * BLOCK;
        let mut acc_b: i64 = 0;
        let mut j = 0usize;
        while j < BLOCK {
            acc_b += x[base + j] as i64 * w_row[base + j] as i64;
            j += 1;
        }
        acc_total += (acc_b * block_scales[b] as i64) >> 32;
        b += 1;
    }
    clamp_i32(acc_total, -2_000_000_000, 2_000_000_000)
}

/// RMSNorm over Q16.16 x with Q16.16 per-element gain. eps real 1e-5.
pub fn rmsnorm<const N: usize>(x: &[i32], norm_q16: &[i32]) -> [i32; N] {
    let mut ss: u64 = 0;
    for &xi in x.iter().take(N) {
        let v = xi as i64;
        ss += (v * v) as u64;      // Q32.32 per element
    }
    let ms_q32 = ss / N as u64;    // ΣX²/n ; X=x_real*2^16
    // RMS_X(Q16.16) = sqrt(ms_q32 / 2^32 + eps) * 2^16 = sqrt(ms_q32 + eps*2^32)
    let eps_q32: u64 = 43;   // round(1e-5 * 2^32)
    let rms_x = isqrt(ms_q32 + eps_q32).max(1);
    let mut out = [0i32; N];
    for i in 0..N {
        let num = x[i] as i64 * norm_q16[i] as i64;
        let denom = rms_x as i64;
        let v = if num >= 0 { (num + denom / 2) / denom } else { -((-num + denom / 2) / denom) };
        out[i] = clamp_i32(v, -2_000_000_000, 2_000_000_000);
    }
    out
}

/// SiLU(gate)*up -> Q16.16 hidden, using shared LUT for silu(gate).
pub fn silu_mul(gate_x: &[i32], up_x: &[i32], silu_lut: &[i32], out: &mut [i32]) {
    let n = gate_x.len().min(up_x.len()).min(out.len());
    for i in 0..n {
        let x = gate_x[i] as i64;
        // LUT input real range [-8,8]; LUT[k]: real = k/32 - 8
        // key k = (x_real + 8) * 32 = (x_X + 8*65536) / 2048
        let key = (x + 524_288) >> 11;
        let key = if key < 0 { 0 } else if key >= SILU_STEPS as i64 { (SILU_STEPS - 1) as i64 } else { key } as usize;
        let s = silu_lut[key];                // Q16.16 silu(gate)
        out[i] = clamp_i32((s as i64 * up_x[i] as i64) >> 16, -2_000_000_000, 2_000_000_000);
    }
}

/// RoPE on one head in place (Q16.16 values, Q15 cos/sin; pos bounded).
pub fn rope_head(x: &mut [i32], pos: usize, cos_tab: &[i16], sin_tab: &[i16]) {
    let p = if pos < MAX_POS { pos } else { MAX_POS - 1 };
    let base = p * HALF;
    for i in 0..HALF {
        let cosv = cos_tab[base + i] as i64;
        let sinv = sin_tab[base + i] as i64;
        let x1 = x[i] as i64;
        let x2 = x[i + HALF] as i64;
        let r1 = (x1 * cosv - x2 * sinv) >> 15;
        let r2 = (x1 * sinv + x2 * cosv) >> 15;
        x[i] = clamp_i32(r1, -2_000_000_000, 2_000_000_000);
        x[i + HALF] = clamp_i32(r2, -2_000_000_000, 2_000_000_000);
    }
}

/// Scaled dot-product attention for one query head against cached KV.
pub fn attention_head(
    q: &[i32],
    k_cache: &[[i32; KV_DIM]; MAX_POS],
    v_cache: &[[i32; KV_DIM]; MAX_POS],
    pos: usize,
    kv_off: usize,
    exp_lut: &[i32],
    out: &mut [i32],
) {
    let len = if pos + 1 < MAX_POS { pos + 1 } else { MAX_POS };
    let mut scores = [0i32; MAX_POS];
    let mut smax = i32::MIN;
    for t in 0..len {
        let mut acc: i64 = 0;
        let krow = &k_cache[t][kv_off..kv_off + HEAD_DIM];
        for i in 0..HEAD_DIM { acc += q[i] as i64 * krow[i] as i64; }
        // score_X(Q16.16) = acc * inv_sqrt96 / 2^16  =  acc * inv_sqrt96_q15 >> 31
        let score = ((acc * INV_SQRT_HEAD_DIM_Q15) >> 31) as i32;
        scores[t] = score;
        if score > smax { smax = score; }
    }
    let mut denom: i64 = 0;
    let mut exps = [0i32; MAX_POS];
    for t in 0..len {
        let dx = scores[t].saturating_sub(smax);   // <=0 Q16.16
        let dx_pos = -dx;
        // key = (-(score-smax)) * 16 ; score_X=X16.16; want k for x=dx_real in [-16,0]
        // k = -dx_real * 16 = -(dx_X / 65536) * 16 = -dx_X >> 12
        let key = ((dx_pos as i64) >> 12).clamp(0, (EXP_STEPS - 1) as i64) as usize;
        let e = exp_lut[key];
        exps[t] = e;
        denom += e as i64;
    }
    let denom = if denom == 0 { 1 } else { denom };
    for j in 0..HEAD_DIM { out[j] = 0; }
    let mut acc = [0i64; HEAD_DIM];
    for t in 0..len {
        let e = exps[t] as i64;
        let vrow = &v_cache[t][kv_off..kv_off + HEAD_DIM];
        for j in 0..HEAD_DIM { acc[j] += e * vrow[j] as i64; }
    }
    for j in 0..HEAD_DIM { out[j] = clamp_i32(acc[j] / denom, -2_000_000_000, 2_000_000_000); }
}

/// Embed per-row Q8 word row -> Q16.16 activation vector.
pub fn embed_row(w: Tensor, token: u32, out: &mut [i32; N_EMBD]) {
    let tok = (token as usize).min(VOCAB - 1);
    let row = &w.data[tok * N_EMBD..(tok + 1) * N_EMBD];
    let scales_base = tok * (N_EMBD / BLOCK);
    for j in 0..N_EMBD {
        let s = w.scales[scales_base + j / BLOCK] as i64;
        let v = (row[j] as i64 * s) >> 16;   // W_q * S * 2^32 >>16 = W_q*S*2^16
        out[j] = clamp_i32(v, -2_000_000_000, 2_000_000_000);
    }
}

/// Repetition penalty for the argmax: a candidate already in the recent
/// window loses `1<<24` of score. Pure, so the penalty is testable without
/// weights — on a crafted window the penalized winner changes.
pub fn penalized_score(acc: i64, idx: u32, recent: &[u32]) -> i64 {
    if recent.contains(&idx) { acc - (1i64 << 24) } else { acc }
}

/// True when any 3-token sequence occurs at least twice in `ids`.
/// Greedy decoding on a weak base falls into exactly these loops.
pub fn has_repeated_trigram(ids: &[u32]) -> bool {
    if ids.len() < 6 { return false; }
    for i in 0..=ids.len() - 3 {
        for j in i + 1..=ids.len() - 3 {
            if ids[i] == ids[j] && ids[i + 1] == ids[j + 1] && ids[i + 2] == ids[j + 2] {
                return true;
            }
        }
    }
    false
}

/// Push `id` into the fixed recent-token window (shift-left when full).
pub fn push_recent(window: &mut [u32; 24], len: &mut usize, id: u32) {
    if *len < window.len() {
        window[*len] = id;
        *len += 1;
    } else {
        window.copy_within(1.., 0);
        window[window.len() - 1] = id;
    }
}

/// One forward step. Returns argmax token id. `cache` holds KV for pos 0..=pos.
pub fn forward_token(w: &LlmWeights, cache: &mut KvCache, token: u32, pos: usize) -> u32 {
    forward_token_inner(w, cache, token, pos, &[])
}

/// As `forward_token`, but candidates already in `recent` (the last
/// generated ids) are penalized in the lm_head argmax. This is the loop
/// guard greedy decoding needs: the penalized winner can change.
pub fn forward_token_penalized(w: &LlmWeights, cache: &mut KvCache, token: u32, pos: usize, recent: &[u32]) -> u32 {
    forward_token_inner(w, cache, token, pos, recent)
}

fn forward_token_inner(w: &LlmWeights, cache: &mut KvCache, token: u32, pos: usize, recent: &[u32]) -> u32 {
    let pos = if pos >= MAX_POS { MAX_POS - 1 } else { pos };
    let mut x = [0i32; N_EMBD];
    embed_row(w.embed, token, &mut x);

    let xn = rmsnorm::<N_EMBD>(&x, w.input_norm);

    let mut q = [0i32; N_EMBD];
    let mut k = [0i32; KV_DIM];
    let mut v = [0i32; KV_DIM];
    for o in 0..N_EMBD {
        let row = &w.q_proj.data[o * N_EMBD..(o + 1) * N_EMBD];
        let srow = &w.q_proj.scales[o * (N_EMBD / BLOCK)..(o + 1) * (N_EMBD / BLOCK)];
        q[o] = dot_q8_row(&xn, row, srow);
    }
    for o in 0..KV_DIM {
        let rowk = &w.k_proj.data[o * N_EMBD..(o + 1) * N_EMBD];
        let sk = &w.k_proj.scales[o * (N_EMBD / BLOCK)..(o + 1) * (N_EMBD / BLOCK)];
        k[o] = dot_q8_row(&xn, rowk, sk);
        let rowv = &w.v_proj.data[o * N_EMBD..(o + 1) * N_EMBD];
        let sv = &w.v_proj.scales[o * (N_EMBD / BLOCK)..(o + 1) * (N_EMBD / BLOCK)];
        v[o] = dot_q8_row(&xn, rowv, sv);
    }

    for h in 0..N_HEAD {
        let off = h * HEAD_DIM;
        rope_head(&mut q[off..off + HEAD_DIM], pos, w.rope_cos, w.rope_sin);
    }
    for h in 0..N_KV_HEAD {
        let off = h * HEAD_DIM;
        rope_head(&mut k[off..off + HEAD_DIM], pos, w.rope_cos, w.rope_sin);
    }

    cache.k[pos] = k;
    cache.v[pos] = v;

    let kv_group = N_HEAD / N_KV_HEAD;
    let mut attn = [0i32; N_EMBD];
    for h in 0..N_HEAD {
        let kv_head = h / kv_group;
        let kv_off = kv_head * HEAD_DIM;
        let qoff = h * HEAD_DIM;
        let mut head_out = [0i32; HEAD_DIM];
        attention_head(
            &q[qoff..qoff + HEAD_DIM],
            &cache.k, &cache.v,
            pos, kv_off, w.exp_lut, &mut head_out,
        );
        for j in 0..HEAD_DIM { attn[qoff + j] = head_out[j]; }
    }

    let mut attn_proj = [0i32; N_EMBD];
    for o in 0..N_EMBD {
        let row = &w.o_proj.data[o * N_EMBD..(o + 1) * N_EMBD];
        let srow = &w.o_proj.scales[o * (N_EMBD / BLOCK)..(o + 1) * (N_EMBD / BLOCK)];
        attn_proj[o] = dot_q8_row(&attn, row, srow);
    }
    for i in 0..N_EMBD { x[i] = x[i].saturating_add(attn_proj[i]); }

    let xn2 = rmsnorm::<N_EMBD>(&x, w.post_attn_norm);
    let mut gate = [0i32; MLP_DIM];
    let mut up = [0i32; MLP_DIM];
    for o in 0..MLP_DIM {
        let rowg = &w.gate.data[o * N_EMBD..(o + 1) * N_EMBD];
        let sg = &w.gate.scales[o * (N_EMBD / BLOCK)..(o + 1) * (N_EMBD / BLOCK)];
        gate[o] = dot_q8_row(&xn2, rowg, sg);
        let rowu = &w.up.data[o * N_EMBD..(o + 1) * N_EMBD];
        let su = &w.up.scales[o * (N_EMBD / BLOCK)..(o + 1) * (N_EMBD / BLOCK)];
        up[o] = dot_q8_row(&xn2, rowu, su);
    }
    let mut h = [0i32; MLP_DIM];
    silu_mul(&gate, &up, w.silu_lut, &mut h);
    let mut mlp_out = [0i32; N_EMBD];
    for o in 0..N_EMBD {
        let row = &w.down.data[o * MLP_DIM..(o + 1) * MLP_DIM];
        let srow = &w.down.scales[o * (MLP_DIM / BLOCK)..(o + 1) * (MLP_DIM / BLOCK)];
        mlp_out[o] = dot_q8_row(&h, row, srow);
    }
    for i in 0..N_EMBD { x[i] = x[i].saturating_add(mlp_out[i]); }

    let xn_final = rmsnorm::<N_EMBD>(&x, w.final_norm);

    let mut best: i64 = i64::MIN;
    let mut best_idx: u32 = 0;
    let bpr = N_EMBD / BLOCK;   // blocks per output row
    for o in 0..VOCAB {
        let row = &w.lm_head.data[o * N_EMBD..(o + 1) * N_EMBD];
        let srow = &w.lm_head.scales[o * bpr..(o + 1) * bpr];
        let mut acc_total: i64 = 0;
        let mut b = 0usize;
        while b < bpr {
            let base = b * BLOCK;
            let mut acc_b: i64 = 0;
            let mut j = 0usize;
            while j < BLOCK { acc_b += xn_final[base + j] as i64 * row[base + j] as i64; j += 1; }
            acc_total += (acc_b * srow[b] as i64) >> 32;
            b += 1;
        }
        let adj = penalized_score(acc_total, o as u32, recent);
        if adj > best { best = adj; best_idx = o as u32; }
    }
    best_idx
}
