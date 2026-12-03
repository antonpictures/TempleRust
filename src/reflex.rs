// src/reflex.rs — TempleRust living spinal cord & reflex overlay
//
// PURE no_std, integer-only, zero floats, zero heap. Drop-in for both
// temple_bridge.rs (host) and the Ring-0 kernel (Phase 5).
//
// Implements two wtable-lm mechanisms in native Rust:
//   1. Training-Free Edit Layer (EditOverlay): instant fact/reflex injection
//   2. 64-bit SplitMix sparse rule channels (WTableSpinalCord): hot-swappable
//      PHRASE:/PAIR:/DEL: rule tables + state-transition reflexes.
//
// Creature Sheet: 16 toggleable stats (StatMask u16), 4 groups.

#![cfg_attr(not(feature = "bridge"), no_std)]

// ---------- Stat mask ----------

pub type StatMask = u16;

pub const STAT_ENERGY: u16 = 1 << 0;   // VITALS
pub const STAT_EVAL_HEALTH: u16 = 1 << 1;
pub const STAT_SCARS: u16 = 1 << 2;
pub const STAT_SEE: u16 = 1 << 3;      // SENSES
pub const STAT_MOTION: u16 = 1 << 4;
pub const STAT_LIGHT: u16 = 1 << 5;
pub const STAT_HUE: u16 = 1 << 6;
pub const STAT_HEAR: u16 = 1 << 7;
pub const STAT_CURIOSITY: u16 = 1 << 8; // DRIVES
pub const STAT_STARTLE: u16 = 1 << 9;
pub const STAT_FATIGUE: u16 = 1 << 10;
pub const STAT_BOND: u16 = 1 << 11;
pub const STAT_OWNER_KNOWN: u16 = 1 << 12; // IDENTITY
pub const STAT_BOOT_AGE: u16 = 1 << 13;
pub const STAT_FIRST_PERSON: u16 = 1 << 14;
pub const STAT_VOICE_SHIELD: u16 = 1 << 15;

pub const MASK_VITALS: u16 = STAT_ENERGY | STAT_EVAL_HEALTH | STAT_SCARS;
pub const MASK_SENSES: u16 = STAT_SEE | STAT_MOTION | STAT_LIGHT | STAT_HUE | STAT_HEAR;
pub const MASK_DRIVES: u16 = STAT_CURIOSITY | STAT_STARTLE | STAT_FATIGUE | STAT_BOND;
pub const MASK_IDENTITY: u16 = STAT_OWNER_KNOWN | STAT_BOOT_AGE | STAT_FIRST_PERSON | STAT_VOICE_SHIELD;
pub const MASK_ALL: u16 = 0xFFFF;

pub const STAT_NAMES: [&str; 16] = [
    "ENERGY", "EVAL_HEALTH", "SCARS",
    "SEE", "MOTION", "LIGHT", "HUE", "HEAR",
    "CURIOSITY", "STARTLE", "FATIGUE", "BOND",
    "OWNER_KNOWN", "BOOT_AGE", "FIRST_PERSON", "VOICE_SHIELD",
];

pub const STAT_GROUPS: [&str; 4] = ["VITALS", "SENSES", "DRIVES", "IDENTITY"];

// ---------- Raw state from host ----------

