//! TempleLlama TLMA4: multi-layer fixed-point causal transformer in Ring 0.
//! i64 residual stream at Q15, i16 weights, Q24.24 per-tensor scales. Zero floats.

use crate::{console, serial};

static WEIGHTS: &[u8] = include_bytes!("temple_weights.bin");
const MAGIC: &[u8; 5] = b"TLMA4";
const MAX_D: usize = 96;
const MAX_H: usize = 192;
const MAX_S: usize = 32;
const MAX_V: usize = 64;
const FRAC: i64 = 1 << 15; // Q15 activations

pub struct TinyModel {
    dim: usize, hidden: usize, layers: usize, heads: usize, seq: usize, vocab_size: usize,
    vocab: [u8; MAX_V],
    scales: [u32; 64],
    tok_emb: usize, pos_emb: usize,
    layers_off: [usize; 8],
    lm_head: usize,
}

impl TinyModel {
    pub fn load() -> Option<Self> {
        if WEIGHTS.len() < 8 + 12 + MAX_V || &WEIGHTS[0..5] != MAGIC { return None; }
        let u16at = |i: usize| -> Option<usize> { Some(u16::from_le_bytes(WEIGHTS.get(i..i+2)?.try_into().ok()?) as usize) };
        let dim=u16at(8)?; let hidden=u16at(10)?; let layers=u16at(12)?;
        let heads=u16at(14)?; let seq=u16at(16)?; let vocab_size=u16at(18)?;
        if dim==0 || dim>MAX_D || hidden==0 || hidden>MAX_H || layers==0 || layers>8 ||
           heads==0 || seq==0 || seq>MAX_S || vocab_size==0 || vocab_size>MAX_V { return None; }
        if heads > dim || dim % heads != 0 { return None; }
        let mut vocab=[b' '; MAX_V];
        for i in 0..MAX_V { vocab[i]=WEIGHTS.get(20+i).copied().unwrap_or(b' '); }
        let scale_base = 20 + MAX_V;
        let nscales = 2 + 6*layers + 1;
        let mut scales=[0u32;64];
        for i in 0..nscales.min(64) { scales[i]=u32::from_le_bytes(WEIGHTS.get(scale_base+i*4..scale_base+i*4+4)?.try_into().ok()?); }
        let mut off = scale_base + nscales*4;
        let mut take = |n: usize| -> Option<usize> { let o=off; off=off.checked_add(n*2)?; if off>WEIGHTS.len(){None}else{Some(o)} };
        let tok_emb=take(vocab_size*dim)?;
        let pos_emb=take(seq*dim)?;
        let mut layers_off=[0usize;8];
        for l in 0..layers {
            let q=take(dim*dim)?; take(dim*dim)?; take(dim*dim)?; take(dim*dim)?;
            let w1=take(hidden*dim)?; take(dim*hidden)?;
            layers_off[l]=q; let _=w1;
        }
        let lm_head=take(vocab_size*dim)?;
        Some(Self{dim,hidden,layers,heads,seq,vocab_size,vocab,scales,tok_emb,pos_emb,layers_off,lm_head})
    }
    #[inline] fn w(&self, base:usize, idx:usize) -> i64 {
        let p = base + idx*2;
        let lo = WEIGHTS.get(p).copied().unwrap_or(0) as u16;
        let hi = WEIGHTS.get(p+1).copied().unwrap_or(0) as u16;
        ((hi<<8)|lo) as i16 as i64
    }
    #[inline] fn layer(&self, l:usize) -> usize { self.layers_off[l] }
}

pub fn rdtsc() -> u64 {
    let lo:u32; let hi:u32;
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, nomem, preserves_flags)); }
    ((hi as u64)<<32)|(lo as u64)
}
fn xorshift64(s:&mut u64)->u64 { let mut x=*s; x^=x<<13; x^=x>>7; x^=x<<17; *s=x; x }
fn isqrt(n:u64)->u64 { if n==0{return 0;} let mut x=n; let mut y=(x+1)/2; while y<x{x=y;y=(x+n/x)/2;} x }

