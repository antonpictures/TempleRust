//! Port of engine/test_vad_segment_host.py — host-only gate for the VAD
//! segmenter state machine. No QEMU, no Python. Includes the real source.

include!("../../src/vad_segment.rs");

#[test]
fn vad_segment_host_gate() {
    let mut seg = VadSegmenter::new(VadConfig::default());
    let frame = vec![0.0f32; FRAME_SAMPLES];

    assert!(seg.push(&frame, 0.9).is_none());
    assert!(!seg.in_speech);

    for _ in 0..2 { assert!(seg.push(&frame, 0.9).is_none()); }
    assert!(matches!(seg.push(&frame, 0.9), Some(VadEvent::Start)));
    assert!(seg.in_speech);

    seg.reset();
    assert!(!seg.in_speech);

    seg.guarded = true;
    for _ in 0..10 { assert!(seg.push(&frame, 0.6).is_none()); }
    assert!(!seg.in_speech);
    for _ in 0..8 { assert!(seg.push(&frame, 0.8).is_none()); }
    assert!(matches!(seg.push(&frame, 0.8), Some(VadEvent::Start)));
}
