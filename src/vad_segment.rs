// VAD segmenter — pure logic, no audio I/O, no allocation beyond Vec.
// Ported from ANTON_SIFTA/!facetoface/workers/vad-segmenter.js.
//
// Turns per-frame speech probabilities (from Silero VAD) into utterances.
// Two thresholds: normally a short confident run opens an utterance, but while
// the assistant is talking ("guarded") the bar is higher and longer, so a cough
// or leaked speaker audio doesn't cut her off while a real interruption still
// does.
//
// Frame size: 512 samples at 16 kHz = 32 ms.

pub const FRAME_SAMPLES: usize = 512;

#[derive(Clone, Copy, Debug)]
pub struct VadConfig {
    pub start_prob: f32,
    pub start_frames: usize,
    pub guarded_start_prob: f32,
    pub guarded_start_frames: usize,
    pub end_prob: f32,
    pub end_frames: usize,
    pub trail_frames: usize,
    pub preroll_frames: usize,
    pub min_speech_frames: usize,
    pub max_frames: usize,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            start_prob: 0.5,
            start_frames: 4, // 128 ms
            guarded_start_prob: 0.75,
            guarded_start_frames: 9, // 288 ms
            end_prob: 0.35,
            end_frames: 17, // 544 ms of quiet ends the turn
            trail_frames: 6, // keep 192 ms of quiet tail
            preroll_frames: 12, // 384 ms before trigger
            min_speech_frames: 8, // 256 ms of actual speech
            max_frames: 938, // 30 s
        }
    }
}

#[derive(Debug, Clone)]
pub enum VadEvent {
    Start,
    End { samples: Vec<f32> },
    Misfire,
}

pub struct VadSegmenter {
    pub cfg: VadConfig,
    pub guarded: bool,
    preroll: Vec<Vec<f32>>,
    speech: Vec<Vec<f32>>,
    in_speech: bool,
    run: usize,
    quiet: usize,
    voiced: usize,
}

impl VadSegmenter {
    pub fn new(cfg: VadConfig) -> Self {
        Self {
            cfg,
            guarded: false,
            preroll: Vec::new(),
            speech: Vec::new(),
            in_speech: false,
            run: 0,
            quiet: 0,
            voiced: 0,
        }
    }

    pub fn reset(&mut self) {
        self.preroll.clear();
        self.speech.clear();
        self.in_speech = false;
        self.run = 0;
        self.quiet = 0;
        self.voiced = 0;
    }

    /// Feed one 512-sample frame with its speech probability.
    /// Returns an event or None.
    pub fn push(&mut self, frame: &[f32], prob: f32) -> Option<VadEvent> {
        let cfg = self.cfg;
        if !self.in_speech {
            self.preroll.push(frame.to_vec());
            let max_preroll = cfg.preroll_frames + cfg.guarded_start_frames;
            if self.preroll.len() > max_preroll {
                self.preroll.remove(0);
            }
            let (start_prob, start_frames) = if self.guarded {
                (cfg.guarded_start_prob, cfg.guarded_start_frames)
            } else {
                (cfg.start_prob, cfg.start_frames)
            };
            self.run = if prob >= start_prob { self.run + 1 } else { 0 };
            if self.run < start_frames {
                return None;
            }
            self.in_speech = true;
            self.speech = std::mem::take(&mut self.preroll);
            self.preroll.clear();
            self.voiced = self.run;
            self.quiet = 0;
            self.run = 0;
            return Some(VadEvent::Start);
        }

        self.speech.push(frame.to_vec());
        if prob >= cfg.end_prob {
            self.quiet = 0;
            self.voiced += 1;
        } else {
            self.quiet += 1;
        }
        if self.quiet >= cfg.end_frames || self.speech.len() >= cfg.max_frames {
            let drop_tail = self.quiet.saturating_sub(cfg.trail_frames);
            let kept_len = self.speech.len().saturating_sub(drop_tail);
            let voiced = self.voiced;
            let mut samples = Vec::with_capacity(kept_len * FRAME_SAMPLES);
            for f in self.speech.iter().take(kept_len) {
                samples.extend_from_slice(f);
            }
            self.reset();
            if voiced < cfg.min_speech_frames {
                return Some(VadEvent::Misfire);
            }
            return Some(VadEvent::End { samples });
        }
        None
    }
}
