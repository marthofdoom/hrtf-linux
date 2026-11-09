//! Optional room model (D-102; built as D-110..D-114): a few early reflections plus a short
//! sparse decorrelated tail, added to the HRTF-RENDERED (relocated) signal only.
//!
//! * Input = the two ear signals of the HRTF branch after the DF EQ (`render.rs`), i.e. NOT
//!   the upmix-v2 kept (passthrough) content (it carries its own cues/room) and NOT the stereo
//!   LF direct branch below the crossover (D-110).
//! * Every reflection is a delayed, low-passed, scaled copy: the direct path only gets a
//!   scalar `direct_gain` (level compensation, D-111). Zero added latency.
//! * Reflections come in mirrored pairs: one "from the left" (read from the left ear signal,
//!   near tap into the left ear, far tap `spread_ms` later, head-shadowed and darker, into the
//!   right ear) and one from the right, at slightly different delays. The tail is velvet
//!   noise (sparse ±1 pulses, independent positions and signs per ear) fed alternately
//!   from both ears, so the ears receive decorrelated reflections (no mono send).
//! * Mirror symmetry makes the room's total two-ear power a fixed multiple of
//!   `P_L + P_R` of its input (taps assumed mutually incoherent and incoherent with the
//!   direct sound: delays >= 3 ms, distinct), whatever the source direction, so one setup
//!   scalar keeps the output level-neutral (D-016).
//! * Real-time: rings and taps preallocated in `new`, `process` is allocation- and panic-free;
//!   delays are derived from seconds (rate independent); `reset` clears all state.

use crate::conv::ConvError;

/// `room = off|light|medium|custom` (D-112). Presets are UNTUNED starting points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoomPreset {
    #[default]
    Off,
    Light,
    Medium,
    /// Medium's values as the base, every parameter overridable.
    Custom,
}

impl RoomPreset {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(RoomPreset::Off),
            "light" => Some(RoomPreset::Light),
            "medium" => Some(RoomPreset::Medium),
            "custom" => Some(RoomPreset::Custom),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            RoomPreset::Off => "off",
            RoomPreset::Light => "light",
            RoomPreset::Medium => "medium",
            RoomPreset::Custom => "custom",
        }
    }
    /// Base parameters of the preset; `None` = room off.
    pub fn params(self) -> Option<RoomParams> {
        match self {
            RoomPreset::Off => None,
            RoomPreset::Light => Some(RoomParams::LIGHT),
            RoomPreset::Medium | RoomPreset::Custom => Some(RoomParams::MEDIUM),
        }
    }
}

/// `[headphone] type = none|open|closed` (D-102/D-112): a coarse class that only picks a
/// room preset when `room` is not given explicitly. No tonal shelf (left out, D-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeadphoneType {
    #[default]
    None,
    Open,
    Closed,
}

impl HeadphoneType {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(HeadphoneType::None),
            "open" => Some(HeadphoneType::Open),
            "closed" => Some(HeadphoneType::Closed),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            HeadphoneType::None => "none",
            HeadphoneType::Open => "open",
            HeadphoneType::Closed => "closed",
        }
    }
    /// none -> off, open -> light, closed -> medium (UNTUNED).
    pub fn preset(self) -> RoomPreset {
        match self {
            HeadphoneType::None => RoomPreset::Off,
            HeadphoneType::Open => RoomPreset::Light,
            HeadphoneType::Closed => RoomPreset::Medium,
        }
    }
}

/// Effective preset: an explicit `room` wins (also `off`), otherwise the headphone class.
pub fn effective_preset(room: Option<RoomPreset>, headphone: HeadphoneType) -> RoomPreset {
    room.unwrap_or(headphone.preset())
}