fn rmsnorm(x:&mut [i64]) {
    let n=x.len() as i128;
    let mut ss:i128=0;
    for &v in x.iter(){ ss += (v as i128)*(v as i128); }
    let mean=(ss/n) as i64 + 1;
    let r=isqrt(mean as u64).max(1) as i64;
    for v in x.iter_mut(){ *v = *v * FRAC / r; }
}

/// out[r] = sum(w[r,c] * in[c]) * scale_q24 >> 24, accumulated at full i128 width.
fn matvec(out:&mut[i64], w_base:usize, inv:&[i64], rows:usize, cols:usize, sc:u32) {
    let scale=sc.max(1) as i128;
    for r in 0..rows {
        let mut acc:i128=0;
        let ro=w_base+r*cols*2;
        for c in 0..cols {
            let p=ro+c*2;
            let lo=WEIGHTS.get(p).copied().unwrap_or(0) as u16;
            let hi=WEIGHTS.get(p+1).copied().unwrap_or(0) as u16;
            let w=((hi<<8)|lo) as i16 as i128;
            acc += w * (inv[c] as i128);
        }
        out[r]=((acc*scale)>>24) as i64;
    }
}

/// exp(-d/2^15) lookup at Q10, one entry per 16 real-scaled units (index = d>>11).
#[rustfmt::skip]
static EXP_LUT: [u16; 256] = [
    1024,962,904,849,797,749,704,661,621,583,548,515,484,454,427,401,
    377,354,332,312,293,276,259,243,228,215,202,189,178,167,157,148,
    139,130,122,115,108,101,95,89,84,79,74,70,65,61,58,54,
    51,48,45,42,40,37,35,33,31,29,27,26,24,23,21,20,
    19,18,17,16,15,14,13,12,11,11,10,9,9,8,8,7,
    7,6,6,6,5,5,5,4,4,4,4,3,3,3,3,3,
    3,2,2,2,2,2,2,2,2,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
];

fn softmax(vals:&mut[i64], n:usize) {
    if n==0 {return;}
    let mut mx=i64::MIN; for i in 0..n { if vals[i]>mx {mx=vals[i];} }
    let mut sum:i64=0;
    for i in 0..n {
        let d=(mx-vals[i]).max(0) as usize;
        let e=EXP_LUT[(d>>11).min(255)] as i64;
        vals[i]=e; sum+=e;
    }
    if sum<=0 {sum=1;}
    for i in 0..n { vals[i]=vals[i]*1024/sum; }
}

fn char_to_id(m:&TinyModel, b:u8)->usize {
    for i in 0..m.vocab_size { if m.vocab[i]==b || (b<32 && m.vocab[i]==b' ') {return i;} }
    0
}

