//! OFFLINE level measurement (tests, `hrtfctl levels`, evidence). Not real-time code:
//! allocates freely. Never used by `Renderer::process`.
//!
//! Method (D-018): every test signal is PERIODIC (period `n`, synthesised bin by bin in
//! the frequency domain, deterministic random phases), the renderer is run for two
//! periods and the second is measured, so the measured power is the exact steady-state
//! (circular) power with no estimation noise. The reference is plain playback of the
//! same input ([`Layout::downmix`] + the identical LFE low-pass), measured the same way.
//! Level = per-ear output power / per-ear reference power, dB.
//!
//! "Decorrelated" channels are made EXACTLY orthogonal: channel `c` of `C` only uses
//! FFT bins `k ≡ c (mod C)` (same spectral envelope, disjoint bins), so no cross-term
//! between channels survives a period. For the LTI configurations (everything except the
//! upmix) each channel is additionally rendered alone and the powers are summed, which is
//! the exact expectation over all phase relations (this is also how multichannel TONES
//! are treated: a tone per channel at the same frequency cannot be decorrelated).

use crate::layout::Layout;
use crate::render::{RenderConfig, Renderer};
use crate::Hrtf;
use realfft::RealFftPlanner;

pub const BAND_LO_HZ: f64 = 20.0;
pub const BAND_HI_HZ: f64 = 20000.0;
/// Default period: 2^16 samples (1.37 s at 48 kHz), longer than any IR + EQ + settling.
pub const PERIOD: usize = 1 << 16;
/// RMS of every noise channel (-20 dBFS).
pub const NOISE_RMS: f64 = 0.1;

/// Spectral shape of a periodic test signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// Flat power density over [lo, hi].
    White { lo: f64, hi: f64 },
    /// 1/f power density over [lo, hi].
    Pink { lo: f64, hi: f64 },
    /// Sine at the bin nearest `f` (exactly periodic in the period).
    Tone { f: f64 },
}

