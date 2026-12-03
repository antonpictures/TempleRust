//! TempleRust crypto: CRC-32/ISO-HDLC, SHA-256, hex helpers. Zero alloc, zero floats.

pub const CRC32_INIT: u32 = 0xFFFF_FFFF;

pub fn crc32_update(crc: &mut u32, data: &[u8]) {
    for &b in data {
        *crc ^= b as u32;
        for _ in 0..8 {
            let lsb = *crc & 1;
            *crc >>= 1;
            if lsb != 0 { *crc ^= 0xEDB8_8320; }
        }
    }
}

pub fn crc32_finish(crc: u32) -> u32 {
    !crc
}

pub fn crc32_iso_hdlc(data: &[u8]) -> u32 {
    let mut crc = CRC32_INIT;
    crc32_update(&mut crc, data);
    crc32_finish(crc)
}

const K: [u32; 64] = [
    0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
    0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
    0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
    0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
    0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
    0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
    0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
    0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
];

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19,
    ];
    let ml = data.len();
    let mut i = 0usize;
    while i + 64 <= ml {
        process_block(&mut h, &data[i..i + 64]);
        i += 64;
    }
    let rem = ml - i;
    let bits = (ml as u64).wrapping_mul(8);
    if rem < 56 {
        let mut tail = [0u8; 64];
        tail[..rem].copy_from_slice(&data[i..i + rem]);
        tail[rem] = 0x80;
        tail[56..64].copy_from_slice(&bits.to_be_bytes());
        process_block(&mut h, &tail);
    } else {
        let mut tail = [0u8; 128];
        tail[..rem].copy_from_slice(&data[i..i + rem]);
        tail[rem] = 0x80;
        tail[120..128].copy_from_slice(&bits.to_be_bytes());
        process_block(&mut h, &tail[..64]);
        process_block(&mut h, &tail[64..128]);
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn rotr(x: u32, n: u32) -> u32 { (x >> n) | (x << (32 - n)) }

fn process_block(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for t in 0..16 {
        w[t] = ((block[t * 4] as u32) << 24) | ((block[t * 4 + 1] as u32) << 16)
            | ((block[t * 4 + 2] as u32) << 8) | (block[t * 4 + 3] as u32);
    }
    for t in 16..64 {
        let s0 = rotr(w[t - 15], 7) ^ rotr(w[t - 15], 18) ^ (w[t - 15] >> 3);
        let s1 = rotr(w[t - 2], 17) ^ rotr(w[t - 2], 19) ^ (w[t - 2] >> 10);
        w[t] = w[t - 16].wrapping_add(s0).wrapping_add(w[t - 7]).wrapping_add(s1);
    }
    let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
        (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
    for t in 0..64 {
        let s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[t]).wrapping_add(w[t]);
        let s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);
        hh = g; g = f; f = e; e = d.wrapping_add(temp1);
        d = c; c = b; b = a; a = temp1.wrapping_add(temp2);
    }
    h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b); h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f); h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
}

pub fn crc32(data: &[u8]) -> u32 { crc32_iso_hdlc(data) }

pub fn sha256_hex(data: &[u8], out: &mut [u8; 64]) -> usize {
    let d = sha256(data);
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut n = 0;
    for i in 0..32 {
        let hi = (d[i] >> 4) as usize;
        let lo = (d[i] & 15) as usize;
        out[n] = H[hi]; n += 1;
        out[n] = H[lo]; n += 1;
    }
    n
}

pub fn hex8(v: u32) -> [u8; 8] {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut o = [0u8; 8];
    for i in 0..8 {
        o[i] = H[((v >> (28 - i * 4)) & 15) as usize];
    }
    o
}

/// First 8 bytes of a SHA-256 digest as 16 lowercase hex characters (64-bit
/// wire prefix). The full 32-byte digest remains available to kernel callers.
pub fn digest_prefix_hex16(digest: &[u8; 32]) -> [u8; 16] {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut o = [0u8; 16];
    for i in 0..8 {
        o[i * 2] = H[(digest[i] >> 4) as usize];
        o[i * 2 + 1] = H[(digest[i] & 15) as usize];
    }
    o
}