/// Room parameters (all times in ms, rate independent).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomParams {
    /// Room (all reflections) power re the direct HRTF sound, dB (= -DRR).
    pub amount_db: f64,
    /// First / last early-reflection pair centre, ms.
    pub er_first_ms: f64,
    pub er_last_ms: f64,
    /// Early-reflection pairs (taps = 2 x pairs, each with a near and a far ear copy).
    pub er_pairs: usize,
    /// Decay (RT60-like): amplitude envelope -60 dB per `decay_ms`, ER and tail.
    pub decay_ms: f64,
    /// Tail end, ms (the tail starts at 0.6 x `er_last_ms`).
    pub tail_ms: f64,
    /// Tail pulses per ear.
    pub tail_pulses: usize,
    /// Tail power re early-reflection power, dB.
    pub tail_db: f64,
    /// Far-ear lag of each reflection re its near ear, ms (interaural spread).
    pub spread_ms: f64,
    /// Far-ear gain re near ear (head shadow), dB.
    pub shadow_db: f64,
    /// One-pole low-pass corner of the first reflections (air/wall absorption), Hz;
    /// later reflections and far-ear copies x0.5, the tail x0.25 (cascaded).
    pub damping_hz: f64,
}

impl RoomParams {
    /// UNTUNED starting point (open-back headphones).
    pub const LIGHT: RoomParams = RoomParams {
        amount_db: -12.0,
        er_first_ms: 3.0,
        er_last_ms: 25.0,
        er_pairs: 4,
        decay_ms: 200.0,
        tail_ms: 80.0,
        tail_pulses: 24,
        tail_db: -3.0,
        spread_ms: 0.4,
        shadow_db: -4.0,
        damping_hz: 9000.0,
    };
    /// UNTUNED starting point (closed-back headphones).
    pub const MEDIUM: RoomParams = RoomParams {
        amount_db: -6.0,
        er_first_ms: 3.0,
        er_last_ms: 40.0,
        er_pairs: 5,
        decay_ms: 300.0,
        tail_ms: 120.0,
        tail_pulses: 32,
        tail_db: 0.0,
        spread_ms: 0.5,
        shadow_db: -4.0,
        damping_hz: 7000.0,
    };

    /// Parameter names accepted by [`RoomParams::set`] (config keys `room_<name>`).
    pub const KEYS: [&'static str; 11] = [
        "amount_db",
        "er_first_ms",
        "er_last_ms",
        "er_pairs",
        "decay_ms",
        "tail_ms",
        "tail_pulses",
        "tail_db",
        "spread_ms",
        "shadow_db",
        "damping_hz",
    ];

    /// Set one parameter by name (config / CLI plumbing; range checks in `validate`).
    pub fn set(&mut self, key: &str, v: f64) -> Result<(), String> {
        let count = |v: f64| -> Result<usize, String> {
            if v >= 0.0 && v.fract() == 0.0 && v <= 1024.0 {
                Ok(v as usize)
            } else {
                Err(format!("room {key}: expected a small non-negative integer"))
            }
        };
        match key {
            "amount_db" => self.amount_db = v,
            "er_first_ms" => self.er_first_ms = v,
            "er_last_ms" => self.er_last_ms = v,
            "er_pairs" => self.er_pairs = count(v)?,
            "decay_ms" => self.decay_ms = v,
            "tail_ms" => self.tail_ms = v,
            "tail_pulses" => self.tail_pulses = count(v)?,
            "tail_db" => self.tail_db = v,
            "spread_ms" => self.spread_ms = v,
            "shadow_db" => self.shadow_db = v,
            "damping_hz" => self.damping_hz = v,
            _ => {
                return Err(format!(
                    "unknown room parameter '{key}' (one of {})",
                    Self::KEYS.join(", ")
                ))
            }
        }
        Ok(())
    }