impl Shape {
    pub fn pink() -> Self {
        Shape::Pink {
            lo: BAND_LO_HZ,
            hi: BAND_HI_HZ,
        }
    }
    pub fn white() -> Self {
        Shape::White {
            lo: BAND_LO_HZ,
            hi: BAND_HI_HZ,
        }
    }
    /// Pink octave band centred on `fc` (fc/sqrt2 .. fc*sqrt2).
    pub fn octave(fc: f64) -> Self {
        Shape::Pink {
            lo: fc / std::f64::consts::SQRT_2,
            hi: fc * std::f64::consts::SQRT_2,
        }
    }
}

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next_f64(&mut self) -> f64 {
        let s = &mut self.0;
        *s ^= *s >> 12;
        *s ^= *s << 25;
        *s ^= *s >> 27;
        (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Period for rate `fs`: ~1.37 s (2^16 at 48 kHz), so the bin spacing is the same at
/// every rate.
pub fn period_for(fs: f64) -> usize {
    ((fs * PERIOD as f64 / 48000.0).round() as usize).next_power_of_two()
}

/// One period of a test signal, `rms` (noise) or peak `rms*sqrt2` (tone), f32.
/// `seed` selects the phases. `comb = (m, r)` keeps only bins `k ≡ r (mod m)` (tones:
/// moved to bin `k0 + r`), for exactly orthogonal channels.
pub fn periodic_comb(
    shape: Shape,
    n: usize,
    fs: f64,
    seed: u64,
    rms: f64,
    comb: (usize, usize),
) -> Vec<f32> {
    let mut planner = RealFftPlanner::<f64>::new();
    let inv = planner.plan_fft_inverse(n);
    let mut spec = inv.make_input_vec();
    let mut rng = Rng::new(seed);
    let df = fs / n as f64;
    for (k, c) in spec.iter_mut().enumerate() {
        let ph = 2.0 * std::f64::consts::PI * rng.next_f64();
        let f = k as f64 * df;
        let mag2 = match shape {
            _ if k % comb.0.max(1) != comb.1 => 0.0,
            Shape::White { lo, hi } if f >= lo && f <= hi => 1.0,
            Shape::Pink { lo, hi } if f >= lo && f <= hi => 1.0 / f,
            _ => 0.0,
        };
        *c = num_complex::Complex::from_polar(mag2.sqrt(), ph);
    }
    if let Shape::Tone { f } = shape {
        let k = ((f / df).round() as usize + comb.1).clamp(1, n / 2 - 1);
        spec[k] = num_complex::Complex::from_polar(1.0, spec[k].arg());
    }
    spec[0].im = 0.0;
    if let Some(c) = spec.last_mut() {
        c.im = 0.0;
    }
    let mut x = inv.make_output_vec();
    if inv.process(&mut spec, &mut x).is_err() {
        return vec![0.0; n];
    }
    let p = x.iter().map(|v| v * v).sum::<f64>() / n as f64;
    let g = if p > 0.0 { rms / p.sqrt() } else { 0.0 };
    x.iter().map(|v| (v * g) as f32).collect()
}

/// One period of a test signal (all bins), see [`periodic_comb`].
pub fn periodic(shape: Shape, n: usize, fs: f64, seed: u64, rms: f64) -> Vec<f32> {
    periodic_comb(shape, n, fs, seed, rms, (1, 0))
}

/// Mean power of a slice.
pub fn power(x: &[f32]) -> f64 {
    x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64
}

/// Run `r` over two periods of `inputs` (each one period long, a multiple of the block)
/// and return the second period of both ears.
pub fn render_steady(r: &mut Renderer, inputs: &[Vec<f32>]) -> (Vec<f32>, Vec<f32>) {
    let b = r.block();
    let n = inputs[0].len();
    let mut ol = vec![0.0f32; 2 * n];
    let mut or = vec![0.0f32; 2 * n];
    for k in 0..2 * n / b {
        let off = (k * b) % n;
        let refs: Vec<&[f32]> = inputs.iter().map(|x| &x[off..off + b]).collect();
        r.process(
            &refs,
            &mut ol[k * b..(k + 1) * b],
            &mut or[k * b..(k + 1) * b],
        );
    }
    (ol[n..].to_vec(), or[n..].to_vec())
}

/// Plain playback of the same input: downmix to the ears + the renderer's LFE path
/// (same filter, same gain), steady state over the second period.
pub fn reference_steady(
    layout: Layout,
    inputs: &[Vec<f32>],
    fs: f64,
    cfg: &RenderConfig,
) -> (Vec<f32>, Vec<f32>) {
    let n = inputs[0].len();
    let dm = layout.downmix();
    let mut l = vec![0.0f64; n];
    let mut r = vec![0.0f64; n];
    for (c, x) in inputs.iter().enumerate() {
        for i in 0..n {
            l[i] += dm[c][0] * x[i] as f64;
            r[i] += dm[c][1] * x[i] as f64;
        }
    }
    if let Some(ch) = layout.lfe_index() {
        use crate::render::Biquad;
        let q = [0.541_196_100_146_197, 1.306_562_964_876_376_5];
        let mut st = [
            Biquad::lowpass(fs, cfg.lfe_cutoff_hz, q[0]),
            Biquad::lowpass(fs, cfg.lfe_cutoff_hz, q[1]),
        ];
        let g = 10f64.powf(cfg.lfe_gain_db / 20.0);
        let x = &inputs[ch];
        let mut y = vec![0.0f64; n];
        for _ in 0..2 {
            for (i, v) in x.iter().enumerate() {
                let a = st[0].tick(*v as f64);
                y[i] = st[1].tick(a) * g;
            }
        }
        for i in 0..n {
            l[i] += y[i];
            r[i] += y[i];
        }
    }
    (
        l.iter().map(|v| *v as f32).collect(),
        r.iter().map(|v| *v as f32).collect(),
    )
}

/// Per-ear output and reference power of `inputs` rendered jointly.
pub fn powers(
    hrtf: &Hrtf,
    cfg: RenderConfig,
    inputs: &[Vec<f32>],
) -> Result<([f64; 2], [f64; 2]), String> {
    let fs = hrtf.sample_rate();
    let mut r = Renderer::new(hrtf, fs, cfg).map_err(|e| e.to_string())?;
    let (yl, yr) = render_steady(&mut r, inputs);
    if r.fault() {
        return Err("renderer fault".into());
    }
    let (rl, rr) = reference_steady(cfg.layout, inputs, fs, &cfg);
    Ok(([power(&yl), power(&yr)], [power(&rl), power(&rr)]))
}

fn ratio_db(out: [f64; 2], refp: [f64; 2]) -> [f64; 2] {
    let db = |a: f64, b: f64| 10.0 * (a.max(1e-300) / b.max(1e-300)).log10();
    [db(out[0], refp[0]), db(out[1], refp[1])]
}

/// Per-ear level of the renderer vs plain playback, dB (inputs rendered jointly).
pub fn level_db(hrtf: &Hrtf, cfg: RenderConfig, inputs: &[Vec<f32>]) -> Result<[f64; 2], String> {
    let (o, r) = powers(hrtf, cfg, inputs)?;
    Ok(ratio_db(o, r))
}

/// Per-ear level with every channel rendered ALONE and the powers summed: the exact
/// decorrelated-input level of an LTI configuration.
pub fn level_db_power_sum(
    hrtf: &Hrtf,
    cfg: RenderConfig,
    inputs: &[Vec<f32>],
) -> Result<[f64; 2], String> {
    let n = inputs[0].len();
    let (mut o, mut r) = ([0.0f64; 2], [0.0f64; 2]);
    for c in 0..inputs.len() {
        let one: Vec<Vec<f32>> = (0..inputs.len())
            .map(|i| {
                if i == c {
                    inputs[i].clone()
                } else {
                    vec![0.0; n]
                }
            })
            .collect();
        let (oc, rc) = powers(hrtf, cfg, &one)?;
        for e in 0..2 {
            o[e] += oc[e];
            r[e] += rc[e];
        }
    }
    Ok(ratio_db(o, r))
}

/// How the channels of a multichannel test signal relate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coherence {
    /// Independent phases per channel (decorrelated; tones: fixed random phases, i.e.
    /// still coherent between channels — reported as such).
    Decorrelated,
    /// Stereo only: L = R.
    InPhase,
    /// Stereo only: L = -R.
    AntiPhase,
}

/// Build the input channels for `layout` (LFE channel included, same shape).
pub fn make_inputs(
    layout: Layout,
    shape: Shape,
    coh: Coherence,
    n: usize,
    fs: f64,
) -> Vec<Vec<f32>> {
    let ch = layout.channels();
    match coh {
        Coherence::Decorrelated => (0..ch)
            .map(|c| periodic_comb(shape, n, fs, 1000 + 17 * c as u64, NOISE_RMS, (ch, c)))
            .collect(),
        Coherence::InPhase | Coherence::AntiPhase => {
            let x = periodic(shape, n, fs, 4242, NOISE_RMS);
            let s = if coh == Coherence::AntiPhase {
                -1.0
            } else {
                1.0
            };
            let y: Vec<f32> = x.iter().map(|v| v * s).collect();
            let mut v = vec![x, y];
            v.truncate(ch);
            v
        }
    }
}

/// The reviewer's signal set: (label, shape).
pub fn standard_shapes() -> Vec<(&'static str, Shape)> {
    vec![
        ("white", Shape::white()),
        ("pink", Shape::pink()),
        ("oct 125 Hz", Shape::octave(125.0)),
        ("oct 1 kHz", Shape::octave(1000.0)),
        ("oct 4 kHz", Shape::octave(4000.0)),
        ("oct 8 kHz", Shape::octave(8000.0)),
        ("tone 1 kHz", Shape::Tone { f: 1000.0 }),
        ("tone 60 Hz", Shape::Tone { f: 60.0 }),
    ]
}

/// One row of a level table.
#[derive(Debug, Clone)]
pub struct LevelRow {
    pub config: String,
    pub signal: String,
    pub db: [f64; 2],
}

/// The standard configurations: (label, layout, upmix, coherence).
pub fn standard_configs() -> Vec<(&'static str, Layout, bool, Coherence)> {
    use Coherence::*;
    vec![
        ("mono", Layout::Mono, false, Decorrelated),
        ("stereo off", Layout::Stereo, false, Decorrelated),
        ("stereo on", Layout::Stereo, true, Decorrelated),
        ("5.1", Layout::Surround51, false, Decorrelated),
        ("7.1", Layout::Surround71, false, Decorrelated),
        ("stereo off L=R", Layout::Stereo, false, InPhase),
        ("stereo on L=R", Layout::Stereo, true, InPhase),
        ("stereo off L=-R", Layout::Stereo, false, AntiPhase),
        ("stereo on L=-R", Layout::Stereo, true, AntiPhase),
    ]
}

/// Level of one configuration and signal (decorrelated LTI configs: power sum).
pub fn level_of(
    hrtf: &Hrtf,
    layout: Layout,
    upmix: bool,
    coh: Coherence,
    shape: Shape,
    block: usize,
) -> Result<[f64; 2], String> {
    let fs = hrtf.sample_rate();
    let n = period_for(fs);
    let inputs = make_inputs(layout, shape, coh, n, fs);
    let cfg = RenderConfig::new(layout, upmix, block);
    let lti = !(layout == Layout::Stereo && upmix);
    if lti && coh == Coherence::Decorrelated && inputs.len() > 1 {
        level_db_power_sum(hrtf, cfg, &inputs)
    } else {
        level_db(hrtf, cfg, &inputs)
    }
}

/// Full table for one HRTF preparation and block size.
pub fn level_table(hrtf: &Hrtf, block: usize) -> Result<Vec<LevelRow>, String> {
    let mut rows = Vec::new();
    for (cname, layout, upmix, coh) in standard_configs() {
        for (sname, shape) in standard_shapes() {
            rows.push(LevelRow {
                config: cname.into(),
                signal: sname.into(),
                db: level_of(hrtf, layout, upmix, coh, shape, block)?,
            });
        }
    }
    Ok(rows)
}
