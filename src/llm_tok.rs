//! In-kernel SentencePiece-BPE tokenizer for tinyllm13m — the ring-0 twin
//! of the host tokenizer in src/bin/llm_tokenizer.rs. Same semantics:
//! normalize (prepend U+2581, space -> U+2581), merge lowest-rank pairs
//! first (all occurrences, left to right), byte fallback per UTF-8 byte,
//! detokenize with U+2581 -> space and one leading space stripped.
//! Tables come from llm_tok_data (generated; see gen_llm_tok). Fixed
//! arrays only: symbols are slices of the normalized byte buffer, so a
//! merge extends a slice instead of building a new string.

use crate::llm_tok_data::*;

const NO_ID: u32 = u32::MAX;
const NORM_CAP: usize = 384;
const MAX_SYMBOLS: usize = 96;

#[derive(Clone, Copy)]
struct Sym {
    off: u16,
    len: u16,
    id: u32,
}

fn piece_bytes(id: u32) -> &'static [u8] {
    let s = VOCAB_OFFSETS[id as usize] as usize;
    let e = VOCAB_OFFSETS[id as usize + 1] as usize;
    &VOCAB_BLOB.as_bytes()[s..e]
}

/// piece -> id via binary search over the sorted piece index.
fn piece_id(piece: &[u8]) -> Option<u32> {
    let mut lo = 0usize;
    let mut hi = PIECE_INDEX.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        let id = PIECE_INDEX[mid];
        match piece_bytes(id).cmp(piece) {
            core::cmp::Ordering::Less => lo = mid + 1,
            core::cmp::Ordering::Greater => hi = mid,
            core::cmp::Ordering::Equal => return Some(id),
        }
    }
    None
}

/// merge rank for an id pair via binary search (MERGES sorted by pair).
fn merge_rank(left: u32, right: u32) -> Option<u32> {
    let mut lo = 0usize;
    let mut hi = MERGES.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        let (l, r, rank) = MERGES[mid];
        match (l, r).cmp(&(left, right)) {
            core::cmp::Ordering::Less => lo = mid + 1,
            core::cmp::Ordering::Greater => hi = mid,
            core::cmp::Ordering::Equal => return Some(rank),
        }
    }
    None
}

fn push_id(out: &mut [u32], n: &mut usize, v: u32) {
    if *n < out.len() {
        out[*n] = v;
        *n += 1;
    }
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 { 1 } else if b >= 0xC0 && b < 0xE0 { 2 } else if b >= 0xE0 && b < 0xF0 { 3 } else { 4 }
}

/// Encode text to token ids (BOS id 1 first when add_bos). Mirrors the host
/// tokenizer exactly for inputs within the fixed caps (384 normalized
/// bytes / 96 symbols); longer inputs truncate at the caps.
pub fn encode(text: &str, add_bos: bool, out: &mut [u32]) -> usize {
    // Normalize: prepend U+2581 (E2 96 81), space -> U+2581. Byte-wise is
    // safe: 0x20 cannot occur inside a multi-byte UTF-8 sequence.
    let mut norm = [0u8; NORM_CAP];
    let mut nlen = 0usize;
    let push3 = |norm: &mut [u8; NORM_CAP], nlen: &mut usize| {
        if *nlen + 3 <= NORM_CAP {
            norm[*nlen] = 0xE2;
            norm[*nlen + 1] = 0x96;
            norm[*nlen + 2] = 0x81;
            *nlen += 3;
        }
    };
    push3(&mut norm, &mut nlen);
    for &b in text.as_bytes() {
        if b == b' ' {
            push3(&mut norm, &mut nlen);
        } else if nlen < NORM_CAP {
            norm[nlen] = b;
            nlen += 1;
        }
    }

    // Initial symbols: one per Unicode scalar, id resolved if in vocab.
    let mut syms = [Sym { off: 0, len: 0, id: NO_ID }; MAX_SYMBOLS];
    let mut nsym = 0usize;
    let mut i = 0usize;
    while i < nlen && nsym < MAX_SYMBOLS {
        let mut clen = utf8_len(norm[i]);
        if i + clen > nlen { clen = nlen - i; }
        let id = piece_id(&norm[i..i + clen]).unwrap_or(NO_ID);
        syms[nsym] = Sym { off: i as u16, len: clen as u16, id };
        nsym += 1;
        i += clen;
    }

    // BPE merges: lowest rank first, all occurrences left-to-right.
    loop {
        let mut best_rank = u32::MAX;
        let mut best: Option<usize> = None;
        let mut k = 0usize;
        while k + 1 < nsym {
            let (a, b) = (syms[k].id, syms[k + 1].id);
            if a != NO_ID && b != NO_ID {
                if let Some(r) = merge_rank(a, b) {
                    if r < best_rank {
                        best_rank = r;
                        best = Some(k);
                    }
                }
            }
            k += 1;
        }
        let Some(bi) = best else { break };
        let (a_id, b_id) = (syms[bi].id, syms[bi + 1].id);
        let mut w = 0usize;
        let mut r = 0usize;
        while r < nsym {
            if r + 1 < nsym && syms[r].id == a_id && syms[r + 1].id == b_id {
                // Destination slot w may lag r after earlier merges in this
                // pass: the merged slice starts at syms[r].off, not whatever
                // stale offset syms[w] still holds.
                let off = syms[r].off;
                let new_len = syms[r].len + syms[r + 1].len;
                let start = off as usize;
                syms[w] = Sym {
                    off,
                    len: new_len,
                    id: piece_id(&norm[start..start + new_len as usize]).unwrap_or(NO_ID),
                };
                w += 1;
                r += 2;
            } else {
                syms[w] = syms[r];
                w += 1;
                r += 1;
            }
        }
        nsym = w;
        if nsym <= 1 { break; }
    }

    let mut nout = 0usize;
    if add_bos {
        push_id(out, &mut nout, 1);
    }
    let mut s = 0usize;
    while s < nsym {
        let sym = syms[s];
        if sym.id != NO_ID {
            push_id(out, &mut nout, sym.id);
        } else {
            // Byte fallback: one <0xXX> id per UTF-8 byte, else <unk> (0).
            let mut any = false;
            let start = sym.off as usize;
            let end = start + sym.len as usize;
            let mut j = start;
            while j < end {
                let id = BYTE_FALLBACK_IDS[norm[j] as usize];
                if id != NO_ID {
                    push_id(out, &mut nout, id);
                    any = true;
                }
                j += 1;
            }
            if !any {
                push_id(out, &mut nout, 0);
            }
        }
        s += 1;
    }
    nout
}

