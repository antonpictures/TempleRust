#![allow(dead_code)]
//! tinyllm Phase 1 gate: the swarm-reflex is a pure function.
//!
//! Same prompt bytes + same embedded weights = same output bytes, on any
//! machine, forever. Also audits the source for banned constructs.

pub mod console {
    #[derive(Clone, Copy)]
    pub struct Color(pub u8, pub u8, pub u8);
    pub const WHITE: Color = Color(255, 255, 255);
    pub const LIGHT_CYAN: Color = Color(85, 255, 255);
    pub const TEXT_BAND_Y0: usize = 144;
    pub const TEXT_BAND_Y1: usize = 300;
    pub const LINE_PITCH_PX: usize = 20;
    pub fn clear_canvas() {}
    pub fn puts(_s: &str) {}
    pub fn draw_text(_x: usize, _y: usize, _t: &str, _c: Color) {}
    pub fn note_banner(_bottom: usize) {}
}
pub mod serial {
    pub fn puts(_s: &str) {}
    pub fn put_hex(_v: u64) {}
}

#[path = "../../src/tinyllm.rs"]
mod tinyllm;

#[path = "../../src/llm_core.rs"]
mod llm_core;

// Phase 2 chain output (replaces the Phase 1 random-graph golden). Order-3
// backoff splices corpus fragments at 3-byte overlaps; pinning the exact
// bytes keeps any drift loud.
const GOLDEN: &[u8] = b".ytes as and the dwello.";

fn gen(prompt: &str, max: usize) -> Vec<u8> {
    let mut ids = [0u8; tinyllm::MAX_PROMPT];
    let n = tinyllm::tokenize(prompt, &mut ids);
    let mut out = [0u8; tinyllm::MAX_OUT];
    let made = tinyllm::forward(&ids[..n], max, &mut out);
    out[..made].to_vec()
}

#[test]
fn tokenizer_roundtrips_bytes() {
    let mut ids = [0u8; tinyllm::MAX_PROMPT];
    let n = tinyllm::tokenize("hello swarm!", &mut ids);
    assert_eq!(&ids[..n], b"hello swarm!");
    let mut back = [0u8; tinyllm::MAX_PROMPT];
    let m = tinyllm::detokenize(&ids[..n], &mut back);
    assert_eq!(&back[..m], b"hello swarm!");
}

#[test]
fn forward_is_deterministic_and_golden() {
    let a = gen("hello swarm", 24);
    let b = gen("hello swarm", 24);
    assert_eq!(a, b, "same prompt diverged between runs");
    assert!(!a.is_empty());
    assert_eq!(a.as_slice(), GOLDEN, "golden output drifted");
}

#[test]
fn forward_stays_printable_and_bounded() {
    let out = gen("who are you", tinyllm::MAX_OUT);
    assert!(out.len() <= tinyllm::MAX_OUT);
    assert!(!out.is_empty());
    for &b in &out {
        assert!(
            b == b' '
                || b.is_ascii_alphanumeric()
                || matches!(b, b'.' | b',' | b'?' | b'!' | b'\'' | b'-'),
            "generated non-printable byte {}",
            b
        );
    }
}

#[test]
fn different_prompts_give_different_answers() {
    let a = gen("hello swarm", 24);
    let b = gen("goodbye moon", 24);
    assert_ne!(a, b);
}

#[test]
fn empty_prompt_still_answers() {
    let a = gen("", 12);
    let b = gen("", 12);
    assert_eq!(a, b);
    assert!(!a.is_empty());
}

#[test]
fn weights_hash_is_stable_and_params_sane() {
    assert_eq!(tinyllm::weights_hash(), tinyllm::weights_hash());
    assert_ne!(tinyllm::weights_hash(), 0);
    assert!(tinyllm::PARAMS > 10_000 && tinyllm::PARAMS < 21_000);
}

#[test]
fn repetition_penalty_changes_argmax_on_crafted_window() {
    // Candidate 7 outscores 9 unpenalized (100 > 90); with 7 in the recent
    // window its penalized score drops below 9 — the argmax must flip.
    let recent = [3u32, 7, 9];
    assert_eq!(llm_core::penalized_score(100, 7, &recent), 100 - (1 << 24));
    assert_eq!(llm_core::penalized_score(50, 8, &recent), 50, "absent candidates stay unpenalized");
    let winner = |window: &[u32]| {
        [(9u32, 90i64), (7u32, 100i64)]
            .iter()
            .map(|&(idx, acc)| (idx, llm_core::penalized_score(acc, idx, window)))
            .max_by_key(|&(_, s)| s)
            .unwrap()
            .0
    };
    assert_eq!(winner(&[]), 7, "without a window the raw argmax wins");
    // Only the raw winner (7) is in the window; 9 stays at 90 and now wins.
    assert_eq!(winner(&[3, 7]), 9, "penalty must change the argmax");
}

#[test]
fn repeated_trigram_and_recent_window_behaviour() {
    assert!(llm_core::has_repeated_trigram(&[1, 2, 3, 4, 1, 2, 3]));
    assert!(!llm_core::has_repeated_trigram(&[1, 2, 3, 4, 5, 6]));
    assert!(!llm_core::has_repeated_trigram(&[1, 2, 3]));
    assert!(!llm_core::has_repeated_trigram(&[7, 7, 7, 7, 7]), "below the 6-token floor");
    let mut w = [0u32; 24];
    let mut len = 0usize;
    for i in 0..30u32 {
        llm_core::push_recent(&mut w, &mut len, i);
    }
    assert_eq!(len, 24);
    assert_eq!(w[0], 6, "oldest evicted once the window wraps");
    assert_eq!(w[23], 29);
}

#[test]
fn kernel_generate_has_repetition_control() {
    let llm = include_str!("../../src/llm.rs");
    assert!(llm.contains("forward_token_penalized"), "generate must use the penalized argmax");
    assert!(llm.contains("[LLM] stopped: repetition"), "trigram stop must be logged");
    assert!(llm.contains("has_repeated_trigram"), "generate must stop on repeated trigrams");
    assert!(llm.contains("push_recent"), "generate must maintain the recent window");
    let core = include_str!("../../src/llm_core.rs");
    assert!(core.contains("1i64 << 24"), "penalty magnitude must be 1<<24");
}

#[test]
fn source_stays_pure() {
    let src = include_str!("../../src/tinyllm.rs");
    for banned in ["f32", "f64", "rdtsc", "rtc::", "alloc", "std::", "host(7)"] {
        assert!(!src.contains(banned), "tinyllm.rs contains banned token {:?}", banned);
    }
}
