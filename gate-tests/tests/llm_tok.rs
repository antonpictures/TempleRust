#![allow(dead_code)]
//! Kernel tokenizer gate: src/llm_tok.rs (ring-0 BPE) must encode identically
//! to the host tokenizer and round-trip decode. Goldens were produced by the
//! host tokenizer (src/bin/llm_tokenizer.rs) via gen_llm_tok.

#[path = "../../src/llm_tok_data.rs"]
mod llm_tok_data;

#[path = "../../src/llm_tok.rs"]
mod llm_tok;

const GOLDENS: &[(&str, &[u32])] = &[
    ("TempleRust is a", &[1, 18057, 29934, 504, 338, 263]),
    ("hello world", &[1, 22172, 3186]),
    ("good afternoon", &[1, 1781, 17724]),
    ("who are you", &[1, 1058, 526, 366]),
    ("I am Alice", &[1, 306, 626, 16308]),
    ("draw a circle", &[1, 4216, 263, 8607]),
    ("explain quantum computing", &[1, 5649, 12101, 20602]),
    ("the quick brown fox", &[1, 278, 4996, 17354, 1701, 29916]),
    ("Ring-0 operating system", &[1, 17716, 29899, 29900, 13598, 1788]),
    ("to be or not to be", &[1, 304, 367, 470, 451, 304, 367]),
    ("12345", &[1, 29871, 29896, 29906, 29941, 29946, 29945]),
    ("Hello, World!", &[1, 15043, 29892, 2787, 29991]),
    ("a", &[1, 263]),
    ("", &[1, 29871]),
    (" ", &[1, 259]),
    ("the of and to in is you that it", &[1, 278, 310, 322, 304, 297, 338, 366, 393, 372]),
    ("def f(x): return x+1", &[1, 822, 285, 29898, 29916, 1125, 736, 921, 29974, 29896]),
    ("Café au lait", &[1, 315, 28059, 782, 425, 277]),
    ("naïve façade", &[1, 1055, 30085, 345, 2258, 30019, 1943]),
    ("under_score token", &[1, 1090, 29918, 13628, 5993]),
];

#[test]
fn kernel_encode_matches_host_goldens() {
    assert_eq!(GOLDENS.len(), 20);
    for (text, expected) in GOLDENS {
        let mut out = [0u32; 64];
        let n = llm_tok::encode(text, true, &mut out);
        assert_eq!(&out[..n], *expected, "encode({:?}) drifted from host tokenizer", text);
    }
}

#[test]
fn kernel_decode_round_trips() {
    for (text, ids) in GOLDENS {
        let mut buf = [0u8; 512];
        let n = llm_tok::decode(ids, &mut buf);
        assert_eq!(&buf[..n], text.as_bytes(), "decode(encode({:?})) did not round-trip", text);
    }
}

#[test]
fn temple_rust_is_a_golden_stream() {
    let mut out = [0u32; 64];
    let n = llm_tok::encode("TempleRust is a", true, &mut out);
    assert_eq!(&out[..n], &[1, 18057, 29934, 504, 338, 263]);
}

#[test]
fn generated_tables_are_searchable() {
    use llm_tok_data::*;
    let piece = |id: u32| -> &[u8] {
        let s = VOCAB_OFFSETS[id as usize] as usize;
        let e = VOCAB_OFFSETS[id as usize + 1] as usize;
        &VOCAB_BLOB.as_bytes()[s..e]
    };
    // PIECE_INDEX must be sorted by piece bytes (binary search precondition).
    for w in PIECE_INDEX.windows(2) {
        assert!(piece(w[0]) <= piece(w[1]), "PIECE_INDEX disordered at {} vs {}", w[0], w[1]);
    }
    // MERGES must be sorted by (left, right).
    for w in MERGES.windows(2) {
        assert!((w[0].0, w[0].1) < (w[1].0, w[1].1), "MERGES disordered at {:?} vs {:?}", w[0], w[1]);
    }
    // Binary search must find known pieces.
    let find = |want: &[u8]| -> Option<u32> {
        let mut lo = 0usize;
        let mut hi = PIECE_INDEX.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            let id = PIECE_INDEX[mid];
            match piece(id).cmp(want) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(id),
            }
        }
        None
    };
    assert_eq!(find("i".as_bytes()), Some(29875));
    assert_eq!(find("n".as_bytes()), Some(29876));
    assert_eq!(find("▁comput".as_bytes()), Some(2912));
    // Merge rank binary search must find (i, n) -> 2.
    let mut lo = 0usize;
    let mut hi = MERGES.len();
    let mut found = None;
    while lo < hi {
        let mid = (lo + hi) / 2;
        let (l, r, rank) = MERGES[mid];
        match (l, r).cmp(&(29875, 29876)) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => { found = Some(rank); break; }
        }
    }
    assert_eq!(found, Some(2));
}

#[test]
fn kernel_tokenizer_source_stays_pure() {
    let src = include_str!("../../src/llm_tok.rs");
    for banned in ["f32", "f64", "std::", "alloc", "rdtsc"] {
        assert!(!src.contains(banned), "llm_tok.rs contains banned token {:?}", banned);
    }
}
