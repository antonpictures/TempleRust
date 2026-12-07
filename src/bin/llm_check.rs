//! Host verification for `llm_core` Q16.16 + per-row Q8. Rust only.

use std::fs;

#[path = "../llm_core.rs"]
mod llm_core;
use llm_core::*;

mod tables { include!("../../src/llm_tables.rs"); }

fn read_u32(b: &[u8], off: &mut usize) -> u32 { let v = u32::from_le_bytes(b[*off..*off+4].try_into().unwrap()); *off += 4; v }

struct Owned {
    embed: Vec<i8>, embed_s: Vec<u32>,
    q: Vec<i8>, q_s: Vec<u32>,
    k: Vec<i8>, k_s: Vec<u32>,
    v: Vec<i8>, v_s: Vec<u32>,
    o: Vec<i8>, o_s: Vec<u32>,
    gate: Vec<i8>, gate_s: Vec<u32>,
    up: Vec<i8>, up_s: Vec<u32>,
    down: Vec<i8>, down_s: Vec<u32>,
    head: Vec<i8>, head_s: Vec<u32>,
    in_norm: Vec<i32>, post_norm: Vec<i32>, fin_norm: Vec<i32>,
}

fn read_i8s(b: &[u8], off: &mut usize, len: usize) -> Vec<i8> { let v: Vec<i8> = b[*off..*off+len].iter().map(|&x| x as i8).collect(); *off += len; v }
fn read_i32s(b: &[u8], off: &mut usize, len: usize) -> Vec<i32> { let mut v = Vec::with_capacity(len); for i in 0..len { v.push(i32::from_le_bytes(b[*off+4*i..*off+4*i+4].try_into().unwrap())); } *off += 4*len; v }

fn load(path: &str) -> Owned {
    let buf = fs::read(path).expect("read llm8");
    let mut off = 0usize;
    assert_eq!(read_u32(&buf, &mut off), 0x4C4C4D38, "magic");
    assert_eq!(read_u32(&buf, &mut off), 1, "version");
    let i8t = |off: &mut usize| {
        let n_rows = read_u32(&buf, off) as usize;
        let n_cols = read_u32(&buf, off) as usize;
        let n_scales = n_rows * (n_cols / 32);
        let mut scales = Vec::with_capacity(n_scales);
        for _ in 0..n_scales { scales.push(read_u32(&buf, off)); }
        let len = read_u32(&buf, off) as usize;
        (scales, read_i8s(&buf, off, len))
    };
    let i32t = |off: &mut usize| { let len = read_u32(&buf, off) as usize; read_i32s(&buf, off, len) };
    let (embed_s, embed) = i8t(&mut off); let (q_s, q) = i8t(&mut off); let (k_s, k) = i8t(&mut off);
    let (v_s, v) = i8t(&mut off); let (o_s, o) = i8t(&mut off); let (gate_s, gate) = i8t(&mut off);
    let (up_s, up) = i8t(&mut off); let (down_s, down) = i8t(&mut off); let (head_s, head) = i8t(&mut off);
    let in_norm = i32t(&mut off); let post_norm = i32t(&mut off); let fin_norm = i32t(&mut off);
    Owned { embed, embed_s, q, q_s, k, k_s, v, v_s, o, o_s, gate, gate_s, up, up_s, down, down_s, head, head_s, in_norm, post_norm, fin_norm }
}

fn weights(o: &Owned) -> LlmWeights<'_> {
    LlmWeights {
        embed: Tensor { data: &o.embed, scales: &o.embed_s },
        q_proj: Tensor { data: &o.q, scales: &o.q_s },
        k_proj: Tensor { data: &o.k, scales: &o.k_s },
        v_proj: Tensor { data: &o.v, scales: &o.v_s },
        o_proj: Tensor { data: &o.o, scales: &o.o_s },
        gate: Tensor { data: &o.gate, scales: &o.gate_s },
        up: Tensor { data: &o.up, scales: &o.up_s },
        down: Tensor { data: &o.down, scales: &o.down_s },
        lm_head: Tensor { data: &o.head, scales: &o.head_s },
        input_norm: &o.in_norm, post_attn_norm: &o.post_norm, final_norm: &o.fin_norm,
        rope_cos: &tables::ROPE_COS_Q15, rope_sin: &tables::ROPE_SIN_Q15,
        exp_lut: &tables::EXP_Q15, silu_lut: &tables::SILU_LUT_Q16,
    }
}

fn rmsnorm_f32<const N: usize>(x: &[f32; N], g: &[f32; N]) -> [f32; N] {
    let ms = x.iter().map(|&v| v*v).sum::<f32>() / N as f32;
    let inv = 1.0 / (ms + 1e-5).sqrt();
    let mut out = [0.0; N]; for i in 0..N { out[i] = x[i] * inv * g[i]; } out
}
fn silu(x: f32) -> f32 { x * (1.0 / (1.0 + (-x).exp())) }