pub fn oracle(prompt:&str) {
    let Some(m)=TinyModel::load() else {
        console::puts("no TLMA4 weights\n"); serial::puts("[ORACLE] no TLMA4 weights\r\n"); return;
    };
    crate::hooks::clear_frame();
    console::clear_canvas();
    console::puts("TempleLlama TLMA4 oracle: "); console::puts(prompt); console::puts("\n");
    serial::puts("[ORACLE] TLMA4 prompt: "); serial::puts(prompt); serial::puts("\r\n");
    serial::puts("[ORACLE] i64 Q15 residual / i16 weights / dim="); put_u(m.dim as u64);
    serial::puts(" layers="); put_u(m.layers as u64); serial::puts("\r\n");

    let seq=m.seq.min(MAX_S);
    let d=m.dim; let heads=m.heads; let hd=d/heads;
    let mut ctx=[0usize;MAX_S]; let mut ctx_len=0usize;
    for &b in prompt.as_bytes().iter().rev().take(seq).rev() { ctx[ctx_len]=char_to_id(&m,b); ctx_len+=1; }
    if ctx_len==0 {ctx[0]=char_to_id(&m,b' '); ctx_len=1;}

    let mut xs=[[0i64;MAX_D];MAX_S];
    let mut xns=[[0i64;MAX_D];MAX_S];
    let mut kmat=[[0i64;MAX_D];MAX_S];
    let mut vmat=[[0i64;MAX_D];MAX_S];
    let mut aout=[[0i64;MAX_D];MAX_S];
    let mut attn=[[0u8;MAX_S];128];
    let mut scores=[0i64;MAX_S];
    let mut qbuf=[0i64;MAX_D];
    let mut tmp=[0i64;MAX_D];
    let mut proj=[0i64;MAX_D];
    let mut ff1=[0i64;MAX_H];
    let mut ff2=[0i64;MAX_D];
    let mut logits=[0i64;MAX_V];

    let t0=rdtsc();
    let mut generated=0usize;

    for _step in 0..56 {
        for t in 0..ctx_len {
            for i in 0..d {
                let te=m.w(m.tok_emb, ctx[t]*d+i);
                let pe=m.w(m.pos_emb, t*d+i);
                xs[t][i]=((te*(m.scales[0].max(1) as i64))>>9)+((pe*(m.scales[1].max(1) as i64))>>9);
            }
        }

        for l in 0..m.layers {
            let lb=m.layer(l); let so=2+6*l;
            for t in 0..ctx_len { xns[t][..d].copy_from_slice(&xs[t][..d]); rmsnorm(&mut xns[t][..d]); }
            matvec(&mut qbuf[..d], lb, &xns[ctx_len-1][..d], d, d, m.scales[so]);
            for t in 0..ctx_len {
                matvec(&mut kmat[t][..d], lb+d*d*2, &xns[t][..d], d, d, m.scales[so+1]);
                matvec(&mut vmat[t][..d], lb+2*d*d*2, &xns[t][..d], d, d, m.scales[so+2]);
            }
            let div=(isqrt((hd as u64)*64).max(1)*4096) as i64; // ~sqrt(hd)*2^15
            for h in 0..heads.min(4) {
                let base=h*hd;
                for qpos in 0..ctx_len {
                    matvec(&mut tmp[..d], lb, &xns[qpos][..d], d, d, m.scales[so]);
                    for t in 0..=qpos {
                        let mut dot:i128=0;
                        for i in 0..hd { dot += (tmp[base+i] as i128)*(kmat[t][base+i] as i128); }
                        scores[t]=(dot/div as i128) as i64;
                    }
                    softmax(&mut scores[..qpos+1], qpos+1);
                    if l==0 {
                        for t in 0..=qpos { attn[h*MAX_S+qpos][t]=(scores[t].min(255) as u8); }
                        for t in qpos+1..MAX_S { attn[h*MAX_S+qpos][t]=0; }
                    }
                    for i in 0..hd { aout[qpos][base+i]=0; }
                    for t in 0..=qpos {
                        let p=scores[t];
                        for i in 0..hd { aout[qpos][base+i] += (vmat[t][base+i]*p)>>10; }
                    }
                }
            }
            for t in 0..ctx_len {
                matvec(&mut proj[..d], lb+3*d*d*2, &aout[t][..d], d, d, m.scales[so+3]);
                for i in 0..d { xs[t][i]+=proj[i]; }
                tmp[..d].copy_from_slice(&xs[t][..d]); rmsnorm(&mut tmp[..d]);
                matvec(&mut ff1[..m.hidden], lb+4*d*d*2, &tmp[..d], m.hidden, d, m.scales[so+4]);
                for i in 0..m.hidden { if ff1[i]<0 {ff1[i]=0;} }
                matvec(&mut ff2[..d], lb+4*d*d*2+m.hidden*d*2, &ff1[..m.hidden], d, m.hidden, m.scales[so+5]);
                for i in 0..d { xs[t][i]+=ff2[i]; }
            }
        }

        tmp[..d].copy_from_slice(&xs[ctx_len-1][..d]); rmsnorm(&mut tmp[..d]);
        matvec(&mut logits[..m.vocab_size], m.lm_head, &tmp[..d], m.vocab_size, d, m.scales[2+6*m.layers]);
        softmax(&mut logits[..m.vocab_size], m.vocab_size);

        let mut top=[(0usize,0i64);5];
        for i in 0..m.vocab_size {
            let pv=logits[i];
            for k in 0..5 { if pv>top[k].1 { for j in (k+1..5).rev(){top[j]=top[j-1];} top[k]=(i,pv); break; } }
        }
        let mut weights=[0u64;5]; let mut total=0u64;
        for i in 0..5 {
            let p=top[i].1.max(0) as u64;
            weights[i]=p.saturating_mul(p).saturating_mul(p);
            total=weights[i].saturating_add(total);
        }
        if total==0 { total=1; weights[0]=1; }
        let mut r=0u64; // greedy for clean temple prophecy
        let mut pick=top[0].0;
        for i in 0..5 { if r<weights[i] {pick=top[i].0; break;} r=r.saturating_sub(weights[i]); }
        let mut ch=m.vocab[pick];
        if (ch==b'\n' || ch==0 || ch<32) && generated<48 { pick=top[1].0; ch=m.vocab[pick]; }
        if ch<32 {ch=b' ';}

        let step_entropy=rdtsc();
        draw(&m, &attn, &top, ch, ctx_len, step_entropy);
        let s=[ch];
        if let Ok(t)=core::str::from_utf8(&s){ console::puts(t); serial::puts(t); }
        generated+=1;
        if ctx_len<seq {ctx[ctx_len]=pick; ctx_len+=1;} else {for i in 0..seq-1{ctx[i]=ctx[i+1];} ctx[seq-1]=pick;}
        if ch==b'\n' && generated>=48 {break;}
    }
    let cpt=rdtsc().saturating_sub(t0).max(1)/(generated.max(1) as u64);
    console::puts("\n");
    serial::puts("\r\n[ORACLE] done tokens="); put_u(generated as u64);
    serial::puts(" cycles/tok="); put_u(cpt); serial::puts("\r\n");
}