    pub fn validate(&self, fs: f64) -> Result<(), ConvError> {
        let bad = |m: &str| Err(ConvError::Params(format!("room: {m}")));
        let p = self;
        if !(p.amount_db.is_finite() && (-40.0..=0.0).contains(&p.amount_db)) {
            return bad("amount_db must be in [-40, 0]");
        }
        if !(p.er_first_ms >= 1.0 && p.er_last_ms >= p.er_first_ms && p.er_last_ms <= 100.0) {
            return bad("need 1 <= er_first_ms <= er_last_ms <= 100");
        }
        if !(1..=8).contains(&p.er_pairs) || !(0..=64).contains(&p.tail_pulses) {
            return bad("er_pairs 1..=8, tail_pulses 0..=64");
        }
        if !(p.decay_ms >= 20.0 && p.decay_ms <= 2000.0) {
            return bad("decay_ms must be in [20, 2000]");
        }
        if !(p.tail_ms >= p.er_last_ms && p.tail_ms <= 250.0) {
            return bad("tail_ms must be in [er_last_ms, 250]");
        }
        if !(p.tail_db.is_finite() && (-40.0..=10.0).contains(&p.tail_db)) {
            return bad("tail_db must be in [-40, 10]");
        }
        if !(p.spread_ms >= 0.0 && p.spread_ms <= 1.5) {
            return bad("spread_ms must be in [0, 1.5]");
        }
        if !(p.shadow_db.is_finite() && (-30.0..=0.0).contains(&p.shadow_db)) {
            return bad("shadow_db must be in [-30, 0]");
        }
        if !(p.damping_hz >= 1000.0 && p.damping_hz <= fs / 2.5) {
            return bad("damping_hz must be in [1000, fs/2.5]");
        }
        Ok(())
    }

    /// Direct-path compensation `g_d = 1/sqrt(1 + 10^(amount/10))` as dB (D-111).
    pub fn direct_gain_db(&self) -> f64 {
        -10.0 * (1.0 + 10f64.powf(self.amount_db / 10.0)).log10()
    }
}

const STAGES: usize = 3;
/// Ring index stage of early near taps after this delay (ms): darker (wall absorption).
const LATE_ER_MS: f64 = 12.0;
/// Pair members: the second side is this much later (relative) than the first.
const PAIR_SKEW: f64 = 0.12;

#[derive(Debug, Clone, Copy)]
struct Tap {
    src: usize,
    stage: usize,
    delay: usize,
    gain: f32,
}

/// One-pole low-pass `y += a (x - y)`.
#[derive(Debug, Clone, Copy)]
struct OnePole {
    a: f32,
    y: f32,
}

impl OnePole {
    fn new(fs: f64, fc: f64) -> Self {
        OnePole {
            a: (1.0 - (-2.0 * std::f64::consts::PI * fc / fs).exp()) as f32,
            y: 0.0,
        }
    }
    /// Power response at normalised angular frequency w.
    fn power(&self, w: f64) -> f64 {
        let a = self.a as f64;
        let p = 1.0 - a;
        a * a / (1.0 - 2.0 * p * w.cos() + p * p)
    }
}

