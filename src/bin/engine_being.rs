//! Minimal "being" layer for TempleRust: prediction error, habituation, and
//! shared-attention decisions over the sensory scratch channels.
//!
//! This is deliberately not a claim about consciousness. It is a small,
//! integer-only control layer with falsifiable behaviour contracts:
//!
//! - TV/background audio alone never triggers an ambient remark.
//! - A remark requires a fresh background transcript *and* a recent owner
//!   reaction (motion/voice energy), plus salient prediction error.
//! - Repeated stimulation habituates: effective salience decays as a channel
//!   keeps firing, so a loud TV cannot hold the spotlight forever.
//! - Remarks are rate-limited to one per `AMBIENT_COOLDOWN_MS`.
//!
//! The bridge feeds one observation per sensory glance (~1.5-3 s) and acts on
//! `Decision::AmbientRemark` by waking the cortex with that reason.

/// Minimum gap between ambient remarks.
pub const AMBIENT_COOLDOWN_MS: i64 = 30_000;
/// A background transcript counts as "just heard" for this long.
pub const BACKGROUND_WINDOW_MS: i64 = 6_000;
/// An owner reaction stays linked to a transcript for this long.
pub const REACTION_WINDOW_MS: i64 = 4_000;
/// Normalized salience needed before an ambient remark is allowed.
pub const SALIENCE_THRESHOLD: i64 = 80;