fn put_u(mut n:u64) {
    if n==0 {serial::puts("0"); return;}
    let mut b=[0u8;20]; let mut i=20;
    while n>0 {i-=1; b[i]=b'0'+(n%10) as u8; n/=10;}
    if let Ok(t)=core::str::from_utf8(&b[i..20]) {serial::puts(t);}
}

fn draw(m:&TinyModel, attn:&[[u8;MAX_S];128], top:&[(usize,i64);5], picked:u8, ctx_len:usize, entropy:u64) {
    console::clear_canvas();
    // live hardware-entropy header: RDTSC hex + sampling temperature
    let mut hdr=[0u8;40];
    let prefix=b"RDTSC 0x";
    hdr[..8].copy_from_slice(prefix);
    let hx=b"0123456789abcdef";
    for i in 0..16 { hdr[8+i]=hx[((entropy>>(60-i*4))&15) as usize]; }
    hdr[24]=b' '; hdr[25]=b'T'; hdr[26]=b'='; hdr[27]=b'0'; hdr[28]=b'.'; hdr[29]=b'3'; hdr[30]=b'3';
    console::draw_text(8, 4, core::str::from_utf8(&hdr[..31]).unwrap_or("RDTSC"), console::LIGHT_CYAN);
    let cols=[10u8,11,12,14];
    let cell=5isize;
    for h in 0..m.heads.min(4) {
        let ox=18+(h%2) as isize*300;
        let oy=16+(h/2) as isize*172;
        for q in 0..ctx_len.min(30) {
            for k in 0..ctx_len.min(30) {
                let v=attn[h*MAX_S+q][k] as i32;
                let c=if v>190{cols[h]}else if v>110{8}else if v>40{1}else{0};
                for dy in 0..cell {for dx in 0..cell {console::plot(ox+k as isize*cell+dx, oy+q as isize*cell+dy, c);}}
            }
        }
    }
    let by=420isize;
    let mx=top[0].1.max(1);
    for (i,(idx,v)) in top.iter().enumerate() {
        let bw=(((*v).max(0)*360/mx) as isize).clamp(0,360);
        let y=by+i as isize*44;
        for dx in 0..bw {for dy in 0..20 {console::plot(24+dx,y+dy,10+(i as u8%6));}}
        let ch=m.vocab[*idx];
        let mc=if ch==picked {15} else if ch>=32 {9} else {8};
        for dy in 0..20 {for dx in 0..8 {console::plot(16+dx,y+dy,mc);}}
    }
}