#[derive(Clone, Copy, Default)]
pub struct CreatureRawState {
    pub energy: i64,        // SCRATCH[6] 0..100
    pub eval_health: i64,    // SCRATCH[7] 0/1
    pub scars: i64,         // 0..16
    pub see: i64,           // SCRATCH[1] 0/1/2
    pub motion: i64,        // SCRATCH[2] 0..1000
    pub light: i64,         // SCRATCH[3] 0..80
    pub hue: i64,           // SCRATCH[4] 0..360
    pub hear: i64,          // SCRATCH[5] 0..100
    pub boot_count: i64,    // 1 = newborn
    pub owner_known: i64,   // 0/1
    pub curiosity: i64,     // 0..100 drive (computed)
    pub startle: i64,       // 0..100 drive (computed)
    pub fatigue: i64,       // 0..100 drive (computed)
    pub bond: i64,          // 0..100 drive (computed)
    pub prev_see: i64,      // for edge-triggered transitions
    pub prev_hear: i64,
    pub prev_energy: i64,
    pub ticks_awake: i64,
    pub last_motion: i64,   // for delta motion
    pub last_reflex_tag: u8,    // TAG_* of last spinal reflex
    pub last_reflex_tick: i64,  // ticks_awake when last reflex fired
    pub prev_masked_see: i64,
    pub prev_masked_hear: i64,
    pub prev_masked_motion: i64,
    pub prev_masked_energy: i64,
}

// ---------- Masked (effective) state ----------

#[derive(Clone, Copy, Default)]
pub struct MaskedState {
    pub energy: i64,
    pub eval_health: i64,
    pub scars: i64,
    pub see: i64,
    pub motion: i64,
    pub light: i64,
    pub hue: i64,
    pub hear: i64,
    pub curiosity: i64,
    pub startle: i64,
    pub fatigue: i64,
    pub bond: i64,
    pub owner_known: i64,
    pub boot_age: i64,       // 0/1 (veteran flag)
    pub first_person: bool,
    pub voice_shield: bool,
    pub mask: StatMask,
    pub mood: u8,            // 0=NUMB,1=SERENE,2=ATTENTIVE,3=CURIOUS,4=EXHAUSTED,5=BLINDED,6=STARTLED
    pub status: u8,          // bitfield: 1=BLINKING,2=DEAFENED,4=LOW_POWER,8=LONELY,16=WOUNDED
}

// Status bits
pub const ST_BLINKING: u8 = 1;
pub const ST_DEAFENED: u8 = 2;
pub const ST_LOW_POWER: u8 = 4;
pub const ST_LONELY: u8 = 8;
pub const ST_WOUNDED: u8 = 16;

// Mood ids
pub const MOOD_NUMB: u8 = 0;
pub const MOOD_SERENE: u8 = 1;
pub const MOOD_ATTENTIVE: u8 = 2;
pub const MOOD_CURIOUS: u8 = 3;
pub const MOOD_EXHAUSTED: u8 = 4;
pub const MOOD_BLINDED: u8 = 5;
pub const MOOD_STARTLED: u8 = 6;

pub const MOOD_NAMES: [&str; 7] = ["NUMB", "SERENE", "ATTENTIVE", "CURIOUS", "EXHAUSTED", "BLINDED", "STARTLED"];

// ---------- helpers ----------

#[inline]
pub fn clamp_i64(v: i64, lo: i64, hi: i64) -> i64 {
    if v < lo { lo } else if v > hi { hi } else { v }
}

#[inline]
pub fn isqrt_u64(n: u64) -> u64 {
    // integer sqrt via Newton (no floats)
    if n == 0 { return 0; }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x { x = y; y = (x + n / x) / 2; }
    x
}

// ---------- effective state ----------

