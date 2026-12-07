//! Host-side converter: arnir0/Tiny-LLM safetensors (F16/F32) -> LLM8 binary.
//!
//! LLM8 layout (all little-endian, fixed order; no names, kernel matches order):
//!   magic u32 = 0x4C4C4D38 ("LLM8"), version u32 = 1
//!   Q8 per-tensor matrices, in order: embed,q_proj,k_proj,v_proj,o_proj,
//!     gate,up,down,lm_head
//!     each: scale_fp u32 (scale * 65536; w_real = w_q * scale; scale = max_abs/127)
//!           len u32 (numel) , i8 payload[len]
//!   Q8.8 norms, in order: input_layernorm, post_attention_layernorm, norm
//!     each: len u32 (numel), i16 payload[len]   (i16 value = w_real * 256)
//!
//! Side output: src/llm_tables.rs with Q15 rope cos/sin, Q15 exp, Q8.8 SiLU LUT.
//!
//! Emits: src/tinyllm13m.bin

use std::fs;
use std::path::Path;

const N_EMBD: usize = 192;
const N_HEAD: usize = 2;
const N_KV_HEAD: usize = 1;
const HEAD_DIM: usize = N_EMBD / N_HEAD; // 96
const KV_DIM: usize = N_KV_HEAD * HEAD_DIM; // 96
const MLP_DIM: usize = 1024;
const VOCAB: usize = 32000;
const MAX_POS: usize = 64;
const HALF: usize = HEAD_DIM / 2; // 48
const SILU_STEPS: usize = 512;
const EXP_STEPS: usize = 256;

fn read_safetensors(path: &str) -> Vec<(String, Vec<u32>, Vec<f32>)> {
    let buf = fs::read(path).expect("read safetensors");
    let hlen = u64::from_le_bytes(buf[0..8].try_into().unwrap()) as usize;
    let header: serde_json::Value =
        serde_json::from_slice(&buf[8..8 + hlen]).expect("safetensors header json");
    let data = &buf[8 + hlen..];
    let mut out = Vec::new();
    let obj = header.as_object().unwrap();
    for (name, meta) in obj {
        if name == "__metadata__" { continue; }
        let dtype = meta["dtype"].as_str().unwrap();
        let shape: Vec<u32> = meta["shape"].as_array().unwrap()
            .iter().map(|v| v.as_u64().unwrap() as u32).collect();
        let off0 = meta["data_offsets"][0].as_u64().unwrap() as usize;
        let off1 = meta["data_offsets"][1].as_u64().unwrap() as usize;
        let raw = &data[off0..off1];
        let numel: usize = shape.iter().product::<u32>() as usize;
        let vals: Vec<f32> = match dtype {
            "F16" => raw.chunks_exact(2).map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]]))).collect(),
            "BF16" => raw.chunks_exact(2).map(|c| f32::from_bits((u16::from_le_bytes([c[0], c[1]]) as u32) << 16)).collect(),
            "F32" => raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect(),
            other => panic!("dtype {}", other),
        };
        assert_eq!(vals.len(), numel, "{} numel", name);
        out.push((name.clone(), shape, vals));
    }
    out
}

fn f16_to_f32(h: u16) -> f32 {
    let s = (h >> 15) as u32;
    let e = ((h >> 10) & 0x1f) as i32;
    let f = (h & 0x3ff) as u32;
    let v = if e == 0 {
        (f as f32) * 2f32.powi(-24)
    } else if e == 31 {
        if f == 0 { f32::INFINITY } else { f32::NAN }
    } else {
        (1.0 + f as f32 / 1024.0) * 2f32.powi(e - 15)
    };
    if s == 1 { -v } else { v }
}

fn quant_i8(vals: &[f32]) -> (u32, Vec<i8>) {
    let max_abs = vals.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let scale = if max_abs == 0.0 { 1.0 } else { max_abs / 127.0 };
    let scale_fp = ((scale as f64) * 4294967296.0).round().max(1.0).min(u32::MAX as f64) as u32; // Q32
    let q = vals.iter().map(|&w| {
        let v = (w / scale).round() as i32;
        v.clamp(-127, 127) as i8
    }).collect();
    (scale_fp, q)
}

