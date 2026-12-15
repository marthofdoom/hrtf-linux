//! Top-level renderer: layout -> engine (fixed-speaker convolution or stereo upmix),
//! diffuse-field EQ, stereo LF direct path, LFE path, input/output guards.
//! Real-time contract as in [`crate::conv`].
//!
//! Per block (all zero-latency, block-in/block-out):
//! ```text
//! inputs --finite guard--> [stereo: LR4 split] --HP--> engine (HRIR conv | upmix)
//!                                  |                       -> DF EQ (one FIR per ear)
//!                                  +--LP--> L->left ear, R->right ear (unity) --+
//!        LFE channel --LP 120 Hz, -6 dB--> both ears ---------------------------+--> out
//!                                                                 --finite guard--> out
//! ```
//!
//! Level (D-016/D-018/D-033): every virtual source carries one calibration scalar (folded
//! into its HRIR partitions: zero runtime cost). Fixed layouts: every directional
//! speaker renders a unit-power pink feed (20 Hz-20 kHz) at the SAME total two-ear power,
//! chosen so decorrelated equal-power pink over all directional channels matches the
//! plain-playback (downmix, [`Layout::downmix`]) total ([`Layout::calibration_targets`]). Gains come from band-limited
//! pink-weighted power of the equalised HRIRs (`crate::eq::PinkMeter`), never from the
//! time-domain energy of resampled IRs, so they do not depend on the graph rate (H3).

use crate::conv::{ConvError, Convolver, SharedFir2};
use crate::layout::{resolve, Layout};
use crate::room::{Room, RoomInfo, RoomParams};
use crate::spatial::{SourceModel, UpmixMode, UpmixParams, UpmixSynth, Upmixer};
use crate::Hrtf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Most channels any layout has (7.1).
pub const MAX_CHANNELS: usize = 8;
/// Longest LF direct-path alignment delay searched (samples).
const MAX_LF_DELAY: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderConfig {
    pub layout: Layout,
    /// Stereo only: analyse + upmix instead of two fixed speakers at ±30°.
    /// Mono has no inter-channel cue: it is always one source at 0°.
    pub upmix: bool,
    pub block: usize,
    /// LFE level per ear, dB (D-003; default -6 dB, revisit by listening).
    pub lfe_gain_db: f64,
    /// LFE low-pass: 4th-order Butterworth corner, Hz.
    pub lfe_cutoff_hz: f64,
    /// Stereo LF direct path (D-019): Linkwitz-Riley 4th-order corner (-6 dB point), Hz.
    /// Below it L/R go straight to the left/right ear at plain-playback level (no
    /// speaker-pair summation, so anti-phase/wide bass is not cancelled); above it the
    /// HRTF path. Default 250 Hz: direct path within 1 dB below ~150 Hz, so the whole
    /// 125 Hz octave of anti-phase content stays within 1 dB. 0 disables the split.
    /// Applies to the stereo layout (upmix on and off) only.
    pub lf_crossover_hz: f64,
    pub upmix_params: UpmixParams,
    /// Optional room model on the HRTF branch (D-102, D-110..D-114). `None` (default) =
    /// anechoic, bit-identical to the renderer before the room model existed.
    pub room: Option<RoomParams>,
}

impl RenderConfig {
    pub fn new(layout: Layout, upmix: bool, block: usize) -> Self {
        RenderConfig {
            layout,
            upmix,
            block,
            lfe_gain_db: -6.0,
            lfe_cutoff_hz: 120.0,
            lf_crossover_hz: 250.0,
            upmix_params: UpmixParams::default(),
            room: None,
        }
    }
}

/// Transposed direct form II biquad, f64 state (low corner frequencies need it).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    /// RBJ cookbook low-pass.
    pub(crate) fn lowpass(fs: f64, fc: f64, q: f64) -> Self {
        let w = 2.0 * std::f64::consts::PI * fc / fs;
        let (sn, cs) = w.sin_cos();
        let al = sn / (2.0 * q);
        let a0 = 1.0 + al;
        let b1 = (1.0 - cs) / a0;
        Biquad {
            b: [b1 * 0.5, b1, b1 * 0.5],
            a: [-2.0 * cs / a0, (1.0 - al) / a0],
            z: [0.0; 2],
        }
    }
    /// RBJ cookbook high-pass.
    pub(crate) fn highpass(fs: f64, fc: f64, q: f64) -> Self {
        let w = 2.0 * std::f64::consts::PI * fc / fs;
        let (sn, cs) = w.sin_cos();
        let al = sn / (2.0 * q);
        let a0 = 1.0 + al;
        let b1 = (1.0 + cs) / a0;
        Biquad {
            b: [b1 * 0.5, -b1, b1 * 0.5],
            a: [-2.0 * cs / a0, (1.0 - al) / a0],
            z: [0.0; 2],
        }
    }
    /// Complex response at normalised angular frequency `w` (rad/sample).
    pub(crate) fn response(&self, w: f64) -> num_complex::Complex<f64> {
        let z1 = num_complex::Complex::from_polar(1.0, -w);
        let z2 = z1 * z1;
        (self.b[0] + self.b[1] * z1 + self.b[2] * z2) / (1.0 + self.a[0] * z1 + self.a[1] * z2)
    }
    #[inline]
    pub(crate) fn tick(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
    /// Once per block: flush non-finite or tiny (denormal-prone) state.
    fn flush(&mut self) {
        for z in &mut self.z {
            if !z.is_finite() || z.abs() < 1e-30 {
                *z = 0.0;
            }
        }
    }
    fn reset(&mut self) {
        self.z = [0.0; 2];
    }
}

const BUTTER4_Q: [f64; 2] = [0.541_196_100_146_197, 1.306_562_964_876_376_5];

/// LFE: 4th-order Butterworth low-pass (two biquads), added equally to both ears.
/// Causal IIR in the time domain: zero latency, no extra FFT partitions.
pub(crate) struct Lfe {
    channel: usize,
    gain: f64,
    stages: [Biquad; 2],
}