fn test_numeric() {
    let mut xi = [0i32; 192]; let mut xf = [0f32; 192]; let mut gi = [0i32; 192]; let mut gf = [0f32; 192];
    for i in 0..192 { xf[i] = (i as f32 * 0.37).sin() * 0.5 + 0.1; xi[i] = (xf[i] * 65536.0) as i32; gf[i] = 1.0 + 0.1 * ((i % 7) as f32); gi[i] = (gf[i] * 65536.0) as i32; }
    let oi = rmsnorm::<192>(&xi, &gi); let of = rmsnorm_f32::<192>(&xf, &gf);
    let mut maxerr = 0.0f32; for i in 0..192 { let e = (oi[i] as f32 / 65536.0 - of[i]).abs(); if e > maxerr { maxerr = e; } }
    println!("rmsnorm max err: {:.5}", maxerr);

    let lut = tables::SILU_LUT_Q16;
    let mut gate = [0i32; 8]; let mut up = [0i32; 8]; let mut out = [0i32; 8];
    for i in 0..8 { let g = (i as f32 - 4.0) * 0.5; gate[i] = (g * 65536.0) as i32; up[i] = (0.3 * 65536.0) as i32; }
    silu_mul(&gate[..8], &up[..8], &lut, &mut out[..8]);
    let mut maxerr = 0.0f32;
    for i in 0..8 { let x = gate[i] as f32 / 65536.0; let u = up[i] as f32 / 65536.0; let e = (silu(x)*u - out[i] as f32 / 65536.0).abs(); if e > maxerr { maxerr = e; } }
    println!("silu*up max err: {:.5}", maxerr);

    let pos = 3usize; let half = 48;
    let mut qi = [0i32; 96]; let mut qf = [0f32; 96];
    for i in 0..96 { let v = (i as f32 * 0.11).sin() * 0.4; qi[i] = (v * 65536.0) as i32; qf[i] = v; }
    let mut qi_out = qi; rope_head(&mut qi_out, pos, &tables::ROPE_COS_Q15, &tables::ROPE_SIN_Q15);
    let x1: Vec<f32> = qf[..half].to_vec(); let x2: Vec<f32> = qf[half..].to_vec(); let mut qf_out = qf;
    for i in 0..half { let inv_freq = 1.0f32 / 10000f32.powf(i as f32 / half as f32); let angle = pos as f32 * inv_freq; let (c, s) = (angle.cos(), angle.sin()); let a = x1[i]; let b = x2[i]; qf_out[i] = a * c - b * s; qf_out[i + half] = a * s + b * c; }
    let mut maxerr = 0.0f32; for i in 0..96 { let e = (qi_out[i] as f32 / 65536.0 - qf_out[i]).abs(); if e > maxerr { maxerr = e; } }
    println!("rope max err: {:.5}", maxerr);

    // attention len1
    let mut k_cache = [[0i32; KV_DIM]; MAX_POS]; let mut v_cache = [[0i32; KV_DIM]; MAX_POS];
    let mut q1 = [0i32; HEAD_DIM]; let mut v1 = [0i32; KV_DIM];
    for i in 0..HEAD_DIM { q1[i] = (i as i32 - 48) * 400; v1[i] = (i as i32 * 300) - 9600; }
    k_cache[0][..HEAD_DIM].copy_from_slice(&q1); v_cache[0][..HEAD_DIM].copy_from_slice(&v1[..HEAD_DIM]);
    let mut aout = [0i32; HEAD_DIM];
    attention_head(&q1, &k_cache, &v_cache, 0, 0, &tables::EXP_Q15, &mut aout);
    let mut maxerr = 0.0f32; for j in 0..HEAD_DIM { let e = (aout[j] as f32 - v1[j] as f32).abs(); if e > maxerr { maxerr = e; } }
    println!("attention len1 max err (int units): {:.5}", maxerr);
}

fn main() {
    test_numeric();
    let root = env!("CARGO_MANIFEST_DIR");
    let owned = load(&format!("{}/src/tinyllm13m.bin", root));
    let w = weights(&owned);
    println!("weights loaded: embed rows={} head rows={}", owned.embed_s.len(), owned.head_s.len());

    let ref_txt = fs::read_to_string("/tmp/tinyllm13m/ref_tokens.json").unwrap();
    let refj: serde_json::Value = serde_json::from_str(&ref_txt).unwrap();
    let prompt_ids: Vec<u32> = refj["prompt_ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
    let expect_gen: Vec<u32> = refj["gen_ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();

    let mut cache = KvCache::new(); let mut pos = 0usize; let mut last = 0u32;
    for &tok in &prompt_ids { last = forward_token(&w, &mut cache, tok, pos); pos += 1; }
    let mut got = Vec::new(); let n = expect_gen.len(); let mut fed = last; got.push(fed);
    for _ in 1..n { let pred = forward_token(&w, &mut cache, fed, pos); got.push(pred); fed = pred; pos += 1; }
    let total_match = got.iter().zip(expect_gen.iter()).filter(|(a,b)| a==b).count();
    let prefix = got.iter().zip(expect_gen.iter()).take_while(|(a,b)| a==b).count();
    println!("expect gen : {:?}", expect_gen);
    println!("got    gen : {:?}", got);
    println!("prefix match: {}/{}  total match: {}/{}", prefix, n, total_match, n);
}
