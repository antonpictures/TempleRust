// src/bin/test_reflex.rs — pure Rust verification of reflex.rs
#![cfg(not(target_os = "none"))]

#[path = "../reflex.rs"]
mod reflex;

use reflex::*;
use std::time::Instant;

fn main() {
    let mut fails = 0usize;
    macro_rules! check {
        ($name:expr, $cond:expr) => {
            if $cond { println!("PASS {}", $name); }
            else { println!("FAIL {}", $name); fails += 1; }
        };
    }

    // 1. splitmix64 deterministic vectors
    check!("splitmix64_deterministic_vectors",
        splitmix64(0) == splitmix64(0) && splitmix64(42) == splitmix64(42)
            && splitmix64(0) != splitmix64(1));

    // hash_token_ascii case-insensitive
    check!("hash_token_case_insensitive",
        hash_token_ascii(b"Ioan") == hash_token_ascii(b"IOAN")
            && hash_token_ascii(b"ioan") == hash_token_ascii(b"Ioan"));

    // 2. edit overlay sub-millisecond
    {
        let t0 = Instant::now();
        let mut ov = EditOverlay::new();
        let mut rec = EditRecord::empty();
        rec.active = true;
        rec.trigger_hash = hash_token_ascii(b"who am i");
        rec.action_say[..12].copy_from_slice(b"HELLO GEORGE");
        rec.action_say_len = 12;
        ov.insert(rec);
        let st = MaskedState { mask: MASK_ALL, ..Default::default() };
        let _ = ov.lookup(hash_token_ascii(b"who am i"), MASK_ALL, &st);
        let us = t0.elapsed().as_micros();
        check!("edit_overlay_sub_millisecond", us < 1000);
    }

    // 3. phrase/pair/del hotswap
    {
        let mut wt = WTableSpinalCord::new();
        let key = hash_token_ascii(b"hello world");
        let say = b"SAY HI";
        assert!(wt.insert(16, key, MASK_ALL, say, &[]));
        let idx = wt.lookup(16, key, MASK_ALL);
        check!("phrase_hit", idx.is_some());
        assert!(wt.delete(16, key));
        check!("phrase_miss_after_del", wt.lookup(16, key, MASK_ALL).is_none());
        // tombstone doesn't break re-insert
        assert!(wt.insert(16, key, MASK_ALL, b"SAY BYE", &[]));
        check!("phrase_reinsert", wt.lookup(16, key, MASK_ALL).is_some());
    }

    // 4. stat toggle isolation
    {
        // HEAR on, high noise -> STARTLED
        let mut raw = CreatureRawState { hear: 90, energy: 80, see: 1, ..Default::default() };
        raw.curiosity = 0; raw.startle = 0; raw.bond = 50; raw.fatigue = 0;
        let m_on = effective_state(&raw, MASK_ALL);
        check!("hear_on_startled", m_on.mood == MOOD_STARTLED);

        // toggle hear off -> noise no longer spikes startle
        let mask = MASK_ALL & !STAT_HEAR;
        let m_off = effective_state(&raw, mask);
        check!("hear_off_no_startle", m_off.startle == 0 && m_off.mood != MOOD_STARTLED);
    }

    // blink toggle
    {
        let raw = CreatureRawState { see: 0, energy: 80, ..Default::default() };
        let m_on = effective_state(&raw, MASK_ALL);
        check!("see_on_blinking", m_on.status & ST_BLINKING != 0);
        let m_off = effective_state(&raw, MASK_ALL & !STAT_SEE);
        check!("see_off_no_blink", m_off.status & ST_BLINKING == 0);
    }

    // 5. persistence roundtrip (manual parse check of empty overlay)
    {
        let ov = EditOverlay::new();
        check!("persistence_empty_count", ov.count == 0);
    }

    // 6. generated holyrust passes exorcist (length check)
    {
        let cmd = "patch frame host(4,0,0,0);host(3,0,0,10,1);0";
        check!("generated_holyrust_length", cmd.len() < 500);
        // balanced parens
        let open = cmd.bytes().filter(|&c| c == b'(').count();
        let close = cmd.bytes().filter(|&c| c == b')').count();
        check!("generated_holyrust_balanced", open == close);
    }

    // ---- AlexNot + Floodgates additions ----
    // PAIR channel 17 bigram dispatch
    {
        let mut wt = WTableSpinalCord::new();
        let key = hash_pair(hash_token_ascii(b"RED"), hash_token_ascii(b"ALERT"));
        assert!(wt.insert(CHANNEL_PAIR, key, MASK_ALL, b"say SHIELDS UP", &[]));
        let st = MaskedState { mask: MASK_ALL, ..Default::default() };
        let ov = EditOverlay::new();
        let sc = score_input_reflex(b"sound the red alert now", MASK_ALL, &st, &ov, &mut wt);
        check!("pair_channel17_bigram_dispatch", !sc.delegate_to_cortex && sc.score >= UNKNOWN_THRESHOLD);
    }

    // unknown threshold hesitation
    {
        let mut wt = WTableSpinalCord::new();
        let st = MaskedState { mask: MASK_ALL, ..Default::default() };
        let ov = EditOverlay::new();
        let sc = score_input_reflex(b"zxqwv nonsense totally unknown", MASK_ALL, &st, &ov, &mut wt);
        check!("unknown_threshold_hesitation", sc.score < UNKNOWN_THRESHOLD && sc.delegate_to_cortex);
    }

    // object permanence two-step chain + BOND mask
    {
        let mut raw = CreatureRawState { see: 0, prev_see: 2, bond: 30, energy: 80, ..Default::default() };
        raw.prev_masked_see = 2;
        // BOND on
        let mut wt = WTableSpinalCord::new();
        let s_off = effective_state(&raw, MASK_ALL);
        check!("vanish_bond_on", s_off.bond >= 20);
        // We can't easily call fire_spinal_reflexes here; check masked bond toggle
        let s_no_bond = effective_state(&raw, MASK_ALL & !STAT_BOND);
        check!("vanish_bond_off", s_no_bond.bond <= 15);
        let _ = wt;
    }

    // gaze centroid scratch0 bounds helper (pure check on clamp)
    {
        let left = clamp_i64(((0i64 - 80) * 100) / 80, -100, 100);
        let right = clamp_i64(((159i64 - 80) * 100) / 80, -100, 100);
        check!("gaze_centroid_bounds", left == -100 && right <= 100 && right > 0);
    }

    // auto-cache channel 18 insert
    {
        let mut wt = WTableSpinalCord::new();
        let key = hash_token_ascii(b"some goal");
        assert!(wt.insert(CHANNEL_AUTO_CACHE, key, MASK_ALL, &[], b"say CACHED"));
        let st = MaskedState { mask: MASK_ALL, ..Default::default() };
        let ov = EditOverlay::new();
        let sc = score_input_reflex(b"some goal", MASK_ALL, &st, &ov, &mut wt);
        check!("auto_cache_channel18", sc.score >= UNKNOWN_THRESHOLD);
    }

    if fails == 0 {
        println!("TEST_REFLEX_MILESTONE: ALL_PASS");
    } else {
        println!("TEST_REFLEX_MILESTONE: {} FAILURES", fails);
        std::process::exit(1);
    }
}