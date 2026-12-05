//! Whole-fly connectome engine (host-side, pure Rust, no deps).
//!
//! Runs a sparse event-driven LIF simulation over a FlyWire-style connectome.
//! Designed to be the "brain" that drives the Ring-0 fly body over COM1.
//!
//! - Supports real FlyWire CSV (neurons/connections) when provided.
//! - Can generate a deterministic whole-fly-scale 140,000-neuron connectome
//!   (layered optic/olfactory/central/descending/motor structure) for offline
//!   use, so the creature has "all its neurons" even without the full dataset.
//! - Event-driven sparse scatter: only spiking neurons emit synaptic events.
//! - Integer/fixed-point state (i32 mV-like units) for determinism.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;

pub const WHOLE_FLY_NEURONS: usize = 140_000;
pub const DEFAULT_DT_MS: u16 = 1;

#[derive(Clone, Copy, Debug)]
pub struct NeuronMeta {
    pub group: u8,      // 0 sensory,1 optic,2 olfactory,3 central,4 descending,5 motor
    pub sign: i8,       // +1 excitatory, -1 inhibitory
}

#[derive(Clone, Debug)]
pub struct Connectome {
    pub n: usize,
    pub offsets: Vec<u32>,   // n+1
    pub targets: Vec<u32>,   // edges
    pub weights: Vec<i16>,   // signed synaptic weight
    pub meta: Vec<NeuronMeta>,
    pub sensory_lo: usize,
    pub sensory_n: usize,
    pub motor_lo: usize,
    pub motor_n: usize,
    pub dn_lo: usize,
    pub dn_n: usize,
}

#[derive(Clone, Debug)]
pub struct FlyBrain {
    pub c: Connectome,
    pub v: Vec<i32>,         // membrane potential (mV*100)
    pub refrac: Vec<u8>,     // refractory ticks remaining
    pub spike_buf: Vec<u32>, // indices that spiked this tick
    pub input: Vec<i32>,     // external current per neuron (cleared each tick)
    pub tick: u64,
    pub rng: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MotorOut {
    pub turn: i32,      // -100..100
    pub thrust: i32,    // 0..100
    pub lift: i32,      // -100..100
    pub mood_alert: i32, // 0..100
    pub spikes: usize,
}

impl Connectome {
    pub fn edge_count(&self) -> usize { self.targets.len() }

    /// Generate a deterministic whole-fly-scale layered connectome.
    /// This is not a measured FlyWire wiring, but a structural whole-neuron-count
    /// graph with plausible region sizes and sparse connectivity that the engine
    /// can run. Load real FlyWire CSV to replace wiring.
    pub fn generate_whole_fly(seed: u32) -> Self {
        let n = WHOLE_FLY_NEURONS;
        // Region layout (approximate Drosophila CNS proportions, sums to 140000)
        let n_sens = 8_000usize;
        let n_optic = 60_000usize;
        let n_olf = 4_000usize;
        let n_central = 58_000usize;
        let n_dn = 2_000usize;
        let n_motor = n - (n_sens + n_optic + n_olf + n_central + n_dn); // 8000
        let mut meta = vec![NeuronMeta { group: 3, sign: 1 }; n];
        let mut off = 0usize;
        fn set_region(meta: &mut [NeuronMeta], n: usize, off: &mut usize, count: usize, group: u8, inhib_pct: u32, seed: u32) {
            for i in 0..count {
                let idx = *off + i;
                if idx >= n { break; }
                let sign = if lcg(seed ^ (idx as u32).wrapping_mul(2654435761)) % 100 < inhib_pct { -1 } else { 1 };
                meta[idx] = NeuronMeta { group, sign };
            }
            *off += count;
        }
        let sensory_lo = off; set_region(&mut meta, n, &mut off, n_sens, 0, 10, seed);
        let optic_lo = off; set_region(&mut meta, n, &mut off, n_optic, 1, 20, seed);
        let olf_lo = off; set_region(&mut meta, n, &mut off, n_olf, 2, 20, seed);
        let central_lo = off; set_region(&mut meta, n, &mut off, n_central, 3, 25, seed);
        let dn_lo = off; set_region(&mut meta, n, &mut off, n_dn, 4, 10, seed);
        let motor_lo = off; set_region(&mut meta, n, &mut off, n_motor, 5, 15, seed);
        let _ = (optic_lo, olf_lo, central_lo, sensory_lo);

        // Sparse connectivity: each neuron gets k outgoing edges by region.
        // Stored as CSR. Total edges ~ 140k * 24 = 3.36M (fits easily in RAM).
        let mut offsets = Vec::with_capacity(n + 1);
        let mut targets = Vec::with_capacity(n * 24);
        let mut weights = Vec::with_capacity(n * 24);
        let mut rng = seed ^ 0xA5A5_5A5A;
        offsets.push(0u32);
        for i in 0..n {
            let (k, t_lo, t_hi): (usize, usize, usize) = match meta[i].group {
                0 => (16, sensory_lo, dn_lo),          // sensory -> optic/olf/central
                1 => (24, optic_lo, dn_lo),            // optic -> optic/central
                2 => (20, olf_lo, dn_lo),              // olf -> central
                3 => (28, central_lo, motor_lo + n_motor), // central recurrent + to dn/motor
                4 => (32, dn_lo, motor_lo + n_motor),  // descending -> motor/central
                _ => (12, motor_lo, motor_lo + n_motor), // motor recurrent
            };
            let mut e = 0usize;
            let mut tries = 0usize;
            while e < k && tries < k * 4 {
                rng = lcg(rng ^ (i as u32));
                let span = (t_hi - t_lo).max(1);
                let j = t_lo + (rng as usize % span);
                tries += 1;
                if j == i { continue; }
                let wmag = 10 + ((rng >> 8) % 40) as i16; // 10..49
                let w = if meta[i].sign < 0 { -wmag * 2 } else { wmag };
                targets.push(j as u32);
                weights.push(w);
                e += 1;
            }
            offsets.push(targets.len() as u32);
        }

        Connectome {
            n,
            offsets,
            targets,
            weights,
            meta,
            sensory_lo,
            sensory_n: n_sens.min(4096), // use a subset as injected sensory
            motor_lo,
            motor_n: n_motor,
            dn_lo,
            dn_n: n_dn,
        }
    }