pub fn effective_state(raw: &CreatureRawState, mask: StatMask) -> MaskedState {
    let mut m = MaskedState::default();
    m.mask = mask;

    // VITALS
    if mask & STAT_ENERGY != 0 { m.energy = clamp_i64(raw.energy, 0, 100); }
    if mask & STAT_EVAL_HEALTH != 0 { m.eval_health = raw.eval_health & 1; }
    if mask & STAT_SCARS != 0 { m.scars = clamp_i64(raw.scars, 0, 16); }
    // SENSES
    if mask & STAT_SEE != 0 { m.see = clamp_i64(raw.see, 0, 2); }
    if mask & STAT_MOTION != 0 { m.motion = clamp_i64(raw.motion, 0, 1000); }
    if mask & STAT_LIGHT != 0 { m.light = clamp_i64(raw.light, 0, 80); }
    if mask & STAT_HUE != 0 { m.hue = clamp_i64(raw.hue, 0, 360); }
    if mask & STAT_HEAR != 0 { m.hear = clamp_i64(raw.hear, 0, 100); }
    // IDENTITY
    if mask & STAT_OWNER_KNOWN != 0 { m.owner_known = raw.owner_known & 1; }
    if mask & STAT_BOOT_AGE != 0 { m.boot_age = if raw.boot_count > 1 { 1 } else { 0 }; }
    if mask & STAT_FIRST_PERSON != 0 { m.first_person = true; }
    if mask & STAT_VOICE_SHIELD != 0 { m.voice_shield = true; }

    // DRIVES — derived, but only if their stat bit is on
    let mut curiosity = 0i64;
    let mut startle = 0i64;
    let mut fatigue = 0i64;
    let mut bond = 0i64;

    if mask & STAT_CURIOSITY != 0 {
        // rises when see==1 (quiet eye) && motion<8
        if m.see == 1 && m.motion < 8 { curiosity = clamp_i64(raw.curiosity + 4, 0, 100); }
        else { curiosity = clamp_i64(raw.curiosity, 0, 100); }
    }
    if mask & STAT_STARTLE != 0 {
        let delta_motion = (m.motion - raw.last_motion).abs();
        if m.hear >= 65 || delta_motion >= 120 {
            startle = 95;
        } else {
            startle = clamp_i64(raw.startle - 15, 0, 100);
        }
    }
    if mask & STAT_FATIGUE != 0 {
        fatigue = clamp_i64(100 - m.energy + (raw.ticks_awake / 200), 0, 100);
    }
    if mask & STAT_BOND != 0 {
        if m.see == 2 { bond = clamp_i64(raw.bond + 5, 0, 100); }
        else { bond = clamp_i64(raw.bond - 1, 0, 100); }
    }
    m.curiosity = curiosity;
    m.startle = startle;
    m.fatigue = fatigue;
    m.bond = bond;

    // Status effects
    let mut st: u8 = 0;
    if (mask & STAT_SEE != 0) && m.see == 0 { st |= ST_BLINKING; }
    if (mask & STAT_HEAR != 0) && m.hear >= 75 { st |= ST_DEAFENED; }
    if (mask & STAT_ENERGY != 0) && m.energy <= 20 { st |= ST_LOW_POWER; }
    if (mask & STAT_BOND != 0) && m.bond <= 15 && m.curiosity >= 60 { st |= ST_LONELY; }
    if (mask & STAT_SCARS != 0) && m.scars > 0 { st |= ST_WOUNDED; }
    m.status = st;

    // Mood (priority order)
    let mood = if m.startle >= 70 { MOOD_STARTLED }
        else if (mask & STAT_SEE != 0) && m.see == 0 { MOOD_BLINDED }
        else if m.fatigue >= 75 { MOOD_EXHAUSTED }
        else if m.curiosity >= 60 { MOOD_CURIOUS }
        else if m.see == 2 { MOOD_ATTENTIVE }
        else if mask == 0 { MOOD_NUMB }
        else { MOOD_SERENE };
    m.mood = mood;

    m
}

// ---------- SplitMix64 ----------

#[inline]
pub const fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

pub fn hash_token_ascii(bytes: &[u8]) -> u64 {
    // uppercase-normalized FNV-1a -> splitmix64
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        let c = if b >= b'a' && b <= b'z' { b - 32 } else { b };
        h ^= c as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    splitmix64(h)
}

pub fn hash_pair(tok_a: u64, tok_b: u64) -> u64 {
    splitmix64(tok_a ^ splitmix64(tok_b))
}

// ---------- Edit Overlay (training-free facts) ----------

pub const MAX_EDITS: usize = 64;
pub const EDIT_SAY_CAP: usize = 96;
pub const EDIT_HR_CAP: usize = 256;