impl Lfe {
    pub(crate) fn new(channel: usize, fs: f64, fc: f64, gain_db: f64) -> Self {
        Lfe {
            channel,
            gain: 10f64.powf(gain_db / 20.0),
            stages: [
                Biquad::lowpass(fs, fc, BUTTER4_Q[0]),
                Biquad::lowpass(fs, fc, BUTTER4_Q[1]),
            ],
        }
    }
    #[inline]
    pub(crate) fn process_add(&mut self, x: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        for ((v, l), r) in x.iter().zip(out_l.iter_mut()).zip(out_r.iter_mut()) {
            let y0 = self.stages[0].tick(*v as f64);
            let y = self.stages[1].tick(y0) * self.gain;
            *l += y as f32;
            *r += y as f32;
        }
        self.stages.iter_mut().for_each(Biquad::flush);
    }
    pub(crate) fn reset(&mut self) {
        self.stages.iter_mut().for_each(Biquad::reset);
    }
}

/// Stereo LF split (D-019): Linkwitz-Riley 4 (two identical Butterworth-2 sections per
/// branch). LP and HP outputs are in phase at every frequency (HP/LP = (s/w0)^4, real
/// positive on the jw axis) and sum to a 2nd-order allpass, so blending the direct and
/// HRTF branches never notches. The direct branch is delayed by `delay` samples, chosen
/// at setup to align it with the HRTF branch's phase around the corner.
struct LfSplit {
    lp: [[Biquad; 2]; 2],
    hp: [[Biquad; 2]; 2],
    delay: usize,
    /// Per channel: `delay` history samples followed by the current block's LP output.
    direct: [Vec<f32>; 2],
    /// Per channel: HP output of the current block (engine input).
    high: [Vec<f32>; 2],
}

impl LfSplit {
    fn sections(fs: f64, fc: f64) -> ([Biquad; 2], [Biquad; 2]) {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        (
            [Biquad::lowpass(fs, fc, q), Biquad::lowpass(fs, fc, q)],
            [Biquad::highpass(fs, fc, q), Biquad::highpass(fs, fc, q)],
        )
    }
    fn new(fs: f64, fc: f64, delay: usize, block: usize) -> Self {
        let (lp, hp) = Self::sections(fs, fc);
        LfSplit {
            lp: [lp, lp],
            hp: [hp, hp],
            delay,
            direct: [vec![0.0; delay + block], vec![0.0; delay + block]],
            high: [vec![0.0; block], vec![0.0; block]],
        }
    }
    /// Split both channels of one block.
    #[inline]
    fn process(&mut self, x: [&[f32]; 2]) {
        let d = self.delay;
        #[allow(clippy::needless_range_loop)]
        for c in 0..2 {
            let dir = &mut self.direct[c];
            let n = dir.len();
            // Keep the last `d` LP samples of the previous block as history.
            dir.copy_within(n - d.., 0);
            let [lp0, lp1] = &mut self.lp[c];
            let [hp0, hp1] = &mut self.hp[c];
            for ((v, o_lp), o_hp) in x[c]
                .iter()
                .zip(dir[d..].iter_mut())
                .zip(self.high[c].iter_mut())
            {
                let v = *v as f64;
                *o_lp = lp1.tick(lp0.tick(v)) as f32;
                *o_hp = hp1.tick(hp0.tick(v)) as f32;
            }
            for bq in [lp0, lp1, hp0, hp1] {
                bq.flush();
            }
        }
    }
    /// Add the (delayed) direct branch: channel c -> ear c.
    #[inline]
    fn add_direct(&self, out_l: &mut [f32], out_r: &mut [f32]) {
        let b = out_l.len();
        for (o, d) in out_l.iter_mut().zip(&self.direct[0][..b]) {
            *o += *d;
        }
        for (o, d) in out_r.iter_mut().zip(&self.direct[1][..b]) {
            *o += *d;
        }
    }
    fn reset(&mut self) {
        for c in 0..2 {
            self.lp[c].iter_mut().for_each(Biquad::reset);
            self.hp[c].iter_mut().for_each(Biquad::reset);
            self.direct[c].fill(0.0);
            self.high[c].fill(0.0);
        }
    }
}

/// Fault counters, shared with the non-real-time side (`Renderer::faults`). Only
/// relaxed atomic increments on the audio thread: lock-free, no allocation.
#[derive(Debug, Default)]
pub struct Faults {
    /// Malformed `process()` calls (wrong channel count / block length): output zeroed.
    pub malformed: AtomicU64,
    /// Blocks with at least one non-finite input sample (those samples were zeroed).
    pub nonfinite_input_blocks: AtomicU64,
    /// Blocks whose output came out non-finite despite finite input (overflow of huge
    /// inputs or an internal error): output zeroed and all signal state reset.
    pub nonfinite_output_blocks: AtomicU64,
    /// Internal engine errors (FFT failure; impossible by construction).
    pub internal: AtomicU64,
}

/// Plain-number copy of [`Faults`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FaultSnapshot {
    pub malformed: u64,
    pub nonfinite_input_blocks: u64,
    pub nonfinite_output_blocks: u64,
    pub internal: u64,
}

impl FaultSnapshot {
    pub fn any(&self) -> bool {
        self.malformed + self.nonfinite_input_blocks + self.nonfinite_output_blocks + self.internal
            > 0
    }
}

