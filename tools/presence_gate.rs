//! Deterministic gate for the host-only presence logic.
//! No QEMU, no camera, no Ollama: pure state-machine and parser checks.
//! Compiled by engine/test_presence_host.py with `rustc --edition 2021`.
include!("../src/presence.rs");

fn main() {
    // --- Defect B: grace is wall-clock, latched once, re-armed on sight ---
    let mut g = AbsenceGate::new();
    assert!(!g.miss(40_000, 40_000), "no baseline must not announce absence");
    g.seen(0);
    assert!(!g.miss(39_999, 40_000), "39.999 s must NOT announce (sub-grace)");
    assert!(!g.tripped(), "gate must still be armed just below grace");
    assert!(g.miss(40_000, 40_000), "40 s exactly must announce once");
    assert!(g.tripped(), "gate must be tripped after emitting");
    assert!(!g.miss(50_000, 40_000), "second miss must be latched silent");
    assert!(!g.miss(90_000, 40_000), "still latched, no receipt spam");
    g.seen(90_001);
    assert!(g.armed(), "seen() must re-arm the gate");
    assert!(!g.miss(100_000, 40_000), "short second absence must stay silent");
    assert!(g.miss(130_001, 40_000), "second long absence announces again");
    assert_eq!(AbsenceGate::DEFAULT_GRACE_MS, 40_000);

    // --- bare-label alias + explicit mark ---
    assert_eq!(classify_mark("mark T1-start"), Some("T1-start".to_string()));
    assert_eq!(classify_mark("Mark t4c-start"), Some("t4c-start".to_string()));
    assert_eq!(classify_mark("T4c-start"), Some("T4c-start".to_string()));
    assert_eq!(classify_mark("t12-END"), Some("t12-END".to_string()));
    assert_eq!(classify_mark("T4B STARTED"), None, "cortex line is not a mark");
    assert_eq!(classify_mark("t123-start"), None, "three digits is not a trial");
    assert_eq!(classify_mark("hello"), None);
    assert_eq!(classify_mark("mark "), None);
    assert_eq!(classify_mark("mark a b"), None);

    // --- Terry's `auto`: machine-timed stdin replay ---
    let t6 = auto_script("T6").unwrap();
    assert_eq!(t6.len(), 2);
    assert_eq!(t6[0].delay_ms, 0);
    assert_eq!(t6[0].command, "mark T6-start");
    assert_eq!(t6[1].delay_ms, 360_000);
    assert_eq!(t6[1].command, "mark T6-end");
    let sg = auto_script("subgrace").unwrap();
    assert_eq!(sg[1].delay_ms, 15_000);
    assert_eq!(sg[1].command, "mark T4c-end");
    let ge = auto_script("gate").unwrap();
    assert_eq!(ge[1].delay_ms, 200);
    let ad = auto_script("T7 20").unwrap();
    assert_eq!(ad[0].command, "mark T7-start");
    assert_eq!(ad[1].command, "mark T7-end");
    assert_eq!(ad[1].delay_ms, 20_000);
    assert!(auto_script("bogus").is_none());
    assert!(auto_script("T7 -1").is_none());
    assert!(auto_script("T7 1 2").is_none());

    println!("PRESENCE_GATE: ALL_PASS");
}