#[derive(Clone, Copy)]
pub struct EditRecord {
    pub active: bool,
    pub trigger_hash: u64,        // phrase hash or token-pair hash (0 = stat-only reflex)
    pub required_mask: StatMask,   // stats that MUST be enabled
    pub stat_idx: u8,             // 0..15 selector (255 = no stat condition)
    pub min_val: i64,
    pub max_val: i64,
    pub action_say: [u8; EDIT_SAY_CAP],
    pub action_say_len: u8,
    pub action_hr: [u8; EDIT_HR_CAP],
    pub action_hr_len: u16,
    pub hits: u32,
}

impl EditRecord {
    pub const fn empty() -> Self {
        EditRecord {
            active: false,
            trigger_hash: 0,
            required_mask: 0,
            stat_idx: 255,
            min_val: 0,
            max_val: 0,
            action_say: [0; EDIT_SAY_CAP],
            action_say_len: 0,
            action_hr: [0; EDIT_HR_CAP],
            action_hr_len: 0,
            hits: 0,
        }
    }
}

pub struct EditOverlay {
    pub slots: [EditRecord; MAX_EDITS],
    pub count: usize,
}

impl EditOverlay {
    pub fn new() -> Self {
        EditOverlay { slots: [EditRecord::empty(); MAX_EDITS], count: 0 }
    }

    /// Insert or replace. Returns slot index or None if full.
    pub fn insert(&mut self, rec: EditRecord) -> Option<usize> {
        // replace existing same trigger
        for i in 0..MAX_EDITS {
            if self.slots[i].active && self.slots[i].trigger_hash == rec.trigger_hash {
                self.slots[i] = rec;
                return Some(i);
            }
        }
        for i in 0..MAX_EDITS {
            if !self.slots[i].active {
                self.slots[i] = rec;
                if i >= self.count { self.count = i + 1; }
                return Some(i);
            }
        }
        None
    }

    /// Lookup: first active record whose trigger matches AND required_mask subset of mask
    /// AND (stat_idx==255 OR masked stat value in [min,max]).
    pub fn lookup(&self, trigger: u64, mask: StatMask, st: &MaskedState) -> Option<usize> {
        for i in 0..MAX_EDITS {
            let r = &self.slots[i];
            if !r.active { continue; }
            if r.trigger_hash != trigger { continue; }
            if r.required_mask & mask != r.required_mask { continue; }
            if r.stat_idx != 255 {
                let val = stat_value(st, r.stat_idx as usize);
                if val < r.min_val || val > r.max_val { continue; }
            }
            return Some(i);
        }
        None
    }

    pub fn delete(&mut self, trigger: u64) -> bool {
        let mut removed = false;
        for i in 0..MAX_EDITS {
            if self.slots[i].active && self.slots[i].trigger_hash == trigger {
                self.slots[i] = EditRecord::empty();
                removed = true;
            }
        }
        removed
    }
}

fn stat_value(st: &MaskedState, idx: usize) -> i64 {
    match idx {
        0 => st.energy, 1 => st.eval_health, 2 => st.scars,
        3 => st.see, 4 => st.motion, 5 => st.light, 6 => st.hue, 7 => st.hear,
        8 => st.curiosity, 9 => st.startle, 10 => st.fatigue, 11 => st.bond,
        12 => st.owner_known, 13 => st.boot_age,
        14 => if st.first_person { 1 } else { 0 },
        15 => if st.voice_shield { 1 } else { 0 },
        _ => 0,
    }
}

// ---------- Sparse rule channels (wtable-lm style) ----------

pub const WT_SLOTS: usize = 256;
pub const WT_PROBE_MAX: usize = 8;