    /// Load a FlyWire-style edge list CSV: pre_pt_root_id,post_pt_root_id,syn_count
    /// Neurons are mapped to compact indices in order of first appearance.
    /// If neuron metadata CSV is unavailable, signs default excitatory.
    pub fn load_connections_csv(path: &Path, limit: Option<usize>) -> io::Result<Self> {
        let f = File::open(path)?;
        let r = BufReader::new(f);
        let mut id_map: std::collections::BTreeMap<u64, u32> = std::collections::BTreeMap::new();
        let mut edges: Vec<(u32, u32, i16)> = Vec::new();
        let mut next_id: u32 = 0;
        for (line_no, line) in r.lines().enumerate() {
            let line = line?;
            if line_no == 0 && line.to_ascii_lowercase().contains("pre") { continue; }
            if line.trim().is_empty() { continue; }
            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() < 2 { continue; }
            let pre: u64 = parts[0].trim().parse().unwrap_or(0);
            let post: u64 = parts[1].trim().parse().unwrap_or(0);
            let syn: i16 = parts.get(2).and_then(|s| s.trim().parse().ok()).unwrap_or(1);
            if pre == 0 || post == 0 { continue; }
            let pre_i = *id_map.entry(pre).or_insert_with(|| { let v = next_id; next_id += 1; v });
            let post_i = *id_map.entry(post).or_insert_with(|| { let v = next_id; next_id += 1; v });
            edges.push((pre_i, post_i, syn.clamp(1, 200)));
            if let Some(lim) = limit { if edges.len() >= lim { break; } }
        }
        let n = next_id as usize;
        let mut by_pre: Vec<Vec<(u32, i16)>> = vec![Vec::new(); n];
        for (pre, post, syn) in edges {
            by_pre[pre as usize].push((post, syn));
        }
        let mut offsets = Vec::with_capacity(n + 1);
        let mut targets = Vec::new();
        let mut weights = Vec::new();
        offsets.push(0u32);
        for i in 0..n {
            for (t, w) in &by_pre[i] { targets.push(*t); weights.push(*w); }
            offsets.push(targets.len() as u32);
        }
        let meta = vec![NeuronMeta { group: 3, sign: 1 }; n];
        let sensory_n = n.min(2048);
        let motor_n = (n / 20).clamp(64, 4096).min(n);
        let dn_n = (n / 50).clamp(32, 2000).min(n);
        Ok(Connectome {
            n, offsets, targets, weights, meta,
            sensory_lo: 0, sensory_n,
            motor_lo: n.saturating_sub(motor_n), motor_n,
            dn_lo: n.saturating_sub(motor_n + dn_n), dn_n,
        })
    }
}

impl FlyBrain {
    pub fn new(c: Connectome, seed: u32) -> Self {
        let n = c.n;
        FlyBrain {
            c,
            v: vec![0i32; n],
            refrac: vec![0u8; n],
            spike_buf: Vec::with_capacity(8192),
            input: vec![0i32; n],
            tick: 0,
            rng: if seed == 0 { 0xC0FFEE } else { seed },
        }
    }

