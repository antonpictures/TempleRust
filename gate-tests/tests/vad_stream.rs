//! VAD max-length regression (the Stranger Channel must not wait 30 s).

#[path = "../../src/vad_segment.rs"]
mod vad_segment;

use vad_segment::{VadConfig, VadEvent, VadSegmenter, FRAME_SAMPLES};

fn frame(voice: bool) -> Vec<f32> {
    if voice {
        (0..FRAME_SAMPLES)
            .map(|i| (i as f32 * 0.05).sin() * 0.2)
            .collect()
    } else {
        vec![0.0; FRAME_SAMPLES]
    }
}

#[test]
fn max_frames_emits_partial_and_still_listens() {
    let mut cfg = VadConfig::default();
    cfg.start_frames = 2;
    cfg.end_frames = 4;
    cfg.min_speech_frames = 2;
    cfg.max_frames = 6; // 6 * 32 ms = 192 ms

    let mut seg = VadSegmenter::new(cfg);
    let mut ends = 0usize;
    let mut started = false;
    // Long unbroken "speech": no silence at all. Must yield more than one
    // partial segment instead of one 30-second utterance.
    for _ in 0..20 {
        match seg.push(&frame(true), 0.9) {
            Some(VadEvent::Start) => started = true,
            Some(VadEvent::End { samples }) => {
                ends += 1;
                assert_eq!(samples.len(), 6 * FRAME_SAMPLES);
            }
            Some(VadEvent::Misfire) => {}
            None => {}
        }
    }
    assert!(started);
    assert!(ends >= 2, "expected repeated partial segments, got {}", ends);
}

#[test]
fn default_max_is_eight_seconds_not_thirty() {
    let cfg = VadConfig::default();
    assert_eq!(cfg.max_frames, 250); // 250 * 32 ms = 8 s
    assert!(cfg.max_frames * FRAME_SAMPLES / 16_000 <= 8);
}