#[derive(Clone, Copy)]
pub struct WtEntry {
    pub active: bool,
    pub tombstone: bool,
    pub key: u64,
    pub channel: u8,         // 0=STATE_REFLEX, 16=PHRASE, 17=PAIR
    pub required_mask: StatMask,
    pub response_say: [u8; EDIT_SAY_CAP],
    pub response_say_len: u8,
    pub response_hr: [u8; EDIT_HR_CAP],
    pub response_hr_len: u16,
    pub hits: u32,
}

impl WtEntry {
    pub const fn empty() -> Self {
        WtEntry {
            active: false, tombstone: false, key: 0, channel: 0,
            required_mask: 0,
            response_say: [0; EDIT_SAY_CAP],
            response_say_len: 0,
            response_hr: [0; EDIT_HR_CAP],
            response_hr_len: 0,
            hits: 0,
        }
    }
}

pub struct WTableSpinalCord {
    pub slots: [WtEntry; WT_SLOTS],
}

impl WTableSpinalCord {
    pub fn new() -> Self {
        WTableSpinalCord { slots: [WtEntry::empty(); WT_SLOTS] }
    }

    fn key_for(channel: u8, key: u64) -> u64 {
        splitmix64((channel as u64) << 56 ^ key)
    }

    /// Insert. Returns true on success.
    pub fn insert(&mut self, channel: u8, key: u64, required_mask: StatMask,
                  say: &[u8], hr: &[u8]) -> bool {
        let k = Self::key_for(channel, key);
        let mut idx = (k as usize) % WT_SLOTS;
        for _ in 0..WT_PROBE_MAX {
            let e = &mut self.slots[idx];
            if !e.active || e.tombstone {
                *e = WtEntry {
                    active: true, tombstone: false, key: k, channel,
                    required_mask,
                    response_say: Self::copy_say(say),
                    response_say_len: say.len().min(EDIT_SAY_CAP) as u8,
                    response_hr: Self::copy_hr(hr),
                    response_hr_len: hr.len().min(EDIT_HR_CAP) as u16,
                    hits: 0,
                };
                return true;
            }
            if e.active && !e.tombstone && e.key == k && e.channel == channel {
                // replace
                e.required_mask = required_mask;
                e.response_say = Self::copy_say(say);
                e.response_say_len = say.len().min(EDIT_SAY_CAP) as u8;
                e.response_hr = Self::copy_hr(hr);
                e.response_hr_len = hr.len().min(EDIT_HR_CAP) as u16;
                return true;
            }
            idx = (idx + 1) % WT_SLOTS;
        }
        false
    }

    fn copy_say(src: &[u8]) -> [u8; EDIT_SAY_CAP] {
        let mut out = [0u8; EDIT_SAY_CAP];
        let n = src.len().min(EDIT_SAY_CAP);
        out[..n].copy_from_slice(&src[..n]);
        out
    }
    fn copy_hr(src: &[u8]) -> [u8; EDIT_HR_CAP] {
        let mut out = [0u8; EDIT_HR_CAP];
        let n = src.len().min(EDIT_HR_CAP);
        out[..n].copy_from_slice(&src[..n]);
        out
    }

    /// Lookup. Returns slot index.
    pub fn lookup(&mut self, channel: u8, key: u64, mask: StatMask) -> Option<usize> {
        let k = Self::key_for(channel, key);
        let mut idx = (k as usize) % WT_SLOTS;
        for _ in 0..WT_PROBE_MAX {
            let e = &mut self.slots[idx];
            if !e.active && !e.tombstone { return None; }
            if e.active && !e.tombstone && e.key == k && e.channel == channel {
                if e.required_mask & mask != e.required_mask { return None; }
                e.hits = e.hits.saturating_add(1);
                return Some(idx);
            }
            idx = (idx + 1) % WT_SLOTS;
        }
        None
    }