impl Faults {
    pub fn snapshot(&self) -> FaultSnapshot {
        FaultSnapshot {
            malformed: self.malformed.load(Ordering::Relaxed),
            nonfinite_input_blocks: self.nonfinite_input_blocks.load(Ordering::Relaxed),
            nonfinite_output_blocks: self.nonfinite_output_blocks.load(Ordering::Relaxed),
            internal: self.internal.load(Ordering::Relaxed),
        }
    }
    fn clear(&self) {
        self.malformed.store(0, Ordering::Relaxed);
        self.nonfinite_input_blocks.store(0, Ordering::Relaxed);
        self.nonfinite_output_blocks.store(0, Ordering::Relaxed);
        self.internal.store(0, Ordering::Relaxed);
    }
    #[inline]
    pub(crate) fn bump(c: &AtomicU64) {
        c.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(crate) fn all_finite(x: &[f32]) -> bool {
    // Branch-free reduction (vectorises): exponent all-ones <=> Inf/NaN.
    x.iter().fold(0u32, |acc, v| {
        acc | u32::from(v.to_bits() & 0x7f80_0000 == 0x7f80_0000)
    }) == 0
}

enum Engine {
    Fixed(Box<Convolver>),
    Upmix(Box<Upmixer>),
}

impl Engine {
    fn fault(&self) -> bool {
        match self {
            Engine::Fixed(c) => c.fault(),
            Engine::Upmix(u) => u.fault(),
        }
    }
    fn reset(&mut self) {
        match self {
            Engine::Fixed(c) => c.reset(),
            Engine::Upmix(u) => u.reset(),
        }
    }
}

/// Setup-time level calibration (D-018). For a unit-power feed whose plain playback puts
/// amplitude `dir = (d_L, d_R)` into the ears, finds the scalar `g` on a source's HRIR
/// pair such that the TOTAL two-ear pink power (20 Hz-20 kHz) of the rendered path equals
/// the plain-playback total `d_L² + d_R²`. The path is exactly what `process` does:
/// HRIR -> DF EQ FIR (complex, the real FIR) and, when the stereo LF split is active,
/// `HP·g·H` summed COHERENTLY with the direct branch `LP·delay·d_e` at each ear:
/// `Σ_k w_k Σ_e |d_e·LPd_k + g·HP_k·G_k·H_e,k|² = d_L² + d_R²`, a quadratic in `g`.
/// Without the split it reduces to `g = |d| / sqrt(T_L + T_R)`.
struct Calibrator<'a> {
    set: &'a crate::sofa::HrirSet,
    /// Cache of equalised spectra per measurement (setup only).
    cache: std::collections::HashMap<usize, [Vec<num_complex::Complex<f64>>; 2]>,
    fft: Arc<dyn realfft::RealToComplex<f64>>,
    t: Vec<f64>,
    c: Vec<num_complex::Complex<f64>>,
    /// Pink weights (sum 1 over the band).
    w: Vec<f64>,
    /// DF EQ FIR spectrum.
    geq: Vec<num_complex::Complex<f64>>,
    /// Per bin (LP·e^{-jωd}, HP) of the LF split, if active.
    split: Option<Vec<(num_complex::Complex<f64>, num_complex::Complex<f64>)>>,
}

impl<'a> Calibrator<'a> {
    fn new(hrtf: &'a Hrtf, fs: f64, split: Option<(f64, usize)>) -> Result<Self, ConvError> {
        use crate::levels::{BAND_HI_HZ, BAND_LO_HZ};
        let need = hrtf.set.ir_len().max(hrtf.eq_fir.len());
        let nf = need.max((fs / 1.5) as usize).next_power_of_two();
        let mut planner = realfft::RealFftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(nf);
        let mut t = fft.make_input_vec();
        let mut c = fft.make_output_vec();
        let df = fs / nf as f64;
        let hi = BAND_HI_HZ.min(fs / 2.0);
        let norm = (hi / BAND_LO_HZ).ln();
        let w: Vec<f64> = (0..=nf / 2)
            .map(|k| {
                let f = k as f64 * df;
                let a = (f - 0.5 * df).max(BAND_LO_HZ);
                let b = (f + 0.5 * df).min(hi);
                if b <= a {
                    0.0
                } else {
                    (b / a).ln() / norm
                }
            })
            .collect();
        t.fill(0.0);
        t[..hrtf.eq_fir.len()].copy_from_slice(&hrtf.eq_fir);
        fft.process(&mut t, &mut c)
            .map_err(|e| ConvError::Fft(e.to_string()))?;
        let geq = c.clone();
        let split = split.map(|(fc, d)| {
            let (lp, hp) = LfSplit::sections(fs, fc);
            (0..=nf / 2)
                .map(|k| {
                    let om = 2.0 * std::f64::consts::PI * k as f64 / nf as f64;
                    let lpr = lp[0].response(om)
                        * lp[1].response(om)
                        * num_complex::Complex::from_polar(1.0, -om * d as f64);
                    (lpr, hp[0].response(om) * hp[1].response(om))
                })
                .collect()
        });
        Ok(Calibrator {
            set: &hrtf.set,

            cache: std::collections::HashMap::new(),
            fft,
            t,
            c,
            w,
            geq,
            split,
        })
    }