/// Deterministic xorshift64* in [0, 1).
fn rng(s: &mut u64) -> f64 {
    *s ^= *s >> 12;
    *s ^= *s << 25;
    *s ^= *s >> 27;
    (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
}

/// Setup summary (logs, evidence).
#[derive(Debug, Clone)]
pub struct RoomInfo {
    pub params: RoomParams,
    /// Direct HRTF path gain, dB (level compensation).
    pub direct_gain_db: f64,
    /// Early / tail share of the room power (sums to 1).
    pub early_share: f64,
    pub taps_per_ear: usize,
    /// Longest delay, samples.
    pub max_delay: usize,
}

pub struct Room {
    block: usize,
    mask: usize,
    wpos: usize,
    /// rings[stage][src ear], power-of-two length.
    rings: [[Vec<f32>; 2]; STAGES],
    lp: [[OnePole; STAGES]; 2],
    /// Taps per output ear.
    taps: [Vec<Tap>; 2],
    direct_gain: f32,
    info: RoomInfo,
}

impl Room {
    /// `hp_fc`: corner of the LR4 high-pass in front of the HRTF branch (stereo LF split), if
    /// any; it shapes the pink reference the low-pass power gains are computed on.
    pub fn new(
        fs: f64,
        block: usize,
        p: RoomParams,
        hp_fc: Option<f64>,
    ) -> Result<Self, ConvError> {
        p.validate(fs)?;
        if block == 0 {
            return Err(ConvError::BlockSize(block));
        }
        let ms = |t: f64| ((t * 1e-3 * fs).round() as usize).max(1);
        let fcs = [p.damping_hz, 0.5 * p.damping_hz, 0.25 * p.damping_hz];
        let lp1: [OnePole; STAGES] = [
            OnePole::new(fs, fcs[0]),
            OnePole::new(fs, fcs[1]),
            OnePole::new(fs, fcs[2]),
        ];
        // Pink-weighted (20 Hz-20 kHz, x |HP_LR4|^2 if split) power gain of each cascade.
        let gstage = {
            let nb = 4096;
            let (lo, hi) = (
                crate::levels::BAND_LO_HZ,
                crate::levels::BAND_HI_HZ.min(fs / 2.0),
            );
            let hp = hp_fc.map(|fc| {
                let q = std::f64::consts::FRAC_1_SQRT_2;
                [
                    crate::render::Biquad::highpass(fs, fc, q),
                    crate::render::Biquad::highpass(fs, fc, q),
                ]
            });
            let mut g = [0.0f64; STAGES];
            let mut wsum = 0.0;
            for i in 0..nb {
                // Log-spaced points = pink weighting.
                let f = lo * (hi / lo).powf((i as f64 + 0.5) / nb as f64);
                let w = 2.0 * std::f64::consts::PI * f / fs;
                let wt = hp.map_or(1.0, |h| (h[0].response(w) * h[1].response(w)).norm_sqr());
                wsum += wt;
                let mut c = 1.0;
                for (s, gs) in g.iter_mut().enumerate() {
                    c *= lp1[s].power(w);
                    *gs += wt * c;
                }
            }
            g.map(|v| v / wsum)
        };
        let env = |t_ms: f64| 10f64.powf(-3.0 * t_ms / p.decay_ms);
        let shadow = 10f64.powf(p.shadow_db / 20.0);
        // (output ear, tap, unscaled amplitude) for early reflections and tail separately.
        let mut early: Vec<(usize, Tap, f64)> = Vec::new();
        for k in 0..p.er_pairs {
            let t = if p.er_pairs == 1 {
                p.er_first_ms
            } else {
                p.er_first_ms
                    * (p.er_last_ms / p.er_first_ms).powf(k as f64 / (p.er_pairs - 1) as f64)
            };
            // Same amplitude for both mirror members (1/sqrt distance x decay): symmetric power.
            let a = (p.er_first_ms / t).sqrt() * env(t);
            for side in 0..2 {
                let tau = t * (1.0 + PAIR_SKEW * ((side + k) % 2) as f64);
                let st = usize::from(tau >= LATE_ER_MS);
                let near = Tap {
                    src: side,
                    stage: st,
                    delay: ms(tau),
                    gain: 0.0,
                };
                let far = Tap {
                    src: side,
                    stage: (st + 1).min(STAGES - 1),
                    delay: ms(tau + p.spread_ms),
                    gain: 0.0,
                };
                early.push((side, near, a));
                early.push((1 - side, far, a * shadow));
            }
        }
        let mut tail: Vec<(usize, Tap, f64)> = Vec::new();
        let (t0, t1) = (0.6 * p.er_last_ms, p.tail_ms);
        let seg = (t1 - t0) / p.tail_pulses.max(1) as f64;
        for ear in 0..2 {
            let mut s =
                0x5DEE_CE66_D1CE_4E5Bu64 ^ (ear as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            for j in 0..p.tail_pulses {
                let pos = t0 + (j as f64 + rng(&mut s)) * seg;
                let sign = if rng(&mut s) < 0.5 { -1.0 } else { 1.0 };
                // Gain from the segment centre (same sequence in both ears: symmetric power);
                // sources alternate L/R with opposite phase per ear.
                let a = sign * env(t0 + (j as f64 + 0.5) * seg);
                let tap = Tap {
                    src: (j + ear) % 2,
                    stage: STAGES - 1,
                    delay: ms(pos),
                    gain: 0.0,
                };
                tail.push((ear, tap, a));
            }
        }
        let pw = |v: &[(usize, Tap, f64)]| -> f64 {
            v.iter().map(|(_, t, a)| a * a * gstage[t.stage]).sum()
        };
        let (e_er, e_tail) = (pw(&early), pw(&tail));
        let tail_scale = if e_tail > 0.0 {
            (10f64.powf(p.tail_db / 10.0) * e_er / e_tail).sqrt()
        } else {
            0.0
        };
        let e_total = e_er + tail_scale * tail_scale * e_tail;
        let ratio = 10f64.powf(p.amount_db / 10.0);
        let g_d = 1.0 / (1.0 + ratio).sqrt();
        // Room total = (E/2)(P_L + P_R) s^2 = ratio g_d^2 (P_L + P_R).
        let s = g_d * (2.0 * ratio / e_total).sqrt();
        let mut taps: [Vec<Tap>; 2] = [Vec::new(), Vec::new()];
        let mut max_delay = 0;
        for (ear, mut t, a) in early
            .into_iter()
            .map(|(e, t, a)| (e, t, a * s))
            .chain(tail.into_iter().map(|(e, t, a)| (e, t, a * s * tail_scale)))
        {
            t.gain = a as f32;
            max_delay = max_delay.max(t.delay);
            taps[ear].push(t);
        }
        for t in &mut taps {
            t.sort_by_key(|t| (t.stage, t.src, t.delay));
        }
        let len = (max_delay + block + 1).next_power_of_two();
        let ring = || [vec![0.0f32; len], vec![0.0f32; len]];
        let info = RoomInfo {
            params: p,
            direct_gain_db: 20.0 * g_d.log10(),
            early_share: e_er / e_total,
            taps_per_ear: taps[0].len(),
            max_delay,
        };
        Ok(Room {
            block,
            mask: len - 1,
            wpos: 0,
            rings: [ring(), ring(), ring()],
            lp: [lp1, lp1],
            taps,
            direct_gain: g_d as f32,
            info,
        })
    }

    pub fn info(&self) -> &RoomInfo {
        &self.info
    }

    pub fn reset(&mut self) {
        for st in &mut self.rings {
            for r in st {
                r.fill(0.0);
            }
        }
        for ear in &mut self.lp {
            for f in ear {
                f.y = 0.0;
            }
        }
        self.wpos = 0;
    }

    /// In place on one block of the HRTF branch: `y = g_d x + reflections(x)`. Blocks of
    /// another length are ignored (the renderer checks lengths before).
    #[inline]
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let b = self.block;
        if l.len() != b || r.len() != b {
            return;
        }
        let (mask, w0) = (self.mask, self.wpos);
        for (src, x) in [&*l, &*r].into_iter().enumerate() {
            let [f0, f1, f2] = &mut self.lp[src];
            let [r0, r1, r2] = &mut self.rings;
            let (r0, r1, r2) = (&mut r0[src], &mut r1[src], &mut r2[src]);
            for (n, v) in x.iter().enumerate() {
                let i = (w0 + n) & mask;
                f0.y += f0.a * (*v - f0.y);
                f1.y += f1.a * (f0.y - f1.y);
                f2.y += f2.a * (f1.y - f2.y);
                r0[i] = f0.y;
                r1[i] = f1.y;
                r2[i] = f2.y;
            }
            for f in [f0, f1, f2] {
                if !f.y.is_finite() || f.y.abs() < 1e-30 {
                    f.y = 0.0;
                }
            }
        }
        let g = self.direct_gain;
        for (ear, out) in [l, r].into_iter().enumerate() {
            for v in out.iter_mut() {
                *v *= g;
            }
            for t in &self.taps[ear] {
                let ring = &self.rings[t.stage][t.src];
                // delay >= 1 and the current block was written above: causal, 0 latency.
                let start = (w0 + mask + 1 - t.delay) & mask;
                let first = (mask + 1 - start).min(b);
                let (o1, o2) = out.split_at_mut(first);
                for (o, x) in o1.iter_mut().zip(&ring[start..start + first]) {
                    *o += t.gain * *x;
                }
                for (o, x) in o2.iter_mut().zip(&ring[..b - first]) {
                    *o += t.gain * *x;
                }
            }
        }
        self.wpos = (w0 + b) & mask;
    }
}