    /// Tombstone delete (O(1) logical).
    pub fn delete(&mut self, channel: u8, key: u64) -> bool {
        let k = Self::key_for(channel, key);
        let mut idx = (k as usize) % WT_SLOTS;
        for _ in 0..WT_PROBE_MAX {
            let e = &mut self.slots[idx];
            if !e.active && !e.tombstone { return false; }
            if e.active && !e.tombstone && e.key == k && e.channel == channel {
                e.tombstone = true;
                e.active = false;
                return true;
            }
            idx = (idx + 1) % WT_SLOTS;
        }
        false
    }

    pub fn count_active(&self) -> usize {
        self.slots.iter().filter(|e| e.active && !e.tombstone).count()
    }
}

// ---------- Owner name store ----------

pub const OWNER_CAP: usize = 24;

#[derive(Clone, Copy)]
pub struct OwnerStore {
    pub name: [u8; OWNER_CAP],
    pub len: u8,
    pub known: bool,
}

impl OwnerStore {
    pub const fn new() -> Self { OwnerStore { name: [0; OWNER_CAP], len: 0, known: false } }
    pub fn set(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(OWNER_CAP);
        self.name = [0; OWNER_CAP];
        self.name[..n].copy_from_slice(&bytes[..n]);
        self.len = n as u8;
        self.known = n > 0;
    }
    pub fn as_bytes(&self) -> &[u8] { &self.name[..self.len as usize] }
}

// ---------- Mood name helper ----------

pub fn mood_name(m: u8) -> &'static str {
    if (m as usize) < MOOD_NAMES.len() { MOOD_NAMES[m as usize] } else { "NUMB" }
}

pub fn status_str(status: u8, buf: &mut [u8; 64]) -> usize {
    // writes comma-separated status names, returns len
    let names: [&str; 5] = ["BLINKING", "DEAFENED", "LOW_POWER", "LONELY", "WOUNDED"];
    let bits: [u8; 5] = [ST_BLINKING, ST_DEAFENED, ST_LOW_POWER, ST_LONELY, ST_WOUNDED];
    let mut pos = 0usize;
    let mut first = true;
    for i in 0..5 {
        if status & bits[i] != 0 {
            if !first && pos + 1 < buf.len() { buf[pos] = b','; pos += 1; }
            first = false;
            let name = names[i].as_bytes();
            if pos + name.len() < buf.len() {
                buf[pos..pos+name.len()].copy_from_slice(name);
                pos += name.len();
            }
        }
    }
    if pos == 0 {
        let n = b"NONE".len();
        buf[..n].copy_from_slice(b"NONE");
        pos = n;
    }
    pos
}

// ================= Floodgates + AlexNot additions =================

pub const UNKNOWN_THRESHOLD: i64 = 50;
pub const CHANNEL_STATE_REFLEX: u8 = 0;
pub const CHANNEL_PHRASE: u8 = 16;
pub const CHANNEL_PAIR: u8 = 17;
pub const CHANNEL_AUTO_CACHE: u8 = 18;

// Reflex tags
pub const TAG_NONE: u8 = 0;
pub const TAG_BLINK: u8 = 1;
pub const TAG_VANISHED: u8 = 2;
pub const TAG_NOISE: u8 = 3;
pub const TAG_COINCIDENCE: u8 = 4;
pub const TAG_UNSEEN_SOUND: u8 = 5;
pub const TAG_LOW_POWER: u8 = 6;

#[derive(Clone, Copy)]
pub struct ReflexScore {
    pub score: i64,
    pub channel: u8,
    pub say_len: u8,
    pub say: [u8; EDIT_SAY_CAP],
    pub hr_len: u16,
    pub hr: [u8; EDIT_HR_CAP],
    pub delegate_to_cortex: bool,
    pub hesitation: bool,
}

impl ReflexScore {
    pub const fn empty() -> Self { ReflexScore { score: 0, channel: 0, say_len: 0, say: [0; EDIT_SAY_CAP], hr_len: 0, hr: [0; EDIT_HR_CAP], delegate_to_cortex: true, hesitation: false } }
}