    /// Equalised spectra (HRIR · DF EQ) of both ears of measurement `m`, cached.
    fn spectra(&mut self, m: usize) -> Result<&[Vec<num_complex::Complex<f64>>; 2], ConvError> {
        #[allow(clippy::map_entry)]
        if !self.cache.contains_key(&m) {
            let mut pair: [Vec<num_complex::Complex<f64>>; 2] = [Vec::new(), Vec::new()];
            for (ear, out) in pair.iter_mut().enumerate() {
                let x = self.set.ir(m, ear);
                self.t.fill(0.0);
                self.t[..x.len()].copy_from_slice(x);
                self.fft
                    .process(&mut self.t, &mut self.c)
                    .map_err(|e| ConvError::Fft(e.to_string()))?;
                *out = self.c.iter().zip(&self.geq).map(|(h, g)| h * g).collect();
            }
            self.cache.insert(m, pair);
        }
        self.cache
            .get(&m)
            .ok_or_else(|| ConvError::Setup("calibrator cache".into()))
    }
}

impl crate::spatial::SourceModel for Calibrator<'_> {
    fn gain(&mut self, m: usize, dir: [f64; 2]) -> Result<f64, ConvError> {
        let h = self.spectra(m)?.clone();
        let target = dir[0] * dir[0] + dir[1] * dir[1];
        let (mut a, mut b, mut c) = (0.0f64, 0.0f64, 0.0f64);
        for k in 0..self.w.len() {
            let wk = self.w[k];
            if wk == 0.0 {
                continue;
            }
            for (e, he) in h.iter().enumerate() {
                match &self.split {
                    None => a += wk * he[k].norm_sqr(),
                    Some(sp) => {
                        let (lp, hp) = sp[k];
                        let x = hp * he[k];
                        let d = lp * dir[e];
                        a += wk * x.norm_sqr();
                        b += 2.0 * wk * (d.conj() * x).re;
                        c += wk * d.norm_sqr();
                    }
                }
            }
        }
        // a g² + b g + (c - target) = 0, positive root.
        let disc = b * b - 4.0 * a * (c - target);
        if !(a > 0.0 && a.is_finite() && disc >= 0.0) {
            return Err(ConvError::Setup(format!(
                "calibration of measurement {m} failed (a={a}, b={b}, c={c})"
            )));
        }
        let g = (-b + disc.sqrt()) / (2.0 * a);
        if !(g.is_finite() && g > 0.0) {
            return Err(ConvError::Setup(format!(
                "calibration of measurement {m}: no positive gain"
            )));
        }
        Ok(g)
    }

    fn pink_cross(&mut self, a: (usize, f64), b: (usize, f64)) -> Result<f64, ConvError> {
        let ha = self.spectra(a.0)?.clone();
        let hb = self.spectra(b.0)?.clone();
        let mut s = 0.0f64;
        for (k, w) in self.w.iter().enumerate() {
            if *w != 0.0 {
                for e in 0..2 {
                    s += w * (ha[e][k] * hb[e][k].conj()).re;
                }
            }
        }
        Ok(a.1 * b.1 * s)
    }

    /// Kept path (upmix v2): unit feed in channel c, ear c receives `LP·z^-d_lf` (direct
    /// branch, if the split is on) plus `g·HP·z^-delay` (kept HF part; no HRIR, no DF EQ).
    /// Solve `Σ_k w_k |LPd_k + g·HP_k·z_k^-delay|² = 1` for g (same quadratic as `gain`).
    /// Without the split: `g = 1 / sqrt(Σ w_k) = 1`.
    fn keep_gain(&mut self, delay: usize) -> Result<f64, ConvError> {
        let nf = 2 * (self.w.len() - 1);
        let (mut a, mut b, mut c) = (0.0f64, 0.0f64, 0.0f64);
        for (k, &wk) in self.w.iter().enumerate() {
            if wk == 0.0 {
                continue;
            }
            match &self.split {
                None => a += wk,
                Some(sp) => {
                    let (lp, hp) = sp[k];
                    let om = 2.0 * std::f64::consts::PI * k as f64 / nf as f64;
                    let x = hp * num_complex::Complex::from_polar(1.0, -om * delay as f64);
                    a += wk * x.norm_sqr();
                    b += 2.0 * wk * (lp.conj() * x).re;
                    c += wk * lp.norm_sqr();
                }
            }
        }
        let disc = b * b - 4.0 * a * (c - 1.0);
        let g = (-b + disc.max(0.0).sqrt()) / (2.0 * a);
        if !(a > 0.0 && disc >= 0.0 && g.is_finite() && g > 0.0) {
            return Err(ConvError::Setup(format!(
                "kept-path calibration failed (a={a}, b={b}, c={c})"
            )));
        }
        Ok(g)
    }
}

/// Resolved speakers and calibration gains of a fixed (non-stereo-split) layout, exactly as
/// [`Renderer::new`] computes them for `layout` (D-033): `(speaker, linear gain)` per
/// directional channel, LFE skipped. Setup only. Used by [`crate::auto`], whose 5.1 / 7.1
/// states must match the fixed renderers bit for bit.
pub(crate) fn fixed_layout_sources(
    hrtf: &Hrtf,
    sample_rate: f64,
    layout: Layout,
) -> Result<Vec<(crate::layout::Resolved, f64)>, ConvError> {
    let mut cal = Calibrator::new(hrtf, sample_rate, None)?;
    let targets = layout.calibration_targets();
    resolve(layout, &hrtf.set)
        .into_iter()
        .map(|s| Ok((s, cal.gain(s.measurement, targets[s.channel])?)))
        .collect()
}

/// One virtual source of the engine.
#[derive(Debug, Clone)]
pub struct SourceInfo {
    pub label: String,
    pub measurement: usize,
    pub gain: f64,
}

/// What setup decided, for logs/evidence.
#[derive(Debug, Clone)]
pub struct RenderInfo {
    /// Every virtual source: label, HRIR measurement index, linear calibration gain.
    pub sources: Vec<SourceInfo>,
    /// LF direct-path alignment delay (samples), if the split is active.
    pub lf_delay: Option<usize>,
    pub eq_partitions: usize,
    pub hrir_partitions: usize,
    /// Room model setup, if on.
    pub room: Option<RoomInfo>,
}

pub struct Renderer {
    cfg: RenderConfig,
    engine: Engine,
    eq: SharedFir2,
    lfe: Option<Lfe>,
    split: Option<LfSplit>,
    /// Room model (HRTF branch only) and the kept-path scratch it needs (len B each).
    room: Option<Room>,
    kept: [Vec<f32>; 2],
    /// Zeroed copies of inputs that contained non-finite samples.
    clean: Vec<Vec<f32>>,
    faults: Arc<Faults>,
    info: RenderInfo,
}