    pub fn reset(&mut self, seed: u32) {
        for v in &mut self.v { *v = 0; }
        for r in &mut self.refrac { *r = 0; }
        self.input.fill(0);
        self.spike_buf.clear();
        self.tick = 0;
        self.rng = if seed == 0 { 0xC0FFEE } else { seed };
    }

    #[inline]
    fn rand(&mut self) -> u32 {
        let mut x = self.rng;
        if x == 0 { x = 0x6D2B79F5; }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    /// Inject sensory current. `values` are 0..255.
    pub fn inject_sensory(&mut self, values: &[u8]) {
        let n = self.c.sensory_n.min(values.len());
        let base = self.c.sensory_lo;
        for i in 0..n {
            let idx = base + i;
            if idx >= self.c.n { break; }
            // scale 0..255 -> 0..3000 (mV*100 units)
            self.input[idx] = self.input[idx].saturating_add((values[i] as i32) * 12);
        }
    }

    /// Inject a scalar stimulus to a named region (for demos/tests).
    pub fn inject_region(&mut self, group: u8, amount: i32, count: usize) {
        let mut injected = 0usize;
        let n = self.c.n;
        let mut i = (self.rand() as usize) % n.max(1);
        let mut tries = 0usize;
        while injected < count && tries < n.min(count * 20) {
            if self.c.meta[i].group == group {
                self.input[i] = self.input[i].saturating_add(amount);
                injected += 1;
            }
            i += 1;
            if i >= n { i = 0; }
            tries += 1;
        }
    }

    /// One simulation tick (1 ms). Event-driven scatter from spikes.
    pub fn step(&mut self) -> MotorOut {
        let n = self.c.n;
        self.spike_buf.clear();
        let threshold: i32 = 900; // lower threshold so network sustains activity
        let v_rest: i32 = 0;
        let leak_num: i32 = 8;   // leak ~8%
        let leak_den: i32 = 100;

        // Integrate + threshold
        for i in 0..n {
            if self.refrac[i] > 0 {
                self.refrac[i] -= 1;
                self.v[i] = v_rest;
                self.input[i] = 0;
                continue;
            }
            // leak toward rest
            let dv = (self.v[i] - v_rest) * leak_num / leak_den;
            let mut v = self.v[i] - dv + self.input[i];
            // spontaneous noise for liveness
            let r = self.rand();
            if (r & 0x1f) == 0 { v += 120; }
            if (r & 0x3ff) == 0 { v += 500; }
            if v > 6000 { v = 6000; }
            if v < -2000 { v = -2000; }
            if v >= threshold {
                self.spike_buf.push(i as u32);
                self.v[i] = v_rest;
                self.refrac[i] = 2;
            } else {
                self.v[i] = v;
            }
            self.input[i] = 0;
        }

        // Sparse scatter
        let spikes = self.spike_buf.len();
        for s in 0..spikes {
            let pre = self.spike_buf[s] as usize;
            let start = self.c.offsets[pre] as usize;
            let end = self.c.offsets[pre + 1] as usize;
            let mut e = start;
            while e < end {
                let post = self.c.targets[e] as usize;
                let w = self.c.weights[e] as i32;
                if post < n {
                    self.input[post] = self.input[post].saturating_add(w * 35);
                }
                e += 1;
            }
        }

        self.tick += 1;
        self.readout(spikes)
    }

    fn readout(&self, spikes: usize) -> MotorOut {
        // Descending neuron activity -> motor command
        let mut left: i32 = 0;
        let mut right: i32 = 0;
        let mut fwd: i32 = 0;
        let mut alert: i32 = 0;
        let dn0 = self.c.dn_lo;
        let dn_n = self.c.dn_n.max(1);
        let mut i = 0usize;
        while i < dn_n {
            let idx = dn0 + i;
            if idx >= self.c.n { break; }
            let a = self.v[idx].max(0);
            // partition DNs into channels by index
            match i % 4 {
                0 => left += a,
                1 => right += a,
                2 => fwd += a,
                _ => alert += a,
            }
            i += 1;
        }
        let norm = (dn_n as i32 / 4).max(1);
        let turn = ((right - left) / norm).clamp(-100, 100);
        let thrust = (fwd / norm).clamp(0, 100);
        let mood_alert = (alert / norm).clamp(0, 100);

        // Motor neuron population average for lift
        let mut lift_acc: i32 = 0;
        let m0 = self.c.motor_lo;
        let m_n = self.c.motor_n.max(1);
        let mut j = 0usize;
        while j < m_n {
            let idx = m0 + j;
            if idx >= self.c.n { break; }
            lift_acc += self.v[idx];
            j += 1;
        }
        let lift = ((lift_acc / m_n as i32) / 10).clamp(-100, 100);
        MotorOut { turn, thrust, lift, mood_alert, spikes }
    }

    pub fn summary(&self) -> String {
        format!("neurons={} edges={} tick={} last_spikes_buf={}", self.c.n, self.c.edge_count(), self.tick, self.spike_buf.len())
    }
}

fn lcg(x: u32) -> u32 {
    x.wrapping_mul(1664525).wrapping_add(1013904223)
}

impl Connectome {
    /// Save compact binary format (FLC1).
    pub fn save_bin(&self, path: &Path) -> io::Result<()> {
        let mut f = File::create(path)?;
        f.write_all(b"FLC1")?;
        write_u32(&mut f, 1)?; // version
        write_u32(&mut f, self.n as u32)?;
        write_u32(&mut f, self.targets.len() as u32)?;
        write_u32(&mut f, self.sensory_lo as u32)?;
        write_u32(&mut f, self.sensory_n as u32)?;
        write_u32(&mut f, self.motor_lo as u32)?;
        write_u32(&mut f, self.motor_n as u32)?;
        write_u32(&mut f, self.dn_lo as u32)?;
        write_u32(&mut f, self.dn_n as u32)?;
        for i in 0..=self.n { write_u32(&mut f, self.offsets[i])?; }
        for &t in &self.targets { write_u32(&mut f, t)?; }
        for &w in &self.weights { write_i16(&mut f, w)?; }
        for m in &self.meta { f.write_all(&[m.group, m.sign as u8])?; }
        Ok(())
    }