/// Scan input, return highest-scoring reflex against UNKNOWN_THRESHOLD.
pub fn score_input_reflex(
    goal: &[u8],
    mask: StatMask,
    st: &MaskedState,
    overlay: &EditOverlay,
    wt: &mut WTableSpinalCord,
) -> ReflexScore {
    let mut best = ReflexScore::empty();
    let key_exact = hash_token_ascii(goal);

    // 1. EditOverlay exact -> 100
    for e in overlay.slots.iter() {
        if !e.active { continue; }
        if e.trigger_hash != key_exact { continue; }
        if e.required_mask & mask != e.required_mask { continue; }
        if e.stat_idx != 255 {
            let val = stat_value_pub(st, e.stat_idx as usize);
            if val < e.min_val || val > e.max_val { continue; }
        }
        best.score = 100; best.channel = CHANNEL_PHRASE;
        best.say_len = e.action_say_len; best.say = e.action_say;
        best.hr_len = e.action_hr_len; best.hr = e.action_hr;
        break;
    }

    // 2. WT Channel 16 PHRASE exact -> 90
    if best.score < 90 {
        if let Some(idx) = wt.lookup(CHANNEL_PHRASE, key_exact, mask) {
            let e = &wt.slots[idx];
            best.score = 90; best.channel = CHANNEL_PHRASE;
            best.say_len = e.response_say_len; best.say = e.response_say;
            best.hr_len = e.response_hr_len; best.hr = e.response_hr;
        }
    }

    // 2b. WT Channel 18 AUTO_CACHE exact -> 60
    if best.score < 60 {
        if let Some(idx) = wt.lookup(CHANNEL_AUTO_CACHE, key_exact, mask) {
            let e = &wt.slots[idx];
            best.score = 60; best.channel = CHANNEL_AUTO_CACHE;
            best.say_len = e.response_say_len; best.say = e.response_say;
            best.hr_len = e.response_hr_len; best.hr = e.response_hr;
        }
    }

    // 3. PAIR Channel 17 bigram scan -> 75 / 55
    if best.score < 75 {
        let mut words: [[u8; 32]; 32] = [[0; 32]; 32];
        let mut word_lens = [0usize; 32];
        let mut wn = 0usize;
        let mut cur = [0u8; 32]; let mut cl = 0usize;
        for &b in goal {
            if b.is_ascii_alphanumeric() {
                let c = b.to_ascii_uppercase();
                if cl < 32 { cur[cl] = c; cl += 1; }
            } else if cl > 0 && wn < 32 {
                let mut w = [0u8; 32]; w[..cl].copy_from_slice(&cur[..cl]);
                words[wn] = w; word_lens[wn] = cl; wn += 1; cl = 0;
            }
        }
        if cl > 0 && wn < 32 {
            let mut w = [0u8; 32]; w[..cl].copy_from_slice(&cur[..cl]);
            words[wn] = w; word_lens[wn] = cl; wn += 1;
        }
        let mut i = 0usize;
        while i + 1 < wn && best.score < 75 {
            let ha = hash_token_ascii(&words[i][..word_lens[i]]);
            let hb = hash_token_ascii(&words[i+1][..word_lens[i+1]]);
            let key = hash_pair(ha, hb);
            if let Some(idx) = wt.lookup(CHANNEL_PAIR, key, mask) {
                let e = &wt.slots[idx];
                let sc = if e.required_mask != 0 { 75 } else { 55 };
                best.score = sc; best.channel = CHANNEL_PAIR;
                best.say_len = e.response_say_len; best.say = e.response_say;
                best.hr_len = e.response_hr_len; best.hr = e.response_hr;
            }
            i += 1;
        }
    }

    best.delegate_to_cortex = best.score < UNKNOWN_THRESHOLD;
    best.hesitation = best.score > 0 && best.score < UNKNOWN_THRESHOLD;
    best
}

pub fn stat_value_pub(st: &MaskedState, idx: usize) -> i64 { stat_value(st, idx) }