impl Renderer {
    /// `hrtf` must be prepared for `sample_rate` (see [`crate::prepare`]).
    pub fn new(hrtf: &Hrtf, sample_rate: f64, cfg: RenderConfig) -> Result<Self, ConvError> {
        let set = &hrtf.set;
        if (set.sample_rate() - sample_rate).abs() > 1e-9 {
            return Err(ConvError::RateMismatch {
                set: set.sample_rate(),
                graph: sample_rate,
            });
        }
        if !(cfg.lf_crossover_hz == 0.0
            || (cfg.lf_crossover_hz > 20.0 && cfg.lf_crossover_hz < sample_rate / 8.0))
        {
            return Err(ConvError::Params(format!(
                "lf_crossover_hz {} must be 0 (off) or in (20, fs/8)",
                cfg.lf_crossover_hz
            )));
        }
        if !(cfg.lfe_cutoff_hz > 0.0
            && cfg.lfe_cutoff_hz < sample_rate / 4.0
            && cfg.lfe_gain_db.is_finite())
        {
            return Err(ConvError::Params("LFE cutoff/gain".into()));
        }
        let layout = cfg.layout;
        let split_on = layout == Layout::Stereo && cfg.lf_crossover_hz > 0.0;
        let lf_delay = if split_on {
            Some(lf_alignment_delay(hrtf, sample_rate, cfg.lf_crossover_hz)?)
        } else {
            None
        };
        let mut cal = Calibrator::new(
            hrtf,
            sample_rate,
            lf_delay.map(|d| (cfg.lf_crossover_hz, d)),
        )?;
        let mut sources = Vec::new();
        let engine = if layout == Layout::Stereo && cfg.upmix {
            // Kept (passthrough) part: delayed like the LF direct branch, so the two halves
            // of the LR4 split stay an allpass (plain playback, D-016).
            let up = Upmixer::new(
                set,
                &mut cal,
                sample_rate,
                cfg.block,
                cfg.upmix_params,
                lf_delay.unwrap_or(0),
            )?;
            for (i, &(m, g)) in up.sources().iter().enumerate() {
                let az = crate::layout::wrap_deg(set.positions()[m].azimuth_deg);
                let kind = if i < up.grid_azimuths().len() {
                    "grid"
                } else {
                    "ambience"
                };
                sources.push(SourceInfo {
                    label: format!("{kind} @ {az}°"),
                    measurement: m,
                    gain: g,
                });
            }
            Engine::Upmix(Box::new(up))
        } else {
            let spk = resolve(layout, set);
            let targets = layout.calibration_targets();
            let mut irs: Vec<[&[f64]; 2]> = Vec::with_capacity(spk.len());
            let mut gains = Vec::with_capacity(spk.len());
            for s in &spk {
                // Target: equal level for every directional speaker, total = downmix
                // total (D-033).
                let g = cal.gain(s.measurement, targets[s.channel])?;
                irs.push([set.ir(s.measurement, 0), set.ir(s.measurement, 1)]);
                gains.push(g);
                sources.push(SourceInfo {
                    label: format!("ch{} @ {}°", s.channel, s.used_az_deg),
                    measurement: s.measurement,
                    gain: g,
                });
            }
            Engine::Fixed(Box::new(Convolver::new(cfg.block, &irs, &gains)?))
        };
        let hrir_partitions = set.ir_len().div_ceil(cfg.block);
        let mut eq = SharedFir2::new(cfg.block, &hrtf.eq_fir, 1.0)?;
        // Junction match (D-202): only behind the adaptive upmix's `xfade` synthesis (`bin`
        // stays the shipped path, bit-identical).
        let up = &cfg.upmix_params;
        eq.set_junction_match(
            layout == Layout::Stereo
                && cfg.upmix
                && up.mode != UpmixMode::Passthrough
                && up.synth == UpmixSynth::Xfade
                && up.junction_match,
        );
        let lfe = layout
            .lfe_index()
            .map(|ch| Lfe::new(ch, sample_rate, cfg.lfe_cutoff_hz, cfg.lfe_gain_db));
        let split = lf_delay.map(|d| LfSplit::new(sample_rate, cfg.lf_crossover_hz, d, cfg.block));
        let room = match cfg.room {
            Some(p) => Some(Room::new(
                sample_rate,
                cfg.block,
                p,
                split.as_ref().map(|_| cfg.lf_crossover_hz),
            )?),
            None => None,
        };
        let kept_len = if room.is_some() { cfg.block } else { 0 };
        let info = RenderInfo {
            sources,
            lf_delay: split.as_ref().map(|s| s.delay),
            eq_partitions: eq.partitions(),
            hrir_partitions,
            room: room.as_ref().map(|r| r.info().clone()),
        };
        Ok(Renderer {
            clean: vec![vec![0.0; cfg.block]; layout.channels()],
            cfg,
            engine,
            eq,
            lfe,
            split,
            room,
            kept: [vec![0.0; kept_len], vec![0.0; kept_len]],
            faults: Arc::new(Faults::default()),
            info,
        })
    }

    pub fn config(&self) -> &RenderConfig {
        &self.cfg
    }
    pub fn info(&self) -> &RenderInfo {
        &self.info
    }
    pub fn block(&self) -> usize {
        self.cfg.block
    }
    pub fn channels(&self) -> usize {
        self.cfg.layout.channels()
    }
    /// Algorithmic latency in samples beyond the host block: 0 (see `conv` docs). The
    /// acoustic onset of the output is the HRIR onset after the common-lead trim.
    pub fn latency_samples(&self) -> usize {
        0
    }
    /// True if any fault was counted since construction / the last `reset()`.
    pub fn fault(&self) -> bool {
        self.faults.snapshot().any() || self.engine.fault() || self.eq.fault()
    }
    /// Shared fault counters: clone the `Arc` at setup and read it from any thread.
    pub fn faults(&self) -> Arc<Faults> {
        Arc::clone(&self.faults)
    }
    pub fn upmixer(&self) -> Option<&Upmixer> {
        match &self.engine {
            Engine::Upmix(u) => Some(u),
            Engine::Fixed(_) => None,
        }
    }

    /// Clear ALL signal state (engine, EQ, LF split, LFE) and the fault counters.
    /// Real-time safe (no allocation), O(state size).
    pub fn reset(&mut self) {
        self.reset_state();
        self.faults.clear();
    }