#[derive(Debug, Clone)]
pub struct Observation {
    pub now_ms: i64,
    /// SCRATCH[0..7]: paddle, see, motion, light, hue, hear, energy, health.
    pub scratch: [i64; 8],
    /// Ring-0 debounced face label says the owner is present.
    pub owner_present: bool,
    /// Age of the newest *unverified* background transcript, in ms.
    pub background_age_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Silent(&'static str),
    AmbientRemark { source: &'static str, salience: i64 },
}

#[derive(Debug)]
pub struct Being {
    pred: [i64; 8],
    initialized: bool,
    habit: [i64; 8],
    last_reaction_ms: Option<i64>,
    last_remark_ms: Option<i64>,
}

const fn zero8() -> [i64; 8] {
    [0; 8]
}

fn hue_error(a: i64, b: i64) -> i64 {
    let d = (a - b).abs() % 360;
    d.min(360 - d)
}

impl Being {
    pub const fn new() -> Self {
        Being {
            pred: zero8(),
            initialized: false,
            habit: zero8(),
            last_reaction_ms: None,
            last_remark_ms: None,
        }
    }

    fn effective(&self, ch: usize, error: i64) -> i64 {
        // Repeated firing raises habituation and discounts the same channel.
        error / (1 + self.habit[ch] / 4)
    }

    pub fn observe(&mut self, obs: &Observation) -> Decision {
        let now = obs.now_ms;
        let cur = obs.scratch;

        if !self.initialized {
            self.pred = cur;
            self.initialized = true;
            return Decision::Silent("warmup");
        }

        // Habituation decays slowly; salient firing (below) raises it again.
        for h in self.habit.iter_mut() {
            *h -= *h / 16;
        }

        let errors = [
            0,
            (cur[1] - self.pred[1]).abs(),
            (cur[2] - self.pred[2]).abs(),
            (cur[3] - self.pred[3]).abs(),
            hue_error(cur[4], self.pred[4]),
            (cur[5] - self.pred[5]).abs(),
            (cur[6] - self.pred[6]).abs(),
            (cur[7] - self.pred[7]).abs(),
        ];

        // Normalize channels into one salience score and remember the winner.
        let candidates: [(&'static str, usize, i64); 6] = [
            ("see", 1, self.effective(1, errors[1]) * 90),
            ("motion", 2, self.effective(2, errors[2]) / 4),
            ("light", 3, self.effective(3, errors[3]) * 2),
            ("hue", 4, self.effective(4, errors[4]) / 2),
            ("hear", 5, self.effective(5, errors[5])),
            ("health", 7, self.effective(7, errors[7]) * 90),
        ];
        let (source, source_ch, salience) = candidates
            .iter()
            .max_by_key(|(_, _, s)| *s)
            .map(|(n, c, s)| (*n, *c, *s))
            .unwrap_or(("none", 0, 0));

        // Raise habituation only on genuinely salient channels.
        if salience >= SALIENCE_THRESHOLD {
            self.habit[source_ch] = (self.habit[source_ch] + 1).min(64);
        }

        // Exponential-ish predictor update in integers (alpha = 1/8).
        for i in 0..8 {
            self.pred[i] += (cur[i] - self.pred[i]) / 8;
        }

        // Owner reaction: visible movement, optionally with voice energy.
        // Loud TV alone (high HEAR, low MOTION) is explicitly not a reaction.
        let reaction = cur[2] >= 140 || (cur[2] >= 80 && cur[5] >= 55);
        if reaction {
            self.last_reaction_ms = Some(now);
        }

        if !obs.owner_present {
            return Decision::Silent("owner_absent");
        }
        if salience < SALIENCE_THRESHOLD {
            return Decision::Silent("below_salience");
        }
        let Some(age) = obs.background_age_ms else {
            return Decision::Silent("no_background_transcript");
        };
        if age < 0 || age > BACKGROUND_WINDOW_MS {
            return Decision::Silent("background_transcript_stale");
        }
        let Some(reacted_at) = self.last_reaction_ms else {
            return Decision::Silent("no_owner_reaction");
        };
        // The reaction must not predate the transcript by more than the window.
        let transcript_at = now - age;
        if reacted_at + 3_000 < transcript_at || now - reacted_at > REACTION_WINDOW_MS {
            return Decision::Silent("reaction_outside_window");
        }
        if let Some(last) = self.last_remark_ms {
            if now - last < AMBIENT_COOLDOWN_MS {
                return Decision::Silent("cooldown");
            }
        }
        self.last_remark_ms = Some(now);
        Decision::AmbientRemark { source, salience }
    }
}

impl Default for Being {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(now: i64, motion: i64, hear: i64, bg_age: Option<i64>) -> Observation {
        Observation {
            now_ms: now,
            // paddle, see, motion, light, hue, hear, energy, health
            scratch: [0, 1, motion, 40, 90, hear, 80, 1],
            owner_present: true,
            background_age_ms: bg_age,
        }
    }

    #[test]
    fn tv_alone_stays_silent() {
        let mut b = Being::new();
        assert_eq!(b.observe(&obs(0, 10, 10, None)), Decision::Silent("warmup"));
        // Loud TV: high HEAR, fresh transcript, but no owner reaction.
        // (Later ticks may report below_salience as the predictor catches up;
        // the contract is simply: never a remark.)
        for t in [2_000, 4_000, 6_000] {
            match b.observe(&obs(t, 12, 100, Some(500))) {
                Decision::Silent(_) => {}
                other => panic!("TV alone must stay silent, got {:?}", other),
            }
        }
    }

    #[test]
    fn reaction_after_tv_allows_one_remark_then_cooldown() {
        let mut b = Being::new();
        let _ = b.observe(&obs(0, 10, 10, None));
        // Owner moves/vocalizes within 1 s of a fresh TV transcript.
        match b.observe(&obs(1_000, 600, 70, Some(1_000))) {
            Decision::AmbientRemark { source, salience } => {
                assert_eq!(source, "motion");
                assert!(salience >= SALIENCE_THRESHOLD);
            }
            other => panic!("expected remark, got {:?}", other),
        }
        // Immediate repeat is suppressed by the cooldown contract.
        assert_eq!(
            b.observe(&obs(2_000, 650, 75, Some(500))),
            Decision::Silent("cooldown")
        );
    }

    #[test]
    fn no_transcript_no_remark() {
        let mut b = Being::new();
        let _ = b.observe(&obs(0, 10, 10, None));
        assert_eq!(
            b.observe(&obs(1_000, 600, 70, None)),
            Decision::Silent("no_background_transcript")
        );
    }
}