fn push_byte(out: &mut [u8], n: &mut usize, b: u8) {
    if *n < out.len() {
        out[*n] = b;
        *n += 1;
    }
}

/// Append bytes converting U+2581 (E2 96 81) sequences to a single space.
fn push_converted(out: &mut [u8], n: &mut usize, bytes: &[u8]) {
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == 0xE2 && i + 2 < bytes.len() && bytes[i + 1] == 0x96 && bytes[i + 2] == 0x81 {
            push_byte(out, n, b' ');
            i += 3;
        } else {
            push_byte(out, n, bytes[i]);
            i += 1;
        }
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// Decode ids to bytes (U+2581 -> space, one leading space stripped).
/// Returns the byte count written. Non-ASCII output bytes pass through
/// raw; callers drawing text should sanitize.
pub fn decode(ids: &[u32], out: &mut [u8]) -> usize {
    let mut n = 0usize;
    let mut stack = [0u8; 128];
    let mut nb = 0usize;
    for &id in ids {
        if id as usize >= VOCAB_LEN { continue; }
        let piece = piece_bytes(id);
        if piece.is_empty() || piece == b"<s>" || piece == b"</s>" || piece == b"<unk>" {
            if nb > 0 {
                let run = stack;
                push_converted(out, &mut n, &run[..nb]);
                nb = 0;
            }
            continue;
        }
        if piece.len() == 6 && piece.starts_with(b"<0x") && piece[5] == b'>' {
            match (hex_val(piece[3]), hex_val(piece[4])) {
                (Some(h), Some(l)) => {
                    if nb >= stack.len() {
                        let run = stack;
                        push_converted(out, &mut n, &run[..nb]);
                        nb = 0;
                    }
                    stack[nb] = (h << 4) | l;
                    nb += 1;
                    continue;
                }
                _ => {
                    // Malformed byte piece: flush, then emit the piece raw.
                    if nb > 0 {
                        let run = stack;
                        push_converted(out, &mut n, &run[..nb]);
                        nb = 0;
                    }
                    push_converted(out, &mut n, piece);
                    continue;
                }
            }
        }
        if nb > 0 {
            let run = stack;
            push_converted(out, &mut n, &run[..nb]);
            nb = 0;
        }
        push_converted(out, &mut n, piece);
    }
    if nb > 0 {
        let run = stack;
        push_converted(out, &mut n, &run[..nb]);
    }
    if n > 0 && out[0] == b' ' {
        let mut i = 1usize;
        while i < n {
            out[i - 1] = out[i];
            i += 1;
        }
        n -= 1;
    }
    n
}