fn quant_i32_q16(vals: &[f32]) -> Vec<i32> {
    vals.iter().map(|&w| ((w as f64 * 65536.0).round() as i64).clamp(-2_000_000_000, 2_000_000_000) as i32).collect()
}

fn put_u32(out: &mut Vec<u8>, v: u32) { out.extend_from_slice(&v.to_le_bytes()); }

const BLOCK: usize = 32;

fn emit_i8(out: &mut Vec<u8>, vals: &[f32], n_rows: usize, n_cols: usize, name: &str) {
    assert_eq!(vals.len(), n_rows * n_cols, "tensor {}", name);
    assert_eq!(n_cols % BLOCK, 0, "n_cols {} not divisible by {}", n_cols, BLOCK);
    // PER-BLOCK scales (Q8_0-style): one scale per 32 consecutive elements per
    // output row, payload row-major.
    let blocks_per_row = n_cols / BLOCK;
    let n_blocks = n_rows * blocks_per_row;
    put_u32(out, n_rows as u32);
    put_u32(out, n_cols as u32);
    let mut scales = Vec::with_capacity(n_blocks);
    let mut payload = Vec::with_capacity(n_rows * n_cols);
    for r in 0..n_rows {
        for b in 0..blocks_per_row {
            let block = &vals[r * n_cols + b * BLOCK..r * n_cols + (b + 1) * BLOCK];
            let (scale_fp, q) = quant_i8(block);
            scales.push(scale_fp);
            payload.extend(q);
        }
    }
    for &s in &scales { put_u32(out, s); }
    put_u32(out, payload.len() as u32);
    for &b in &payload { out.push(b as u8); }
    let smin = scales.iter().min().copied().unwrap_or(0);
    let smax = scales.iter().max().copied().unwrap_or(0);
    println!("{:<44} {:>9} i8 block32 scales={} range={:.6}..{:.6}", name, vals.len(), n_blocks, smin as f64/4294967296.0, smax as f64/4294967296.0);
}
fn emit_i32_q16(out: &mut Vec<u8>, vals: &[f32], expect_numel: usize, name: &str) {
    assert_eq!(vals.len(), expect_numel, "tensor {}", name);
    let q = quant_i32_q16(vals);
    put_u32(out, q.len() as u32);
    for &b in &q { out.extend_from_slice(&b.to_le_bytes()); }
    println!("{:<44} {:>9} i32 q16.16", name, vals.len());
}