    pub fn load_bin(path: &Path) -> io::Result<Self> {
        let mut f = File::open(path)?;
        let mut magic = [0u8; 4];
        f.read_exact(&mut magic)?;
        if &magic != b"FLC1" { return Err(io::Error::new(io::ErrorKind::InvalidData, "bad magic")); }
        let ver = read_u32(&mut f)?;
        if ver != 1 { return Err(io::Error::new(io::ErrorKind::InvalidData, "bad version")); }
        let n = read_u32(&mut f)? as usize;
        let e = read_u32(&mut f)? as usize;
        let sensory_lo = read_u32(&mut f)? as usize;
        let sensory_n = read_u32(&mut f)? as usize;
        let motor_lo = read_u32(&mut f)? as usize;
        let motor_n = read_u32(&mut f)? as usize;
        let dn_lo = read_u32(&mut f)? as usize;
        let dn_n = read_u32(&mut f)? as usize;
        let mut offsets = vec![0u32; n + 1];
        for i in 0..=n { offsets[i] = read_u32(&mut f)?; }
        let mut targets = vec![0u32; e];
        for i in 0..e { targets[i] = read_u32(&mut f)?; }
        let mut weights = vec![0i16; e];
        for i in 0..e { weights[i] = read_i16(&mut f)?; }
        let mut meta = vec![NeuronMeta { group: 3, sign: 1 }; n];
        let mut mb = [0u8; 2];
        for i in 0..n { f.read_exact(&mut mb)?; meta[i] = NeuronMeta { group: mb[0], sign: mb[1] as i8 }; }
        Ok(Connectome { n, offsets, targets, weights, meta, sensory_lo, sensory_n, motor_lo, motor_n, dn_lo, dn_n })
    }
}

fn write_u32(w: &mut dyn Write, v: u32) -> io::Result<()> { w.write_all(&v.to_le_bytes()) }
fn write_i16(w: &mut dyn Write, v: i16) -> io::Result<()> { w.write_all(&v.to_le_bytes()) }
fn read_u32(r: &mut dyn Read) -> io::Result<u32> { let mut b=[0u8;4]; r.read_exact(&mut b)?; Ok(u32::from_le_bytes(b)) }
fn read_i16(r: &mut dyn Read) -> io::Result<i16> { let mut b=[0u8;2]; r.read_exact(&mut b)?; Ok(i16::from_le_bytes(b)) }

pub fn demo_motor_to_fly_cmd(out: &MotorOut, last: &mut (i32,i32,i32)) -> Vec<String> {
    let mut cmds = Vec::new();
    // Map turn/thrust to target offset on 816x696 canvas.
    let cx = 416i32;
    let cy = 356i32;
    let tx = (cx + out.turn * 4).clamp(40, 780);
    let ty = (cy - out.lift * 2 - out.thrust * 2).clamp(40, 660);
    let mood_code = if out.mood_alert > 25 { 2 } else if out.thrust > 15 { 1 } else { 0 };
    let mood = match mood_code { 2 => "alert", 1 => "curious", _ => "calm" };
    if (tx - last.0).abs() > 18 || (ty - last.1).abs() > 18 {
        cmds.push(format!("fly target {} {}", tx, ty));
        last.0 = tx; last.1 = ty;
    }
    if mood_code != last.2 {
        cmds.push(format!("fly mood {}", mood));
        last.2 = mood_code;
    }
    cmds
}