    /// Clear all signal state, keep the fault counters ([`crate::auto`] parks an engine).
    pub(crate) fn reset_state(&mut self) {
        self.engine.reset();
        self.eq.reset();
        if let Some(l) = &mut self.lfe {
            l.reset();
        }
        if let Some(s) = &mut self.split {
            s.reset();
        }
        if let Some(r) = &mut self.room {
            r.reset();
        }
    }

    /// One block: `inputs[ch]` in layout channel order, each len B. Outputs len B.
    /// Never produces NaN/Inf: non-finite input samples are zeroed (counted); a
    /// non-finite output (overflow) zeroes the block and resets the state (counted).
    pub fn process(&mut self, inputs: &[&[f32]], out_l: &mut [f32], out_r: &mut [f32]) {
        let b = self.cfg.block;
        if inputs.len() != self.channels()
            || inputs.iter().any(|x| x.len() != b)
            || out_l.len() != b
            || out_r.len() != b
        {
            Faults::bump(&self.faults.malformed);
            out_l.fill(0.0);
            out_r.fill(0.0);
            return;
        }
        // Input guard (M2): cheap scan; copy + zero only if something is non-finite.
        let mut refs: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
        let n_ch = inputs.len().min(MAX_CHANNELS);
        if inputs.iter().all(|x| all_finite(x)) {
            refs[..n_ch].copy_from_slice(&inputs[..n_ch]);
        } else {
            Faults::bump(&self.faults.nonfinite_input_blocks);
            for (dst, src) in self.clean.iter_mut().zip(inputs) {
                for (d, s) in dst.iter_mut().zip(src.iter()) {
                    *d = if s.is_finite() { *s } else { 0.0 };
                }
            }
            for (r, c) in refs.iter_mut().zip(&self.clean) {
                *r = c;
            }
        }
        let inputs = &refs[..n_ch];
        let lfe_ch = self.lfe.as_ref().map(|l| l.channel);
        let engine_fault_before = self.engine.fault();
        // HRTF stage up to its accumulated spectra, then the DF EQ stage takes them over
        // without rounding the intermediate signal to f32 (`conv::BlockFft64`).
        let ok = match &mut self.engine {
            Engine::Fixed(conv) => {
                let mut src: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
                let mut n = 0;
                if let (Some(sp), [l, r]) = (&mut self.split, inputs) {
                    sp.process([l, r]);
                    src[0] = &sp.high[0];
                    src[1] = &sp.high[1];
                    n = 2;
                } else {
                    for (ch, x) in inputs.iter().enumerate() {
                        if Some(ch) != lfe_ch && n < MAX_CHANNELS {
                            src[n] = x;
                            n += 1;
                        }
                    }
                }
                conv.process_spectra(&src[..n])
            }
            Engine::Upmix(up) => match inputs {
                [l, r] => {
                    if let Some(sp) = &mut self.split {
                        sp.process([l, r]);
                        let [hl, hr] = &sp.high;
                        up.process_spectra(hl, hr)
                    } else {
                        up.process_spectra(l, r)
                    }
                }
                _ => false,
            },
        };
        if !ok && !engine_fault_before {
            Faults::bump(&self.faults.internal);
        }
        let (acc, keep) = match &self.engine {
            Engine::Fixed(c) => (c.acc(), None),
            Engine::Upmix(u) => (u.acc(), u.keep_spectra()),
        };
        // On failure acc is zero: the EQ stage then just rings out its own history.
        // Upmix v2 kept part joins AFTER the DF EQ (added to the EQ stage's output
        // spectra, same overlap-save frame layout: no extra FFT, no latency).
        match &mut self.room {
            None => self.eq.process_from_acc_with(acc, keep, out_l, out_r),
            Some(room) => {
                // Room on (D-110): reflections from the HRTF branch only; the kept part
                // is inverse-transformed separately and added after the room.
                let [kl, kr] = &mut self.kept;
                self.eq
                    .process_from_acc_split(acc, keep, out_l, out_r, kl, kr);
                room.process(out_l, out_r);
                if keep.is_some() {
                    for (o, k) in out_l.iter_mut().zip(kl.iter()) {
                        *o += *k;
                    }
                    for (o, k) in out_r.iter_mut().zip(kr.iter()) {
                        *o += *k;
                    }
                }
            }
        }
        if let Some(sp) = &self.split {
            sp.add_direct(out_l, out_r);
        }
        if let Some(lfe) = &mut self.lfe {
            if let Some(x) = inputs.get(lfe.channel) {
                lfe.process_add(x, out_l, out_r);
            }
        }
        // Output guard: finite input can still overflow f32 (|x| ~ 1e38).
        if !(all_finite(out_l) && all_finite(out_r)) {
            Faults::bump(&self.faults.nonfinite_output_blocks);
            out_l.fill(0.0);
            out_r.fill(0.0);
            self.reset_state();
        }
    }
}

/// Choose the LF direct-path delay (0..=MAX_LF_DELAY samples) that best aligns it with
/// the calibrated ±30° HRTF pair (through HP, DF EQ) around the crossover: maximise the
/// worst level (dB) of the summed response for in-phase and for uncorrelated L/R over
/// [fc/4, 2 fc] (first maximum wins). Setup only. With MIT KEMAR at 48 kHz and the
/// default 24 dB EQ LF cap (D-017) this picks 4 samples (it was 1 with the 20 dB cap:
/// the minimum-phase EQ's larger LF boost adds group delay to the HRTF branch around
/// the crossover; the M1 note "0" predates the DF EQ). Pinned by a unit test.
fn lf_alignment_delay(hrtf: &Hrtf, fs: f64, fc: f64) -> Result<usize, ConvError> {
    let scores = lf_alignment_scores(hrtf, fs, fc)?;
    let mut best = (0usize, f64::NEG_INFINITY);
    for (d, &score) in scores.iter().enumerate() {
        if score > best.1 + 1e-9 {
            best = (d, score);
        }
    }
    Ok(best.0)
}