fn find<'a>(tensors: &'a [(String, Vec<u32>, Vec<f32>)], name: &str) -> &'a [f32] {
    &tensors.iter().find(|(n, _, _)| n == name).unwrap_or_else(|| panic!("missing {}", name)).2
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = args.get(1).cloned().unwrap_or_else(|| "/tmp/tinyllm13m/model.safetensors".into());
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tensors = read_safetensors(&src);

    let mut out: Vec<u8> = Vec::new();
    put_u32(&mut out, 0x4C4C4D38); // "LLM8"
    put_u32(&mut out, 1);

    emit_i8(&mut out, find(&tensors, "model.embed_tokens.weight"), VOCAB, N_EMBD, "embed_tokens");
    emit_i8(&mut out, find(&tensors, "model.layers.0.self_attn.q_proj.weight"), N_EMBD, N_EMBD, "q_proj");
    emit_i8(&mut out, find(&tensors, "model.layers.0.self_attn.k_proj.weight"), KV_DIM, N_EMBD, "k_proj");
    emit_i8(&mut out, find(&tensors, "model.layers.0.self_attn.v_proj.weight"), KV_DIM, N_EMBD, "v_proj");
    emit_i8(&mut out, find(&tensors, "model.layers.0.self_attn.o_proj.weight"), N_EMBD, N_EMBD, "o_proj");
    emit_i8(&mut out, find(&tensors, "model.layers.0.mlp.gate_proj.weight"), MLP_DIM, N_EMBD, "gate_proj");
    emit_i8(&mut out, find(&tensors, "model.layers.0.mlp.up_proj.weight"), MLP_DIM, N_EMBD, "up_proj");
    emit_i8(&mut out, find(&tensors, "model.layers.0.mlp.down_proj.weight"), N_EMBD, MLP_DIM, "down_proj");
    emit_i8(&mut out, find(&tensors, "lm_head.weight"), VOCAB, N_EMBD, "lm_head");

    emit_i32_q16(&mut out, find(&tensors, "model.layers.0.input_layernorm.weight"), N_EMBD, "input_layernorm");
    emit_i32_q16(&mut out, find(&tensors, "model.layers.0.post_attention_layernorm.weight"), N_EMBD, "post_attention_layernorm");
    emit_i32_q16(&mut out, find(&tensors, "model.norm.weight"), N_EMBD, "norm");

    let bin_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tinyllm13m.bin");
    fs::write(&bin_path, &out).expect("write llm8");
    println!("wrote {} ({} bytes)", bin_path.display(), out.len());

    // ---- tables ----
    let mut rope_cos = vec![0i16; MAX_POS * HALF];
    let mut rope_sin = vec![0i16; MAX_POS * HALF];
    for pos in 0..MAX_POS {
        for i in 0..HALF {
            let inv_freq = 1.0f64 / 10000f64.powf(i as f64 / HALF as f64);
            let angle = pos as f64 * inv_freq;
            rope_cos[pos * HALF + i] = (32767.0 * angle.cos()).round() as i16;
            rope_sin[pos * HALF + i] = (32767.0 * angle.sin()).round() as i16;
        }
    }
    let mut exp_q15 = vec![0i32; EXP_STEPS];
    for k in 0..EXP_STEPS {
        let x = -(k as f64) / 16.0;
        exp_q15[k] = (32768.0 * x.exp()).round() as i32;
    }
    let mut silu = vec![0i32; SILU_STEPS];
    for k in 0..SILU_STEPS {
        let x = k as f64 / 32.0 - 8.0;
        let sig = 1.0 / (1.0 + (-x).exp());
        silu[k] = (x * sig * 65536.0).round() as i32;
    }

    // Emit arrays with a helper
    let mut rs = String::new();
    rs.push_str("// Generated by convert_llm. Q15 rope tables, Q15 exp, Q16.16 SiLU LUT.\n");
    rs.push_str(&format!("pub const MAX_POS: usize = {};\n", MAX_POS));
    rs.push_str(&format!("pub const HALF: usize = {};\n", HALF));
    rs.push_str(&format!("pub const SILU_STEPS: usize = {};\n", SILU_STEPS));
    rs.push_str(&format!("pub const EXP_STEPS: usize = {};\n", EXP_STEPS));
    fn write_arr(name: &str, vals: &[i32], ty: &str, len_expr: &str) -> String {
        let mut s = format!("pub static {}: [{}; {}] = [", name, ty, len_expr);
        for (i, v) in vals.iter().enumerate() {
            if i % 12 == 0 { s.push_str("\n    "); }
            s.push_str(&format!("{}, ", v));
        }
        s.push_str("\n];\n");
        s
    }
    let rc: Vec<i32> = rope_cos.iter().map(|&v| v as i32).collect();
    let rsn: Vec<i32> = rope_sin.iter().map(|&v| v as i32).collect();
    rs.push_str(&write_arr("ROPE_COS_Q15", &rc, "i16", "MAX_POS * HALF"));
    rs.push_str(&write_arr("ROPE_SIN_Q15", &rsn, "i16", "MAX_POS * HALF"));
    rs.push_str(&write_arr("EXP_Q15", &exp_q15, "i32", "EXP_STEPS"));
    rs.push_str(&write_arr("SILU_LUT_Q16", &silu, "i32", "SILU_STEPS"));

    let tables_path = root.join("src").join("llm_tables.rs");
    fs::write(&tables_path, rs).expect("write tables");
    println!("wrote {}", tables_path.display());
}