/// Score (worst summed level, dB) of every candidate delay 0..=MAX_LF_DELAY.
fn lf_alignment_scores(hrtf: &Hrtf, fs: f64, fc: f64) -> Result<Vec<f64>, ConvError> {
    use num_complex::Complex;
    let set = &hrtf.set;
    let spk = resolve(Layout::Stereo, set);
    let fl = spk[0].measurement;
    let mut cal = Calibrator::new(hrtf, fs, None)?;
    let g = cal.gain(fl, [1.0, 0.0])?;
    let (lp, hp) = LfSplit::sections(fs, fc);
    let dtft = |x: &[f64], w: f64| -> Complex<f64> {
        let step = Complex::from_polar(1.0, -w);
        let mut z = Complex::new(1.0, 0.0);
        let mut acc = Complex::new(0.0, 0.0);
        for v in x {
            acc += z * *v;
            z *= step;
        }
        acc
    };
    let nf = 48;
    let freqs: Vec<f64> = (0..nf)
        .map(|i| fc / 4.0 * 8f64.powf(i as f64 / (nf - 1) as f64))
        .collect();
    struct Pt {
        w: f64,
        lp: Complex<f64>,
        hll: Complex<f64>,
        hrl: Complex<f64>,
    }
    let pts: Vec<Pt> = freqs
        .iter()
        .map(|&f| {
            let w = 2.0 * std::f64::consts::PI * f / fs;
            let geq = dtft(&hrtf.eq_fir, w);
            let lpr = lp[0].response(w) * lp[1].response(w);
            let hpr = hp[0].response(w) * hp[1].response(w);
            Pt {
                w,
                lp: lpr,
                hll: hpr * geq * dtft(set.ir(fl, 0), w) * g,
                hrl: hpr * geq * dtft(set.ir(fl, 1), w) * g,
            }
        })
        .collect();
    Ok((0..=MAX_LF_DELAY)
        .map(|d| {
            let mut worst = f64::INFINITY;
            for p in &pts {
                let a = p.lp * Complex::from_polar(1.0, -p.w * d as f64) + p.hll;
                let inph = (a + p.hrl).norm_sqr();
                let unc = a.norm_sqr() + p.hrl.norm_sqr();
                worst = worst.min(inph.min(unc));
            }
            10.0 * worst.max(1e-300).log10()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The LF split delay the docs quote is what the search picks (KEMAR, 48 kHz, default
    /// EQ). The optimum is shallow (measured worst summed level -0.90 dB at d=0, -0.80 dB
    /// at d=4): the delay is a 0.1 dB refinement, not a correctness issue.
    /// Upmix v2 partial split (D-035): with the keep weight FORCED to 0..1 in every band,
    /// total two-ear power vs plain playback. Pans and decorrelated beds stay within 0.5 dB
    /// at every w. Binaural content: its w = 0 end is the relocate render (content-coloured,
    /// up to +1.1 dB, pre-existing), so the bound is 0.5 dB around the straight line (dB)
    /// between the two ends (the split's own cross-term error, `KEEP_SPLIT_RHO`).
    /// D-240 (pan image law): the binaural rows' bound is 0.75 dB (was 0.5). The narrower
    /// centre renders a binaural source's relocated share nearer the kept one, so the two are
    /// more coherent than `KEEP_SPLIT_RHO` assumes: measured worst 0.67 dB (bin 150, B = 64,
    /// w = 0.5; 0.46 with `pan_center = 1`), while the w = 0 end improved (bin 30: -0.60 ->
    /// 0.00). Forced partial weights only; pan / decorrelated rows keep 0.5 (measured <= 0.26).
    #[test]
    fn partial_split_level_probe() {
        use crate::levels::*;
        let h = crate::prepare(&crate::default_hrir_path(), 48000.0).unwrap();
        let fs = 48000.0;
        let n = period_for(fs);
        let p1 = periodic_comb(Shape::pink(), n, fs, 51, NOISE_RMS, (1, 0));
        let p2 = periodic_comb(Shape::pink(), n, fs, 52, NOISE_RMS, (1, 0));
        let bin = |az: f64| {
            let m = h.set.nearest(az, 0.0);
            let xd: Vec<f64> = p1.iter().map(|v| *v as f64).collect();
            let mut o = vec![vec![0.0f32; n], vec![0.0f32; n]];
            for (e, oo) in o.iter_mut().enumerate() {
                let y = crate::conv::convolve_f64(&xd, h.set.ir(m, e));
                let mut acc = vec![0.0f64; n];
                for (i, v) in y.iter().enumerate() {
                    acc[i % n] += v;
                }
                for (d, s) in oo.iter_mut().zip(acc) {
                    *d = s as f32;
                }
            }
            o
        };
        let pan = |az: f64| {
            let phi = std::f64::consts::FRAC_PI_4 * (1.0 - az / 90.0);
            vec![
                p1.iter()
                    .map(|v| v * phi.cos() as f32)
                    .collect::<Vec<f32>>(),
                p1.iter().map(|v| v * phi.sin() as f32).collect(),
            ]
        };
        let cases: Vec<(String, Vec<Vec<f32>>)> = vec![
            ("bin 30".into(), bin(30.0)),
            ("bin 90".into(), bin(90.0)),
            ("bin 150".into(), bin(150.0)),
            // L == R (KEMAR is symmetric): never kept in Auto (a real cross-spectrum),
            // printed only.
            ("mono 0".into(), bin(0.0)),
            ("pan 0".into(), pan(0.0)),
            ("pan 45".into(), pan(45.0)),
            ("pan 90".into(), pan(90.0)),
            ("decorr".into(), vec![p1.clone(), p2.clone()]),
        ];
        for b in [64usize, 256] {
            for (name, x) in &cases {
                let mut line = format!("B={b} {name:8}");
                let mut lv = Vec::new();
                for w in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    let cfg = RenderConfig::new(Layout::Stereo, true, b);
                    let mut r = Renderer::new(&h, fs, cfg).unwrap();
                    if let Engine::Upmix(u) = &mut r.engine {
                        u.force_keep(Some(w));
                    }
                    let (yl, yr) = render_steady(&mut r, x);
                    let (rl, rr) = reference_steady(Layout::Stereo, x, fs, &cfg);
                    let t = 10.0 * ((power(&yl) + power(&yr)) / (power(&rl) + power(&rr))).log10();
                    line += &format!("  w{w:.2} {t:+.2}");
                    lv.push((w as f64, t));
                }
                println!("{line}");
                let (t0, t1) = (lv[0].1, lv[4].1);
                for &(w, t) in lv.iter().filter(|_| !name.starts_with("mono")) {
                    let base = if name.starts_with("bin") {
                        t0 + w * (t1 - t0)
                    } else {
                        0.0
                    };
                    let bound = if name.starts_with("bin") { 0.75 } else { 0.5 };
                    assert!((t - base).abs() <= bound, "B={b} {name} w={w}: {t:+.2} dB");
                }
            }
        }
    }

    /// Finding 5 (Stage 1 review): a partial split sums the delayed passthrough with an
    /// HRTF re-render of the SAME content, i.e. a comb. Bed-free binaural source, forced w:
    /// per-bin amplitude of the output relative to the interference-free power sum of its
    /// two parts, `sqrt(w |Y_1|² + a_p(w)² |Y_0|²)` (Y_1 passthrough, Y_0 full HRTF render),
    /// 500 Hz-16 kHz, percentiles. Printed (evidence); asserted only at w = 1 (flat).
    #[test]
    fn partial_split_comb_probe() {
        use crate::levels::*;
        use realfft::RealFftPlanner;
        let h = crate::prepare(&crate::default_hrir_path(), 48000.0).unwrap();
        let fs = 48000.0;
        let n = period_for(fs);
        let p1 = periodic_comb(Shape::pink(), n, fs, 51, NOISE_RMS, (1, 0));
        let mut fft = RealFftPlanner::<f64>::new();
        let fwd = fft.plan_fft_forward(n);
        let spec = |x: &[f32]| {
            let mut a: Vec<f64> = x.iter().map(|v| *v as f64).collect();
            let mut o = fwd.make_output_vec();
            fwd.process(&mut a, &mut o).unwrap();
            o.iter().map(|c| c.norm()).collect::<Vec<f64>>()
        };
        for az in [30.0, 90.0, 150.0] {
            let m = h.set.nearest(az, 0.0);
            let xd: Vec<f64> = p1.iter().map(|v| *v as f64).collect();
            let x: Vec<Vec<f32>> = (0..2)
                .map(|e| {
                    let y = crate::conv::convolve_f64(&xd, h.set.ir(m, e));
                    let mut acc = vec![0.0f64; n];
                    for (i, v) in y.iter().enumerate() {
                        acc[i % n] += v;
                    }
                    acc.iter().map(|v| *v as f32).collect()
                })
                .collect();
            let b = 128;
            let out = |w: f32| {
                let cfg = RenderConfig::new(Layout::Stereo, true, b);
                let mut r = Renderer::new(&h, fs, cfg).unwrap();
                if let Engine::Upmix(u) = &mut r.engine {
                    u.force_keep(Some(w));
                }
                render_steady(&mut r, &x)
            };
            let (pl, pr) = out(1.0);
            let (sl, sr) = (spec(&pl), spec(&pr));
            let (zl, zr) = out(0.0);
            let (hl, hr) = (spec(&zl), spec(&zr));
            let (k0, k1) = (
                (500.0 * n as f64 / fs) as usize,
                (16000.0 * n as f64 / fs) as usize,
            );
            let mut line = format!("bin {az:5.0}:");
            for w in [0.25f32, 0.5, 0.75, 1.0] {
                let (yl, yr) = out(w);
                let (ql, qr) = (spec(&yl), spec(&yr));
                let rho = 0.12f64; // KEEP_SPLIT_RHO
                let wd = w as f64;
                let ap = -wd.sqrt() * rho + (wd * rho * rho + 1.0 - wd).max(0.0).sqrt();
                let inc = |s: f64, h0: f64| (wd * s * s + ap * ap * h0 * h0).sqrt().max(1e-30);
                let mut d: Vec<f64> = (k0..k1)
                    .flat_map(|k| [ql[k] / inc(sl[k], hl[k]), qr[k] / inc(sr[k], hr[k])])
                    .map(|v| 20.0 * v.max(1e-12).log10())
                    .collect();
                d.sort_by(|a, c| a.partial_cmp(c).unwrap());
                let pc = |q: f64| d[((d.len() - 1) as f64 * q) as usize];
                line += &format!(
                    "  w{w:.2} p1 {:+6.1} p50 {:+5.1} p99 {:+5.1} dB",
                    pc(0.01),
                    pc(0.5),
                    pc(0.99)
                );
                if w == 1.0 {
                    assert!(pc(0.01).abs() < 0.01 && pc(0.99).abs() < 0.01);
                }
            }
            println!("{line}");
        }
    }

    #[test]
    fn lf_alignment_delay_matches_docs() {
        let h = crate::prepare(&crate::default_hrir_path(), 48000.0).unwrap();
        let sc = lf_alignment_scores(&h, 48000.0, 250.0).unwrap();
        let d = lf_alignment_delay(&h, 48000.0, 250.0).unwrap();
        let row: Vec<String> = sc.iter().take(10).map(|v| format!("{v:+.3}")).collect();
        println!(
            "LF delay scores d=0..9 (worst summed dB): {}",
            row.join(" ")
        );
        println!("chosen {d}");
        assert_eq!(d, 4, "docs (D-019, D-034) say 4 samples");
        let r = Renderer::new(&h, 48000.0, RenderConfig::new(Layout::Stereo, true, 128)).unwrap();
        assert_eq!(r.info().lf_delay, Some(4));
    }
}
